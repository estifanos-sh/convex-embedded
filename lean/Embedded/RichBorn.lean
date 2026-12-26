import Embedded.Bare

/-!
# A log field born in a push that starts no field

The model of the design against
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

The insert stores the value as written, each item and node without an `_id` under the one its
first state gives it, on the deployment as on the device. A start of that row keeps every id it
names (`Embedded.Bare.start_ids`), and both sides start from the one row, so they are one state.
The row is not the state's render: a render orders a tree's nodes depth first, sorts a set, merges
a rich text's marks and shows an absent container empty. For each of the four, a start of the
render is the start of the row as written (`set_alike`, `marks_alike`, `absent_alike`,
`tree_alike`), so no reader of either form derives another state. The forms differ
(`written_not_rendered`): the row reads as written until a write changes it, and a digest of the
render names no such row.
-/

/-- A set's members as a start holds them: each once, rising. -/
def enter (x : Nat) : List Nat → List Nat
  | [] => [x]
  | y :: ys => if x < y then x :: y :: ys else if x = y then y :: ys else y :: enter x ys

def members (written : List Nat) : List Nat := written.foldr enter []

theorem mem_enter (x z : Nat) (l : List Nat) : z ∈ enter x l ↔ z = x ∨ z ∈ l := by
  induction l with
  | nil => simp [enter]
  | cons y ys ih =>
    simp only [enter]
    split
    · simp
    · split
      · next h => subst h; simp
      · simp only [List.mem_cons, ih]
        exact ⟨fun h => h.elim (fun h => .inr (.inl h)) (fun h => h.elim .inl (fun h => .inr (.inr h))),
          fun h => h.elim (fun h => .inr (.inl h)) (fun h => h.elim .inl (fun h => .inr (.inr h)))⟩

theorem enter_rising (x : Nat) (l : List Nat) (h : l.Pairwise (· < ·)) :
    (enter x l).Pairwise (· < ·) := by
  induction l with
  | nil => simp [enter]
  | cons y ys ih =>
    have ⟨head, tail⟩ := List.pairwise_cons.mp h
    simp only [enter]
    split
    · next lt =>
      refine List.pairwise_cons.mpr ⟨fun z hz => ?_, h⟩
      cases List.mem_cons.mp hz with
      | inl eq => omega
      | inr mem => have := head z mem; omega
    · split
      · exact h
      · refine List.pairwise_cons.mpr ⟨fun z hz => ?_, ih tail⟩
        cases (mem_enter x z ys).mp hz with
        | inl eq => omega
        | inr mem => exact head z mem

theorem members_rising (l : List Nat) : (members l).Pairwise (· < ·) := by
  induction l with
  | nil => simp [members]
  | cons x xs ih => exact enter_rising x _ ih

theorem members_of_rising (l : List Nat) (h : l.Pairwise (· < ·)) : members l = l := by
  induction l with
  | nil => rfl
  | cons x xs ih =>
    have ⟨head, tail⟩ := List.pairwise_cons.mp h
    show enter x (members xs) = x :: xs
    rw [ih tail]
    cases xs with
    | nil => rfl
    | cons y ys => simp [enter, head y (by simp)]

theorem set_alike (written : List Nat) : members (members written) = members written :=
  members_of_rising _ (members_rising written)

/-- A rich text's marks as a start holds them, one paint a char, and as a render spells them,
maximal runs. -/
def runs : List V → List (Nat × V)
  | [] => []
  | c :: cs =>
    match runs cs with
    | (n, d) :: rest => if c = d then (n + 1, d) :: rest else (1, c) :: (n, d) :: rest
    | [] => [(1, c)]

def paint (marks : List (Nat × V)) : List V := marks.flatMap fun (n, c) => List.replicate n c

theorem marks_alike (painted : List V) : paint (runs painted) = painted := by
  induction painted with
  | nil => rfl
  | cons c cs ih =>
    simp only [runs]
    split
    · next n d rest h =>
      rw [h] at ih
      split
      · next eq =>
        subst eq
        simpa [paint, List.replicate_succ] using ih
      · simpa [paint] using ih
    · next h =>
      rw [h] at ih
      simpa [paint] using ih

omit [DecidableEq V] in
/-- A container an item does not name starts empty, as the render's empty one does. -/
theorem absent_alike (written : Option (List V)) :
    (some (written.getD [])).getD [] = written.getD [] := rfl

/-- A tree's nodes as written, each with its parent by id; a start holds each parent's children
in the order written. -/
abbrev Nodes := List (Nat × Option Nat)

def under (w : Nodes) (parent : Option Nat) : List Nat := (w.filter (·.2 == parent)).map (·.1)

def walk (w : Nodes) : Nat → Option Nat → Nodes
  | 0, _ => []
  | depth + 1, parent => (under w parent).flatMap fun c => (c, parent) :: walk w depth (some c)

/-- The render's order: depth first. -/
def preorder (w : Nodes) : Nodes := walk w w.length none

/-- Every tree of up to three nodes, under every parent each can name. -/
def forests : List Nodes :=
  let up : List (Option Nat) := [none, some 0, some 1, some 2]
  [[]] ++ up.map (fun a => [(0, a)]) ++
    up.flatMap (fun a => up.map fun b => [(0, a), (1, b)]) ++
    up.flatMap (fun a => up.flatMap fun b => up.map fun c => [(0, a), (1, b), (2, c)])

/-- For every one with no cycle, each parent's children stand in the render as written. -/
theorem tree_alike :
    ∀ w ∈ forests, (preorder w).length = w.length →
      ∀ p ∈ [none, some 0, some 1, some 2], under (preorder w) p = under w p := by
  decide

/-- The row as written is not its render. -/
theorem written_not_rendered :
    members [3, 1, 1] ≠ [3, 1, 1] ∧
      preorder [(0, none), (1, none), (2, some 0)] ≠ [(0, none), (1, none), (2, some 0)] := by
  decide

end Embedded.RichBorn
