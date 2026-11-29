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

The logged adoption (owner, 2026-11-29; lane wadoptlog): the first view that adopts an outside
write logs it, and every later view and the fold reuse it, so a window is a chain of stages.

- `logged_exact`: with any number of stages, rows before the first and between every two, and
  every outside write moving the register it writes, the fold over the logged chain is plain
  Convex's commit order. Proved in general. `split` is no longer a case: `logged_239`.
- `view_prefix`, `one_tie_176`: a view's ties are a prefix of the fold's, one tie an index;
  derived from the row's value alone, seed 176's view and fold named one index under two.
- The cases left: `logged_unmoved` (a write of what the chain ends at), `logged_behind` (a view
  on an earlier stage that commits after a later outside write no row before it saw), and a
  slice that ends inside the window (not modelled). A write back to the head's value with a
  row's view between is now exact (`logged_back`).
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


/-! ## The logged adoption (owner, 2026-11-29)

The first view that adopts an outside write logs that adoption, and every later view and the fold
reuse it: the window's adoptions are a chain of logged values, each the state the next one diffs
from. A row names how many of them its view stood on, and the fold applies the whole chain first,
then each stage's moved registers again just before the first row that stood on it. -/

/-- One stage of a window: a group of outside writes no view adopted between, then the rows whose
views stood on what they left. -/
structure Stage where
  outside : List Write
  rows : List Write

/-- Plain Convex over the stages from `p`: each stage's outside writes, then its rows. -/
def plainStages (p : Regs) : List Stage → Regs
  | [] => p
  | st :: rest => plainStages (writes (writes p st.outside) st.rows) rest

/-- What the chain logged last: the row's value at the fold. -/
def lastStage (prev : Regs) : List Stage → Regs
  | [] => prev
  | st :: rest => lastStage (writes prev st.outside) rest

/-- The fold over `s`, the chain applied: each stage's moved registers again (`prev` the stage
before it), then the rows that stood on it. -/
def foldStages (s prev : Regs) : List Stage → Regs
  | [] => s
  | st :: rest =>
    let cur := writes prev st.outside
    foldStages (writes (fun k => if prev k = cur k then s k else cur k) st.rows) cur rest

/-- Every outside write moves the register it writes, relative to the stage before it. -/
def Moved (prev : Regs) : List Stage → Prop
  | [] => True
  | st :: rest =>
    (∀ o ∈ st.outside, writes prev st.outside o.key ≠ prev o.key) ∧
      Moved (writes prev st.outside) rest

/-- Whether some stage moves register `k`. -/
def Touched (prev : Regs) (k : Key) : List Stage → Prop
  | [] => False
  | st :: rest => prev k ≠ writes prev st.outside k ∨ Touched (writes prev st.outside) k rest

theorem last_untouched (k : Key) :
    ∀ (stages : List Stage) (prev : Regs), ¬ Touched prev k stages → lastStage prev stages k = prev k := by
  intro stages
  induction stages with
  | nil => intro _ _; rfl
  | cons st rest ih =>
    intro prev untouched
    have still : prev k = writes prev st.outside k := Classical.byContradiction fun h =>
      untouched (Or.inl h)
    have later : ¬ Touched (writes prev st.outside) k rest := fun h => untouched (Or.inr h)
    show lastStage (writes prev st.outside) rest k = prev k
    rw [ih _ later, ← still]

theorem stages_plain :
    ∀ (stages : List Stage) (prev s p : Regs), Moved prev stages →
      (∀ k, ¬ Touched prev k stages → s k = p k) →
      foldStages s prev stages = plainStages p stages := by
  intro stages
  induction stages with
  | nil =>
    intro prev s p _ agree
    funext k
    exact agree k (fun h => h)
  | cons st rest ih =>
    intro prev s p moved agree
    let cur := writes prev st.outside
    show foldStages (writes (fun k => if prev k = cur k then s k else cur k) st.rows) cur rest
      = plainStages (writes (writes p st.outside) st.rows) rest
    apply ih cur _ _ moved.2
    intro k later
    apply writes_same (a := fun k => if prev k = cur k then s k else cur k)
      (b := writes p st.outside)
    by_cases same : prev k = cur k
    · rw [pick_pos same]
      have apart : ∀ o ∈ st.outside, o.key ≠ k := fun o m e =>
        moved.1 o m (by rw [e]; exact same.symm)
      rw [writes_apart st.outside apart]
      exact agree k (fun h => h.elim (fun d => d same) (fun t => later t))
    · rw [pick_neg same]
      have wrote : ∃ o ∈ st.outside, o.key = k := Classical.byContradiction fun none =>
        same (writes_apart st.outside (fun o m e => none ⟨o, m, e⟩)).symm
      exact (writes_cover st.outside wrote).symm

/-- A window of `k` stages with rows between them: where every outside write moves the register
it writes, the fold over the logged chain is plain Convex's commit order, for every list of rows
before the first outside write and every list of stages. -/
theorem logged_exact (head : Regs) (before : List Write) (stages : List Stage)
    (moved : Moved head stages) :
    foldStages (writes (lastStage head stages) before) head stages =
      plainStages (writes head before) stages := by
  apply stages_plain stages head _ _ moved
  intro k untouched
  exact writes_same (last_untouched k stages head untouched) before

/-! ### The machine: views log the adoption they derive -/

/-- A row as the log holds it: its write and how many of the window's logged adoptions its view
stood on. -/
structure Stood where
  write : Write
  level : Nat

structure Chain where
  head : Regs
  shown : Regs
  /-- The adoptions logged, oldest first: each the row's value as the view that logged it read
  it. -/
  adopted : List Regs
  log : List Stood

namespace Chain

/-- The state the logged chain leaves: its last adoption, or the head before one. -/
def top (c : Chain) : Regs := c.adopted.getLast?.getD c.head

/-- A view of the row as its commit finds it: it reuses the chain, and where the row differs
from the chain's end it adopts and logs that value. -/
def current (c : Chain) (w : Write) : Chain :=
  let adopted := if digest c.shown = digest c.top then c.adopted else c.adopted ++ [c.shown]
  { c with adopted, log := c.log ++ [⟨w, adopted.length⟩] }

/-- A view that stood on the chain's first `level` adoptions and adopted nothing past them, its
commit later than an outside write it did not see. -/
def stale (c : Chain) (level : Nat) (w : Write) : Chain :=
  { c with log := c.log ++ [⟨w, level⟩] }

end Chain

inductive Step
  | row (w : Write)
  | stale (level : Nat) (w : Write)
  | out (w : Write)

def Step.write : Step → Write
  | .row w | .stale _ w | .out w => w

def chainStep (c : Chain) : Step → Chain
  | .row w => c.current w
  | .stale level w => c.stale level w
  | .out w => { c with shown := put c.shown w }

def chainRun (head : Regs) (steps : List Step) : Chain :=
  steps.foldl chainStep { head, shown := head, adopted := [], log := [] }

def chainCommitted (head : Regs) (steps : List Step) : Regs :=
  steps.foldl (fun s e => put s e.write) head

/-- Stage `j`'s moved registers again over `s`: `prev` the stage before it. -/
def againAt (prev cur s : Regs) : Regs := fun k => if prev k = cur k then s k else cur k

/-- The stages from `done` through `upto` again, in order. -/
def againThrough (stages : List Regs) (head : Regs) (s : Regs) (done upto : Nat) : Regs :=
  ((List.range stages.length).filter (fun j => done ≤ j ∧ j < upto)).foldl
    (fun s j => againAt ((stages.take j).getLast?.getD head) (stages.getD j head) s) s

/-- The fold: the logged chain, and the row's value past it where it differs, applied first; then
the rows in log order, each stage's moved registers again just before the first row that stood on
it, and every stage left at the end. -/
def chainFold (c : Chain) : Regs :=
  let stages := if digest c.shown = digest c.top then c.adopted else c.adopted ++ [c.shown]
  let rec go (s : Regs) (done : Nat) : List Stood → Regs
    | [] => againThrough stages c.head s done stages.length
    | r :: rest =>
      let up := max done r.level
      go (put (againThrough stages c.head s done up) r.write) up rest
  go c.shown 0 c.log

/-- Oracle seed 239, shrunk: a plain write, a push that saw it, a plain write of the key the push
wrote. Today's fold adopts the last value alone and the push folds after both. -/
def seed239 : List Step := [.out ⟨1, 1⟩, .row ⟨0, 2⟩, .out ⟨0, 1⟩]

theorem logged_239 :
    chainFold (chainRun zero seed239) 0 = 1 ∧ chainCommitted zero seed239 0 = 1 ∧
      fold (run zero [.out ⟨1, 1⟩, .row ⟨0, 2⟩, .out ⟨0, 1⟩]) 0 = 2 := by decide

def twoWindows : List Step :=
  [.row ⟨0, 1⟩, .out ⟨1, 3⟩, .row ⟨2, 4⟩, .row ⟨1, 5⟩, .out ⟨0, 2⟩, .out ⟨2, 6⟩, .row ⟨1, 1⟩,
    .out ⟨1, 2⟩]

theorem logged_interleaved :
    (List.range 3).map (chainFold (chainRun zero twoWindows)) =
      (List.range 3).map (chainCommitted zero twoWindows) := by decide

/-- A view's ties: the index each adoption it stood on mints under, `writers` past the field's
dictionary, as the value it adopted. -/
def viewTies (adopted : List Regs) (writers level : Nat) : List (Nat × Nat) :=
  ((adopted.take level).zip (List.range level)).map (fun (s, j) => (writers + j, digest s))

/-- The fold's ties: every stage of its chain. -/
def foldTies (c : Chain) (writers : Nat) : List (Nat × Nat) :=
  let stages := if digest c.shown = digest c.top then c.adopted else c.adopted ++ [c.shown]
  (stages.zip (List.range stages.length)).map (fun (s, j) => (writers + j, digest s))

/-- Seed 176's shape: a view adopts the first outside write, a second lands before the fold.
Logged, the view's one index is the fold's first stage's; derived from the row's value alone (the
view's digest against the fold's), the fold met one index under two ties. -/
def seed176 : List Step := [.out ⟨0, 1⟩, .row ⟨1, 2⟩, .out ⟨2, 3⟩]

theorem one_tie_176 :
    let c := chainRun zero seed176
    viewTies c.adopted 1 1 = (foldTies c 1).take 1 ∧
      digest (put zero ⟨0, 1⟩) ≠ digest c.shown := by decide

/-- Every view's ties are a prefix of the fold's: the chain only grows in a window, and a view
stands on a prefix of it. -/
theorem view_prefix (c : Chain) (writers level : Nat) (h : level ≤ c.adopted.length) :
    viewTies c.adopted writers level = (viewTies c.adopted writers c.adopted.length).take level := by
  unfold viewTies
  rw [List.take_length, ← List.map_take]
  congr 1
  show List.zipWith Prod.mk _ _ = (List.zipWith Prod.mk _ _).take level
  rw [List.take_zipWith, List.take_range, Nat.min_eq_left h]

/-! ### The cases it leaves -/

/-- An outside write of what the chain already ends at moves nothing, and plain Convex keeps it
over the row before it (`unmoved`, as before). -/
theorem logged_unmoved :
    chainFold (chainRun zero [.row ⟨2, 5⟩, .out ⟨2, 0⟩]) 2 = 5 ∧
      chainCommitted zero [.row ⟨2, 5⟩, .out ⟨2, 0⟩] 2 = 0 := by decide

/-- A write and a write back with a row between are now two stages: the row that saw the first
folds between them, as plain Convex orders it. -/
theorem logged_back :
    chainFold (chainRun zero [.out ⟨0, 1⟩, .row ⟨1, 2⟩, .out ⟨0, 0⟩]) 0 = 0 ∧
      chainCommitted zero [.out ⟨0, 1⟩, .row ⟨1, 2⟩, .out ⟨0, 0⟩] 0 = 0 ∧
      chainFold (chainRun zero [.out ⟨0, 1⟩, .row ⟨0, 2⟩, .out ⟨0, 0⟩]) 0 = 0 := by decide

/-- A view that stood on a stage and commits after a later outside write no row before it saw
folds before that write (`fold_behind`, the owner's ruling of 2026-11-29). -/
theorem logged_behind :
    chainFold (chainRun zero [.out ⟨1, 1⟩, .row ⟨2, 1⟩, .out ⟨0, 2⟩, .stale 1 ⟨0, 1⟩]) 0 = 2 ∧
      chainCommitted zero [.out ⟨1, 1⟩, .row ⟨2, 1⟩, .out ⟨0, 2⟩, .stale 1 ⟨0, 1⟩] 0 = 1 := by
  decide

/-- The same view after a row that saw the later write folds after it: commit order. -/
theorem logged_late :
    chainFold (chainRun zero [.out ⟨1, 1⟩, .row ⟨2, 1⟩, .out ⟨0, 2⟩, .row ⟨2, 3⟩,
        .stale 1 ⟨0, 1⟩]) 0 = 1 ∧
      chainCommitted zero [.out ⟨1, 1⟩, .row ⟨2, 1⟩, .out ⟨0, 2⟩, .row ⟨2, 3⟩,
        .stale 1 ⟨0, 1⟩] 0 = 1 := by decide

end Embedded.LagOrder
