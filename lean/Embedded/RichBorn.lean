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

/-! ## Ids a row's insert assigns (`docs/spec/fields/merge.yaml, Assigned`)

A list or tree value inserted with items that name no `_id` (a tree's parents by index) holds
none on the row until a start names them: every other reader reads no id to place an item by,
and draws a tree flat. Every new `_id` is assigned at commit (`docs/spec/fields/kinds.yaml,
Opaque`). The ids the field's first state gives the value are a function of the value alone
(`seed`), so the row the insert writes is that state's render (`named`), on the deployment as on
the device, with no answer between them.

- A held field stays bare on the named row: every start keeps each id a row names (`start`,
  `Embedded.Bare.start_ids`), so the device's start of its named row and the deployment's later
  start of the row are one state (`named_same`), the row reads the inserted value (`named_reads`),
  names an id for every item (`named_ids`), and the device's records land as it folded them
  (`named_lands`). A row whose value no plain write moved stands; one moved runs them at head
  (`named_moved`).
- A log field's start re-mints the value it adopts (`Embedded.Bare.stripStart`), so a bare named
  row would meet a start whose ids are not the row's (`Embedded.Bare.strip_refuses`,
  `strip_moves`): it starts at the insert instead, with the seed every start writes, the one the
  device laid (`seed_same`), and the row holds its render (`started_reads`, `started_lands`).
-/

/-- The row as the insert stores a value: as written, its items naming no id, or named by the
ids its first state gives them. -/
inductive Row (V : Type) where
  | raw (v : List V)
  | named (r : List (Id × V))

/-- The ids a reader of the row can place an item by. -/
def ids : Row V → List Id
  | .raw _ => []
  | .named r => r.map (·.1)

/-- What the insert of `v` stores under the rule: the render of `v`'s first state. -/
def named (v : List V) : List (Id × V) := render (seed v)

omit [DecidableEq V] in
/-- Stored raw, no item of a non-empty value has an id a reader can place by. -/
theorem raw_unnamed (v : List V) : ids (.raw v) = [] := rfl

omit [DecidableEq V] in
/-- Named, every item has one. -/
theorem named_ids (v : List V) : (ids (.named (named v))).length = v.length := by
  simp only [ids, named, render, seed]
  rw [List.length_map, ← List.length_map (f := (·.2)), mint_text]

omit [DecidableEq V] in
/-- The named row reads the inserted value. -/
theorem named_reads (v : List V) : (named v).map (·.2) = v := seed_text v

omit [DecidableEq V] in
/-- The device's start of the row it named and the deployment's start of the row it named are
one state, holding every id the first state gave. -/
theorem named_same (v : List V) :
    start (named v) = seed v ∧ liveIds (start (named v)) = liveIds (seed v) :=
  ⟨rfl, rfl⟩

/-- A push of the device's ops `os`, keyed on its start of the named row `d`, onto the bare
field whose row is `r`: an unmoved row starts as `d` does and folds them; a moved one runs them
at head. -/
def landNamed (d : List (Id × V)) (os : List (Op V)) (r : List (Id × V)) : Landed V :=
  if r = d then .merged (run (start r) os) else .head

/-- The device's records land as its own fold of them on its start of the named row. -/
theorem named_lands (v : List V) (os : List (Op V)) :
    landNamed (named v) os (named v) = .merged (run (start (named v)) os) := by
  simp [landNamed]

/-- A plain write moved the row: the records run at head. -/
theorem named_moved (v : List V) (r : List (Id × V)) (os : List (Op V)) (h : r ≠ named v) :
    landNamed (named v) os r = .head := by
  simp [landNamed, h]

omit [DecidableEq V] in
/-- A log field started at the insert with the seed reads the inserted value, each item under
the id the seed gave it. -/
theorem started_reads (v : List V) :
    read (.started (seed v)) = v ∧ render (begin (.started (seed v))) = named v :=
  ⟨seed_text v, rfl⟩

/-- The device's records, keyed on the seed it laid, fold past the start the insert made. -/
theorem started_lands (v : List V) (os : List (Op V)) :
    land v os (.started (seed v)) = .merged (device v os) := rfl

/-- At its smallest: a tree's `[a, b]`, `b` under `a` by index on the raw row, names `a` and `b`
as `⟨0, 1⟩` and `⟨0, 2⟩`; the device's node under `b` by that id lands on the deployment's start
of the row. -/
example :
    ids (.raw [(1 : Nat), 2]) = [] ∧ ids (.named (named [(1 : Nat), 2])) = [⟨0, 1⟩, ⟨0, 2⟩] ∧
      landNamed (named [1, 2]) [.ins (some ⟨0, 2⟩) ⟨2, 1⟩ 5] (named [(1 : Nat), 2]) =
        .merged (some ⟨[(⟨0, 1⟩, 1), (⟨0, 2⟩, 2), (⟨2, 1⟩, 5)], []⟩) := by
  refine ⟨rfl, rfl, ?_⟩
  rw [named_lands]
  exact congrArg Landed.merged (by decide)

end Embedded.RichBorn
