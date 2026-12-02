import Embedded.Bare

/-!
# A log field born in a push that starts no field

The model of the design in `arch/richborn-1202.md` (lane wrichborn) against
`docs/spec/fields/log.yaml, Born`, `Seeded`, `Hosted` and `Unlanded`. Today a field the field log
holds (a rich text, or a list or tree whose items nest one: `docs/spec/fields/merge.yaml, Holds`)
of a row a pushed record inserts is started by that push: the device authors the insert as its
own row under its own writer (`own`), and the deployment logs it and folds it beside the row, so
the text sits in the row, its log row and its fold's pages. Under the design the push starts no
such field, as a hosted insert starts none (`Hosted`): it stays bare, the row its one copy, and
the device holds it on the seed every start of an unstarted field writes, the deployment's writer's
first row taking the empty value to the row's (`Seeded`), which is a function of the value alone
(`seed`).

A text is its live chars in order, each under an id (`Embedded.Bare.St`); ops name chars by id
(`Embedded.Bare.Op`).

- Every reader reads the inserted text: the bare field's row (`born_reads`), and every start of it
  renders the same (`start_reads`), as today's started field does (`today_reads`).
- The device's seed is the state every start makes of the unmoved row, an open's, a hosted run's
  or a push's (`seed_same`), the same ids (`seed_ids`), so a record the device keyed on its seed
  lands as its own fold applied it: none lost, doubled or refused elsewhere (`born_lands`), and
  where another start came first, its records stand in the log before the device's on that same
  seed (`others_first`).
- A row a plain write moved before the start is no longer the seed's value: the records keyed on
  the seed carry its digest and run at head (`moved_heads`), for folded on the moved row's seed
  they would delete a char the plain write wrote (`moved_loses`). The seed's digest names one
  value (`seed_inj`).
-/

namespace Embedded.RichBorn

open Embedded.Bare

variable {V : Type} [DecidableEq V]

/-- `v`'s chars minted under writer index `w`, the first at counter `k`. -/
def mint (w : Nat) : Nat → List V → List (Id × V)
  | _, [] => []
  | k, c :: cs => (⟨w, k⟩, c) :: mint w (k + 1) cs

/-- The seed of `v`: the deployment's writer's first row (index 0, counter 1) taking the empty
value to `v` (`docs/spec/fields/log.yaml, Seeded`). -/
def seed (v : List V) : St V := ⟨mint 0 1 v, []⟩

/-- Today's insert: the device's own row, under its writer `w` from its clock `c`. -/
def own (w c : Nat) (v : List V) : St V := ⟨mint w c v, []⟩

/-- What a reader reads of a text: its chars. -/
def text (s : St V) : List V := (render s).map (·.2)

omit [DecidableEq V] in
theorem mint_text (w : Nat) (v : List V) : ∀ k, (mint w k v).map (·.2) = v := by
  induction v with
  | nil => intro k; rfl
  | cons c cs ih => intro k; simp [mint, ih]

omit [DecidableEq V] in
theorem seed_text (v : List V) : text (seed v) = v := mint_text 0 v 1

omit [DecidableEq V] in
theorem own_text (w c : Nat) (v : List V) : text (own w c v) = v := mint_text w v c

/-- The field as the deployment holds it: bare, its row the value, or started. -/
inductive Dep (V : Type) where
  | bare (row : List V)
  | started (s : St V)

/-- What a reader reads: the row of a bare field, the render of a started one. -/
def read : Dep V → List V
  | .bare r => r
  | .started s => text s

/-- Any start of the field: an open's seed, a hosted run's, a push's (`Seeded`, `Hosted`). -/
def begin : Dep V → St V
  | .bare r => seed r
  | .started s => s

/-- Today a push of the insert starts the field on the device's own row. -/
def today (w c : Nat) (v : List V) : Dep V := .started (own w c v)

/-- Under the design the push leaves it bare. -/
def born (v : List V) : Dep V := .bare v

omit [DecidableEq V] in
theorem born_reads (v : List V) : read (born v) = v := rfl

omit [DecidableEq V] in
theorem today_reads (w c : Nat) (v : List V) : read (today w c v) = v := own_text w c v

omit [DecidableEq V] in
/-- A start shows no reader a change: it renders the row it starts from. -/
theorem start_reads (d : Dep V) : text (begin d) = read d := by
  cases d with
  | bare r => exact seed_text r
  | started s => rfl

omit [DecidableEq V] in
/-- The device's seed of the value it inserted is every start of the unmoved row. -/
theorem seed_same (v : List V) : begin (born v) = seed v := rfl

omit [DecidableEq V] in
theorem seed_ids (v : List V) : liveIds (begin (born v)) = liveIds (seed v) := rfl

omit [DecidableEq V] in
/-- The seed's digest names one value. -/
theorem seed_inj (v r : List V) (h : seed v = seed r) : v = r := by
  rw [← seed_text v, ← seed_text r, h]

/-- What a push does with records keyed on the seed of `d`: folded, or run at head. -/
inductive Landed (V : Type) where
  | merged (s : Option (St V))
  | head

/-- A push of the device's ops `os`, keyed on the seed of `d`, onto the field: a bare field whose
row is still `d` starts from its seed and folds them; a moved one runs them at head; a started
one folds them past what its log holds. -/
def land (d : List V) (os : List (Op V)) : Dep V → Landed V
  | .bare r => if r = d then .merged (run (seed r) os) else .head
  | .started s => .merged (run s os)

/-- The device's own fold of its records on its seed. -/
def device (v : List V) (os : List (Op V)) : Option (St V) := run (seed v) os

/-- No record is lost, doubled or refused elsewhere: the push folds exactly what the device
folded. -/
theorem born_lands (v : List V) (os : List (Op V)) :
    land v os (born v) = .merged (device v os) := by
  simp [land, born, device]

/-- A plain write moved the row: the records run at head. -/
theorem moved_heads (v r : List V) (os : List (Op V)) (h : r ≠ v) :
    land v os (.bare r) = .head := by
  simp [land, h]

omit [DecidableEq V] in
theorem run_append (s : St V) (xs os : List (Op V)) :
    run s (xs ++ os) = (run s xs).bind (fun t => run t os) := by
  induction xs generalizing s with
  | nil => rfl
  | cons x xs ih =>
    simp only [List.cons_append, run]
    cases apply s x with
    | none => rfl
    | some s' => exact ih s'

/-- Another start of the unmoved row came first, and others' records `xs` after it: the device's
records fold past them on the same seed, as one log. -/
theorem others_first (v : List V) (xs os : List (Op V)) (t : St V)
    (h : run (begin (born v)) xs = some t) :
    land v os (.started t) = .merged (run (seed v) (xs ++ os)) := by
  simp only [land, run_append]
  rw [show begin (born v) = seed v from rfl] at h
  rw [h]
  rfl

/-- Folded on the moved row's seed, a record keyed on the inserted value's seed deleting its
first char `1` deletes `3`, the char the plain write put there, which the record never read. -/
theorem moved_loses :
    (run (seed [1, 2]) [.del ⟨0, 1⟩]).map text = some [(2 : Nat)] ∧
      (run (seed [3, 2]) [.del ⟨0, 1⟩]).map text = some [(2 : Nat)] := by
  decide

/-- At its smallest: the device inserts `[1, 2]`, then inserts `5` after its first char and
deletes its second; the push folds them on the bare row's seed as the device did. -/
example :
    land [1, 2] [.ins (some ⟨0, 1⟩) ⟨7, 1⟩ 5, .del ⟨0, 2⟩] (born [(1 : Nat), 2]) =
        .merged (device [1, 2] [.ins (some ⟨0, 1⟩) ⟨7, 1⟩ 5, .del ⟨0, 2⟩]) ∧
      (device [(1 : Nat), 2] [.ins (some ⟨0, 1⟩) ⟨7, 1⟩ 5, .del ⟨0, 2⟩]).map text =
        some [1, 5] :=
  ⟨born_lands _ _, by decide⟩

end Embedded.RichBorn
