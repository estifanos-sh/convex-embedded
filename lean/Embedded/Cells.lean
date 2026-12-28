/-!
# A held field's view at a cell is one fold of the pending ops filed there

The rules: docs/spec/fields/conflicts.yaml, Keyed, Framed, Marks, Tombstone;
docs/spec/fields/held.yaml, Jumped, Reranked; docs/spec/fields/log.yaml, Viewed.

A view is the head with the pending records folded on in rank order, so a list of ops here is in
rank order. A *cell* is what an op reaches: a keyed name, a text's character, an item, a mark key
on a character. For each kind `fold_at` says the whole fold, read at a cell, is the fold of the ops
filed there over the head's entry, and `moved_only` says a change of the head or of the pending ops
moves only the cells whose entry or ops changed. At a keyed name a case Jumped or Reranked lists
is then a value of the one function `stand`; theorems below show the cases that fold less.

Two things `crates/sequence` holds are not such cells, each decided below: a map's head,
which reads the names under it (`MapHead`), and a mark in a text chunk, which reads its
character's inserts and deletes (`Marks.Chunk`).

Tree placements are not cell-local either; their join is `lean/Embedded/Joined.lean`. Not modelled
here: text positions, moves, an item's nested containers, an op marked ahead, two principals'
floors, sums past 2^53.
-/

namespace Embedded.Cells

abbrev Name := Nat
abbrev Rank := Nat

/-- A name's entry: its value, absent when unset, and the floor a framed reset left. -/
structure Slot where
  value : Option Int
  floor : Option Rank
  deriving DecidableEq, Repr

/-- The two orders are two sets of variants: no op carries a rank it may or may not mean. -/
inductive Edit where
  /-- Commit order: an unframed put, unset or count. It leaves the floor. -/
  | put (v : Int)
  | unset
  | count (d : Int)
  /-- Room order: a framed put or unset at its rank, and a count over the floor its author saw. -/
  | framed (r : Rank) (v : Option Int)
  | over (r : Rank) (d : Int) (floor : Option Rank)
  deriving DecidableEq, Repr

def below : Option Rank → Option Rank → Bool
  | none, some _ => true
  | some a, some b => a < b
  | _, none => false

def apply (s : Slot) : Edit → Slot
  | .put v => { s with value := some v }
  | .unset => { s with value := none }
  | .count d => { s with value := some (s.value.getD 0 + d) }
  | .framed r v => if below s.floor (some r) then ⟨v, some r⟩ else s
  | .over r d f =>
    if below (some r) f then s
    else if f = s.floor then { s with value := some (s.value.getD 0 + d) }
    else if below s.floor f then ⟨some d, f⟩
    else s

/-- The one fold: a name's pending ops, in rank order, over the head's entry. -/
def stand (head : Slot) (ops : List Edit) : Slot := ops.foldl apply head

abbrev Field := Name → Slot

def step (f : Field) (op : Name × Edit) : Field :=
  fun n => if n = op.1 then apply (f n) op.2 else f n

/-- The whole fold, every pending op of every name in rank order. -/
def view (head : Field) (ops : List (Name × Edit)) : Field := ops.foldl step head

def named (n : Name) (ops : List (Name × Edit)) : List Edit :=
  (ops.filter (fun op => op.1 = n)).map (·.2)

/-- The whole fold read at a name is that name's fold alone. -/
theorem fold_at (head : Field) (ops : List (Name × Edit)) (n : Name) :
    view head ops n = stand (head n) (named n ops) := by
  induction ops generalizing head with
  | nil => rfl
  | cons op rest ih =>
    show view (step head op) rest n = _
    rw [ih]
    by_cases h : op.1 = n
    · simp [named, stand, step, h]
    · have h' : ¬ n = op.1 := fun e => h e.symm
      simp [named, stand, step, h, h']

/-- A landing, a placement, a new rank or a departure moves only the names whose head entry or
whose ops changed: every other name stands as it stood. -/
theorem moved_only (head head' : Field) (ops ops' : List (Name × Edit)) (n : Name)
    (same : head n = head' n) (kept : named n ops = named n ops') :
    view head ops n = view head' ops' n := by
  rw [fold_at, fold_at, same, kept]

/-- What a fold of a name costs: the pending ops that name it. -/
theorem work_at (ops : List (Name × Edit)) (n : Name) :
    (named n ops).length = (ops.filter (fun op => op.1 = n)).length := by
  simp [named]

/-- A write at the top folds its one op over the view: nothing below it is read again. -/
theorem lay (head : Slot) (ops : List Edit) (e : Edit) :
    stand head (ops ++ [e]) = apply (stand head ops) e := by
  simp [stand, List.foldl_append]

/-- A landing that folded exactly the lowest pending records, as authored, moves nothing. -/
theorem absorbed (head : Slot) (pre post : List Edit) :
    stand (stand head pre) post = stand head (pre ++ post) := by
  simp [stand, List.foldl_append]

/-! ## Jumped, case by case -/

/-- "The head's entry where none touched it." -/
theorem untouched (head : Slot) : stand head [] = head := rfl

/-- The floor never reads a value. -/
theorem floor_free (a b : Slot) (ops : List Edit) (h : a.floor = b.floor) :
    (stand a ops).floor = (stand b ops).floor := by
  induction ops generalizing a b with
  | nil => exact h
  | cons e rest ih =>
    apply ih
    cases e with
    | put v => exact h
    | unset => exact h
    | count d => exact h
    | framed r v => simp only [apply, h]; split <;> simp_all
    | over r d f =>
      simp only [apply, h]
      by_cases h1 : below (some r) f = true
      · simp [h1, h]
      · simp only [h1, Bool.false_eq_true, ite_false]
        by_cases h2 : f = b.floor
        · simp [h2]
        · simp only [h2, ite_false]
          by_cases h3 : below b.floor f = true
          · simp [h3]
          · simp [h3, h]

/-- "Nothing where a pending record overwrites it over the floors the head holds": past an
unframed put the entry no longer reads the head's value. -/
theorem overwritten (a b : Slot) (pre post : List Edit) (v : Int) (h : a.floor = b.floor) :
    stand a (pre ++ .put v :: post) = stand b (pre ++ .put v :: post) := by
  have f := floor_free a b pre h
  simp only [stand, List.foldl_append, List.foldl_cons, apply]
  simp only [stand] at f
  rw [f]

def sum : List Int → Int
  | [] => 0
  | d :: rest => d + sum rest

/-- "The view's sum moved by the difference where they only add to it": pending counts are the
head's value and their sum, on the head's floor. -/
theorem sums (head : Slot) (ds : List Int) (h : head.value.isSome ∨ ds ≠ []) :
    stand head (ds.map .count) = ⟨some (head.value.getD 0 + sum ds), head.floor⟩ := by
  induction ds generalizing head with
  | nil =>
    cases h with
    | inl some' =>
      cases head with
      | mk value floor =>
        cases value with
        | none => cases some'
        | some v => simp [stand, sum]
    | inr ne => exact absurd rfl ne
  | cons d rest ih =>
    show stand (apply head (.count d)) (rest.map .count) = _
    rw [ih _ (Or.inl rfl)]
    simp [apply, sum, Int.add_assoc]

/-- A head that moves by `x` under pending counts moves the view by `x`. -/
theorem sum_moves (v x : Int) (floor : Option Rank) (ds : List Int) :
    (stand ⟨some (v + x), floor⟩ (ds.map .count)).value =
      ((stand ⟨some v, floor⟩ (ds.map .count)).value).map (· + x) := by
  rw [sums _ _ (Or.inl rfl), sums _ _ (Or.inl rfl)]
  simp only [Option.getD_some, Option.map_some]
  congr 1
  omega

/-! ## Reranked, case by case -/

/-- "Two adds commute": a count that changes its place among counts moves nothing. -/
theorem counts_commute (s : Slot) (a b : Int) :
    apply (apply s (.count a)) (.count b) = apply (apply s (.count b)) (.count a) := by
  simp only [apply, Option.getD_some]
  congr 2
  omega

/-- A framed count stating the floor the entry holds commutes with an unframed one. -/
theorem over_commutes (s : Slot) (r : Rank) (a b : Int) (h : ¬ below (some r) s.floor = true) :
    apply (apply s (.over r a s.floor)) (.count b) = apply (apply s (.count b)) (.over r a s.floor) := by
  simp only [apply, h, Bool.false_eq_true, ite_false, ite_true, Option.getD_some]
  congr 2
  omega

/-- "The one reset at the top of a name deciding it": under one floor, what stands below the top
unframed put is unseen, whatever order it is folded in. -/
theorem top_decides (head : Slot) (pre pre' post : List Edit) (v : Int)
    (h : (stand head pre).floor = (stand head pre').floor) :
    stand head (pre ++ .put v :: post) = stand head (pre' ++ .put v :: post) := by
  simp only [stand, List.foldl_append, List.foldl_cons, apply]
  simp only [stand] at h
  rw [h]

/-! ## A count is two variants, one an order -/

/-- An unframed count always sums: no floor refuses it. -/
theorem count_sums (s : Slot) (d : Int) :
    (apply s (.count d)).value = some (s.value.getD 0 + d) ∧ (apply s (.count d)).floor = s.floor :=
  ⟨rfl, rfl⟩

/-- A `+5` framed over no floor, against an unset framed at rank 3, is no work; unframed, or
stating that floor, it adds. -/
example : apply ⟨none, some 3⟩ (.over 5 5 none) = ⟨none, some 3⟩ := by decide
example : apply ⟨none, some 3⟩ (.count 5) = ⟨some 5, some 3⟩ := by decide
example : apply ⟨none, some 3⟩ (.over 5 5 (some 3)) = ⟨some 5, some 3⟩ := by decide

/-! ## Decided cases: the view after each event is `stand` -/

def owed : List (Name × Edit) :=
  [(0, .framed 2 (some 10)), (1, .count 1), (0, .over 4 5 (some 2)), (1, .count 2), (0, .count 1)]

def head : Field := fun _ => ⟨some 0, none⟩

/-- A landing that moves name 1 alone: name 0 stands, name 1 is the new entry and its two counts. -/
def landed : Field := fun n => if n = 1 then ⟨some 40, none⟩ else head n

example : view head owed 0 = ⟨some 16, some 2⟩ ∧ view head owed 1 = ⟨some 3, none⟩ := by
  decide
example : view landed owed 0 = view head owed 0 ∧ view landed owed 1 = ⟨some 43, none⟩ := by
  decide

/-- A landing brought a framed reset of name 0 ranked above the pending one: the pending reset and
the count over its floor are no work, and the unframed count still adds. -/
def passed : Field := fun n => if n = 0 then ⟨some 7, some 9⟩ else head n

example : view passed owed 0 = ⟨some 8, some 9⟩ := by decide

/-- A member's record placed below the count over its floor, at rank 3: one fold of name 0. -/
def placed : List (Name × Edit) :=
  [(0, .framed 2 (some 10)), (0, .framed 3 none), (1, .count 1), (0, .over 4 5 (some 2)),
   (1, .count 2), (0, .count 1)]

example : view head placed 0 = ⟨some 1, some 3⟩ ∧ view head placed 1 = view head owed 1 := by
  decide

/-! ## Filing: the two theorems once, for every kind of cell below

`seen c op` is the edit an op is at cell `c`, none where it does not reach it; `act` folds one edit
into a cell. -/

section Filed

variable {C O E S : Type} (seen : C → O → Option E) (act : S → E → S)

def filed (c : C) (ops : List O) : List E := ops.filterMap (seen c)

def layer (f : C → S) (op : O) : C → S := fun c => (seen c op).elim (f c) (act (f c))

def whole (head : C → S) (ops : List O) : C → S := ops.foldl (layer seen act) head

theorem whole_at (head : C → S) (ops : List O) (c : C) :
    whole seen act head ops c = (filed seen c ops).foldl act (head c) := by
  induction ops generalizing head with
  | nil => rfl
  | cons op rest ih =>
    show whole seen act (layer seen act head op) rest c = _
    rw [ih]
    cases h : seen c op <;> simp [filed, layer, h]

theorem whole_moved (head head' : C → S) (ops ops' : List O) (c : C)
    (same : head c = head' c) (kept : filed seen c ops = filed seen c ops') :
    whole seen act head ops c = whole seen act head' ops' c := by
  rw [whole_at, whole_at, same, kept]

/-! ## Work: the ops filed at a cell -/

/-- A fold that counts the ops it applies. -/
def counted {S E : Type} (act : S → E → S) (s : S) (es : List E) : S × Nat :=
  es.foldl (fun x e => (act x.1 e, x.2 + 1)) (s, 0)

theorem counted_eq {S E : Type} (act : S → E → S) (s : S) (es : List E) :
    counted act s es = (es.foldl act s, es.length) := by
  have from_ : ∀ (s : S) (k : Nat),
      es.foldl (fun x e => (act x.1 e, x.2 + 1)) (s, k) = (es.foldl act s, k + es.length) := by
    induction es with
    | nil => intro s k; rfl
    | cons e rest ih =>
      intro s k
      simp only [List.foldl_cons, List.length_cons]
      rw [ih]
      congr 1
      omega
  simpa [counted] using from_ s 0

def work (c : C) (ops : List O) : Nat := (filed seen c ops).length

/-- A write appended at the end applies, at each cell, its own ops there to the view that stands:
nothing below it is folded again. -/
theorem laid_at (head : C → S) (ops write : List O) (c : C) :
    counted act (whole seen act head ops c) (filed seen c write) =
      (whole seen act head (ops ++ write) c, work seen c write) := by
  rw [counted_eq, whole_at, whole_at]
  simp [filed, work, List.filterMap_append, List.foldl_append]

/-- Each of the cells stood again over the head, with the ops each stand applied. -/
def restand (head : C → S) (ops : List O) (cells : List C) : List (S × Nat) :=
  cells.map fun c => counted act (head c) (filed seen c ops)

theorem restand_stands (head : C → S) (ops : List O) (cells : List C) :
    (restand seen act head ops cells).map (·.1) = cells.map (whole seen act head ops) := by
  simp [restand, counted_eq, whole_at, Function.comp_def]

theorem restand_work (head : C → S) (ops : List O) (cells : List C) :
    ((restand seen act head ops cells).map (·.2)).sum =
      (cells.map fun c => work seen c ops).sum := by
  simp [restand, counted_eq, work, Function.comp_def]

/-- One record put among the pending ops, or taken from among them, moves no cell it does not
reach, so standing the cells it reaches is the whole fold. -/
theorem record_moves (head : C → S) (pre record post : List O) (c : C)
    (apart : filed seen c record = []) :
    whole seen act head (pre ++ record ++ post) c = whole seen act head (pre ++ post) c := by
  apply whole_moved seen act _ _ _ _ _ rfl
  simp only [filed] at apart
  simp [filed, List.filterMap_append, apart]

end Filed

/-- A write of keyed names appended at the end folds as many ops as it holds. -/
theorem lay_work (head : Field) (ops write : List (Name × Edit)) :
    counted step (view head ops) write = (view head (ops ++ write), write.length) := by
  rw [counted_eq]
  simp [view, List.foldl_append]

/-! ## A strip: an unset reaches every name under it

A name is a path. The head's entry at a name carries the floor the name holds, an unset at a name
above it included (docs/spec/fields/conflicts.yaml, Framed). A map's own head is `MapHead`,
below. -/

namespace Strip

abbrev Path := List Nat

def resets : Edit → Bool
  | .unset => true
  | .framed _ none => true
  | _ => false

/-- The edit an op at path `op.1` is at name `n`. -/
def seen (n : Path) (op : Path × Edit) : Option Edit :=
  if op.1 = n ∨ (resets op.2 = true ∧ op.1 <+: n) then some op.2 else none

def view (head : Path → Slot) (ops : List (Path × Edit)) : Path → Slot :=
  whole seen apply head ops

theorem fold_at (head : Path → Slot) (ops : List (Path × Edit)) (n : Path) :
    view head ops n = stand (head n) (filed seen n ops) :=
  whole_at seen apply head ops n

theorem moved_only (head head' : Path → Slot) (ops ops' : List (Path × Edit)) (n : Path)
    (same : head n = head' n) (kept : filed seen n ops = filed seen n ops') :
    view head ops n = view head' ops' n :=
  whole_moved seen apply head head' ops ops' n same kept

def empty : Path → Slot := fun _ => ⟨none, none⟩

/-- An unset of `[0]` empties `[0, 1]`; a put at `[0]` does not reach it. -/
example : view empty [([0, 1], .put 5), ([0], .unset)] [0, 1] = ⟨none, none⟩ := by decide
example : view empty [([0, 1], .put 5), ([0], .put 7)] [0, 1] = ⟨some 5, none⟩ := by decide
example : view empty [([0], .framed 2 none), ([0, 1], .framed 1 (some 5))] [0, 1] =
    ⟨none, some 2⟩ := by decide

end Strip

/-! ## A text's characters

A cell is a character id (docs/spec/fields/conflicts.yaml, Tombstone). Where a character stands in
the text is its origins' and is not modelled. -/

namespace Text

inductive State | absent | shown | struck
  deriving DecidableEq, Repr

inductive Op
  | insert (c : Nat)
  | delete (c : Nat)
  deriving DecidableEq, Repr

def Op.on : Op → Nat
  | .insert c => c
  | .delete c => c

def apply : State → Op → State
  | .absent, .insert _ => .shown
  | .shown, .delete _ => .struck
  | s, _ => s

def stand (head : State) (ops : List Op) : State := ops.foldl apply head

def seen (c : Nat) (op : Op) : Option Op := if op.on = c then some op else none

def view (head : Nat → State) (ops : List Op) : Nat → State := whole seen apply head ops

theorem fold_at (head : Nat → State) (ops : List Op) (c : Nat) :
    view head ops c = stand (head c) (filed seen c ops) :=
  whole_at seen apply head ops c

theorem moved_only (head head' : Nat → State) (ops ops' : List Op) (c : Nat)
    (same : head c = head' c) (kept : filed seen c ops = filed seen c ops') :
    view head ops c = view head' ops' c :=
  whole_moved seen apply head head' ops ops' c same kept

theorem commute (f : Nat → State) (a b : Op) (h : a.on ≠ b.on) :
    layer seen apply (layer seen apply f a) b = layer seen apply (layer seen apply f b) a := by
  funext c
  by_cases ha : a.on = c <;> by_cases hb : b.on = c
  · exact absurd (ha.trans hb.symm) h
  all_goals simp [layer, seen, ha, hb]

/-- Where no delete of `c` comes before its insert, `c` is shown exactly when it was inserted, or
shown in the head, and no delete names it. So a delete that departs shows the character again
unless another names it, and an insert that departs leaves a delete nothing to strike. -/
theorem shown_iff (head : Nat → State) (ops : List Op) (c : Nat)
    (order : ops.Pairwise fun a b => ¬ (a = .delete c ∧ b = .insert c)) :
    view head ops c = .shown ↔
      head c ≠ .struck ∧ (head c = .shown ∨ .insert c ∈ ops) ∧ .delete c ∉ ops := by
  induction ops generalizing head with
  | nil => cases h : head c <;> simp [view, whole, h]
  | cons op rest ih =>
    rw [List.pairwise_cons] at order
    show view (layer seen apply head op) rest c = .shown ↔ _
    rw [ih _ order.2]
    cases op with
    | insert d =>
      by_cases h : d = c
      · subst h
        cases s : head d <;> simp [layer, seen, Op.on, apply, s]
      · have h' : ¬ c = d := fun e => h e.symm
        simp [layer, seen, Op.on, h, h']
    | delete d =>
      by_cases h : d = c
      · subst h
        have later : .insert d ∉ rest := fun m => order.1 _ m ⟨rfl, rfl⟩
        cases s : head d <;> simp [layer, seen, Op.on, apply, s, later]
      · have h' : ¬ c = d := fun e => h e.symm
        simp [layer, seen, Op.on, h, h']

def empty : Nat → State := fun _ => .absent

example : view empty [.insert 0, .delete 0, .delete 0] 0 = .struck ∧
    view empty [.insert 0, .delete 0] 0 = .struck ∧ view empty [.insert 0] 0 = .shown ∧
    view empty [.delete 0] 0 = .absent := by decide

/-- Without the order, the hypothesis of `shown_iff` fails and so does its statement. -/
example : view empty [.delete 0, .insert 0] 0 = .shown := by decide

end Text

/-! ## Marks

A cell is a mark key on a character (docs/spec/fields/conflicts.yaml, Marks). A mark names the
characters its author saw, never a range, and is a put at each of their cells. -/

namespace Marks

inductive Op
  | mark (key : Nat) (on : List Nat) (value : Option Int)
  | insert (c : Nat)
  deriving DecidableEq, Repr

def seen (x : Nat × Nat) : Op → Option (Option Int)
  | .mark k on v => if k = x.1 ∧ x.2 ∈ on then some v else none
  | .insert _ => none

def apply (_ v : Option Int) : Option Int := v

def stand (head : Option Int) (ops : List (Option Int)) : Option Int := ops.foldl apply head

def view (head : Nat × Nat → Option Int) (ops : List Op) : Nat × Nat → Option Int :=
  whole seen apply head ops

theorem fold_at (head : Nat × Nat → Option Int) (ops : List Op) (x : Nat × Nat) :
    view head ops x = stand (head x) (filed seen x ops) :=
  whole_at seen apply head ops x

theorem moved_only (head head' : Nat × Nat → Option Int) (ops ops' : List Op) (x : Nat × Nat)
    (same : head x = head' x) (kept : filed seen x ops = filed seen x ops') :
    view head ops x = view head' ops' x :=
  whole_moved seen apply head head' ops ops' x same kept

/-- The last mark in list order at a cell decides it, whatever stands below. -/
theorem last_decides (head : Nat × Nat → Option Int) (pre post : List Op) (k c : Nat)
    (on : List Nat) (v : Option Int) (covers : c ∈ on) (last : filed seen (k, c) post = []) :
    view head (pre ++ .mark k on v :: post) (k, c) = v := by
  rw [fold_at]
  simp only [filed] at last
  simp [filed, stand, seen, covers, apply, last, List.filterMap_append]

/-- A character inserted by a later op between those an earlier mark names holds no mark. -/
example : view (fun _ => none) [.insert 0, .insert 2, .mark 7 [0, 2] (some 1), .insert 1] (7, 1) =
      none ∧
    view (fun _ => none) [.insert 0, .insert 2, .mark 7 [0, 2] (some 1), .insert 1] (7, 0) =
      some 1 := by decide

/-! ### The mark as a text chunk holds it

`crates/sequence/src/chunk/codec.rs` holds a mark on the characters the chunk holds: `strike` closes
the struck character's marks and `paint` passes a character the chunk does not hold. So what the
chunk holds at a mark cell is no fold of the marks filed there: the character's inserts and deletes
move it too. One character under one key follows. -/

namespace Chunk

abbrev Held := Text.State × Option Int

inductive Op
  | insert
  | delete
  | mark (v : Option Int)
  deriving DecidableEq, Repr

def chunk : Held → Op → Held
  | (.absent, _), .insert => (.shown, none)
  | (.shown, _), .delete => (.struck, none)
  | (.shown, _), .mark v => (.shown, v)
  | s, _ => s

/-- The character and its mark as two cells, neither reading the other. -/
def cells : Held → Op → Held
  | (p, m), .insert => (Text.apply p (.insert 0), m)
  | (p, m), .delete => (Text.apply p (.delete 0), m)
  | (p, _), .mark v => (p, v)

def render : Held → Option (Option Int)
  | (.shown, m) => some m
  | _ => none

private theorem render_apart (ops : List Op) (s t : Held)
    (order : ops.Pairwise fun a b => ¬ ((∃ v, a = .mark v) ∧ b = .insert))
    (same : s.1 = t.1) (marked : s.1 = .shown → s.2 = t.2)
    (bare : s.1 = .absent → t.2 = none ∨ .insert ∉ ops) :
    render (ops.foldl chunk s) = render (ops.foldl cells t) := by
  induction ops generalizing s t with
  | nil =>
    obtain ⟨p, m⟩ := s
    obtain ⟨q, n⟩ := t
    simp only at same marked
    subst same
    cases p <;> simp_all [render]
  | cons op rest ih =>
    rw [List.pairwise_cons] at order
    obtain ⟨p, m⟩ := s
    obtain ⟨q, n⟩ := t
    simp only at same marked bare
    subst same
    have later : ∀ v, op = .mark v → .insert ∉ rest :=
      fun v e h => order.1 _ h ⟨⟨v, e⟩, rfl⟩
    apply ih _ _ order.2
    all_goals cases op <;> cases p <;> simp_all [chunk, cells, Text.apply]

/-- Folded whole, the chunk shows what two independent cells show, where no mark comes before the
character's insert. -/
theorem render_cells (s : Held) (ops : List Op)
    (order : ops.Pairwise fun a b => ¬ ((∃ v, a = .mark v) ∧ b = .insert))
    (bare : s.1 = .absent → s.2 = none) :
    render (ops.foldl chunk s) = render (ops.foldl cells s) :=
  render_apart ops s s order rfl (fun _ => rfl) (fun h => .inl (bare h))

/-- A mark ranked before the insert: the chunk paints nothing, the cell holds it. -/
example : render ([.mark (some 1), .insert].foldl chunk (.absent, none)) = some none ∧
    render ([.mark (some 1), .insert].foldl cells (.absent, none)) = some (some 1) := by decide

/-- **A departed delete.** The pending ops are a mark, then a delete, and the delete leaves. The
whole fold shows the mark. The mark cell's ops did not change, so a view that stands only the
character's cell keeps what the chunk held at the mark cell, which the strike had closed, and shows
the character unmarked. -/
theorem strike_loses_mark :
    let before := [.mark (some 1), .delete].foldl chunk (.shown, none)
    let after := [.mark (some 1)].foldl chunk (.shown, none)
    let character := Text.stand .shown []
    render after = some (some 1) ∧ render (character, before.2) = some none := by decide

end Chunk

end Marks

/-! ## Items

A cell is an item id: the item and its keys, each the keyed law. A drop is for good
(docs/spec/fields/conflicts.yaml, Retracted). -/

namespace Items

inductive Item
  | absent
  | stands (keys : Field)
  | gone

inductive Op
  | put (x : Nat)
  | drop (x : Nat)
  | set (x : Nat) (n : Name) (e : Edit)
  deriving DecidableEq, Repr

def Op.on : Op → Nat
  | .put x => x
  | .drop x => x
  | .set x _ _ => x

def apply : Item → Op → Item
  | .absent, .put _ => .stands fun _ => ⟨none, none⟩
  | .stands _, .drop _ => .gone
  | .stands keys, .set _ n e => .stands (step keys (n, e))
  | s, _ => s

def stand (head : Item) (ops : List Op) : Item := ops.foldl apply head

def seen (x : Nat) (op : Op) : Option Op := if op.on = x then some op else none

def view (head : Nat → Item) (ops : List Op) : Nat → Item := whole seen apply head ops

theorem fold_at (head : Nat → Item) (ops : List Op) (x : Nat) :
    view head ops x = stand (head x) (filed seen x ops) :=
  whole_at seen apply head ops x

theorem moved_only (head head' : Nat → Item) (ops ops' : List Op) (x : Nat)
    (same : head x = head' x) (kept : filed seen x ops = filed seen x ops') :
    view head ops x = view head' ops' x :=
  whole_moved seen apply head head' ops ops' x same kept

def Item.key (n : Name) : Item → Option Slot
  | .stands keys => some (keys n)
  | _ => none

/-- With the drop, the item is gone; the drop removed, it stands and key 0 is 5. -/
example : (view (fun _ => .absent) [.put 0, .set 0 0 (.put 5), .drop 0] 0).key 0 = none ∧
    (view (fun _ => .absent) [.put 0, .set 0 0 (.put 5)] 0).key 0 = some ⟨some 5, none⟩ := by
  decide

end Items

/-! ## A map's head is not a cell

One map and one key under it, as `crates/sequence/src/chunk/keyed.rs` folds them (`apply`,
`Judged::of`, `Slots::strip`): an admitted write of the key puts the map's head where it is absent,
and an unset of the map "keeps the head of a map one later write of the room left a key under"
(docs/spec/fields/conflicts.yaml, Framed). Both make the head's fold read the key's slot. A present
head is `some 0`. -/

namespace MapHead

structure Map where
  head : Slot
  key : Slot
  deriving DecidableEq, Repr

/-- A put of the key, or an unset of the map; unframed or framed at a rank. -/
inductive Op
  | put (r : Option Rank) (v : Int)
  | strip (r : Option Rank)
  deriving DecidableEq, Repr

def reach (s : Slot) : Slot := { s with value := some (s.value.getD 0) }

def step (m : Map) : Op → Map
  | .put none v => ⟨reach m.head, { m.key with value := some v }⟩
  | .put (some r) v =>
    if below m.head.floor (some r) && below m.key.floor (some r) then
      ⟨reach m.head, ⟨some v, some r⟩⟩
    else m
  | .strip none => ⟨{ m.head with value := none }, { m.key with value := none }⟩
  | .strip (some r) =>
    if below m.head.floor (some r) then
      if below m.key.floor (some r) then ⟨⟨none, some r⟩, ⟨none, none⟩⟩
      else ⟨⟨m.head.value, some r⟩, m.key⟩
    else m

def view (head : Map) (ops : List Op) : Map := ops.foldl step head

def higher (a b : Option Rank) : Option Rank := if below a b then b else a

/-- The key's entry with the floor it holds, the map's unset included. -/
def effective (m : Map) : Slot := ⟨m.key.value, higher m.head.floor m.key.floor⟩

def seen : Op → Edit
  | .put none v => .put v
  | .put (some r) v => .framed r (some v)
  | .strip none => .unset
  | .strip (some r) => .framed r none

/- `below` at `Nat`, the type `omega` reads. -/
private theorem below_some (a b : Nat) : below (some a) (some b) = decide (a < b) := rfl
private theorem below_first (b : Nat) : below none (some b) = true := rfl
private theorem below_last (a : Option Nat) : below a none = false := by cases a <;> rfl

private theorem below_higher (a b : Option Nat) (r : Nat) :
    below (higher a b) (some r) = (below a (some r) && below b (some r)) := by
  cases a with
  | none => cases b <;> simp [higher, below_some, below_first, below_last]
  | some a =>
    cases b with
    | none => simp [higher, below_some, below_first, below_last]
    | some b =>
      by_cases h : a < b <;> rw [Bool.eq_iff_iff] <;> simp [higher, below_some, h] <;> omega

private theorem higher_under (a : Option Nat) (r : Nat) (h : below a (some r) = true) :
    higher a none = a ∧ higher (some r) none = some r ∧
      ∀ b : Nat, below (some b) (some r) = false →
        higher (some r) (some b) = higher a (some b) := by
  refine ⟨by cases a <;> simp [higher, below_last], by simp [higher, below_last], fun b k => ?_⟩
  simp only [below_some, decide_eq_false_iff_not] at k
  cases a with
  | none =>
    by_cases e : r < b
    · simp [higher, below_some, below_first, e]
    · have : r = b := by omega
      simp [higher, below_some, below_first, this]
  | some a =>
    simp only [below_some, decide_eq_true_eq] at h
    have above : a < b := by omega
    by_cases e : r < b
    · simp [higher, below_some, e, above]
    · have : r = b := by omega
      subst this
      simp [higher, below_some, above]

private theorem key_step (m : Map) (op : Op) :
    effective (step m op) = Cells.apply (effective m) (seen op) := by
  obtain ⟨⟨hv, hf⟩, ⟨kv, kf⟩⟩ := m
  cases op with
  | put r v =>
    cases r with
    | none => rfl
    | some r =>
      simp only [step, seen, effective, Cells.apply, below_higher]
      cases h : below hf (some r) <;> cases k : below kf (some r) <;> try rfl
      simp [reach, higher, h]
  | strip r =>
    cases r with
    | none => rfl
    | some r =>
      simp only [step, seen, effective, Cells.apply, below_higher]
      cases h : below hf (some r) with
      | false => rfl
      | true =>
        cases k : below kf (some r) with
        | true => simp [(higher_under _ r h).2.1]
        | false =>
          cases kf with
          | none => simp [below] at k
          | some b => simp [(higher_under _ r h).2.2 b k]

/-- The key under a map is a cell: its fold is the `Strip` law over its effective entry. -/
theorem key_local (head : Map) (ops : List Op) :
    effective (view head ops) = stand (effective head) (ops.map seen) := by
  induction ops generalizing head with
  | nil => rfl
  | cons op rest ih =>
    show effective (view (step head op) rest) = _
    rw [ih, key_step]
    rfl

/-- **A landing under a pending unset of the map.** The landing puts the key at rank 5, above the
pending unset at rank 3. The head's entry at the map and the ops filed there are the same before
and after, and the map is unset before and present after. -/
theorem kept_head_reads_key :
    let before : Map := ⟨⟨some 0, none⟩, ⟨none, none⟩⟩
    let after : Map := ⟨⟨some 0, none⟩, ⟨some 1, some 5⟩⟩
    step before (.put (some 5) 1) = after ∧ before.head = after.head ∧
      (view before [.strip (some 3)]).head = ⟨none, some 3⟩ ∧
      (view after [.strip (some 3)]).head = ⟨some 0, some 3⟩ := by decide

/-- **A landing that only floors the key.** A pending put of the key at rank 3 puts the map's head.
A landed put of the key at rank 5 and then an unframed unset of the map leave the map absent and
the key floored, so the pending put is refused and puts nothing. The head's entry at the map is
absent before and after and the op is the same. -/
theorem refused_put_reaches_nothing :
    let before : Map := ⟨⟨none, none⟩, ⟨none, none⟩⟩
    let after : Map := ⟨⟨none, none⟩, ⟨none, some 5⟩⟩
    view before [.put (some 5) 1, .strip none] = after ∧ before.head = after.head ∧
      (view before [.put (some 3) 1]).head = ⟨some 0, none⟩ ∧
      (view after [.put (some 3) 1]).head = ⟨none, none⟩ := by decide

end MapHead

end Embedded.Cells
