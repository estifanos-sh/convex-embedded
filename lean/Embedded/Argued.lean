/-!
# A field row's argument is handed a head only as far as its caller may read it

The model of the capability that gates the hand-off of a collaborative field's head value into a
run's declared argument (fields/log.yaml, Needed, Reads). A record's field row names a field and
the argument its run reads it as; the deployment reads the field's head and hands it into that
argument before the run (fields/log.yaml, Prepared). On the deployment today nothing checks that
the caller may read the field, so a record naming a field its caller cannot read has that field's
head handed into an argument its handler can store or throw: a cross-field disclosure
(principles.yaml, Authorization).

The design keys the hand-off by a capability the caller holds of the field. A disclosure of a
field to a caller mints `cap(identity, field, upTo)`, a keyed seal the device presents on a write
(fields/disclosure.yaml, Capability; mutations/admission.yaml, Based). A capability reads nothing
past its bound `upTo`: losing access stops what a device reads at the last page it was given
(fields/disclosure.yaml, Capability). So the cap verifies for a caller and field, and the head
stands within the bound.

- **Within the bound**, a verifying cap: the caller may read the head. Hand it; the run commits.
- **Past the bound**, a verifying cap (a removed member still holds the cap of a field it was
  disclosed, but of a page it no longer reads): hand the head so a member still writing can rebase,
  but let nothing the handler derives from it reach the caller — a throw answers a plain
  `EMBEDDED_REJECTED` carrying no handler data, and the run commits only where it wrote the named
  field from that argument, so the head reaches no field the caller reads.
- **No verifying cap** (none, or another caller's or field's), the field having a head and the
  caller not having inserted its row: refused before the read, handing nothing.
- **No head**, or a row the caller inserted (its own value, no disclosure): no cap needed, and the
  entitlement is the caller's own, never the argument it sent — a head equal to the sent value is
  no proof, or a caller tests guesses at a foreign value.

`Design` states where the check is, so today's (no check) and a post-run check are played beside
the design (before the read). The head reaching the caller is observed as `ran (some v)`: a handler
that throws it returns it in the error, and one that commits it to a field the caller reads
discloses it there. The design discloses the head to no caller that may not read it, whatever the
handler does (`before_no_disclosure`, `before_removed_silent`).

Modelled abstractly: the handler's two channels (a thrown error, a committed field the caller
reads) are one observation; the guarded hand-off closes both, so it is modelled as disclosing
nothing. A device's own read of the push answer (`digests`, `tails`) is a separate surface, not
modelled here.
-/

namespace Embedded.Argued

/-- A capability as a disclosure mints it: the caller and field it was minted for, and the bound
past which it reads nothing (fields/disclosure.yaml, Capability). -/
structure Cap where
  identity : Nat
  field : Nat
  upTo : Nat
deriving DecidableEq, Repr

/-- A record's field row at the hand-off: the caller the push is authenticated as, the field its
argument reads and that field's head (absent when the field has none) at position `headAt`, the
capability the row carries, and whether the caller inserted the row in this push (its own value). -/
structure Row where
  caller : Nat
  field : Nat
  head : Option Nat
  headAt : Nat
  cap : Option Cap
  own : Bool
deriving DecidableEq, Repr

/-- The cap verifies for this row's caller and field (a disclosure minted it for them). -/
def Row.capOk (r : Row) : Prop :=
  match r.cap with
  | some c => c.identity = r.caller ∧ c.field = r.field
  | none => False

/-- The head stands within the cap's bound: the caller was given a page through it. -/
def Row.withinBound (r : Row) : Prop :=
  match r.cap with
  | some c => r.headAt ≤ c.upTo
  | none => False

/-- The caller may read the head: it inserted the row, or holds a verifying cap within its bound. -/
def Row.entitled (r : Row) : Prop := r.own = true ∨ (r.capOk ∧ r.withinBound)

/-- A verifying cap past its bound: a member removed since its last page still holds it. -/
def Row.guarded (r : Row) : Prop := ¬ r.entitled ∧ r.capOk

instance (r : Row) : Decidable r.capOk := by unfold Row.capOk; split <;> infer_instance
instance (r : Row) : Decidable r.withinBound := by unfold Row.withinBound; split <;> infer_instance
instance (r : Row) : Decidable r.entitled := by unfold Row.entitled; infer_instance
instance (r : Row) : Decidable r.guarded := by unfold Row.guarded; infer_instance

/-- Where the deployment checks the caller's capability of the field. -/
inductive Design where
  /-- Nothing is checked: the head is always handed (the deployment today). -/
  | today
  /-- The head is handed, then the run is refused where the caller may not read it. -/
  | after
  /-- The head is handed only as far as the caller may read it, before the read (the design). -/
  | before

/-- What the caller can observe of the field after the run: `ran (some v)` means the head `v`
reached the caller, through a thrown error or a field it reads; `ran none` means nothing of the
head did; `refused` means the hand-off refused before the read. -/
inductive Ran where
  | refused
  | ran (observed : Option Nat)
deriving DecidableEq, Repr

inductive Runs : Design → Row → Ran → Prop where
  | today {r v} (h : r.head = some v) : Runs .today r (.ran (some v))
  | today_absent {r} (h : r.head = none) : Runs .today r (.ran none)
  | after {r v} (h : r.head = some v) : Runs .after r (.ran (some v))
  | before_absent {r} (h : r.head = none) : Runs .before r (.ran none)
  | before_entitled {r v} (h : r.head = some v) (e : r.entitled) : Runs .before r (.ran (some v))
  | before_guarded {r v} (h : r.head = some v) (g : r.guarded) : Runs .before r (.ran none)
  | before_refused {r v} (h : r.head = some v) (n : ¬ r.entitled ∧ ¬ r.guarded) :
      Runs .before r .refused

/-- A caller with no cap of a field it did not insert, the field having a head. -/
def foreign : Row where
  caller := 1; field := 7; head := some 42; headAt := 5; cap := none; own := false

/-- A caller handed a cap another caller holds of the field. -/
def stolen : Row where
  caller := 1; field := 7; head := some 42; headAt := 5
  cap := some { identity := 2, field := 7, upTo := 9 }; own := false

/-- A caller handed a cap it holds of another field than the one its row names. -/
def crossed : Row where
  caller := 1; field := 7; head := some 42; headAt := 5
  cap := some { identity := 1, field := 3, upTo := 9 }; own := false

/-- A member removed since its last page: its cap verifies, the head stands past its bound. -/
def removed : Row where
  caller := 1; field := 7; head := some 42; headAt := 9
  cap := some { identity := 1, field := 7, upTo := 5 }; own := false

/-- An honest caller, disclosed the field, the head within its bound. -/
def honest : Row where
  caller := 1; field := 7; head := some 42; headAt := 3
  cap := some { identity := 1, field := 7, upTo := 5 }; own := false

/-- A caller that inserted the row and edits its field before any page: no cap, its own value. -/
def owned : Row where
  caller := 1; field := 7; head := some 42; headAt := 0; cap := none; own := true

/-- A field with no head: no cap needed. -/
def absent : Row where
  caller := 1; field := 7; head := none; headAt := 0; cap := none; own := false

theorem foreign_unentitled : ¬ foreign.entitled := by decide
theorem stolen_unentitled : ¬ stolen.entitled := by decide
theorem crossed_unentitled : ¬ crossed.entitled := by decide
theorem removed_unentitled : ¬ removed.entitled := by decide
theorem removed_guarded : removed.guarded := by decide
theorem honest_entitled : honest.entitled := by decide
theorem owned_entitled : owned.entitled := by decide

/-- Today the head of a field its caller may not read is handed: a disclosure. -/
theorem today_discloses :
    ∃ r : Row, ¬ r.entitled ∧ Runs .today r (.ran (some 42)) :=
  ⟨foreign, foreign_unentitled, .today rfl⟩

/-- Refusing only after the run still hands the head, which a thrown error discloses. -/
theorem after_discloses :
    ∃ r : Row, ¬ r.entitled ∧ Runs .after r (.ran (some 42)) :=
  ⟨foreign, foreign_unentitled, .after rfl⟩

/-- A removed member, whose cap still verifies its identity and the field, observes nothing of the
head past its bound: the disclosure the bound exists to stop. -/
theorem before_removed_silent : Runs .before removed (.ran none) ∧ ¬ removed.entitled :=
  ⟨.before_guarded rfl removed_guarded, removed_unentitled⟩

/-- Under the design, the head reaches only a caller that may read it, whatever the handler does. -/
theorem before_no_disclosure {r : Row} {v : Nat} (ran : Runs .before r (.ran (some v))) :
    r.entitled := by
  cases ran with
  | before_entitled _ e => exact e

/-- Under the design, a caller with no verifying cap of a field it did not insert, the field having
a head, is refused and commits nothing. -/
theorem before_refuses {r : Row} {v : Nat} {out : Ran} (hv : r.head = some v)
    (ran : Runs .before r out) (h : ¬ r.entitled ∧ ¬ r.guarded) : out = .refused := by
  cases ran with
  | before_absent ha => rw [ha] at hv; exact absurd hv nofun
  | before_entitled _ e => exact absurd e h.1
  | before_guarded _ g => exact absurd g h.2
  | before_refused _ _ => rfl

/-- A caller that may read the head is handed it: the honest hand-off is not regressed, and a row
the caller inserted, or a cap within its bound, proceeds. -/
theorem before_faithful {r : Row} {v : Nat} (h : r.head = some v) (e : r.entitled) :
    Runs .before r (.ran (some v)) :=
  .before_entitled h e

/-- A field with no head needs no cap. -/
theorem before_absent_ok : Runs .before absent (.ran none) := .before_absent rfl

end Embedded.Argued
