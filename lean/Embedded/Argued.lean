/-!
# A field row's argument is handed a head only where its caller holds the field

The model of the capability that gates the hand-off of a collaborative field's head value into a
run's declared argument (fields/log.yaml, Needed, Reads). A record's field row names a field and
the argument its run reads it as; the deployment reads the field's head and hands it into that
argument before the run (fields/log.yaml, Prepared). On the deployment today nothing checks that
the caller may read the field, so a record naming a field its caller cannot read has that field's
head handed into an argument its handler can store or throw: a cross-field disclosure
(principles.yaml, Authorization).

The design keys the hand-off by a capability the caller holds of the field. A disclosure of a
field to a caller mints `cap(identity, field)`, the keyed seal the device presents on a write of
it (fields/disclosure.yaml, Capability; mutations/admission.yaml, Based). The device attaches its
grant to any field row carrying an argument; the deployment hands the head only where the cap
verifies for the caller of that field, checked before the read, and refuses a row carrying none,
or one whose cap is another caller's or another field's, `EMBEDDED_REJECTED`, handing nothing and
committing nothing.

`Design` states where the check is, so today's (no check) and a post-run check are played beside
the design (before the read). The leak is observed as the head reaching the run's arguments
(`handed`): a handler that stores it discloses it to a reader of its row, and one that throws it
discloses it in the error, so a check that refuses only after the run still discloses (`after`).

The model holds one field and one head value. It verifies a cap by who it was minted for and which
field, the question a disclosure answers; a cap's value digest and bound (fields/disclosure.yaml,
Capability) are a staleness concern that answers `renew`, not disclosure, and are not modelled.
A removed member still holds a cap of a field it was disclosed (keys.yaml, Removed): its hand-off
is its application handler's refusal (principles.yaml, Authorization), not this gate's, and is not
modelled.
-/

namespace Embedded.Argued

/-- A capability as a disclosure mints it: the caller it was minted for and the field it discloses. -/
structure Cap where
  identity : Nat
  field : Nat
deriving DecidableEq, Repr

/-- A record's field row: the field whose head its argument reads, and the capability it carries,
if any. The field's head value is `head`; the caller the push is authenticated as is `caller`. -/
structure Row where
  caller : Nat
  field : Nat
  head : Nat
  cap : Option Cap
deriving DecidableEq, Repr

/-- The cap verifies for this row's caller and field: it was minted for that caller of that field. -/
def Row.holds (r : Row) : Prop :=
  r.cap = some { identity := r.caller, field := r.field }

instance (r : Row) : Decidable r.holds := by unfold Row.holds; infer_instance

/-- Where the deployment checks the caller's capability of the field. -/
inductive Design where
  /-- Nothing is checked: the head is always handed (the deployment today). -/
  | today
  /-- The head is handed, then the run is refused where the cap does not verify. -/
  | after
  /-- The head is handed only where the cap verifies, before the read (the design). -/
  | before

/-- What the run was given and whether it committed. `handed v` gives the run `v` in its argument,
so a reader of what the handler wrote, or the error it threw, may learn `v`. `refused` gives it
nothing and commits nothing. -/
inductive Ran where
  | handed (value : Nat) (committed : Bool)
  | refused
deriving DecidableEq, Repr

/-- The value the run was handed, if any: what a reader could learn. -/
def Ran.leaked : Ran → Option Nat
  | .handed value _ => some value
  | .refused => none

inductive Runs : Design → Row → Ran → Prop where
  | today (r : Row) : Runs .today r (.handed r.head true)
  | after_holds (r : Row) (h : r.holds) : Runs .after r (.handed r.head true)
  | after_refuses (r : Row) (h : ¬ r.holds) : Runs .after r (.handed r.head false)
  | before_holds (r : Row) (h : r.holds) : Runs .before r (.handed r.head true)
  | before_refuses (r : Row) (h : ¬ r.holds) : Runs .before r .refused

/-- A caller handed a field it never held: its push carries no cap of the field. -/
def foreign : Row where
  caller := 1
  field := 7
  head := 42
  cap := none

/-- A caller handed a cap another caller holds of the field. -/
def stolen : Row where
  caller := 1
  field := 7
  head := 42
  cap := some { identity := 2, field := 7 }

/-- A caller handed a cap it holds of another field than the one its row names. -/
def crossed : Row where
  caller := 1
  field := 7
  head := 42
  cap := some { identity := 1, field := 3 }

/-- An honest caller, disclosed the field, writing it. -/
def honest : Row where
  caller := 1
  field := 7
  head := 42
  cap := some { identity := 1, field := 7 }

theorem foreign_unheld : ¬ foreign.holds := by decide
theorem stolen_unheld : ¬ stolen.holds := by decide
theorem crossed_unheld : ¬ crossed.holds := by decide
theorem honest_holds : honest.holds := by decide

/-- Today the head of a field its caller never held is handed: a disclosure. -/
theorem today_discloses :
    ∃ r : Row, ¬ r.holds ∧ Runs .today r (.handed r.head true) :=
  ⟨foreign, foreign_unheld, .today foreign⟩

/-- Refusing only after the run still hands the head, which a thrown error discloses. -/
theorem after_discloses :
    ∃ r : Row, ¬ r.holds ∧ ∃ out, Runs .after r out ∧ out.leaked = some r.head :=
  ⟨foreign, foreign_unheld, _, .after_refuses foreign foreign_unheld, rfl⟩

/-- Under the design, a caller that does not hold the field is handed nothing, through any row:
no foreign head reaches a run's arguments. -/
theorem before_sound {r : Row} {out : Ran} (ran : Runs .before r out) (h : ¬ r.holds) :
    out.leaked = none := by
  cases ran with
  | before_holds _ held => exact absurd held h
  | before_refuses _ _ => rfl

/-- Under the design, a refused row commits nothing. -/
theorem before_writes_nothing {r : Row} {out : Ran} (ran : Runs .before r out) (h : ¬ r.holds) :
    out = .refused := by
  cases ran with
  | before_holds _ held => exact absurd held h
  | before_refuses _ _ => rfl

/-- Under the design, a caller that holds the field is handed its head: the honest hand-off is not
regressed. -/
theorem before_faithful {r : Row} (h : r.holds) : Runs .before r (.handed r.head true) :=
  .before_holds r h

/-- The design discloses the head to no caller that does not hold the field, whatever the row. -/
theorem before_never_discloses {r : Row} {out : Ran} (ran : Runs .before r out)
    (leaked : out.leaked = some r.head) : r.holds := by
  cases ran with
  | before_holds _ held => exact held
  | before_refuses _ _ => exact absurd leaked nofun

end Embedded.Argued
