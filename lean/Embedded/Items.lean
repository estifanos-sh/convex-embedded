/-!
# A list's items and the containers they nest, addressed by item id

The executable model of a list or tree whose item nests a collaborative kind on the chunk core
(`docs/spec/fields/kinds.yaml, Composed`; `docs/spec/fields/merge.yaml, Holds`). A map field's
nested container is addressed by its declared keys, fixed by its kind; an item's nested container
is addressed by the item's id and the declared keys under it, so the set of addresses follows the
items standing. An item carries a plain key (`plain`, a list item's `Set`) and two nested
containers: a count, whose fold is a sum of differences in any order
(`docs/spec/fields/conflicts.yaml, Exact`), and a cell, the last committed assign
(`docs/spec/fields/merge.yaml, Last`). Every op names its item by id alone, as a drop, a move and
a set do (`crates/sequence/src/chunk/op.rs`), and folds in commit order:

- an op on an item the list does not hold is no work (`absent`), as the chunk fold's is;
- a nested op on a moved item reaches the same container wherever the item stands
  (`moved_carries`, `move_add`, `move_assign`): the address is the id, never the position;
- a dropped item takes its nested containers with it (`drop_add`, `add_drop`): an op folded
  after the drop, or before it, leaves the same list;
- two count ops commute, on one item or two (`add_add`), and ops on two items commute
  whatever their kinds (`add_assign`), so one item's write moves only that item's containers.
-/

namespace Embedded.Items

/-- An item's nested containers, as its address (the item's id, then a declared key) finds
them: a count's sum and a cell's value. -/
structure Nested where
  count : Int := 0
  cell : Option Int := none
deriving DecidableEq, Repr

structure Item where
  id : Nat
  plain : Int
  nested : Nested := {}
deriving DecidableEq, Repr

/-- A write of the field: a list's put of a new item with empty nested containers, its drop,
its move to a place, a set of its plain key, and an op on one of its nested containers. -/
inductive Op where
  | put (place : Nat) (id : Nat) (plain : Int)
  | drop (id : Nat)
  | move (id : Nat) (place : Nat)
  | set (id : Nat) (plain : Int)
  | add (id : Nat) (difference : Int)
  | assign (id : Nat) (value : Int)
deriving DecidableEq, Repr

/-- `a` placed at `n` in `l`, or last past its end. -/
def ins (a : Item) : Nat → List Item → List Item
  | 0, l => a :: l
  | _ + 1, [] => [a]
  | n + 1, x :: xs => x :: ins a n xs

/-- The item the list holds at id `x`. -/
def get (l : List Item) (x : Nat) : Option Item := l.find? (·.id == x)

/-- Each item at id `x` changed by `f`, every other as it stands. -/
def at_ (x : Nat) (f : Item → Item) (l : List Item) : List Item :=
  l.map fun a => if a.id == x then f a else a

def counted (d : Int) (a : Item) : Item := { a with nested := { a.nested with count := a.nested.count + d } }
def celled (v : Int) (a : Item) : Item := { a with nested := { a.nested with cell := some v } }
def plained (v : Int) (a : Item) : Item := { a with plain := v }

def step (l : List Item) : Op → List Item
  | .put n x v => if (get l x).isSome then l else ins { id := x, plain := v } n l
  | .drop x => l.filter (·.id != x)
  | .move x n => match get l x with
    | some a => ins a n (l.filter (·.id != x))
    | none => l
  | .set x v => at_ x (plained v) l
  | .add x d => at_ x (counted d) l
  | .assign x v => at_ x (celled v) l

def fold (l : List Item) (ops : List Op) : List Item := ops.foldl step l

/-! ## An op on an item the list does not hold is no work -/

theorem at_absent (x : Nat) (f : Item → Item) (l : List Item) (h : get l x = none) :
    at_ x f l = l := by
  unfold get at h
  rw [List.find?_eq_none] at h
  unfold at_
  conv => rhs; rw [← List.map_id l]
  apply List.map_congr_left
  intro a ha
  have := h a ha
  simp_all

theorem absent (l : List Item) (x : Nat) (d v : Int) (n : Nat) (h : get l x = none) :
    step l (.add x d) = l ∧ step l (.assign x v) = l ∧ step l (.set x v) = l ∧
      step l (.move x n) = l := by
  refine ⟨at_absent x _ l h, at_absent x _ l h, at_absent x _ l h, ?_⟩
  simp [step, h]

/-! ## The address is the id: a nested op reaches its item wherever it stands -/

/-- Every change here keeps an item's id. -/
def Keeps (f : Item → Item) : Prop := ∀ a, (f a).id = a.id

theorem counted_keeps (d : Int) : Keeps (counted d) := fun _ => rfl
theorem celled_keeps (v : Int) : Keeps (celled v) := fun _ => rfl
theorem plained_keeps (v : Int) : Keeps (plained v) := fun _ => rfl

theorem get_ins_self (a : Item) : ∀ (n : Nat) (l : List Item), (∀ b ∈ l, b.id ≠ a.id) →
    get (ins a n l) a.id = some a := by
  intro n l hl
  induction n generalizing l with
  | zero => simp [ins, get]
  | succ n ih =>
    cases l with
    | nil => simp [ins, get]
    | cons b t =>
      have hb : b.id ≠ a.id := hl b (by simp)
      have ht : ∀ c ∈ t, c.id ≠ a.id := fun c hc => hl c (by simp [hc])
      have := ih t ht
      simp only [get] at this ⊢
      simp [ins, hb, this]

theorem get_some_id {l : List Item} {x : Nat} {a : Item} (h : get l x = some a) : a.id = x := by
  unfold get at h
  have := List.find?_some h
  simpa using this

/-- A move carries the item, its nested containers with it. -/
theorem moved_carries (l : List Item) (x n : Nat) : get (step l (.move x n)) x = get l x := by
  cases h : get l x with
  | none => simp [step, h]
  | some a =>
    have ha := get_some_id h
    simp only [step, h]
    rw [← ha]
    exact get_ins_self a n _ (by intro b hb; simp at hb; simpa [ha] using hb.2)

theorem map_ins (f : Item → Item) (a : Item) : ∀ (n : Nat) (l : List Item),
    (ins a n l).map f = ins (f a) n (l.map f) := by
  intro n l
  induction n generalizing l with
  | zero => simp [ins]
  | succ n ih => cases l with
    | nil => simp [ins]
    | cons b t => simp [ins, ih]

theorem get_at (x y : Nat) (f : Item → Item) (hf : Keeps f) (l : List Item) :
    get (at_ y f l) x = (get l x).map fun a => if a.id == y then f a else a := by
  unfold get at_
  rw [List.find?_map]
  congr 1
  congr 1
  funext a
  by_cases hy : a.id = y <;> simp [hy, hf a]

theorem filter_at (x y : Nat) (f : Item → Item) (hf : Keeps f) (l : List Item) :
    (at_ y f l).filter (·.id != x) = at_ y f (l.filter (·.id != x)) := by
  unfold at_
  rw [List.filter_map]
  congr 1
  apply List.filter_congr
  intro a _
  by_cases hy : a.id = y <;> simp [hy, hf a]

/-- A nested op and a move commute: the op reaches the item by id before or after the move. -/
theorem move_at (l : List Item) (x n y : Nat) (f : Item → Item) (hf : Keeps f) :
    at_ y f (step l (.move x n)) = step (at_ y f l) (.move x n) := by
  simp only [step, get_at x y f hf]
  cases h : get l x with
  | none => simp
  | some a =>
    simp only [Option.map_some]
    rw [filter_at x y f hf, at_, map_ins]
    rfl

theorem move_add (l : List Item) (x n y : Nat) (d : Int) :
    step (step l (.move x n)) (.add y d) = step (step l (.add y d)) (.move x n) :=
  move_at l x n y _ (counted_keeps d)

theorem move_assign (l : List Item) (x n y : Nat) (v : Int) :
    step (step l (.move x n)) (.assign y v) = step (step l (.assign y v)) (.move x n) :=
  move_at l x n y _ (celled_keeps v)

/-! ## A dropped item takes its nested containers with it -/

theorem drop_absent (l : List Item) (x : Nat) : get (step l (.drop x)) x = none := by
  simp only [step, get]
  rw [List.find?_eq_none]
  intro a ha
  simp at ha
  simpa using ha.2

theorem drop_add (l : List Item) (x : Nat) (d : Int) :
    step (step l (.drop x)) (.add x d) = step l (.drop x) :=
  (absent _ x d 0 0 (drop_absent l x)).1

theorem add_drop (l : List Item) (x : Nat) (d : Int) :
    step (step l (.add x d)) (.drop x) = step l (.drop x) := by
  simp only [step]
  rw [filter_at x x _ (counted_keeps d)]
  exact at_absent x _ _ (drop_absent l x)

/-! ## One item's write moves that item's containers alone -/

theorem at_at (x y : Nat) (f g : Item → Item) (hf : Keeps f) (hg : Keeps g)
    (hc : x ≠ y ∨ ∀ a, f (g a) = g (f a)) (l : List Item) :
    at_ x f (at_ y g l) = at_ y g (at_ x f l) := by
  simp only [at_, List.map_map]
  apply List.map_congr_left
  intro a _
  simp only [Function.comp, beq_iff_eq]
  have yes {c : Prop} [Decidable c] {α : Type} (t e : α) (h : c) : (if c then t else e) = t :=
    ite_eq_left_of_eq_true t e (eq_true h)
  have no {c : Prop} [Decidable c] {α : Type} (t e : α) (h : ¬c) : (if c then t else e) = e :=
    ite_eq_right_of_eq_false t e (eq_false h)
  by_cases hy : a.id = y <;> by_cases hx : a.id = x
  · rw [yes _ _ hy, yes _ _ hx, yes _ _ (show (g a).id = x by rw [hg a]; exact hx),
      yes _ _ (show (f a).id = y by rw [hf a]; exact hy)]
    rcases hc with hne | hcomm
    · exact absurd (hx.symm.trans hy) hne
    · exact hcomm a
  · rw [yes _ _ hy, no _ _ hx, no _ _ (show ¬(g a).id = x by rw [hg a]; exact hx), yes _ _ hy]
  · rw [no _ _ hy, yes _ _ hx, no _ _ (show ¬(f a).id = y by rw [hf a]; exact hy)]
  · rw [no _ _ hy, no _ _ hx, no _ _ hy]

theorem add_add (l : List Item) (x y : Nat) (d e : Int) :
    step (step l (.add x d)) (.add y e) = step (step l (.add y e)) (.add x d) := by
  simp only [step]
  refine at_at y x _ _ (counted_keeps e) (counted_keeps d) (Or.inr ?_) l
  intro a
  simp only [counted, Item.mk.injEq, Nested.mk.injEq]
  constructor <;> simp [Int.add_right_comm]

theorem add_assign (l : List Item) (x y : Nat) (d v : Int) :
    step (step l (.add x d)) (.assign y v) = step (step l (.assign y v)) (.add x d) := by
  simp only [step]
  exact at_at y x _ _ (celled_keeps v) (counted_keeps d) (Or.inr fun _ => rfl) l

/-- A count's sum is its differences' in any order (`add_add`), shown on one item. -/
example : fold [{ id := 1, plain := 0 }] [.add 1 2, .move 1 0, .add 1 3, .assign 1 5] =
    fold [{ id := 1, plain := 0 }] [.add 1 3, .assign 1 5, .add 1 2, .move 1 0] := by decide

/-- A nested op folded after its item's drop is no work. -/
example : fold [{ id := 1, plain := 0 }] [.drop 1, .add 1 2] = [] := by decide

end Embedded.Items
