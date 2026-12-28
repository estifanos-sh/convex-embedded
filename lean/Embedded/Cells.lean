/-!
# A held field's view at a cell is one fold of the pending ops filed there

The rules: docs/spec/fields/conflicts.yaml, Keyed, Framed, Marks, Tombstone;
docs/spec/fields/held.yaml, Jumped, Reranked; docs/spec/fields/log.yaml, Viewed.

A view is the head with the pending records folded on in rank order, so a list of ops here is in
rank order. A *cell* is the least part of a container whose fold reads nothing outside it: in a
keyed container a top-level name with every name under it (`Under`), in a text a character with its
marks (`Chars`), in a list or a tree an item with its keys (`Items`). For each `fold_at` says the
whole fold, read at a cell, is the fold of the ops filed there over the head's entries of the cell,
and `moved_only` says a change of the head or of the pending ops moves only the cells whose entries
or ops changed. At a name with none under it a case Jumped or Reranked lists is a value of the one
function `stand`; theorems below show the cases that fold less.

A name under a map is no cell, for the map's head reads the names under it, and neither is a mark,
which a strike of its character takes: `Under` and `Chunk` decide the cases.

Tree placements are not cell-local either; their join is `lean/Embedded/Joined.lean`. Not modelled
here: text positions, moves, lent ranks, an item's nested texts and lists, an op marked ahead, the
re-key, sums past 2^53, and two principals' floors outside `Under`.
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

/-! ## A text chunk's law at one character

`crates/sequence/src/chunk/codec.rs` holds a mark on the characters the chunk shows: `strike`
removes the struck character and closes its marks, and `paint` passes a character the chunk does
not hold (docs/spec/fields/conflicts.yaml, Marks). One character under one key follows. The chunk
keeps nothing of a struck character, so `struck` renders and folds as `absent` does: an insert is
folded only over a head that never held its characters (docs/spec/fields/log.yaml, Covered). -/

namespace Chunk

abbrev Held := Text.State × Option Int

inductive Op
  | insert
  | delete
  | mark (v : Option Int)
  deriving DecidableEq, Repr

def chunk : Held → Op → Held
  | (.absent, _), .insert => (.shown, none)
  | (.struck, _), .insert => (.shown, none)
  | (.shown, _), .delete => (.struck, none)
  | (.shown, _), .mark v => (.shown, v)
  | s, _ => s

def render : Held → Option (Option Int)
  | (.shown, m) => some m
  | _ => none

/-- **A mark is no cell of its own.** The pending ops are a mark, then a delete, and the delete
leaves. The whole fold shows the mark. The ops that are marks did not change, so a view that keeps
what the chunk held of the mark, which the strike had closed, shows the character unmarked. -/
theorem strike_loses_mark :
    let before := [.mark (some 1), .delete].foldl chunk (.shown, none)
    let after := [.mark (some 1)].foldl chunk (.shown, none)
    let character := Text.stand .shown []
    render after = some (some 1) ∧ render (character, before.2) = some none := by decide

end Chunk



/-! ## A keyed cell: a top-level name with every name under it

`crates/sequence/src/chunk/keyed.rs` (`plan`, `floored`, `Slots::put`, `take`, `reach`, `mark`,
`Unset`), `chunk/fold/keyed.rs` (`Judged::of`, `apply`, `summed`) and `chunk/rank.rs`. A name is
the keys to it, a set's member last, so a set's add is a put at its member's name and its remove a
take there. An op reads and writes its own name, the heads above it and the names under it, all of
which share its first key: that key, with every name under it, is the cell, and its state is those
entries. `U` lists the names the field holds, which a strip walks. A head is `Null` in the Rust
and 0 here, and no sum is checked: a count at a name holding no integer, or past 64 bits, is an
error there. -/

namespace Under

abbrev Path := List Nat

/-- A principal and its place in the room's order, `(room, op)` as one number. -/
structure Rank where
  principal : Nat
  number : Nat
  deriving DecidableEq, Repr

/-- A bare numeral ranks under principal 0. -/
instance (n : Nat) : OfNat Rank n := ⟨⟨0, n⟩⟩

/-- An entry as `Slot` holds it. A head is `some 0`. No entry is `blank`. -/
structure Entry where
  value : Option Int
  floor : Option Rank
  strip : Bool
  deriving DecidableEq, Repr

def blank : Entry := ⟨none, none, false⟩

abbrev State := Path → Entry

inductive Op
  | put (p : Path) (r : Option Rank) (v : Int)
  | take (p : Path) (r : Option Rank)
  | strip (p : Path) (r : Option Rank)
  | reach (p : Path) (r : Option Rank)
  | count (p : Path) (d : Int)
  /-- A framed count stating the floor its author saw. -/
  | over (p : Path) (r : Rank) (d : Int) (stated : Option Rank)
  deriving DecidableEq, Repr

def Op.path : Op → Path
  | .put p _ _ | .take p _ | .strip p _ | .reach p _ | .count p _ | .over p _ _ _ => p

/-- `Rank::admits`: another principal's floor refuses nothing. -/
def admits (r : Rank) : Option Rank → Bool
  | none => true
  | some f => f.principal != r.principal || decide (f.number < r.number)

/-- `Rank::moves`. -/
def moves (r : Rank) : Option Rank → Bool
  | none => true
  | some f => f.principal == r.principal

/-- `Rank::standing`, its `None` 0 and below every number: a floor of another principal, or none,
stands at nothing. -/
def height (r : Rank) : Option Rank → Nat
  | none => 0
  | some f => if f.principal = r.principal then f.number + 1 else 0

/-- `Rank::covers`. -/
def covers (r : Rank) (f : Option Rank) : Bool := decide (height r f ≤ height r (some r))

/-- `Judged::of`: an unset above that outranks the op refuses it, and so does the floor of its own
name; `whole` counts the op's own name among its heads and `named` is false for a reach. -/
def admitted (s : State) (p : Path) (whole named : Bool) : Option Rank → Bool
  | none => true
  | some r =>
    (List.range (p.length + 1)).all (fun k =>
      k == 0 || (k == p.length && !whole) || !(s (p.take k)).strip ||
        admits r (s (p.take k)).floor) &&
      (!named || admits r (s p).floor)

/-- `Judged::of`, `Act::Over`: the highest floor standing at an unset above or at the name, with
which the stated floor is compared. No floor above refuses the op. -/
def highest (s : State) (p : Path) (r : Rank) : Nat :=
  max
    ((List.range p.length).foldl (init := 0) fun a k =>
      if k != 0 && (s (p.take k)).strip then max a (height r (s (p.take k)).floor) else a)
    (height r (s p).floor)

def reachE (e : Entry) : Entry := { e with value := some (e.value.getD 0) }

/-- `apply`'s heads: every map above the name, and the name itself when `whole`. -/
def reached (s : State) (p : Path) (whole : Bool) (n : Path) : Entry :=
  if n != [] && n.isPrefixOf p && (n != p || whole) then reachE (s n) else s n

/-- `floored`, with the strip flag a write brings false. -/
def floored (e : Entry) : Option Rank → Option Rank × Bool
  | some r => if moves r e.floor then (some r, false) else (e.floor, e.strip)
  | none => (e.floor, e.strip)

def written (e : Entry) (r : Option Rank) (v : Option Int) : Entry :=
  ⟨v, (floored e r).1, (floored e r).2⟩

/-- `Slot::outranks`. -/
def outranks (r : Rank) (e : Entry) : Bool := !admits r e.floor

/-- `step`'s strip: an entry under the prefix the unset does not outrank. -/
def stood (U : List Path) (s : State) (p : Path) (r : Rank) : Bool :=
  U.any fun y => p.isPrefixOf y && y != p && outranks r (s y)

/-- `Unset::sweep`: the entry itself is outranked, or an unset between it and the prefix is. -/
def stands (s : State) (p : Path) (r : Rank) (n : Path) : Bool :=
  (List.range (n.length + 1)).any fun k =>
    p.isPrefixOf (n.take k) && n.take k != p && outranks r (s (n.take k)) &&
      (k == n.length || (s (n.take k)).strip)

/-- `Unset::sweep` on an entry it does not keep: a floor the unset does not move stays,
its value cleared, which is every floor for an unframed unset; any other entry goes. -/
def swept (r : Option Rank) (e : Entry) : Entry :=
  match e.floor with
  | none => blank
  | some f => if r.all (fun r => !moves r (some f)) then { e with value := none } else blank

/-- The unset's own entry after the walk: `Slots::mark`, holding `head`. -/
def marked (r : Rank) (e : Entry) (head : Option Int) : Entry :=
  if moves r e.floor then ⟨head, some r, true⟩ else ⟨head, e.floor, e.strip⟩

def step (U : List Path) (s : State) : Op → State
  | .put p r v => fun n =>
    if admitted s p false true r then
      if n = p then written (s p) r (some v) else reached s p false n
    else s n
  | .take p r => fun n =>
    if admitted s p false true r then
      if n = p then if (floored (s p) r).1.isNone then blank else written (s p) r none
      else reached s p false n
    else s n
  | .strip p r => fun n =>
    if p != [] && admitted s p false true r then
      if p.isPrefixOf n then
        match r with
        | none => swept none (s n)
        | some r =>
          if n = p then
            marked r (swept (some r) (s p)) (if stood U s p r then (s p).value else none)
          else if stands s p r n then s n else swept (some r) (s n)
      else reached s p false n
    else s n
  | .reach p r => fun n => if admitted s p true false r then reached s p true n else s n
  | .count p d => fun n =>
    if n = p then written (s p) none (some ((s p).value.getD 0 + d)) else reached s p false n
  | .over p r d f => fun n =>
    if covers r f && decide (highest s p r ≤ height r f) then
      if n = p then
        if decide (highest s p r < height r f) && moves r (s p).floor then
          written (s p) f (some d)
        else written (s p) none (some ((s p).value.getD 0 + d))
      else reached s p false n
    else s n

/-- The whole fold: every pending op of the container in rank order over the head. -/
def view (U : List Path) (head : State) (ops : List Op) : State := ops.foldl (step U) head

/-- The ops filed at a cell: those whose path opens with its key. -/
def filed (c : Option Nat) (ops : List Op) : List Op := ops.filter fun op => op.path.head? == c

/-- The head's entries of a cell, and nothing else. -/
def under (c : Option Nat) (head : State) : State := fun n => if n.head? = c then head n else blank

/-- Two states alike at a cell. -/
def Agree (c : Option Nat) (s t : State) : Prop := ∀ n, n.head? = c → s n = t n

private theorem take_head (p : Path) (k : Nat) (h : (k == 0) = false) :
    (p.take k).head? = p.head? := by
  cases k with
  | zero => simp at h
  | succ k => cases p <;> rfl

private theorem prefix_head (a b : Path) (pre : a.isPrefixOf b = true) (ne : (a != []) = true) :
    a.head? = b.head? := by
  cases a with
  | nil => simp at ne
  | cons x a =>
    cases b with
    | nil => simp [List.isPrefixOf] at pre
    | cons y b =>
      simp only [List.isPrefixOf, Bool.and_eq_true, beq_iff_eq] at pre
      simp [pre.1]

private theorem all_ext {α : Type} (l : List α) (f g : α → Bool) (h : ∀ x ∈ l, f x = g x) :
    l.all f = l.all g := by
  induction l with
  | nil => rfl
  | cons x l ih =>
    simp only [List.all_cons]
    rw [h x (by simp), ih fun y hy => h y (by simp [hy])]

private theorem any_ext {α : Type} (l : List α) (f g : α → Bool) (h : ∀ x ∈ l, f x = g x) :
    l.any f = l.any g := by
  induction l with
  | nil => rfl
  | cons x l ih =>
    simp only [List.any_cons]
    rw [h x (by simp), ih fun y hy => h y (by simp [hy])]

section Local

variable {c : Option Nat} {s t : State}

private theorem admitted_agree (a : Agree c s t) (p : Path) (hp : p.head? = c) (whole named : Bool)
    (r : Option Rank) : admitted s p whole named r = admitted t p whole named r := by
  cases r with
  | none => rfl
  | some r =>
    simp only [admitted]
    rw [a p hp]
    congr 1
    apply all_ext
    intro k _
    cases h : k == 0 with
    | true => simp
    | false => rw [a (p.take k) ((take_head p k h).trans hp)]

private theorem foldl_ext {α β : Type} (l : List α) (f g : β → α → β) (b : β)
    (h : ∀ b, ∀ x ∈ l, f b x = g b x) : l.foldl f b = l.foldl g b := by
  induction l generalizing b with
  | nil => rfl
  | cons x l ih =>
    simp only [List.foldl_cons]
    rw [h b x (by simp)]
    exact ih _ fun b y hy => h b y (by simp [hy])

private theorem highest_agree (a : Agree c s t) (p : Path) (hp : p.head? = c) (r : Rank) :
    highest s p r = highest t p r := by
  simp only [highest]
  rw [a p hp]
  congr 1
  apply foldl_ext
  intro x k _
  cases h : k == 0 with
  | true => simp [bne, h]
  | false => rw [a (p.take k) ((take_head p k h).trans hp)]

private theorem reached_agree (a : Agree c s t) (p : Path) (whole : Bool) (n : Path)
    (hn : n.head? = c) : reached s p whole n = reached t p whole n := by
  simp only [reached, a n hn]

private theorem stood_agree (U : List Path) (a : Agree c s t) (p : Path) (hp : p.head? = c)
    (ne : (p != []) = true) (r : Rank) : stood U s p r = stood U t p r := by
  apply any_ext
  intro y _
  cases pre : p.isPrefixOf y with
  | false => simp
  | true => rw [a y ((prefix_head p y pre ne).symm.trans hp)]

private theorem stands_agree (a : Agree c s t) (p : Path) (hp : p.head? = c)
    (ne : (p != []) = true) (r : Rank) (n : Path) : stands s p r n = stands t p r n := by
  apply any_ext
  intro k _
  cases pre : p.isPrefixOf (n.take k) with
  | false => simp
  | true => rw [a (n.take k) ((prefix_head p _ pre ne).symm.trans hp)]

/-- An op of the cell reads the cell alone. -/
theorem step_local (U : List Path) (a : Agree c s t) (op : Op) (hop : op.path.head? = c) :
    Agree c (step U s op) (step U t op) := by
  intro n hn
  cases op with
  | put p r v =>
    simp only [step, admitted_agree a p hop, reached_agree a p false n hn, a p hop, a n hn]
  | take p r =>
    simp only [step, admitted_agree a p hop, reached_agree a p false n hn, a p hop, a n hn]
  | strip p r =>
    simp only [step, admitted_agree a p hop, reached_agree a p false n hn, a p hop, a n hn]
    cases ne : p != [] with
    | false => simp
    | true =>
      cases r with
      | none => rfl
      | some r => simp only [stood_agree U a p hop ne r, stands_agree a p hop ne r n]
  | reach p r => simp only [step, admitted_agree a p hop, reached_agree a p true n hn, a n hn]
  | count p d => simp only [step, reached_agree a p false n hn, a p hop]
  | over p r d f =>
    simp only [step, highest_agree a p hop, reached_agree a p false n hn, a p hop, a n hn]

end Local

private theorem reached_apart (s : State) (p : Path) (whole : Bool) (n : Path)
    (h : n.head? ≠ p.head?) : reached s p whole n = s n := by
  simp only [reached]
  cases ne : n != [] with
  | false => simp
  | true =>
    cases pre : n.isPrefixOf p with
    | false => simp
    | true => exact absurd (prefix_head n p pre ne) h

/-- An op of another cell writes nothing here. -/
theorem step_apart (U : List Path) (s : State) (op : Op) (n : Path)
    (h : n.head? ≠ op.path.head?) : step U s op n = s n := by
  have ne : n ≠ op.path := fun e => h (by rw [e])
  cases op with
  | put p r v => simp only [step, Op.path] at *; simp [ne, reached_apart s p false n h]
  | take p r => simp only [step, Op.path] at *; simp [ne, reached_apart s p false n h]
  | strip p r =>
    simp only [step, Op.path] at *
    cases np : p != [] with
    | false => simp
    | true =>
      cases pre : p.isPrefixOf n with
      | true => exact absurd (prefix_head p n pre np).symm h
      | false => simp [reached_apart s p false n h]
  | reach p r => simp only [step, Op.path] at *; simp [reached_apart s p true n h]
  | count p d => simp only [step, Op.path] at *; simp [ne, reached_apart s p false n h]
  | over p r d f => simp only [step, Op.path] at *; simp [ne, reached_apart s p false n h]

private theorem view_agree (U : List Path) (c : Option Nat) (ops : List Op) (s t : State)
    (a : Agree c s t) : Agree c (view U s ops) (view U t (filed c ops)) := by
  induction ops generalizing s t with
  | nil => exact a
  | cons op rest ih =>
    show Agree c (view U (step U s op) rest) (view U t (filed c (op :: rest)))
    by_cases hop : op.path.head? = c
    · have keep : filed c (op :: rest) = op :: filed c rest := by simp [filed, hop]
      rw [keep]
      exact ih _ _ (step_local U a op hop)
    · have skip : filed c (op :: rest) = filed c rest := by simp [filed, hop]
      rw [skip]
      exact ih _ _ fun n hn => (step_apart U s op n (fun e => hop (e ▸ hn))).trans (a n hn)

/-- The whole fold read anywhere in a cell is the fold of the ops filed at the cell over the head's
entries of the cell. -/
theorem fold_at (U : List Path) (head : State) (ops : List Op) (c : Option Nat) (n : Path)
    (hn : n.head? = c) : view U head ops n = view U (under c head) (filed c ops) n :=
  view_agree U c ops head (under c head) (fun m hm => by simp [under, hm]) n hn

/-- A change of the head or of the pending ops moves only the cells whose entries or ops changed. -/
theorem moved_only (U : List Path) (head head' : State) (ops ops' : List Op) (c : Option Nat)
    (same : Agree c head head') (kept : filed c ops = filed c ops') :
    Agree c (view U head ops) (view U head' ops') := by
  intro n hn
  rw [view_agree U c ops head head' same n hn, view_agree U c ops' head' head' (fun _ _ => rfl) n hn,
    kept]

/-! ### A span stood whole, and the work -/

/-- The ops that name a cell of `X`. -/
def touches (X : List (Option Nat)) (ops : List Op) : List Op :=
  ops.filter fun op => X.contains op.path.head?

/-- A cell of `X` finds the same ops filed among those of `X` as among all. -/
theorem filed_touching (X : List (Option Nat)) (ops : List Op) (c : Option Nat) (hc : c ∈ X) :
    filed c (touches X ops) = filed c ops := by
  simp only [filed, touches, List.filter_filter]
  apply List.filter_congr
  intro op _
  cases h : op.path.head? == c with
  | false => simp
  | true => simp [beq_iff_eq.mp h, hc]

/-- So the whole fold at a cell of `X` is the fold of the ops of `X`: an op may be filed once under
the cells it names together. -/
theorem fold_touching (U : List Path) (head : State) (ops : List Op) (X : List (Option Nat))
    (c : Option Nat) (hc : c ∈ X) :
    Agree c (view U head ops) (view U head (touches X ops)) :=
  moved_only U head head ops _ c (fun _ _ => rfl) (filed_touching X ops c hc).symm

/-- A record put among the pending ops, or taken from among them, moves no cell it does not name. -/
theorem record_moves (U : List Path) (head : State) (pre record post : List Op) (c : Option Nat)
    (apart : c ∉ record.map (·.path.head?)) :
    Agree c (view U head (pre ++ record ++ post)) (view U head (pre ++ post)) := by
  apply moved_only U head head _ _ c (fun _ _ => rfl)
  have none_ : filed c record = [] := by
    simp only [filed, List.filter_eq_nil_iff, beq_iff_eq]
    intro op hop e
    exact apart (List.mem_map.mpr ⟨op, hop, e⟩)
  simp only [filed] at none_
  simp [filed, List.filter_append, none_]

/-- Each of the cells stood again over its entries of the head, with the ops each stand applied. -/
def restand (U : List Path) (head : State) (ops : List Op) (cells : List (Option Nat)) :
    List (State × Nat) :=
  cells.map fun c => counted (step U) (under c head) (filed c ops)

theorem restand_stands (U : List Path) (head : State) (ops : List Op) (cells : List (Option Nat)) :
    (restand U head ops cells).map (·.1) = cells.map fun c => view U (under c head) (filed c ops) := by
  simp [restand, counted_eq, view, Function.comp_def]

/-- Standing the cells a changed record names, each once, applies the ops filed at each. -/
theorem restand_work (U : List Path) (head : State) (ops : List Op) (cells : List (Option Nat)) :
    ((restand U head ops cells).map (·.2)).sum = (cells.map fun c => (filed c ops).length).sum := by
  simp [restand, counted_eq, Function.comp_def]

/-! ### The cases a name alone gets wrong

`m` is `[0]` and its key `[0, 1]`. In each the entry at `m` and the ops whose name is `m` are the
same before and after a landing and `m` differs; the landing changed an entry of the cell, so the
cell is stood again, and its fold is the whole fold. -/

def names : List Path := [[0], [0, 1], [0, 2], [1], [0, 1, 0]]

def of (l : List (Path × Entry)) : State := fun n => ((l.find? (·.1 = n)).map (·.2)).getD blank

/-- The view where only the cells named are stood again over the new head, the rest kept. -/
def restood (U : List Path) (old head : State) (ops : List Op) (moved : List (Option Nat)) :
    State :=
  fun n => if n.head? ∈ moved then view U (under n.head? head) (filed n.head? ops) n else old n

def agrees (U : List Path) (old head : State) (ops : List Op) (moved : List (Option Nat)) : Bool :=
  U.all fun n => restood U old head ops moved n == view U head ops n

/-- A map's head kept by an unset: under a pending unset of the map at rank 3 a landing puts the
key at rank 5 (`keptLive`), and then unsets it at rank 6 (`keptAfter`), so the head alone shows the
map. -/
def kept : List Op := [.strip [0] (some 3)]
def keptBefore : State := of [([0], ⟨some 0, none, false⟩)]
def keptLive : State := view names keptBefore [.put [0, 1] (some 5) 1]
def keptAfter : State := view names keptLive [.strip [0, 1] (some 6)]

theorem kept_head :
    keptBefore [0] = keptLive [0] ∧ keptBefore [0] = keptAfter [0] ∧
    view names keptBefore kept [0] = ⟨none, some 3, true⟩ ∧
    view names keptLive kept [0] = ⟨some 0, some 3, true⟩ ∧
    view names keptAfter kept [0] = ⟨some 0, some 3, true⟩ ∧
    agrees names (view names keptBefore kept) keptLive kept [some 0] = true ∧
    agrees names (view names keptBefore kept) keptAfter kept [some 0] = true := by decide

/-- A map's head reached only by an admitted write: a landing floors the key at rank 5 and unsets
the map, so the pending put at rank 3 is refused and reaches nothing. -/
def refused : List Op := [.put [0, 1] (some 3) 1]
def refusedAfter : State := view names blankState [.put [0, 1] (some 5) 1, .strip [0] none]
  where blankState : State := fun _ => blank

theorem refused_put :
    (fun _ => blank : State) [0] = refusedAfter [0] ∧
    (view names (fun _ => blank) refused [0]).value = some 0 ∧
    (view names refusedAfter refused [0]).value = none ∧
    agrees names (view names (fun _ => blank) refused) refusedAfter refused [some 0] = true := by
  decide

/-- A set under a key is the same cell: its head `[0]`, a member `[0, 1]` removed at rank 6. -/
theorem set_head :
    view names (of [([0], ⟨some 0, none, false⟩), ([0, 1], ⟨none, some 6, false⟩)])
      [.strip [0] (some 3)] [0] = ⟨some 0, some 3, true⟩ := by decide

/-- Another cell does not move: a landing under `[0]` leaves `[1]` as it stood. -/
example : agrees names (view names keptBefore (.count [1] 2 :: kept)) keptAfter
    (.count [1] 2 :: kept) [some 0] = true := by decide

/-! ### A map under the unset map loses its head under `step`: the two orders differ

docs/spec/fields/conflicts.yaml, Framed: "an unset keeps the head of a map one later write of the
room left a key under". `step`'s strip keeps the head of the map it unsets and removes the head of a
map under it, whose key stands; the engine's (`crates/sequence/src/chunk/keyed.rs`, `Unset`) is
`mended`'s. `a` is `[0]`, `a.m` is `[0, 1]`, `a.m.k` is `[0, 1, 0]`: an unset of `a` at rank 3, a put
of the key at rank 5 and its unset at rank 6, in rank order and then as they may commit. -/

theorem nested_head_order :
    (view names (fun _ => blank)
      [.strip [0] (some 3), .put [0, 1, 0] (some 5) 1, .strip [0, 1, 0] (some 6)] [0, 1]).value =
        some 0 ∧
    (view names (fun _ => blank)
      [.put [0, 1, 0] (some 5) 1, .strip [0, 1, 0] (some 6), .strip [0] (some 3)] [0, 1]).value =
        none := by decide

/-- The mend: one rule for every head, the unset map's own among them. An entry under the prefix is
kept where it stands or an entry under it does. -/
def held (U : List Path) (s : State) (p : Path) (r : Rank) (n : Path) : Bool :=
  U.any fun y => n.isPrefixOf y && y != n && stands s p r y

def mended (U : List Path) (s : State) : Op → State
  | .strip p (some r) => fun n =>
    if p != [] && admitted s p false true (some r) then
      if n = p then
        marked r (swept (some r) (s p)) (if held U s p r p then (s p).value else none)
      else if p.isPrefixOf n then
        if stands s p r n || held U s p r n then s n else swept (some r) (s n)
      else reached s p false n
    else s n
  | op => step U s op

private theorem held_agree (U : List Path) {c : Option Nat} {s t : State} (a : Agree c s t)
    (p : Path) (hp : p.head? = c) (ne : (p != []) = true) (r : Rank) (n : Path) :
    held U s p r n = held U t p r n := by
  apply any_ext
  intro y _
  rw [stands_agree a p hp ne r y]

theorem mended_local (U : List Path) {c : Option Nat} {s t : State} (a : Agree c s t) (op : Op)
    (hop : op.path.head? = c) : Agree c (mended U s op) (mended U t op) := by
  intro n hn
  match op with
  | .strip p (some r) =>
    simp only [Op.path] at hop
    simp only [mended, admitted_agree a p hop, reached_agree a p false n hn, a p hop, a n hn]
    cases ne : p != [] with
    | false => simp
    | true =>
      simp only [held_agree U a p hop ne r, stands_agree a p hop ne r n]
  | .strip p none => exact step_local U a (.strip p none) hop n hn
  | .put p r v => exact step_local U a (.put p r v) hop n hn
  | .take p r => exact step_local U a (.take p r) hop n hn
  | .reach p r => exact step_local U a (.reach p r) hop n hn
  | .count p d => exact step_local U a (.count p d) hop n hn
  | .over p r d f => exact step_local U a (.over p r d f) hop n hn

theorem mended_apart (U : List Path) (s : State) (op : Op) (n : Path)
    (h : n.head? ≠ op.path.head?) : mended U s op n = s n := by
  match op with
  | .strip p (some r) =>
    simp only [Op.path] at h
    have ne : n ≠ p := fun e => h (by rw [e])
    simp only [mended]
    cases np : p != [] with
    | false => simp
    | true =>
      cases pre : p.isPrefixOf n with
      | true => exact absurd (prefix_head p n pre np).symm h
      | false => simp [ne, reached_apart s p false n h]
  | .strip p none => exact step_apart U s (.strip p none) n h
  | .put p r v => exact step_apart U s (.put p r v) n h
  | .take p r => exact step_apart U s (.take p r) n h
  | .reach p r => exact step_apart U s (.reach p r) n h
  | .count p d => exact step_apart U s (.count p d) n h
  | .over p r d f => exact step_apart U s (.over p r d f) n h

theorem nested_head_mended :
    ([.strip [0] (some 3), .put [0, 1, 0] (some 5) 1, .strip [0, 1, 0] (some 6)].foldl
      (mended names) (fun _ => blank) [0, 1]).value = some 0 ∧
    ([.put [0, 1, 0] (some 5) 1, .strip [0, 1, 0] (some 6), .strip [0] (some 3)].foldl
      (mended names) (fun _ => blank) [0, 1]).value = some 0 ∧
    names.all (fun n =>
      [.strip [0] (some 3), .put [0, 1, 0] (some 5) 1, .strip [0, 1, 0] (some 6)].foldl
        (mended names) (fun _ => blank) n ==
      [.put [0, 1, 0] (some 5) 1, .strip [0, 1, 0] (some 6), .strip [0] (some 3)].foldl
        (mended names) (fun _ => blank) n) = true := by decide

/-- The mend does not make every order agree over every name: a take at a name that has names under
it, which no kind writes, removes the head a put under it left only when it commits after the put.
-/
theorem mended_order_differs :
    ([.take [0] (some 1), .put [0, 1] (some 2) 1].foldl
      (mended names) (fun _ => blank) [0]).value = some 0 ∧
    ([.put [0, 1] (some 2) 1, .take [0] (some 1)].foldl
      (mended names) (fun _ => blank) [0]).value = none := by decide

end Under

/-! ## Items

A cell is an item id: the item and its keys, a keyed container's entries (`Under`), so a map or a
set under an item's key is inside the item's cell. A drop is for good
(docs/spec/fields/conflicts.yaml, Retracted). -/

namespace Items

inductive Item
  | absent
  | stands (keys : Under.State)
  | gone

inductive Op
  | put (x : Nat)
  | drop (x : Nat)
  | set (x : Nat) (op : Under.Op)
  deriving DecidableEq, Repr

def Op.on : Op → Nat
  | .put x => x
  | .drop x => x
  | .set x _ => x

/-- `U` lists the names an item's keys hold, maps and sets among them. -/
def apply (U : List Under.Path) : Item → Op → Item
  | .absent, .put _ => .stands fun _ => Under.blank
  | .stands _, .drop _ => .gone
  | .stands keys, .set _ op => .stands (Under.step U keys op)
  | s, _ => s

def stand (U : List Under.Path) (head : Item) (ops : List Op) : Item := ops.foldl (apply U) head

def seen (x : Nat) (op : Op) : Option Op := if op.on = x then some op else none

def view (U : List Under.Path) (head : Nat → Item) (ops : List Op) : Nat → Item :=
  whole seen (apply U) head ops

theorem fold_at (U : List Under.Path) (head : Nat → Item) (ops : List Op) (x : Nat) :
    view U head ops x = stand U (head x) (filed seen x ops) :=
  whole_at seen (apply U) head ops x

theorem moved_only (U : List Under.Path) (head head' : Nat → Item) (ops ops' : List Op) (x : Nat)
    (same : head x = head' x) (kept : filed seen x ops = filed seen x ops') :
    view U head ops x = view U head' ops' x :=
  whole_moved seen (apply U) head head' ops ops' x same kept

def Item.key (n : Under.Path) : Item → Option Under.Entry
  | .stands keys => some (keys n)
  | _ => none

/-- With the drop, the item is gone; the drop removed, it stands, and the put under its key 0 left
that key's map a head. -/
example :
    let held : List Op := [.put 0, .set 0 (.put [0, 1] none 5)]
    (view Under.names (fun _ => .absent) (held ++ [.drop 0]) 0).key [0, 1] = none ∧
    (view Under.names (fun _ => .absent) held 0).key [0, 1] = some ⟨some 5, none, false⟩ ∧
    (view Under.names (fun _ => .absent) held 0).key [0] = some ⟨some 0, none, false⟩ := by
  decide

end Items

/-! ## A character with its marks is one cell

The chunk's own law (`Chunk.chunk`) is the fold of the cell: a character's inserts, its
deletes and the marks that name it, in rank order, over what the head holds of it. An op names the
characters it reaches (`Op::Insert`, `Delete` and `Mark` hold spans), so it is filed at them. -/

namespace Chars

abbrev Held := Chunk.Held

inductive Op
  | insert (c : Nat)
  | delete (on : List Nat)
  | mark (on : List Nat) (v : Option Int)
  deriving DecidableEq, Repr

def seen (c : Nat) : Op → Option Chunk.Op
  | .insert x => if x = c then some .insert else none
  | .delete on => if c ∈ on then some .delete else none
  | .mark on v => if c ∈ on then some (.mark v) else none

def stand (head : Held) (ops : List Chunk.Op) : Held := ops.foldl Chunk.chunk head

def view (head : Nat → Held) (ops : List Op) : Nat → Held := whole seen Chunk.chunk head ops

theorem fold_at (head : Nat → Held) (ops : List Op) (c : Nat) :
    view head ops c = stand (head c) (filed seen c ops) :=
  whole_at seen Chunk.chunk head ops c

theorem moved_only (head head' : Nat → Held) (ops ops' : List Op) (c : Nat)
    (same : head c = head' c) (kept : filed seen c ops = filed seen c ops') :
    view head ops c = view head' ops' c :=
  whole_moved seen Chunk.chunk head head' ops ops' c same kept

def Op.names : Op → List Nat
  | .insert x => [x]
  | .delete on => on
  | .mark on _ => on

/-- The ops that name a character of `X`. -/
def touches (X : List Nat) (ops : List Op) : List Op :=
  ops.filter fun op => op.names.any (X.contains ·)

theorem filed_touching (X : List Nat) (ops : List Op) (c : Nat) (hc : c ∈ X) :
    filed seen c (touches X ops) = filed seen c ops := by
  have named (op : Op) (e : Chunk.Op) (h : seen c op = some e) : c ∈ op.names := by
    cases op <;> simp only [seen] at h <;> split at h <;> simp_all [Op.names]
  induction ops with
  | nil => rfl
  | cons op rest ih =>
    simp only [filed, touches] at ih ⊢
    rw [List.filter_cons]
    split
    · simp only [List.filterMap_cons, ih]
    · rename_i skip
      have none_ : seen c op = none := by
        cases h : seen c op with
        | none => rfl
        | some e =>
          exact absurd (List.any_eq_true.mpr ⟨c, named op e h, List.contains_iff_mem.mpr hc⟩) skip
      simp only [List.filterMap_cons, none_, ih]

/-- So the whole fold at a character of a span is the fold of the ops that touch the span: an op may
be filed once under the span it names. -/
theorem fold_touching (head : Nat → Held) (ops : List Op) (X : List Nat) (c : Nat) (hc : c ∈ X) :
    view head ops c = view head (touches X ops) c :=
  moved_only head head ops _ c rfl (filed_touching X ops c hc).symm

/-- The departed delete: the character's cell stood again over the head shows the mark, as the
whole fold does, and the character beside it does not move. -/
theorem departed_delete :
    let head : Nat → Held := fun _ => (.shown, none)
    Chunk.render (view head [.mark [0, 1] (some 1), .delete [0]] 0) = none ∧
    Chunk.render (stand (head 0) (filed seen 0 [.mark [0, 1] (some 1)])) = some (some 1) ∧
    view head [.mark [0, 1] (some 1)] 0 = stand (head 0) (filed seen 0 [.mark [0, 1] (some 1)]) ∧
    view head [.mark [0, 1] (some 1), .delete [0]] 1 = view head [.mark [0, 1] (some 1)] 1 := by
  decide

/-- A mark ranked below the insert of a character it names paints nothing, in the cell as in the
chunk. -/
example : Chunk.render (view (fun _ => (.absent, none)) [.mark [0] (some 1), .insert 0] 0) =
    some none := by decide

end Chars

end Embedded.Cells
