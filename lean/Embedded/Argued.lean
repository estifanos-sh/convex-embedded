/-!
# A field row's argument is handed a head only when its caller already holds it

The model of the capability that gates the hand-off of a collaborative field's head value into a
run's declared argument (fields/log.yaml, Needed, Reads). A record's field row names a field and
the argument its run reads it as; the deployment reads the field's head and hands it into that
argument before the run (fields/log.yaml, Prepared). On the deployment today nothing checks that
the caller may read the field, so a record naming a field its caller cannot read has that field's
head handed into an argument its handler can store or throw: a cross-field disclosure
(principles.yaml, Authorization).

The design is the smallest core that closes it (coordinator, 2026-12-24): the deployment never
hands a head value the caller has not already proved it holds. A disclosure of a field to a caller
mints `cap(identity, field, upTo, disclosed)`, a keyed seal over the value it was shown and the
bound past which it reads nothing (fields/disclosure.yaml, Capability; mutations/admission.yaml,
Based). The hand-off reuses `Capabilities.bound` (component/sequenced/capabilities.ts):

- `read` — the cap verifies for this caller and field, its `disclosed` digest is the head's, and
  the head stands within the bound: the caller already holds this value. Hand it.
- `renew` — the cap verifies but the head is not the value it was shown, or stands past the bound
  (a plain write moved the value without moving the position, feeds.yaml, Renewed; or a page since
  carried it further): hand nothing, answer the record `stale`, so it goes again prepared first
  (Hold) and its device re-reads the field through a fresh page, which the application's own query
  gates (principles.yaml, Authorization) and which re-discloses it or refuses.
- `refused` — no cap, or another caller's or field's: refuse `EMBEDDED_REJECTED` before the read.

So the handler receives the head only on `read`, when the caller already holds that exact value, and
discloses nothing new whatever it does with it — no guard on its error or its writes, and no
assumption that the application refuses a removed member. A field with no head needs no cap, and a
row the caller inserted this push holds its own value (fields/feeds.yaml, Reasked; sync/push.yaml,
Serial): `own` is derived from what the deployment's run inserted, however the push splits, never
from the record's claimed inserts.

`Design` states where the check is, so today's (no check) and a post-run check are played beside
the design. The head reaching the caller is observed as `ran (some v)`. The design hands it only
when the caller holds it (`before_hands_only_held`), so no new value is disclosed; today and a
post-run refusal disclose a value the caller never held.

Residual, not closed here: the gate's outcome (hand, renew, refuse) is one bit per push, so a
caller holding a cap can learn whether the field still equals the value it already holds by whether
its save is handed or renewed. It learns no value it did not already hold.
-/

namespace Embedded.Argued

/-- A capability as a disclosure mints it: the caller and field it was minted for, the digest of
the value it was shown, and the bound past which it reads nothing. -/
structure Cap where
  identity : Nat
  field : Nat
  disclosed : Nat
  upTo : Nat
deriving DecidableEq, Repr

/-- A record's field row at the hand-off: the caller the push is authenticated as, the field its
argument reads and that field's head (absent when the field has none) at position `headAt`, the
capability the row carries, and whether the deployment's run inserted the row this push. -/
structure Row where
  caller : Nat
  field : Nat
  head : Option Nat
  headAt : Nat
  cap : Option Cap
  own : Bool
deriving DecidableEq, Repr

/-- The outcome of `Capabilities.bound` for the head value, and the two cap-less proceed cases. -/
inductive Gate where
  /-- Refuse `EMBEDDED_REJECTED` before the read. -/
  | refuse
  /-- Hand nothing, answer `stale`; the device re-reads through a fresh page. -/
  | renew
  /-- Hand the head: the caller already holds it, or it is the caller's own insert. -/
  | hand
  /-- The field has no head: proceed, handing nothing, no cap needed. -/
  | nothing
deriving DecidableEq, Repr

def Cap.verifies (c : Cap) (r : Row) : Prop := c.identity = r.caller ∧ c.field = r.field

instance (c : Cap) (r : Row) : Decidable (c.verifies r) := by unfold Cap.verifies; infer_instance

/-- The gate the deployment runs at the hand-off (`Capabilities.bound`, with the no-head and own
cases). -/
def Row.gate (r : Row) : Gate :=
  match r.head with
  | none => .nothing
  | some v =>
    if r.own = true then .hand
    else match r.cap with
      | none => .refuse
      | some c =>
        if c.verifies r then
          if c.disclosed = v ∧ r.headAt ≤ c.upTo then .hand else .renew
        else .refuse

/-- A verifying cap minted over value `v`. -/
def Row.capHolds (r : Row) (v : Nat) : Prop :=
  match r.cap with
  | some c => c.verifies r ∧ c.disclosed = v
  | none => False

instance (r : Row) (v : Nat) : Decidable (r.capHolds v) := by
  unfold Row.capHolds; split <;> infer_instance

/-- The caller has already proved it holds value `v` of the field: it inserted the row (its own
value), or holds a verifying cap minted over `v`. -/
def Row.holds (r : Row) (v : Nat) : Prop := (r.own = true ∧ r.head = some v) ∨ r.capHolds v

instance (r : Row) (v : Nat) : Decidable (r.holds v) := by unfold Row.holds; infer_instance

/-- What the caller can observe of the field after the run: `ran (some v)` means the head `v`
reached the caller (via a thrown error or a field it reads); `ran none` nothing of it did;
`renewed` the record was answered stale and re-reads through a fresh page; `refused` the hand-off
refused before the read. -/
inductive Ran where
  | refused
  | renewed
  | ran (observed : Option Nat)
deriving DecidableEq, Repr

/-- The deployment today: the head is always handed, and a handler may store or throw it. -/
def today (r : Row) : Ran := .ran r.head

/-- A post-run check: the head is handed, then the run refused where the caller may not read it,
but the throw already returned the head. -/
def after (r : Row) : Ran := .ran r.head

/-- The design: the hand-off runs the gate, handing the head only where the caller holds it. -/
def before (r : Row) : Ran :=
  match r.gate with
  | .hand => .ran r.head
  | .nothing => .ran none
  | .renew => .renewed
  | .refuse => .refused

/-- A caller with no cap of a field it did not insert, the field having a head. -/
def foreign : Row where
  caller := 1; field := 7; head := some 42; headAt := 5; cap := none; own := false

/-- A caller handed a cap another caller holds of the field. -/
def stolen : Row where
  caller := 1; field := 7; head := some 42; headAt := 5
  cap := some { identity := 2, field := 7, disclosed := 42, upTo := 9 }; own := false

/-- A member removed since its last page: its cap verifies, but a write since changed the field, so
its `disclosed` is not the head though the position has not passed the bound. -/
def removed : Row where
  caller := 1; field := 7; head := some 99; headAt := 5
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }; own := false

/-- A plain write moved the value without moving the position (feeds.yaml, Renewed): `headAt ≤ upTo`
still, but `disclosed` is not the head. -/
def plainWrite : Row := removed

/-- An honest caller, the head the value its cap was minted over, within the bound. -/
def honest : Row where
  caller := 1; field := 7; head := some 42; headAt := 5
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }; own := false

/-- A caller that inserted the row and edits its field before any page: no cap, its own value. -/
def owned : Row where
  caller := 1; field := 7; head := some 42; headAt := 0; cap := none; own := true

/-- A field with no head: no cap needed. -/
def absent : Row where
  caller := 1; field := 7; head := none; headAt := 0; cap := none; own := false

theorem foreign_gate : foreign.gate = .refuse := by decide
theorem stolen_gate : stolen.gate = .refuse := by decide
theorem removed_gate : removed.gate = .renew := by decide
theorem honest_gate : honest.gate = .hand := by decide
theorem owned_gate : owned.gate = .hand := by decide
theorem absent_gate : absent.gate = .nothing := by decide

theorem foreign_unheld : ¬ foreign.holds 42 := by decide
theorem removed_unheld : ¬ removed.holds 99 := by decide

/-- Today the head of a field its caller never held is handed: a disclosure. -/
theorem today_discloses : ¬ foreign.holds 42 ∧ today foreign = .ran (some 42) :=
  ⟨foreign_unheld, rfl⟩

/-- Refusing only after the run still hands the head, which a thrown error discloses. -/
theorem after_discloses : ¬ foreign.holds 42 ∧ after foreign = .ran (some 42) :=
  ⟨foreign_unheld, rfl⟩

/-- Where the gate hands, the caller already holds the head value. -/
theorem gate_hand_holds {r : Row} {v : Nat} (hg : r.gate = .hand) (hv : r.head = some v) :
    r.holds v := by
  unfold Row.gate at hg
  rw [hv] at hg
  dsimp only at hg
  by_cases ho : r.own = true
  · exact Or.inl ⟨ho, hv⟩
  · rw [if_neg ho] at hg
    cases hc : r.cap with
    | none => rw [hc] at hg; dsimp only at hg; exact absurd hg (by decide)
    | some c =>
      rw [hc] at hg; dsimp only at hg
      by_cases hvf : c.verifies r
      · rw [if_pos hvf] at hg
        by_cases hd : c.disclosed = v ∧ r.headAt ≤ c.upTo
        · exact Or.inr (by unfold Row.capHolds; rw [hc]; exact ⟨hvf, hd.1⟩)
        · rw [if_neg hd] at hg; exact absurd hg (by decide)
      · rw [if_neg hvf] at hg; exact absurd hg (by decide)

/-- The core: under the design, a head reaches the caller only when it already holds that value, so
nothing new is disclosed, whatever the handler does with it. -/
theorem before_hands_only_held {r : Row} {v : Nat} (h : before r = .ran (some v)) : r.holds v := by
  unfold before at h
  split at h
  · next hg => injection h with h'; exact gate_hand_holds hg h'
  · next hg => simp at h
  · next hg => simp at h
  · next hg => simp at h

/-- A removed member, whose cap verifies its identity and field, whose field changed since its page,
is renewed and handed nothing: it learns no new value (the disclosure the digest check stops). -/
theorem before_removed_renews : before removed = .renewed ∧ ¬ removed.holds 99 := by
  refine ⟨?_, removed_unheld⟩
  unfold before; rw [removed_gate]

/-- A plain write that moves the value within the bound is caught by the digest, not the position. -/
theorem before_plain_write_renews : before plainWrite = .renewed := before_removed_renews.1

/-- A caller that holds the head is handed it: the honest hand-off and an own insert proceed. -/
theorem before_faithful {r : Row} (h : r.gate = .hand) : before r = .ran r.head := by
  unfold before; rw [h]

/-- A field with no head is handed nothing, needing no cap. -/
theorem before_absent_ok : before absent = .ran none := by
  unfold before; rw [absent_gate]

end Embedded.Argued
