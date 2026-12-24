/-!
# A field row's argument is handed a head only to a cap-holder, and leaks nothing to one the
# application refuses

The model of the capability that gates the hand-off of a collaborative field's head value into a
run's declared argument (fields/log.yaml, Needed, Reads). A record's field row names a field and
the argument its run reads it as; the deployment reads the field's head and hands it into that
argument before the run (fields/log.yaml, Prepared), so a member whose field another writer moved
is handed the current head and rebases its edit over it (Reads, Hold). On the deployment today
nothing checks that the caller may read the field, so a record naming a field its caller cannot
read has that field's head handed into an argument its handler can store or throw: a cross-field
disclosure (principles.yaml, Authorization).

A design that hands only a value the caller's cap is minted over closes the disclosure but does not
converge: a current member saving a field another writer typed has a stale digest, so it would
renew forever as the head keeps moving, and one unanswered push blocks every later write
(principles.yaml, NoLoss). So the head must be handed to a member whose edit is live, and the gate
is two layers:

- **The deployment refuses a caller with no verifying cap of the named field** before the read
  (`capabilityMissing`/`capabilityForeign`): a cross-field attacker, naming a field it was never
  disclosed, is refused and reads nothing. This is the one check that closes the disclosure, since
  such a caller holds no grant of the field (`fields_grant` gives none).
- **A verifying cap is handed the head, and the application refuses a removed member** (principles.
  yaml, Authorization: a mutation checks access again). A caller that once held the field but may
  not now (a removed member, or a stale digest or bound) is still handed the head so a member still
  writing rebases; the application's handler is what refuses one no longer entitled. The hand-off
  guards the error channel so that refusal leaks nothing: every error after the hand-off —
  `validateJson` (which runs outside the run's try), a settle schema error, a crossing refusal — is
  a plain `EMBEDDED_REJECTED` carrying no handler data and no `argued` digests. The commit rests on
  the application refusing a removed member's write, stated as the assumption `appAllows`.

So the head reaches a caller only as a value it holds (its own insert, or a cap minted over the
head within the bound), or as one the application authorizes it to write (`appAllows`); a caller the
deployment or the application refuses observes nothing. A field with no head needs no cap, and a row
the caller inserted holds its own value only while nobody wrote since the insert, checked against
the born value's digest, as a cap is (feeds.yaml, Reasked).

Two measurements the code must honour, not visible in this abstract model:

1. The digest is compared with the exact value that would be handed, which for a field-log row is
   the row value with its unfolded log entries folded in (bases.ts, `#moved`, `through`), not the
   stored row; otherwise another writer's unsettled ops pass under a matching digest.
2. `Capabilities.bound` serves held fields today (chunks.ts); a field-log row needs its own head
   and position supplied to it.
-/

namespace Embedded.Argued

/-- A capability as a disclosure mints it: the caller and field it was minted for, the digest of the
value it was shown, and the bound past which it reads nothing. -/
structure Cap where
  identity : Nat
  field : Nat
  disclosed : Nat
  upTo : Nat
deriving DecidableEq, Repr

/-- A record's field row at the hand-off. `head` is the value that would be handed (for a field-log
row, the row with its unfolded entries; absent when the field has none) at position `headAt`. `born`
is the value the caller's insert of the row seeded, where `own`. `appAllows` is whether the
application's handler authorizes this caller's write of the field (principles.yaml, Authorization). -/
structure Row where
  caller : Nat
  field : Nat
  head : Option Nat
  headAt : Nat
  born : Option Nat
  cap : Option Cap
  own : Bool
  appAllows : Bool
deriving DecidableEq, Repr

/-- The cap verifies for this row's caller and field: a disclosure minted it for them. This is the
deployment's check, and the one that refuses a cross-field caller before the read. -/
def Row.verifyingCap (r : Row) : Bool :=
  match r.cap with
  | some c => c.identity = r.caller && c.field = r.field
  | none => false

/-- The caller holds the exact head value within the cap's bound: the cap verifies, its `disclosed`
digest is the head's (the value digest, not only the position), and the head stands within `upTo`.
Such a caller provably holds the value handed, so it needs no reliance on the application's check. -/
def Row.withinBound (r : Row) : Bool :=
  match r.cap, r.head with
  | some c, some v => c.identity = r.caller && c.field = r.field && c.disclosed = v && r.headAt ≤ c.upTo
  | _, _ => false

/-- The caller inserted the row and nothing has been written since: its head is the value it
seeded, checked by digest as a cap is. -/
def Row.ownFresh (r : Row) : Bool := r.own && (r.head = r.born)

/-- What became of the record at the hand-off and run. -/
inductive Ran where
  /-- The field had no head: the run proceeds, nothing of a head handed. -/
  | noHead
  /-- The deployment refused before the read: the handler never ran. -/
  | refusedBeforeRead
  /-- The head was handed, the handler erred, and a plain `EMBEDDED_REJECTED` carrying no handler
  data answered: nothing of the head reaches the caller. -/
  | plainRefused
  /-- The head was handed and the handler committed: the head may reach a field the caller reads. -/
  | committed
deriving DecidableEq, Repr

/-- Whether the head could reach the caller. -/
def Ran.observes : Ran → Bool
  | .committed => true
  | _ => false

/-- The deployment today: the head is always handed, so a handler may commit it anywhere. -/
def today (r : Row) : Ran := if r.head = none then .noHead else .committed

/-- A post-run check: the head is handed and the run refused where the caller may not read it, but
the throw returned the head — modelled as committed, since the error carried handler data. -/
def after (r : Row) : Ran := today r

/-- The design: refuse a caller with no verifying cap of the named field before the read; a caller
within the bound, or an own-fresh insert, holds the value and commits; a verifying cap past the
bound (a stale digest or position) is handed the head, and the handler commits where the
application allows while any error after the hand-off is a plain refusal (no handler data). -/
def before (r : Row) : Ran :=
  match r.head with
  | none => .noHead
  | some _ =>
    if r.ownFresh || r.withinBound then .committed
    else if r.verifyingCap then
      if r.appAllows then .committed else .plainRefused
    else .refusedBeforeRead

/-- A cross-field attacker: it names a field it was never disclosed, so it holds no verifying cap,
whatever mutation of its own it calls (`appAllows` true for that mutation). -/
def foreign : Row where
  caller := 1; field := 7; head := some 42; headAt := 5; born := none
  cap := none; own := false; appAllows := true

/-- A member removed since its last page: its cap verifies, but the application refuses its write. -/
def removed : Row where
  caller := 1; field := 7; head := some 99; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }; own := false
  appAllows := false

/-- A current member saving a field another writer typed: its cap verifies though its digest is
stale (a plain write moved the value within the position bound, feeds.yaml, Renewed), and the
application allows its write. -/
def member : Row where
  caller := 1; field := 7; head := some 99; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }; own := false
  appAllows := true

/-- An honest member whose cap is minted over the head within the bound: it holds the exact value. -/
def honest : Row where
  caller := 1; field := 7; head := some 42; headAt := 5; born := none
  cap := some { identity := 1, field := 7, disclosed := 42, upTo := 9 }; own := false
  appAllows := true

/-- A caller that inserted the row and edits its field before any page: its own value. -/
def owned : Row where
  caller := 1; field := 7; head := some 42; headAt := 0; born := some 42
  cap := none; own := true; appAllows := true

/-- A field with no head: no cap needed. -/
def absent : Row where
  caller := 1; field := 7; head := none; headAt := 0; born := none
  cap := none; own := false; appAllows := false

/-- Today hands the head of a field its caller never held: a disclosure. -/
theorem today_discloses : ¬ foreign.verifyingCap ∧ ¬ foreign.ownFresh ∧ (today foreign).observes :=
  ⟨by decide, by decide, by decide⟩

/-- A post-run refusal still returns the head through the error. -/
theorem after_discloses : ¬ foreign.verifyingCap ∧ (after foreign).observes := ⟨by decide, by decide⟩

/-- The cross-field attacker is refused before the read and observes nothing: the one check that
closes the disclosure. -/
theorem foreign_refused : before foreign = .refusedBeforeRead ∧ ¬ (before foreign).observes :=
  ⟨by decide, by decide⟩

/-- A removed member, whose cap verifies, is handed the head, but the application refuses its write,
so a plain refusal answers and it observes nothing — no handler data in the error, no commit. -/
theorem removed_silent : before removed = .plainRefused ∧ ¬ (before removed).observes :=
  ⟨by decide, by decide⟩

/-- A current member saving over another writer, its digest stale though its position is within the
bound, is not within bound (the digest, not only the position, decides it), is handed the head, and
its save commits: the convergence the digest-only design lacked (principles.yaml, NoLoss). -/
theorem member_converges :
    member.verifyingCap ∧ member.withinBound = false ∧ before member = .committed :=
  ⟨by decide, by decide, by decide⟩

/-- An honest member within the bound holds the exact value and commits, relying on no application
check. -/
theorem honest_within : honest.withinBound ∧ before honest = .committed := ⟨by decide, by decide⟩

/-- A field with no head is handed nothing, needing no cap. -/
theorem absent_ok : before absent = .noHead := by decide

/-- The disclosure is closed: the head is committed, so could reach the caller, only where the
caller holds its own fresh value, or holds a verifying cap of the field and the application allows
its write. A caller the deployment refuses (no cap) or the application refuses (`appAllows` false)
never has the head committed. -/
theorem before_discloses_only_entitled {r : Row} (h : (before r).observes) :
    r.ownFresh ∨ r.withinBound ∨ (r.verifyingCap ∧ r.appAllows) := by
  have hc : before r = .committed := by
    cases hb : before r with
    | committed => rfl
    | _ => rw [hb] at h; exact absurd h (by simp [Ran.observes])
  unfold before at hc
  split at hc
  · exact absurd hc (by simp)
  · split at hc
    · next ho =>
      rcases (Bool.or_eq_true _ _).mp ho with hf | hw
      · exact Or.inl hf
      · exact Or.inr (Or.inl hw)
    · split at hc
      · split at hc
        · exact Or.inr (Or.inr ⟨by assumption, by assumption⟩)
        · exact absurd hc (by simp)
      · exact absurd hc (by simp)

/-- A caller with no verifying cap of a field it did not insert fresh, the field having a head, is
refused before the read: the handler never runs, so no forged foreign field reaches it. -/
theorem before_refuses_foreign {r : Row} {v : Nat} (hv : r.head = some v)
    (hc : r.verifyingCap = false) (ho : r.ownFresh = false) (hw : r.withinBound = false) :
    before r = .refusedBeforeRead := by
  unfold before
  rw [hv]
  simp [ho, hw, hc]

end Embedded.Argued
