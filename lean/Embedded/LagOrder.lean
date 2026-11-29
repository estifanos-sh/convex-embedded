/-!
# LagOrder: where a fold puts an outside write among the rows it folds

Lane wlagspike (`arch/lag-order.md`), a design model: no port is held to it yet.

`docs/spec/fields/sequencer.yaml, Lag` and `docs/spec/fields/log.yaml, Adopted`: a write from
outside the replicated functions moves only the application row, and the next fold adopts it
first, then applies every unfolded row. A row that committed before the outside write so lands
after it, and a register both wrote (a map key, an item's `v`, a node's `parent`) keeps the row's
value where plain Convex keeps the later write's.

The candidate: a row names the view it stood on, the fold adopts first as today, applies the rows
whose view stood before the outside write, adopts a second time (every register the outside write
moved takes the row's value again), then applies the rest.

One window is the time between two folds of one field. The model is the field's last-writer
registers only: a text's or a list's inserts and deletes fold to one state in any order
(`Folding.#commuting`), so no order of theirs is in question.

- `lag_first`, `lag_loses`: today's fold is plain Convex with the outside writes moved before
  every row, and the shrunk oracle seed 290 is its smallest difference.
- `exact_plain`: with one group of outside writes in the window, each moving the registers it
  writes, the candidate's fold is plain Convex's commit order, for every list of rows before,
  outside writes and rows after.
- `again_idle`: the second adoption writes nothing where no earlier row wrote a register the
  outside write moved.
- `unmoved`: an outside write that leaves the row as it was (it writes what the row shows) reads
  the same as no write, and plain Convex differs: no fold reaches it.
- `split`: two outside writes with a row between them read the same as the two the other way
  round, to a fold that holds the head, the row and each row's view only by whether it is the
  head's or the row's: no such fold reaches both.
- `fold_exact`, `fold_behind`, `fold_late`, `fold_split`: the same on a machine whose rows carry
  digests, the fold comparing each with the control's and never reordering rows. A push whose
  view predates an outside write that commits before it folds before that write (`fold_behind`),
  unless a row that saw the write precedes it in the log (`fold_late`): the order is commit order
  except where an outside write commits between a push's view and its commit and no row before
  that push saw it.
-/

namespace Embedded.LagOrder

abbrev Key := Nat
abbrev Val := Nat

/-- A field's last-writer registers. -/
abbrev Regs := Key → Val

structure Write where
  key : Key
  val : Val

def put (s : Regs) (w : Write) : Regs := fun k => if k = w.key then w.val else s k

def writes (s : Regs) (ws : List Write) : Regs := ws.foldl put s

/-- One window: the value the last fold rendered, the rows whose views stood on it, the outside
writes, each a write of the row as it then showed, and the rows whose views stood on what they
left. -/
structure Window where
  head : Regs
  before : List Write
  outside : List Write
  after : List Write

namespace Window

/-- The application row when the fold runs: no row of the window is rendered into it. -/
def shown (w : Window) : Regs := writes w.head w.outside

/-- Plain Convex: every write at its commit. -/
def plain (w : Window) : Regs := writes (writes (writes w.head w.before) w.outside) w.after

/-- Today: the adoption, then every row. -/
def lag (w : Window) : Regs := writes (writes w.shown w.before) w.after

/-- The second adoption over `first`: a register the outside write moved takes the row's value. -/
def again (w : Window) (first : Regs) : Regs :=
  fun k => if w.head k = w.shown k then first k else w.shown k

/-- The candidate: the adoption, the rows before, the adoption again, the rows after. -/
def exact (w : Window) : Regs := writes (w.again (writes w.shown w.before)) w.after

end Window

theorem pick_pos {c : Prop} [Decidable c] {α : Type} {x y : α} (h : c) :
    (if c then x else y) = x := by simp [h]

theorem pick_neg {c : Prop} [Decidable c] {α : Type} {x y : α} (h : ¬c) :
    (if c then x else y) = y := by simp [h]

theorem writes_same {a b : Regs} {k : Key} (h : a k = b k) :
    ∀ ws : List Write, writes a ws k = writes b ws k := by
  intro ws
  induction ws generalizing a b with
  | nil => exact h
  | cons w rest ih =>
    apply ih (a := put a w) (b := put b w)
    show (if k = w.key then w.val else a k) = (if k = w.key then w.val else b k)
    rw [h]

theorem writes_apart {a : Regs} {k : Key} :
    ∀ ws : List Write, (∀ w ∈ ws, w.key ≠ k) → writes a ws k = a k := by
  intro ws
  induction ws generalizing a with
  | nil => intro _; rfl
  | cons w rest ih =>
    intro apart
    have here : w.key ≠ k := apart w (List.mem_cons_self ..)
    have rest' : ∀ x ∈ rest, x.key ≠ k := fun x m => apart x (List.mem_cons_of_mem _ m)
    have step : writes a (w :: rest) k = writes (put a w) rest k := rfl
    rw [step, ih (a := put a w) rest']
    show (if k = w.key then w.val else a k) = a k
    rw [pick_neg (fun e => here e.symm)]

theorem writes_cover {a b : Regs} {k : Key} :
    ∀ ws : List Write, (∃ w ∈ ws, w.key = k) → writes a ws k = writes b ws k := by
  intro ws
  induction ws generalizing a b with
  | nil => intro ⟨_, m, _⟩; cases m
  | cons w rest ih =>
    intro some
    by_cases later : ∃ x ∈ rest, x.key = k
    · exact ih (a := put a w) (b := put b w) later
    · have here : w.key = k := by
        obtain ⟨x, m, e⟩ := some
        cases m with
        | head => exact e
        | tail _ m => exact absurd ⟨x, m, e⟩ later
      apply writes_same (a := put a w) (b := put b w)
      show (if k = w.key then w.val else a k) = (if k = w.key then w.val else b k)
      rw [pick_pos here.symm, pick_pos here.symm]

theorem writes_append (a : Regs) (xs ys : List Write) :
    writes a (xs ++ ys) = writes (writes a xs) ys := List.foldl_append ..

/-- Today's fold is plain Convex with the outside writes committed before every row. -/
theorem lag_first (w : Window) :
    w.lag = Window.plain { w with before := [], outside := w.outside, after := w.before ++ w.after } := by
  show writes (writes (writes w.head w.outside) w.before) w.after
    = writes (writes (writes w.head []) w.outside) (w.before ++ w.after)
  rw [writes_append]
  rfl

/-- The second adoption makes the rows before and the outside writes what plain Convex makes
them, where every outside write moved the register it wrote. -/
theorem again_plain (w : Window) (moved : ∀ o ∈ w.outside, w.shown o.key ≠ w.head o.key) :
    w.again (writes w.shown w.before) = writes (writes w.head w.before) w.outside := by
  funext k
  show (if w.head k = w.shown k then writes w.shown w.before k else w.shown k) = _
  by_cases wrote : ∃ o ∈ w.outside, o.key = k
  · obtain ⟨o, m, e⟩ := wrote
    have differs : ¬ w.head k = w.shown k := fun same => moved o m (e ▸ same.symm)
    rw [pick_neg differs]
    exact writes_cover w.outside ⟨o, m, e⟩
  · have apart : ∀ o ∈ w.outside, o.key ≠ k := fun o m e => wrote ⟨o, m, e⟩
    have same : w.shown k = w.head k := writes_apart w.outside apart
    rw [pick_pos same.symm, writes_apart w.outside apart]
    exact writes_same same w.before

/-- One group of outside writes, each moving the register it writes: the candidate's fold is
plain Convex's commit order. -/
theorem exact_plain (w : Window) (moved : ∀ o ∈ w.outside, w.shown o.key ≠ w.head o.key) :
    w.exact = w.plain := by
  show writes (w.again (writes w.shown w.before)) w.after = _
  rw [again_plain w moved]
  rfl

/-- The second adoption writes nothing where no row before wrote a register the outside write
moved. -/
theorem again_idle (w : Window) (apart : ∀ r ∈ w.before, w.shown r.key = w.head r.key) :
    w.again (writes w.shown w.before) = writes w.shown w.before := by
  funext k
  show (if w.head k = w.shown k then writes w.shown w.before k else w.shown k) = _
  by_cases same : w.head k = w.shown k
  · rw [pick_pos same]
  · rw [pick_neg same]
    exact (writes_apart w.before (fun r m e => same (by rw [← e]; exact (apart r m).symm))).symm

/-! ## The cases -/

def zero : Regs := fun _ => 0

/-- Oracle seed 290, shrunk: a device's `c := 1` is logged, then a plain write sets `c := 2`. -/
def seed290 : Window := { head := zero, before := [⟨2, 1⟩], outside := [⟨2, 2⟩], after := [] }

theorem lag_loses : seed290.plain 2 = 2 ∧ seed290.lag 2 = 1 ∧ seed290.exact 2 = 2 := by decide

/-- An outside write of what the row already shows, after a row wrote the register. -/
def confirmed : Window := { head := zero, before := [⟨2, 5⟩], outside := [⟨2, 0⟩], after := [] }

/-- The same window without the outside write. -/
def unwritten : Window := { confirmed with outside := [] }

/-- A fold reads the head, the row and the rows: an outside write that moves nothing reads as no
write, and plain Convex keeps it over the row before it. -/
theorem unmoved :
    (∀ k, confirmed.shown k = unwritten.shown k) ∧ confirmed.plain 2 ≠ unwritten.plain 2 := by
  refine ⟨fun k => ?_, by decide⟩
  show (if k = 2 then 0 else 0) = 0
  split <;> rfl

/-- Two groups of outside writes with rows between: `mid`'s views stood on `first` alone. -/
structure Split where
  head : Regs
  first : List Write
  mid : List Write
  second : List Write

namespace Split

def shown (s : Split) : Regs := writes (writes s.head s.first) s.second

def plain (s : Split) : Regs := writes (writes (writes s.head s.first) s.mid) s.second

end Split

def keyThenOther : Split := { head := zero, first := [⟨0, 1⟩], mid := [⟨0, 2⟩], second := [⟨1, 1⟩] }
def otherThenKey : Split := { head := zero, first := [⟨1, 1⟩], mid := [⟨0, 2⟩], second := [⟨0, 1⟩] }

/-- The head, the row and the middle rows are the same in both, and plain Convex differs: a fold
that knows of a middle row's view only that it is neither the head's nor the row's cannot reach
both. -/
theorem split :
    (∀ k, keyThenOther.shown k = otherThenKey.shown k) ∧
      keyThenOther.plain 0 = 2 ∧ otherThenKey.plain 0 = 1 := by
  refine ⟨fun k => ?_, by decide, by decide⟩
  show (if k = 1 then 1 else if k = 0 then 1 else 0) = (if k = 0 then 1 else if k = 1 then 1 else 0)
  by_cases a : k = 0
  · subst a; rfl
  · by_cases b : k = 1
    · subst b; rfl
    · rw [pick_neg b, pick_neg a, pick_neg a, pick_neg b]

/-! ## The machine: rows carry the digest of the view they stood on -/

/-- A digest of three registers, one to one on values below seven. -/
def digest (s : Regs) : Nat := s 0 + 7 * s 1 + 49 * s 2

structure Logged where
  write : Write
  stood : Nat

structure Deployment where
  head : Regs
  shown : Regs
  log : List Logged

inductive Event
  /-- A push or a hosted run whose view is the row as its commit finds it. -/
  | row (w : Write)
  /-- A push whose view predates every outside write of the window, committing now. -/
  | behind (w : Write)
  | out (w : Write)

def step (d : Deployment) : Event → Deployment
  | .row w => { d with log := d.log ++ [⟨w, digest d.shown⟩] }
  | .behind w => { d with log := d.log ++ [⟨w, digest d.head⟩] }
  | .out w => { d with shown := put d.shown w }

def run (head : Regs) (events : List Event) : Deployment :=
  events.foldl step { head, shown := head, log := [] }

/-- Commit order. -/
def committed (head : Regs) (events : List Event) : Regs :=
  events.foldl (fun s e => match e with | .row w | .behind w | .out w => put s w) head

/-- The candidate's fold. Rows keep their log order, which is commit order: the rows before the
first whose view saw the outside write (its digest is not the control's, the digest of what the
last fold rendered) stood before it, and the second adoption follows them. -/
def fold (d : Deployment) : Regs :=
  let stood := digest d.head
  let before := (d.log.takeWhile (fun l => l.stood == stood)).map (·.write)
  let after := (d.log.dropWhile (fun l => l.stood == stood)).map (·.write)
  let first := writes d.shown before
  writes (fun k => if d.head k = d.shown k then first k else d.shown k) after

def interleaved : List Event :=
  [.row ⟨0, 1⟩, .row ⟨1, 1⟩, .out ⟨0, 2⟩, .out ⟨2, 3⟩, .row ⟨2, 4⟩, .row ⟨1, 5⟩]

theorem fold_exact :
    (List.range 3).map (fold (run zero interleaved)) =
      (List.range 3).map (committed zero interleaved) := by decide

/-- A push whose view predates the outside write and whose commit follows it folds before it: its
view's order, where commit order keeps the push's value. -/
theorem fold_behind :
    fold (run zero [.out ⟨0, 2⟩, .behind ⟨0, 1⟩]) 0 = 2 ∧
      committed zero [.out ⟨0, 2⟩, .behind ⟨0, 1⟩] 0 = 1 := by decide

/-- The same push after a row that saw the outside write: that row's commit follows the write
and precedes the push's, so the push folds after both, which is commit order. -/
theorem fold_late :
    fold (run zero [.out ⟨0, 2⟩, .row ⟨1, 3⟩, .behind ⟨0, 1⟩]) 0 = 1 ∧
      committed zero [.out ⟨0, 2⟩, .row ⟨1, 3⟩, .behind ⟨0, 1⟩] 0 = 1 := by decide

/-- Two outside writes with a row between them: the row, having seen the first, folds after both,
as today, so the second loses to it where it wrote the same register. -/
theorem fold_split :
    fold (run zero [.out ⟨1, 1⟩, .row ⟨0, 2⟩, .out ⟨0, 1⟩]) 0 = 2 ∧
      committed zero [.out ⟨1, 1⟩, .row ⟨0, 2⟩, .out ⟨0, 1⟩] 0 = 1 ∧
      fold (run zero [.out ⟨0, 1⟩, .row ⟨0, 2⟩, .out ⟨1, 1⟩]) 0 = 2 ∧
      committed zero [.out ⟨0, 1⟩, .row ⟨0, 2⟩, .out ⟨1, 1⟩] 0 = 2 := by decide

end Embedded.LagOrder
