/-!
# Snapshot: a row's collaborative fields read at one state

Lane wsnapshotdesign (`arch/snapshot-row.md`), a design model: no port is held to it yet.

Owner ruling 2026-12-04: a function reads all of a row's collaborative fields at one consistent
state, as Convex reads a document at one snapshot (`docs/spec/principles.yaml, Convex`). Today a
field is folded, settled, tailed and carried on its own (`docs/spec/fields/merge.yaml, Frontier`,
`Carried`; `docs/spec/fields/feeds.yaml, Tail`; `docs/spec/fields/log.yaml, Reads`), so a run can
see another writer's record in one field and not yet in another. Walker row `chunk mirror`
measured it on the notes demo's `content: e.rich()` and its copy `text: e.text()`: 0/200 seeds
apart read at one cut, 200/200 with the text one round behind.

Two parts.

**The mirror.** A row's fields are texts whose rows each insert one character after an origin,
folded order-independently (siblings by dot, descending: the order a fold reaches whatever order
rows arrive in, `docs/spec/fields/merge.yaml, Fold`). A writer types at a position of the content
it reads and lays the same change onto the text it reads (the demo's `written()`, `rebase`), both
rows under one dot.

- `mirror`: when every record reads both fields at one row frontier, the text's rows are the
  content's, under every schedule of records and frontiers, so the text renders the content's
  characters in the content's order.
- `torn`: one record reading the text a record behind the content, as per-field frontiers allow,
  renders them apart (`acb` against `abc`), every row of both fields present.

**The cut.** Records write some of a row's fields under one counter. A field's frontier names
only counters that wrote it, so "one state" is a row frontier `R` (each writer's records with a
counter below `R`, in every field they wrote), and per-field frontiers are one state only where
each field is complete through `R`.

- `whole`: a record in one field's view and not another field it wrote is no one state.
- `prefix_needed`: each field's own prefix, every record whole, is still no one state when a
  writer's later record is in and an earlier record of another field is not: completeness is
  through a writer's counter across the row's fields, never a field's frontier alone.
- `normalized_iff`: for frontiers naming only counters that wrote their field, the per-field
  frontiers are one state if and only if each field is complete through their join.
- `landed_one`: every field landed through one cursor of the log (the deployment's `(ts, seq)`,
  which one record's rows share in every field, `docs/spec/fields/log.yaml, Cursor`) is one state,
  whatever records wrote which fields, given only that each writer's records stand in counter
  order in the log. The device's landing, the deployment's settle and a tail are all such cuts.
- `split_torn`: two fields landed through two cursors are not, in general.

**Closed sets** (lane wsnapshotdesign2). A reader holds a set, not always a prefix: the
deployment's rendered set, a device's landed set with its own records on top.

- `closed_one`: a set closed per writer (each writer's records in it below its records out of it)
  is one state.
- `inter_closed`: two closed sets meet in one, so the rendered set read through a bound is one
  state (`rendered_cut`); `own_closed`: a writer's every record added keeps it closed
  (`pending_cut`, the device's own records on top).
- `cut_closed`, `landed_cut`: the cut is a commit timestamp and a place in it, the deployment's
  rows first, its writer counted by transaction; `Ordered` then holds for every writer given only
  that a device writer's later transaction holds later counters. Counted by the per-field
  counters `seq` spells, it does not (`hosted_counters`; the same rows by transaction,
  `hosted_cut`).
- `carried_prefix`: carried rows held as landed are `prefix_needed`'s state, so the device keeps
  its own record pending until the feed lands it.
-/

namespace Embedded.Snapshot

/-- A writer and its counter. -/
abbrev Dot := Nat × Nat

/-! ## The mirror -/

/-- A text's log row: its dot, the dot it stands after (`none`: the start), its character. -/
structure Row where
  dot : Dot
  origin : Option Dot
  ch : Nat
deriving DecidableEq, Repr

/-- Siblings fold highest dot first: counter, then writer. -/
def above (a b : Dot) : Bool := b.2 < a.2 || (a.2 == b.2 && b.1 < a.1)

def insert (r : Row) : List Row → List Row
  | [] => [r]
  | s :: rest => if above r.dot s.dot then r :: s :: rest else s :: insert r rest

def children (rows : List Row) (o : Option Dot) : List Row :=
  (rows.filter (·.origin == o)).foldr insert []

/-- The order a fold reaches: each row, then the rows standing after it. -/
def walk : Nat → List Row → Option Dot → List Row
  | 0, _, _ => []
  | fuel + 1, rows, o => (children rows o).flatMap fun r => r :: walk fuel rows (some r.dot)

def render (rows : List Row) : List Row := walk (rows.length + 1) rows none

def chars (rows : List Row) : List Nat := (render rows).map (·.ch)

/-- A field's view at a frontier: the rows whose counter its writer's entry reaches. -/
def view (rows : List Row) (frontier : Nat → Nat) : List Row :=
  rows.filter fun r => r.dot.2 ≤ frontier r.dot.1

/-- A writer typing `ch` at `at_` of the text it read, under `dot`. -/
structure Typed where
  dot : Dot
  at_ : Nat
  ch : Nat
deriving Repr

/-- The row a typed character becomes over a view: after the character at `at_ - 1`, the view's
length bounding it, as `rebase` lays a change onto a shorter text. -/
def place (seen : List Row) (t : Typed) : Row :=
  let shown := render seen
  { dot := t.dot
    origin := if t.at_ = 0 then none else (shown[min t.at_ shown.length - 1]?).map (·.dot)
    ch := t.ch }

/-- One record of the block: what it typed, and the frontier it read each field at. -/
structure Step where
  typed : Typed
  content : Nat → Nat
  text : Nat → Nat

/-- The block's two logs: `content` and `text`. -/
structure Block where
  content : List Row
  text : List Row

def Block.step (b : Block) (s : Step) : Block :=
  { content := b.content ++ [place (view b.content s.content) s.typed]
    text := b.text ++ [place (view b.text s.text) s.typed] }

def run (steps : List Step) : Block := steps.foldl Block.step ⟨[], []⟩

/-- A step read at one row frontier. -/
def Step.one (s : Step) : Prop := s.content = s.text

theorem step_same (b : Block) (s : Step) (h : b.content = b.text) (one : s.one) :
    (b.step s).content = (b.step s).text := by
  unfold Step.one at one
  simp only [Block.step, h, one]

theorem run_same (steps : List Step) (b : Block) (h : b.content = b.text)
    (one : ∀ s ∈ steps, s.one) :
    (steps.foldl Block.step b).content = (steps.foldl Block.step b).text := by
  induction steps generalizing b with
  | nil => simpa using h
  | cons s rest ih =>
    simp only [List.foldl_cons]
    exact ih _ (step_same b s h (one s (by simp))) (fun t ht => one t (by simp [ht]))

/-- Read at one row frontier, whatever records the schedule holds and whatever frontier each
reads at, the text's rows are the content's: the text renders the content's characters in the
content's order. -/
theorem mirror (steps : List Step) (one : ∀ s ∈ steps, s.one) :
    chars (run steps).text = chars (run steps).content := by
  unfold run
  rw [run_same steps ⟨[], []⟩ rfl one]

def all : Nat → Nat := fun _ => 100

/-- Writer 1 types `a`; writer 2 types `b` after it; writer 1, which has folded `b` into the
content and not yet into the text, types `c` at the end of the content it reads. -/
def skewed : List Step :=
  [ ⟨⟨(1, 1), 0, 97⟩, all, all⟩,
    ⟨⟨(2, 1), 1, 98⟩, all, all⟩,
    ⟨⟨(1, 2), 2, 99⟩, all, fun w => if w = 2 then 0 else 100⟩ ]

/-- Every row is in both fields, the same characters, in two orders. -/
theorem torn :
    chars (run skewed).content = [97, 98, 99] ∧ chars (run skewed).text = [97, 99, 98] := by
  decide

/-- The same schedule read at one frontier renders them alike. -/
theorem aligned :
    chars (run (skewed.map fun s => { s with text := s.content })).text = [97, 98, 99] ∧
      chars (run (skewed.map fun s => { s with text := s.content })).content = [97, 98, 99] := by
  decide

/-! ## The cut -/

inductive Field
  | a
  | b
deriving DecidableEq, Repr

/-- A record: its writer, its counter, and which of the row's fields it wrote. -/
structure Rec where
  writer : Nat
  counter : Nat
  a : Bool
  b : Bool
deriving DecidableEq, Repr

def Rec.wrote (r : Rec) : Field → Bool
  | .a => r.a
  | .b => r.b

/-- A per-field frontier names each writer's highest counter folded in that field: the field's
view holds a record that wrote it at or below its writer's entry. -/
abbrev seen (frontier : Nat → Nat) (r : Rec) : Prop := r.counter ≤ frontier r.writer

/-- The row's fields, each read at its own frontier, are one state: one row frontier `R` such that
each field holds exactly the records that wrote it at or below `R`. -/
def OneState (log : List Rec) (fa fb : Nat → Nat) : Prop :=
  ∃ R : Nat → Nat, ∀ r ∈ log,
    (r.a → (seen fa r ↔ seen R r)) ∧ (r.b → (seen fb r ↔ seen R r))

/-- A record in one field's view and out of another field it wrote: no one state. -/
theorem whole (log : List Rec) (fa fb : Nat → Nat) (r : Rec) (hr : r ∈ log)
    (ha : r.a) (hb : r.b) (inA : seen fa r) (outB : ¬ seen fb r) : ¬ OneState log fa fb := by
  rintro ⟨R, h⟩
  have := h r hr
  exact outB (this.2 hb |>.mpr (this.1 ha |>.mp inA))

/-- Writer 1's counter 1 wrote `b`, its counter 2 wrote `a`. Each field read its own prefix (`a`
through 2, `b` through nothing) and each record is whole, yet no row frontier holds counter 2
without counter 1: `a`'s frontier alone cannot say `b` is complete through it. -/
def gap : List Rec := [⟨1, 1, false, true⟩, ⟨1, 2, true, false⟩]

theorem prefix_needed : ¬ OneState gap (fun _ => 2) (fun _ => 0) := by
  rintro ⟨R, h⟩
  have h1 := (h ⟨1, 1, false, true⟩ (by simp [gap])).2 rfl
  have h2 := (h ⟨1, 2, true, false⟩ (by simp [gap])).1 rfl
  have r2 : 2 ≤ R 1 := h2.mp (Nat.le_refl 2)
  have : 1 ≤ 0 := h1.mpr (show 1 ≤ R 1 by omega)
  omega

/-- The same frontiers with counter 1 having written `a` too are one state, at `R = 2`: what
decides is the writer's records across the row, not either field's number. -/
theorem prefix_whole : OneState [⟨1, 1, true, true⟩, ⟨1, 2, true, false⟩] (fun _ => 2)
    (fun _ => 1) :=
  ⟨fun _ => 2, by decide⟩

/-- A frontier names, for each writer, a counter that wrote its field or 0: the form a device's
frontier takes (`docs/spec/fields/merge.yaml, Frontier`). -/
def Normal (log : List Rec) (f : Field) (frontier : Nat → Nat) : Prop :=
  ∀ w, frontier w = 0 ∨ ∃ r ∈ log, r.writer = w ∧ r.wrote f ∧ r.counter = frontier w

/-- A field complete through `R`: no record that wrote it lies past its frontier and at or below
`R`. -/
def Complete (log : List Rec) (f : Field) (frontier R : Nat → Nat) : Prop :=
  ∀ r ∈ log, r.wrote f → r.counter ≤ R r.writer → r.counter ≤ frontier r.writer

def join (fa fb : Nat → Nat) : Nat → Nat := fun w => max (fa w) (fb w)

/-- For normal frontiers, the row's fields are one state exactly when each is complete through
their join: the row frontier is each writer's highest counter in any field, and every field must
hold every record of that writer up to it. -/
theorem normalized_iff (log : List Rec) (fa fb : Nat → Nat) (na : Normal log .a fa)
    (nb : Normal log .b fb) :
    OneState log fa fb ↔ Complete log .a fa (join fa fb) ∧ Complete log .b fb (join fa fb) := by
  constructor
  · rintro ⟨R, h⟩
    -- Each frontier lies at or below `R`: the record it names is in its own view.
    have below_a : ∀ w, fa w ≤ R w := by
      intro w
      rcases na w with z | ⟨r, hr, hw, hf, hc⟩
      · omega
      · have hs : r.counter ≤ R r.writer :=
          ((h r hr).1 hf).mp (show r.counter ≤ fa r.writer by rw [hw, hc]; exact Nat.le_refl _)
        rw [hw, hc] at hs
        exact hs
    have below_b : ∀ w, fb w ≤ R w := by
      intro w
      rcases nb w with z | ⟨r, hr, hw, hf, hc⟩
      · omega
      · have hs : r.counter ≤ R r.writer :=
          ((h r hr).2 hf).mp (show r.counter ≤ fb r.writer by rw [hw, hc]; exact Nat.le_refl _)
        rw [hw, hc] at hs
        exact hs
    refine ⟨fun r hr hf hle => ?_, fun r hr hf hle => ?_⟩
    · have := below_a r.writer
      have := below_b r.writer
      simp only [join] at hle
      exact ((h r hr).1 hf).mpr (show r.counter ≤ R r.writer by omega)
    · have := below_a r.writer
      have := below_b r.writer
      simp only [join] at hle
      exact ((h r hr).2 hf).mpr (show r.counter ≤ R r.writer by omega)
  · rintro ⟨ca, cb⟩
    refine ⟨join fa fb, fun r hr => ⟨fun hf => ⟨fun s => ?_, fun s => ca r hr hf s⟩,
      fun hf => ⟨fun s => ?_, fun s => cb r hr hf s⟩⟩⟩
    · have : r.counter ≤ fa r.writer := s
      show r.counter ≤ max (fa r.writer) (fb r.writer)
      omega
    · have : r.counter ≤ fb r.writer := s
      show r.counter ≤ max (fa r.writer) (fb r.writer)
      omega

/-! ## Landing through one cursor -/

/-- What a field holds once landed through a cursor: the records among the log's first `k` that
wrote it. The log is in cursor order. -/
abbrev Landed (log : List Rec) (k : Nat) (f : Field) (r : Rec) : Prop := r ∈ log.take k ∧ r.wrote f

/-- Each writer's records stand in counter order across the cut: every record before it is below
every record of its writer after it (`docs/spec/fields/log.yaml, Cursor`). -/
def Ordered (log : List Rec) (k : Nat) : Prop :=
  ∀ p ∈ log.take k, ∀ q ∈ log.drop k, p.writer = q.writer → p.counter < q.counter

/-- The first counter of a writer past the cut, or one past every counter. -/
def next (rest : List Rec) (top : Nat) (w : Nat) : Nat :=
  rest.foldr (fun q m => if q.writer = w then min q.counter m else m) top

theorem next_le_of (rest : List Rec) (top : Nat) (q : Rec) (hq : q ∈ rest) :
    next rest top q.writer ≤ q.counter := by
  induction rest with
  | nil => simp at hq
  | cons x rest ih =>
    simp only [next, List.foldr_cons]
    rcases List.mem_cons.mp hq with rfl | h
    · simp only [ite_true]
      exact Nat.min_le_left _ _
    · have := ih h
      simp only [next] at this
      split
      · exact Nat.le_trans (Nat.min_le_right _ _) this
      · exact this

theorem lt_next (rest : List Rec) (top : Nat) (p : Rec) (htop : p.counter < top)
    (h : ∀ q ∈ rest, p.writer = q.writer → p.counter < q.counter) :
    p.counter < next rest top p.writer := by
  induction rest with
  | nil => simpa [next] using htop
  | cons x rest ih =>
    simp only [next, List.foldr_cons]
    have ih' := ih (fun q hq => h q (List.mem_cons_of_mem _ hq))
    simp only [next] at ih'
    split
    · rename_i hw
      have := h x (by simp) hw.symm
      omega
    · exact ih'

def top (log : List Rec) : Nat := log.foldr (fun r m => max r.counter m) 0 + 1

theorem lt_top (log : List Rec) (r : Rec) (hr : r ∈ log) : r.counter < top log := by
  induction log with
  | nil => simp at hr
  | cons x rest ih =>
    simp only [top, List.foldr_cons] at ih ⊢
    rcases List.mem_cons.mp hr with rfl | h
    · omega
    · have := ih h
      omega

/-- Landed through one cursor, the row's fields are one state, whichever fields each record wrote:
the row frontier is each writer's first counter past the cursor, less one. -/
theorem landed_one (log : List Rec) (k : Nat) (ordered : Ordered log k) :
    ∃ R : Nat → Nat, ∀ r ∈ log, ∀ f, r.wrote f →
      (Landed log k f r ↔ r.counter < R r.writer) := by
  refine ⟨next (log.drop k) (top log), fun r hr f hf => ⟨fun ⟨hin, _⟩ => ?_, fun hlt => ⟨?_, hf⟩⟩⟩
  · exact lt_next _ _ r (lt_top log r hr) (ordered r hin)
  · rw [← List.take_append_drop k log] at hr
    rcases List.mem_append.mp hr with h | h
    · exact h
    · have := next_le_of (log.drop k) (top log) r h
      omega

/-- Two fields landed through two cursors: the record between them is in one and not the other,
so no row frontier holds both (`whole`). -/
theorem split_torn :
    Landed [⟨1, 1, true, true⟩] 1 .a ⟨1, 1, true, true⟩ ∧
      ¬ Landed [⟨1, 1, true, true⟩] 0 .b ⟨1, 1, true, true⟩ := by
  decide

/-- The device's case: `a`'s tail read through the log, `b`'s cut short by its budget before
writer 1's counter 1, which wrote only `b`. Each field holds its own prefix, every record in it
whole, and no row frontier holds them: `prefix_needed`, reached by two cursors. -/
theorem split_prefix :
    ¬ ∃ R : Nat → Nat, ∀ r ∈ gap,
      (r.a → (Landed gap 2 .a r ↔ r.counter < R r.writer)) ∧
        (r.b → (Landed gap 0 .b r ↔ r.counter < R r.writer)) := by
  rintro ⟨R, h⟩
  have h1 := (h ⟨1, 1, false, true⟩ (by simp [gap])).2 rfl
  have h2 := (h ⟨1, 2, true, false⟩ (by simp [gap])).1 rfl
  have r2 : 2 < R 1 := h2.mp (by decide)
  have : Landed gap 0 .b ⟨1, 1, false, true⟩ := h1.mpr (show 1 < R 1 by omega)
  exact absurd this (by decide)

/-! ## Closed sets: what any reader holds

A reader's state is a set of records, not always a cursor prefix: the deployment's rendered set
(rows a settle folded and rows a rendering push flagged, `docs/spec/fields/log.yaml, Shown`), a
device's landed set with its own records on top. Any such set is one state when it is closed per
writer: each writer's records in it are below each of its records out of it. -/

section Closed

variable {α : Type}

/-- Each writer's records in `S` are below every record of its writer out of `S`. -/
def Closed (log : List α) (w c : α → Nat) (S : α → Bool) : Prop :=
  ∀ p ∈ log, ∀ q ∈ log, S p = true → S q = false → w p = w q → c p < c q

/-- The least counter of writer `x` among `rest`, or `top`. -/
def least (w c : α → Nat) (rest : List α) (top : Nat) (x : Nat) : Nat :=
  rest.foldr (fun q m => if w q = x then min (c q) m else m) top

theorem least_le (w c : α → Nat) (rest : List α) (top : Nat) (q : α) (hq : q ∈ rest) :
    least w c rest top (w q) ≤ c q := by
  induction rest with
  | nil => simp at hq
  | cons x rest ih =>
    simp only [least, List.foldr_cons]
    rcases List.mem_cons.mp hq with rfl | h
    · simp only [ite_true]
      exact Nat.min_le_left _ _
    · have := ih h
      simp only [least] at this
      split
      · exact Nat.le_trans (Nat.min_le_right _ _) this
      · exact this

theorem lt_least (w c : α → Nat) (rest : List α) (top : Nat) (p : α) (htop : c p < top)
    (h : ∀ q ∈ rest, w p = w q → c p < c q) : c p < least w c rest top (w p) := by
  induction rest with
  | nil => simpa [least] using htop
  | cons x rest ih =>
    simp only [least, List.foldr_cons]
    have ih' := ih (fun q hq => h q (List.mem_cons_of_mem _ hq))
    simp only [least] at ih'
    split
    · rename_i hw
      have := h x (by simp) hw.symm
      omega
    · exact ih'

def ceiling (c : α → Nat) (log : List α) : Nat := log.foldr (fun r m => max (c r) m) 0 + 1

theorem lt_ceiling (c : α → Nat) (log : List α) (r : α) (hr : r ∈ log) : c r < ceiling c log := by
  induction log with
  | nil => simp at hr
  | cons x rest ih =>
    simp only [ceiling, List.foldr_cons] at ih ⊢
    rcases List.mem_cons.mp hr with rfl | h
    · omega
    · have := ih h
      omega

/-- A closed set is one state: one row frontier `R` holds exactly its records, in every field
each wrote. -/
theorem closed_one (log : List α) (w c : α → Nat) (S : α → Bool) (h : Closed log w c S) :
    ∃ R : Nat → Nat, ∀ r ∈ log, (S r = true ↔ c r < R (w r)) := by
  refine ⟨least w c (log.filter fun r => !S r) (ceiling c log), fun r hr => ⟨fun hs => ?_, fun hlt => ?_⟩⟩
  · refine lt_least w c _ _ r (lt_ceiling c log r hr) (fun q hq hw => ?_)
    have hq' := List.mem_filter.mp hq
    exact h r hr q hq'.1 hs (by simpa using hq'.2) hw
  · cases hs : S r
    · have : r ∈ log.filter fun r => !S r := List.mem_filter.mpr ⟨hr, by simp [hs]⟩
      have := least_le w c _ (ceiling c log) r this
      omega
    · rfl

/-- Two closed sets meet in a closed set: the deployment's rendered set read through a bound. -/
theorem inter_closed (log : List α) (w c : α → Nat) (S T : α → Bool) (hs : Closed log w c S)
    (ht : Closed log w c T) : Closed log w c (fun r => S r && T r) := by
  intro p hp q hq hin hout hw
  simp only [Bool.and_eq_true] at hin
  cases h : S q
  · exact hs p hp q hq hin.1 h hw
  · have : T q = false := by simpa [h] using hout
    exact ht p hp q hq hin.2 this hw

/-- A closed set with every record of one writer added stays closed: a device's landed set with
its own records on top, each whole (`docs/spec/fields/merge.yaml, Pending`). -/
theorem own_closed (log : List α) (w c : α → Nat) (S : α → Bool) (own : Nat)
    (h : Closed log w c S) : Closed log w c (fun r => S r || decide (w r = own)) := by
  intro p hp q hq hin hout hw
  simp only [Bool.or_eq_false_iff, decide_eq_false_iff_not] at hout
  have hp' : S p = true := by
    cases hsp : S p
    · simp only [hsp, Bool.false_or, decide_eq_true_eq] at hin
      exact absurd (hw ▸ hin) hout.2
    · rfl
  exact h p hp q hq hp' hout.1 hw

end Closed

/-! ## The cut over transactions

`seq` is no shared key: a hosted row, an adoption and a seed log under the deployment's writer at
`MIN_SAFE_INTEGER` plus a counter it keeps per field, and a chunk row counts per field per call
from 0. What every table shares is the commit timestamp. Within one, the deployment's rows of a
row are one unit, before every device record of the transaction, and a device record's rows share
its counter. So the cut is a commit timestamp and a place within it, `(T, K)`: `K = 0` takes the
transaction's deployment rows, `K = n + 1` its device records through counter `n`. Normalized so,
the deployment's writer is one writer whose counter on the row is its transaction, and `Ordered`
holds for it with no hypothesis; a device writer's needs only that its later transaction holds
later counters (`docs/spec/sync/push.yaml, Serial`). -/

/-- Rows of one record of a row in one transaction: the deployment's (`none`) or a device writer's
record by counter. -/
structure Line where
  ts : Nat
  device : Option Nat
  counter : Nat
  a : Bool
  b : Bool
deriving DecidableEq, Repr

/-- The place within the transaction: the deployment's rows first. -/
def Line.place (l : Line) : Nat :=
  match l.device with
  | none => 0
  | some _ => l.counter + 1

/-- The writer on the row: the deployment's is 0. -/
def Line.writer (l : Line) : Nat :=
  match l.device with
  | none => 0
  | some w => w + 1

/-- The writer's counter on the row: the deployment's transaction, a device record's own. -/
def Line.at (l : Line) : Nat :=
  match l.device with
  | none => l.ts
  | some _ => l.counter

/-- At or below the cut `(T, K)`. -/
def Line.within (T K : Nat) (l : Line) : Bool := decide (l.ts < T ∨ (l.ts = T ∧ l.place ≤ K))

/-- A device writer's later transaction holds later counters. -/
def Serial (log : List Line) : Prop :=
  ∀ p ∈ log, ∀ q ∈ log, ∀ w, p.device = some w → q.device = some w → p.ts < q.ts →
    p.counter < q.counter

theorem cut_closed (log : List Line) (T K : Nat) (serial : Serial log) :
    Closed log Line.writer Line.at (Line.within T K) := by
  intro p hp q hq hin hout hw
  simp only [Line.within, decide_eq_true_eq, decide_eq_false_iff_not, not_or, not_and] at hin hout
  rcases p with ⟨pt, _ | pw, pc, pa, pb⟩ <;> rcases q with ⟨qt, _ | qw, qc, qa, qb⟩ <;>
    simp only [Line.writer, Line.at, Line.place] at hin hout hw ⊢
  · omega
  · omega
  · omega
  · have hw' : pw = qw := by omega
    subst hw'
    by_cases ht : pt < qt
    · exact serial _ hp _ hq pw rfl rfl ht
    · omega

/-- Landed through a cut `(T, K)`, a row's fields are one state, deployment rows and chunk rows
included. -/
theorem landed_cut (log : List Line) (T K : Nat) (serial : Serial log) :
    ∃ R : Nat → Nat, ∀ l ∈ log, (l.within T K = true ↔ l.at < R l.writer) :=
  closed_one log _ _ _ (cut_closed log T K serial)

/-- Read through a bound, a closed rendered set stays one state: the device's tails of a row, all
answered through one bound on one snapshot. -/
theorem rendered_cut (log : List Line) (T K : Nat) (serial : Serial log) (shown : Line → Bool)
    (closed : Closed log Line.writer Line.at shown) :
    ∃ R : Nat → Nat, ∀ l ∈ log, (shown l && l.within T K) = true ↔ l.at < R l.writer :=
  closed_one log _ _ _ (inter_closed log _ _ _ _ closed (cut_closed log T K serial))

/-- The deployment's writer counted by its per-field counters, as `seq` spells it: one transaction
logs `a`'s counter 1, the next `a`'s 2 and `b`'s 1. The cut after the first holds `a`'s 1 and not
`b`'s 1, the same counter of one writer, so no row frontier names it. -/
def hosted : List Rec := [⟨0, 1, true, false⟩, ⟨0, 2, true, false⟩, ⟨0, 1, false, true⟩]

theorem hosted_counters :
    ¬ ∃ R : Nat → Nat, ∀ r ∈ hosted, ∀ f, r.wrote f → (Landed hosted 1 f r ↔ r.counter < R r.writer) := by
  rintro ⟨R, h⟩
  have h1 := h ⟨0, 1, true, false⟩ (by simp [hosted]) .a rfl
  have h3 := h ⟨0, 1, false, true⟩ (by simp [hosted]) .b rfl
  have : 1 < R 0 := h1.mp (by decide)
  exact absurd (h3.mpr this) (by decide)

/-- The same rows counted by transaction are one state at that cut. -/
theorem hosted_cut :
    ∃ R : Nat → Nat, ∀ l ∈ [(⟨1, none, 1, true, false⟩ : Line), ⟨2, none, 2, true, false⟩,
      ⟨2, none, 1, false, true⟩], (l.within 1 0 = true ↔ l.at < R l.writer) :=
  landed_cut _ 1 0 (by
    intro p hp _ _ w h1
    simp only [List.mem_cons, List.not_mem_nil, or_false] at hp
    rcases hp with rfl | rfl | rfl <;> simp at h1)

/-! ## Carried rows

An answer carries the rows its row's committed frontier names in one field
(`docs/spec/fields/merge.yaml, Carried`). Held as landed, they are `prefix_needed`'s state: writer
1's counter 2 carried in `a` because the device's committed row there names it, writer 1's counter
1, which wrote `b` alone, not landed. Closing the carried set by record (every field the record
wrote) does not repair it: the gap is an earlier record in another field, and closing by the
writer's prefix across the row's fields would carry unbounded history. So the device keeps its own
record pending, as authored, until the feed lands it (`own_closed`): the landed cut stays closed
and its own records stand on top whole; the committed version and every row it names arrive
through the feed, in the row's cut. -/

theorem carried_prefix : ¬ OneState gap (fun _ => 2) (fun _ => 0) := prefix_needed

/-- The device's state under that choice: its landed cut, closed, with its own records on top. -/
theorem pending_cut (log : List Line) (T K own : Nat) (serial : Serial log) :
    ∃ R : Nat → Nat, ∀ l ∈ log,
      (l.within T K || decide (l.writer = own)) = true ↔ l.at < R l.writer :=
  closed_one log _ _ _ (own_closed log _ _ _ own (cut_closed log T K serial))

end Embedded.Snapshot
