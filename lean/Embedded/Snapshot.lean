/-!
# Snapshot: a row's collaborative fields read at one state

Lanes wsnapshotdesign to wsnaprev4 (`arch/snapshot-row.md`, revision 4), a design model: no port is held to it yet.

Owner ruling 2026-12-04: a function reads all of a row's collaborative fields at one consistent
state, as Convex reads a document at one snapshot (`docs/spec/principles.yaml, Convex`). Today a
field is folded, settled, tailed and carried on its own (`docs/spec/fields/merge.yaml, Frontier`;
`docs/spec/fields/feeds.yaml, Tail`; `docs/spec/fields/log.yaml, Carried`, `Reads`), so a run can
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
- `cut_closed`, `landed_cut`: the cut is a commit timestamp and a place in it (`at + 1` of the
  record whose run logged the line, 0 for the deployment's lines of no record); every writer,
  the deployment's counted by that key, holds rising counters in key order (`Serial`). Counted by
  the per-field counters `seq` spells, it does not (`hosted_counters`; the same rows by key,
  `hosted_cut`); a hosted chunk row a push's hold writes sits at its record's place (`hold_keyed`).
- `carried_prefix`: carried rows held as landed are `prefix_needed`'s state, so the device keeps
  its own record pending until the feed lands it.

**What keeps it so** (lanes wsnapshotdesign3, wsnaprev4).

- `rendered_closed`, `shown_closed`, `rendered_one`: the deployment's rendered set, moved only by
  settles showing a cut and rendering pushes showing their snapshot and their transaction's lines
  (their records' and the deployment's), stays closed, given `Serial`, `Alone` (no record of the
  push's writer commits inside its span) and `Quiet` (no deployment line of the row does: OCC on
  the row).
- `wait_ends`: (a)'s wait for a hold whose backlog does not fit a fresh call ends within `b - fit`
  resends under any load, the backlog fitting or a resend that did not shrink it refusing the
  record; `wait_starves`: without that rule it need not end. `pinned_ends`: a row's pull rounds
  toward a pinned bound end within the backlog's rows.
- `count_applies`, `sum_fits`: a count's difference is never refused by a settle for another
  record's sake, once its sum is held wider than 64 bits (`int64_joint`: today's is not, nor is
  `i128`, `i128_short`), so a count defers beside another effect (N1).
- `turned_prefix`, `turned_ends`, `landed_places`: an author's frames place on a row in turn order,
  every wait ending; `chained_iff`: checking the immediately preceding frame is checking them all;
  `placed_closed`: a record placed after its writer's earlier records keeps the row closed with no
  frontier for a field it did not write, so a plain-only frame places on arrival
  (`plain_at_once`); `alone_torn`: placed each on its own wait, they do not.

**Removal under a waiting round** (lane wrowremove). A record leaving the folds of a waiting row
renders at once in every field it wrote, at the rendered frontier lowered below it
(`removal_whole`, `removal_closed`, `meet_readmits_nothing`); skipping the unrendered field
tears it (`skip_torn`), waiting for the round leaves the documents ahead of a write's lens
(`wait_lens`), and a kept frontier reads a record filed again as shown (`kept_readmits`).

**Removal cascades and chained refusals** (lane wrowcascade). A record leaves every field it
wrote when any of its rows loses its base (`cascade_whole`, `cascade_closed`; one field at a time
tears, `per_field_torn`), and the session's close, taking every other member's record, is such a
set (`close_upward`). A refused last row's writer falls past every refused row
(`fall_unrefused`; its row before alone can be refused, `chained_names`).

**A window of pages** (lane wwindow). A field's pages from the first carrying an own record's
answer wait unfiled until the row renders, so the fold holds the version of that record the
document shows (`window_agrees`, `window_renders`); filed as they come, a page of `more` leaves the
document behind a write's lens (`paged_torn`).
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
its own records on top, each whole (`docs/spec/fields/merge.yaml, Unsettled`). -/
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
from 0. What every table shares is the commit timestamp. Within one, each line of the row has a
place: 0 for the deployment's lines of no record (a hosted run, an adoption, a seed), `at + 1` for
a pushed record's (`server/plan.ts:223`), and `at + 1` of the record whose hold wrote it for a
hosted chunk row a push's hold makes (`server/replays.ts:639`, `server/mutation.ts:218`). So the
cut is a commit timestamp and a place within it, `(T, K)`. The deployment's writer is one writer
counted by its key `(ts, place)`; a device writer's later key holds a later counter
(`docs/spec/sync/push.yaml, Serial`: one call at a time, its records in counter order). Both are
`Serial` below, one hypothesis. -/

/-- Rows of one record of a row in one transaction: the deployment's (`none`) or a device writer's
record, at a place of the transaction. -/
structure Line where
  ts : Nat
  device : Option Nat
  place : Nat
  counter : Nat
  a : Bool
  b : Bool
deriving DecidableEq, Repr

/-- The writer on the row: the deployment's is 0. -/
def Line.writer (l : Line) : Nat :=
  match l.device with
  | none => 0
  | some w => w + 1

/-- The writer's counter on the row: a device record's own, the deployment's line's rank by key. -/
def Line.at (l : Line) : Nat := l.counter

theorem Line.device_of_writer (p q : Line) (h : p.writer = q.writer) : p.device = q.device := by
  rcases p with ⟨_, _ | pw, _, _, _, _⟩ <;> rcases q with ⟨_, _ | qw, _, _, _, _⟩ <;>
    simp only [Line.writer] at h
  · rfl
  · omega
  · omega
  · simp only [Option.some.injEq]; omega

/-- `p`'s key `(ts, place)` is below `q`'s. -/
def Line.Before (p q : Line) : Prop := p.ts < q.ts ∨ (p.ts = q.ts ∧ p.place < q.place)

instance (p q : Line) : Decidable (p.Before q) := by unfold Line.Before; infer_instance

/-- At or below the cut `(T, K)`. -/
def Line.within (T K : Nat) (l : Line) : Bool := decide (l.ts < T ∨ (l.ts = T ∧ l.place ≤ K))

/-- A writer's lines in key order hold rising counters: the deployment's by the definition of its
counter, a device's by `docs/spec/sync/push.yaml, Serial`. -/
def Serial (log : List Line) : Prop :=
  ∀ p ∈ log, ∀ q ∈ log, p.writer = q.writer → p.Before q → p.counter < q.counter

theorem cut_closed (log : List Line) (T K : Nat) (serial : Serial log) :
    Closed log Line.writer Line.at (Line.within T K) := by
  intro p hp q hq hin hout hw
  simp only [Line.within, decide_eq_true_eq, decide_eq_false_iff_not] at hin hout
  exact serial p hp q hq hw (by unfold Line.Before; omega)

/-- Landed through a cut `(T, K)`, a row's fields are one state, deployment rows and chunk rows
included. -/
theorem landed_cut (log : List Line) (T K : Nat) (serial : Serial log) :
    ∃ R : Nat → Nat, ∀ l ∈ log, (l.within T K = true ↔ l.at < R l.writer) :=
  closed_one log _ _ _ (cut_closed log T K serial)

/-- Read through a bound, a closed rendered set stays one state. -/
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

/-- The same rows counted by key are one state at that cut. -/
def byKey : List Line :=
  [⟨1, none, 0, 1, true, false⟩, ⟨2, none, 0, 2, true, false⟩, ⟨2, none, 0, 2, false, true⟩]

theorem hosted_cut :
    ∃ R : Nat → Nat, ∀ l ∈ byKey, (l.within 1 0 = true ↔ l.at < R l.writer) :=
  landed_cut _ 1 0 (by unfold Serial; decide)

/-- A push at `ts` 5 of device writer 0's records 1 (`at` 0) and 2 (`at` 1), record 2's hold
writing a hosted chunk row at its place `at + 1 = 2`, after record 1 and beside record 2. -/
def held : List Line :=
  [⟨5, some 0, 1, 1, false, true⟩, ⟨5, none, 2, 7, false, true⟩, ⟨5, some 0, 2, 2, true, true⟩]

/-- Keyed so, record 1's row comes before the hosted row record 2's hold wrote (`seq` the field's
hosted counter put it first in the transaction instead), and the cut through record 1 is one
state: it holds record 1 and neither the hosted row nor record 2. -/
theorem hold_keyed :
    (⟨5, some 0, 1, 1, false, true⟩ : Line).Before ⟨5, none, 2, 7, false, true⟩ ∧
      held.map (Line.within 5 1) = [true, false, false] ∧
      ∃ R : Nat → Nat, ∀ l ∈ held, (l.within 5 1 = true ↔ l.at < R l.writer) :=
  ⟨by decide, by decide, landed_cut _ 5 1 (by unfold Serial; decide)⟩

/-! ## Carried rows

An answer that carried the rows its row's committed frontier names in one field would leave them
held as landed in that field alone: `prefix_needed`'s state, writer
1's counter 2 carried in `a` because the device's committed row there names it, writer 1's counter
1, which wrote `b` alone, not landed. Closing the carried set by record (every field the record
wrote) does not repair it: the gap is an earlier record in another field, and closing by the
writer's prefix across the row's fields would carry unbounded history. So the device keeps its own
record pending, as authored, until the feed lands it (`own_closed`): the landed cut stays closed
and its own records stand on top whole; the committed version and every row it names arrive
through the feed, in the row's cut (`docs/spec/fields/merge.yaml, Answered`). -/

theorem carried_prefix : ¬ OneState gap (fun _ => 2) (fun _ => 0) := prefix_needed

/-- The device's state under that choice: its landed cut, closed, with its own records on top. -/
theorem pending_cut (log : List Line) (T K own : Nat) (serial : Serial log) :
    ∃ R : Nat → Nat, ∀ l ∈ log,
      (l.within T K || decide (l.writer = own)) = true ↔ l.at < R l.writer :=
  closed_one log _ _ _ (own_closed log _ _ _ own (cut_closed log T K serial))

/-! ## The rendered set stays closed

A rendering push reads the row in its transaction, so Convex serializes it with every other
write of the row; it renders every row at or below its snapshot `T` (`docs/spec/fields/log.yaml,
Hold`), and its own lines at its commit timestamp `C`: its records' and the deployment's lines
its holds and adoptions wrote. A settle shows a cut (`cut_closed`). A deferred push logs rows and
shows none. Each move adds a closed set, and closed sets join closed. -/

theorem union_closed {α : Type} (log : List α) (w c : α → Nat) (S T : α → Bool)
    (hs : Closed log w c S) (ht : Closed log w c T) : Closed log w c (fun r => S r || T r) := by
  intro p hp q hq hin hout hw
  simp only [Bool.or_eq_true, Bool.or_eq_false_iff] at hin hout
  rcases hin with h | h
  · exact hs p hp q hq h hout.1 hw
  · exact ht p hp q hq h hout.2 hw

/-- At or below a snapshot: what a push's transaction reads. -/
def Line.upTo (T : Nat) (l : Line) : Bool := decide (l.ts ≤ T)

theorem upTo_closed (log : List Line) (T : Nat) (serial : Serial log) :
    Closed log Line.writer Line.at (Line.upTo T) := by
  intro p hp q hq hin hout hw
  simp only [Line.upTo, decide_eq_true_eq, decide_eq_false_iff_not] at hin hout
  exact serial p hp q hq hw (by unfold Line.Before; omega)

/-- No record of writer `w` commits strictly between a push's snapshot `T` and its commit `C`: the
device sends its next call once this one is answered (`docs/spec/sync/push.yaml, Serial`), and a
resend of one call after a lost answer reads and writes the writer's receipt document as the first
does (`docs/spec/mutations/admission.yaml, Resend`), so the later of the two commits retries. -/
def Alone (log : List Line) (T C w : Nat) : Prop :=
  ∀ l ∈ log, l.device = some w → T < l.ts → C ≤ l.ts

/-- No deployment line of the row commits strictly between `T` and `C`: every such line's
transaction writes the row the push reads in its own, so Convex's OCC retries the later. -/
def Quiet (log : List Line) (T C : Nat) : Prop :=
  ∀ l ∈ log, l.device = none → T < l.ts → C ≤ l.ts

/-- What a rendering push at snapshot `T`, committing at `C` as device writer `w`, shows: every
line at or below `T`, and its transaction's lines, its records' and the deployment's. -/
def Line.rendered (T C w : Nat) (l : Line) : Bool :=
  l.upTo T || (decide (l.ts = C) && (decide (l.device = some w) || decide (l.device = none)))

theorem rendered_closed (log : List Line) (T C w : Nat) (serial : Serial log)
    (alone : Alone log T C w) (quiet : Quiet log T C) :
    Closed log Line.writer Line.at (Line.rendered T C w) := by
  intro p hp q hq hin hout hw
  have hdev := Line.device_of_writer p q hw
  simp only [Line.rendered, Line.upTo, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq,
    Bool.or_eq_false_iff, Bool.and_eq_false_iff, decide_eq_false_iff_not] at hin hout
  have hqT : T < q.ts := by omega
  rcases hin with h | ⟨hc, hd⟩
  · exact serial p hp q hq hw (by unfold Line.Before; omega)
  · have hqC : q.ts ≠ C := by
      rcases hout.2 with h | h
      · exact h
      · rcases hd with hd | hd <;> rw [hdev] at hd <;> simp_all
    have hCq : C ≤ q.ts := by
      rcases hd with hd | hd
      · exact alone q hq (hdev ▸ hd) hqT
      · exact quiet q hq (hdev ▸ hd) hqT
    exact serial p hp q hq hw (by unfold Line.Before; omega)

/-- What moves a row's rendered set (`docs/spec/fields/log.yaml, Shown`). -/
inductive Move
  | settle (T K : Nat)
  | render (T C w : Nat)

def Move.shows : Move → Line → Bool
  | .settle T K => Line.within T K
  | .render T C w => Line.rendered T C w

def Move.Valid (log : List Line) : Move → Prop
  | .settle _ _ => True
  | .render T C w => Alone log T C w ∧ Quiet log T C

theorem shown_closed (log : List Line) (serial : Serial log) (moves : List Move)
    (valid : ∀ m ∈ moves, m.Valid log) :
    Closed log Line.writer Line.at (fun l => moves.any (·.shows l)) := by
  induction moves with
  | nil => intro p _ q _ hin; simp at hin
  | cons m rest ih =>
    have hm : Closed log Line.writer Line.at m.shows := by
      cases m with
      | settle T K => exact cut_closed log T K serial
      | render T C w =>
        have hv := valid (.render T C w) (by simp)
        exact rendered_closed log T C w serial hv.1 hv.2
    have hrest := ih fun m' h => valid m' (by simp [h])
    have heq : (fun l => (m :: rest).any (·.shows l)) =
        (fun l => m.shows l || rest.any (·.shows l)) := by
      funext l
      simp [List.any_cons]
    rw [heq]
    exact union_closed log _ _ _ _ hm hrest

/-- The rendered set at rest is one state, whatever settles and renders moved it. -/
theorem rendered_one (log : List Line) (serial : Serial log) (moves : List Move)
    (valid : ∀ m ∈ moves, m.Valid log) :
    ∃ R : Nat → Nat, ∀ l ∈ log, moves.any (·.shows l) = true ↔ l.at < R l.writer :=
  closed_one log _ _ _ (shown_closed log serial moves valid)

/-- And a `tails` answer, that set read through one bound, is one state. -/
theorem answered_one (log : List Line) (serial : Serial log) (moves : List Move)
    (valid : ∀ m ∈ moves, m.Valid log) (T K : Nat) :
    ∃ R : Nat → Nat, ∀ l ∈ log,
      (moves.any (·.shows l) && l.within T K) = true ↔ l.at < R l.writer :=
  rendered_cut log T K serial _ (shown_closed log serial moves valid)

/-! ## Waits that end

(a)'s wait: a rendering record whose hold's backlog `b` does not fit a fresh call is answered
`held`; its device resends once the row's fold has passed the backlog's bound, which its `owed`
watch answers from the row's folded-through key; the next backlog is what the log gained
meanwhile. Nothing bounds that gain (Lag states no rate, and the settle shows every deferred row
first in, first out however fast the log grows), so the wait ends by a counted fact instead: a
resend whose backlog did not shrink since the attempt before is refused `limitExceeded` and kept
as a `rejected` revision. The rounds then end within `b - fit + 1` attempts whatever the load.

M2's: a row's fields render together once every field has reached the row's pinned bound. The
bound stays fixed for the round, so the backlog only shrinks, by at least the one row each pull
files. -/

/-- `f` applied `k` times. -/
def iter (f : Nat → Nat) : Nat → Nat → Nat
  | 0, b => b
  | k + 1, b => iter f k (f b)

theorem drains (fit : Nat) (next : Nat → Nat) (gains : ∀ b, fit < b → next b < b) (b : Nat) :
    ∃ k, k ≤ b - fit ∧ iter next k b ≤ fit := by
  suffices h : ∀ n b, b ≤ n → ∃ k, k ≤ b - fit ∧ iter next k b ≤ fit from h b b (Nat.le_refl b)
  intro n
  induction n with
  | zero => intro b hb; exact ⟨0, by omega, by show b ≤ fit; omega⟩
  | succ n ih =>
    intro b hb
    by_cases h : b ≤ fit
    · exact ⟨0, by omega, h⟩
    · have hlt := gains b (by omega)
      obtain ⟨k, hk, hf⟩ := ih (next b) (by omega)
      exact ⟨k + 1, by omega, hf⟩

/-- (a)'s wait, under any load: within `b - fit` resends either the backlog fits, or a resend
finds a backlog no smaller than the one before and refuses the record. No rate is assumed. -/
theorem wait_ends (fit : Nat) (gained : Nat → Nat) (b : Nat) :
    ∃ k, k ≤ b - fit ∧
      (iter gained k b ≤ fit ∨ iter gained k b ≤ gained (iter gained k b)) := by
  suffices h : ∀ n b, b ≤ n → ∃ k, k ≤ b - fit ∧
      (iter gained k b ≤ fit ∨ iter gained k b ≤ gained (iter gained k b)) from
    h b b (Nat.le_refl b)
  intro n
  induction n with
  | zero => intro b hb; exact ⟨0, by omega, Or.inl (by show b ≤ fit; omega)⟩
  | succ n ih =>
    intro b hb
    by_cases h : b ≤ fit
    · exact ⟨0, by omega, Or.inl h⟩
    · by_cases hg : b ≤ gained b
      · exact ⟨0, by omega, Or.inr hg⟩
      · obtain ⟨k, hk, hf⟩ := ih (gained b) (by omega)
        exact ⟨k + 1, by omega, hf⟩

/-- A log gaining what its settle folds never lets the hold fit: the rule refuses the record at
its first resend instead of holding every later record of its device behind it. -/
theorem wait_starves :
    (¬ ∃ k, k < 11 ∧ iter (fun b : Nat => b) k 10 ≤ 3) ∧ iter (fun b : Nat => b) 0 10 ≤ 10 := by
  decide

/-- M2: a round's bound is pinned, so its backlog `b` only shrinks; each pull files at least the
first row it reads (`log.ts`, the first document exempt), so the row renders within `b` pulls. -/
theorem pinned_ends (room : Nat) (filed : 1 ≤ room) (b : Nat) :
    ∃ k, k ≤ b ∧ iter (fun r => r - room) k b = 0 := by
  obtain ⟨k, hk, hf⟩ := drains 0 (fun r => r - room) (fun r hr => by omega) b
  exact ⟨k, by omega, by omega⟩

/-! ## N1: a count's difference defers beside another effect

A settle folds a row's slice in log order and narrows a failing one to the row that crossed: in
order, a row is flipped where it cannot place or would carry the document past its limit, and
otherwise applies (`docs/spec/fields/log.yaml, Settled`). A count's difference places in every
state (no origin, `docs/spec/fields/conflicts.yaml, Exact`), nests no deeper (`Judged`) and, its sum
held at a fixed width, grows the document by nothing, so no other record's row makes a settle
refuse it. -/

structure Folded where
  grows : Nat
  count : Bool
deriving DecidableEq, Repr

def settle (limit : Nat) (places : List Folded → Folded → Bool) :
    Nat → List Folded → List Folded → List Bool
  | _, _, [] => []
  | size, applied, r :: rest =>
    if (places applied r && decide (size + r.grows ≤ limit)) = true then
      true :: settle limit places (size + r.grows) (applied ++ [r]) rest
    else false :: settle limit places size applied rest

theorem count_applies (limit : Nat) (places : List Folded → Folded → Bool)
    (counts_place : ∀ s r, r.count = true → places s r = true) :
    ∀ (rows applied : List Folded) (size : Nat), size ≤ limit →
      ∀ p ∈ rows.zip (settle limit places size applied rows),
        p.1.count = true → p.1.grows = 0 → p.2 = true := by
  intro rows
  induction rows with
  | nil => intro applied size _ p hp; simp [settle] at hp
  | cons r rest ih =>
    intro applied size hsize p hp hc hg
    by_cases hok : (places applied r && decide (size + r.grows ≤ limit)) = true
    · simp only [settle, hok, ↓reduceIte, List.zip_cons_cons, List.mem_cons] at hp
      rcases hp with rfl | hp
      · rfl
      · have : size + r.grows ≤ limit := by
          simp only [Bool.and_eq_true, decide_eq_true_eq] at hok
          exact hok.2
        exact ih _ _ this p hp hc hg
    · simp only [settle, hok, Bool.false_eq_true, ↓reduceIte, List.zip_cons_cons, List.mem_cons] at hp
      rcases hp with rfl | hp
      · exfalso
        apply hok
        simp only [Bool.and_eq_true, decide_eq_true_eq]
        exact ⟨counts_place _ _ hc, by simp only at hg; omega⟩
      · exact ih _ _ hsize p hp hc hg

/-- Today a held count's sum is a checked 64-bit integer (`checked_add` in
`crates/sequence/src/chunk/fold/keyed.rs`): other writers' differences can bring it within one of
the edge, and a difference within `Exact` then overflows, a refusal another record decides. -/
theorem int64_joint :
    (2 ^ 63 - 1 : Int) < 2 ^ 63 ∧ (1 : Int) < 2 ^ 53 ∧ ¬ ((2 ^ 63 - 1 : Int) + 1 < 2 ^ 63) := by
  decide

theorem sum_within (ds : List Int) (b : Nat) (h : ∀ d ∈ ds, d.natAbs ≤ b) :
    ds.sum.natAbs ≤ ds.length * b := by
  induction ds with
  | nil => simp
  | cons d rest ih =>
    simp only [List.sum_cons, List.length_cons]
    have hd := h d (by simp)
    have hr := ih fun x hx => h x (by simp [hx])
    have := Int.natAbs_add_le d rest.sum
    rw [Nat.succ_mul]
    omega

/-- Held as a 192-bit integer, a count's sum never overflows: a field has fewer than 2^32 writers
(a dictionary index), each fewer than 2^53 records (`runtime/limits/fields.yaml, Counter`) of at
most 256 commands (`fields/kinds.yaml, Commands`), so fewer than 2^93 differences, each within
2^53 (`Exact`). -/
theorem sum_fits (ds : List Int) (few : ds.length < 2 ^ 93) (each : ∀ d ∈ ds, d.natAbs ≤ 2 ^ 53) :
    ds.sum.natAbs < 2 ^ 191 := by
  have h1 := sum_within ds _ each
  have h2 : ds.length * 2 ^ 53 ≤ 2 ^ 93 * 2 ^ 53 := Nat.mul_le_mul_right _ (Nat.le_of_lt few)
  have h3 : (2 : Nat) ^ 93 * 2 ^ 53 < 2 ^ 191 := by decide
  omega


/-- `i128`, the field-log fold's `Count.total` (`crates/sequence/src/fold/keyed.rs`), with an
unchecked `+=`, does not hold that bound either: 2^93 differences of 2^53 pass 2^127. -/
theorem i128_short : (2 : Nat) ^ 127 < 2 ^ 93 * 2 ^ 53 := by decide

/-! ## M4: an author's frames place on a row in turn order

An author's frames reach a member over one link at a time, in turn order (`docs/spec/sync/peers.yaml,
Link`), but each waits for the rows its frontiers name (`Placed`) and those waits end at different
times. Frame `j` of an author on a row (in turn order) ends its own wait at `e j`: the arrival of
the last row it lacks, by a frame or the feed, or the deployment's landing of the row past it,
which by `Serial` lands every earlier one. The rule: a frame places on the row once its own wait
has ended and every earlier frame of its author on the row has placed. -/

def turned (e : Nat → Nat) (t i : Nat) : Prop := ∀ j, j ≤ i → e j ≤ t

/-- Placed frames are a prefix of the author's turns: closed per writer. -/
theorem turned_prefix (e : Nat → Nat) (t i j : Nat) (h : turned e t i) (hj : j ≤ i) :
    turned e t j := fun k hk => h k (by omega)

/-- A placed frame stays placed. -/
theorem turned_stays (e : Nat → Nat) (t t' i : Nat) (h : turned e t i) (ht : t ≤ t') :
    turned e t' i := fun k hk => Nat.le_trans (h k hk) ht

/-- Every frame places, once the waits of it and the frames before it have ended. -/
theorem turned_ends (e : Nat → Nat) (i : Nat) : ∃ t, turned e t i := by
  induction i with
  | zero => exact ⟨e 0, fun j hj => by rw [show j = 0 by omega]; exact Nat.le_refl _⟩
  | succ i ih =>
    obtain ⟨t, ht⟩ := ih
    refine ⟨max t (e (i + 1)), fun j hj => ?_⟩
    by_cases h : j ≤ i
    · exact Nat.le_trans (ht j h) (Nat.le_max_left _ _)
    · rw [show j = i + 1 by omega]
      exact Nat.le_max_right _ _

/-- The deployment's landing of the row past frame `i`, at `l i`, lands every earlier frame
(`Serial`), so it places frame `i` and all before it, whatever their own waits. -/
theorem landed_places (e l : Nat → Nat) (t i : Nat) (serial : ∀ j, j ≤ i → l j ≤ l i)
    (landed : l i ≤ t) : turned (fun j => min (e j) (l j)) t i := fun j hj =>
  Nat.le_trans (Nat.min_le_right _ _) (Nat.le_trans (serial j hj) landed)

/-- Placed each on its own wait, frame 1 shows before frame 0: no prefix. -/
theorem alone_torn :
    let e := fun j : Nat => if j = 0 then 5 else 1
    e 1 ≤ 1 ∧ ¬ e 0 ≤ 1 := by decide

/-- The rule as the member checks it: frame `i` places once its own wait has ended and the
author's immediately preceding frame on the row has placed, one lookup of a map from (author,
row) to its last frame. -/
def chained (e : Nat → Nat) (t : Nat) : Nat → Prop
  | 0 => e 0 ≤ t
  | i + 1 => e (i + 1) ≤ t ∧ chained e t i

/-- Checking the predecessor alone is checking every earlier frame. -/
theorem chained_iff (e : Nat → Nat) (t : Nat) : ∀ i, chained e t i ↔ turned e t i := by
  intro i
  induction i with
  | zero =>
    refine ⟨fun h j hj => by rw [show j = 0 by omega]; exact h, fun h => h 0 (Nat.le_refl 0)⟩
  | succ i ih =>
    refine ⟨fun ⟨h, hp⟩ j hj => ?_, fun h => ⟨h (i + 1) (Nat.le_refl _), ih.mpr fun j hj => h j (by omega)⟩⟩
    by_cases hji : j ≤ i
    · exact (ih.mp hp) j hji
    · rw [show j = i + 1 by omega]; exact h

/-- Placing one record keeps the row's set closed when every earlier record of its writer is
already in, whatever the set holds of any other writer: a frame needs frontiers only for the fields
it writes, to place its ops there, and none for a field it does not write. -/
theorem placed_closed {α : Type} (log : List α) (w c : α → Nat) (S : α → Bool) (r : α)
    (h : Closed log w c S) (unique : ∀ q ∈ log, w q = w r → c q = c r → q = r)
    (prior : ∀ q ∈ log, w q = w r → c q < c r → S q = true) (hr : r ∈ log)
    [DecidableEq α] : Closed log w c (fun q => S q || decide (q = r)) := by
  intro p hp q hq hin hout hw
  simp only [Bool.or_eq_true, Bool.or_eq_false_iff, decide_eq_true_eq,
    decide_eq_false_iff_not] at hin hout
  rcases hin with hs | rfl
  · exact h p hp q hq hs hout.1 hw
  · have hlt : ¬ c q < c p := fun hl => by
      have := prior q hq hw.symm hl
      simp [this] at hout
    have hne : c q ≠ c p := fun he => hout.2 (unique q hq hw.symm he)
    omega

/-- A plain-only frame names no frontier, so its own wait is its arrival: once its author's
preceding frame on the row has placed (none waits, as today), it places on arrival. -/
theorem plain_at_once (e : Nat → Nat) (t i : Nat) (arrived : e (i + 1) ≤ t) (prev : chained e t i) :
    chained e t (i + 1) := ⟨arrived, prev⟩

/-! ## M5 revision 5: the row's entry, and the closed cursor

**The entry** (`docs/spec/fields/merge.yaml, Versioned`; `docs/spec/fields/log.yaml, Adopted`).
A held field's control carries `version` (its chunk state), `row` (the version it last wrote into
the application row) and `digest` (the value that state renders). A fold moves `version` whenever
the chunk state moved, and the row's value and entry only when one of them moved; a plain write
moves the row's value alone. `Entered`: the row's entry is the control's `row` and the row's value
digests to the control's `digest`. Every commit keeps it (`fold_entered`, `plain_entered`), so a
reader judging an outside write by digest adopts exactly when a plain write moved the row since the
last fold that showed it (`adopts_iff`). A fold that shows nothing may move `version` past the
entry (`unshown_passes`); a reader judging by version would adopt there, where nothing was written
(`version_judge_adopts`). Lane wrowhold's red (history seeds 10, 27, 185) was the oracle's stand-in
reading no row at the versions its key-by-key folds committed (`bench/oracle/system.ts`), not this.

**The closed cursor** (`docs/spec/fields/log.yaml, Cursor`). A cursor `(T, K)` whose `K` passes
every place of `T` holds the lines after it exactly where `T < ts` (`closed_after`), one index range,
and is the cut `(T, K)` (`cut_closed` holds of it). A walk may close its cursor only once it read
every line of `T`: it read past `T`, or every line at or below its bound, which `T` is (`atomic`:
a transaction's lines commit together). -/

/-- A held field's control and its application row. -/
structure Entry where
  version : Nat
  row : Nat
  digest : Nat
  entry : Nat
  value : Nat
deriving DecidableEq, Repr

def Entered (e : Entry) : Prop := e.row = e.entry ∧ e.digest = e.value

instance (e : Entry) : Decidable (Entered e) := by unfold Entered; infer_instance

/-- A fold: the chunk state moved, rendering `next`; the row takes the value and the version when
`next` is not what it holds, or its entry is not the control's `row`. -/
def Entry.fold (e : Entry) (next : Nat) : Entry :=
  let v := e.version + 1
  if next ≠ e.value ∨ e.entry ≠ e.row then
    { version := v, row := v, digest := next, entry := v, value := next }
  else
    { e with version := v, digest := next }

/-- A plain write: the row's value alone. -/
def Entry.plain (e : Entry) (value : Nat) : Entry := { e with value := value }

/-- What a reader adopts as an outside write: a row value the control did not render. -/
def Entry.adopts (e : Entry) : Bool := e.value != e.digest

theorem fold_entered (e : Entry) (next : Nat) : Entered (e.fold next) := by
  unfold Entry.fold Entered
  split <;> simp_all

theorem plain_entered (e : Entry) (h : Entered e) (value : Nat) (same : value = e.value) :
    Entered (e.plain value) := by
  subst same; simpa [Entry.plain, Entered] using h

theorem adopts_iff (e : Entry) (h : Entered e) (value : Nat) :
    (e.plain value).adopts = true ↔ value ≠ e.value := by
  unfold Entry.plain Entry.adopts; obtain ⟨_, hd⟩ := h; simp [hd]

/-- A fold that shows nothing passes the entry: `version` 2, the row's entry 1. -/
theorem unshown_passes :
    let e : Entry := { version := 1, row := 1, digest := 7, entry := 1, value := 7 }
    (e.fold 7).version = 2 ∧ (e.fold 7).entry = 1 ∧ Entered (e.fold 7) ∧ (e.fold 7).adopts = false := by
  decide

/-- Judged by version against the entry, the same state adopts though nothing wrote the row. -/
theorem version_judge_adopts :
    let e : Entry := { version := 1, row := 1, digest := 7, entry := 1, value := 7 }
    (e.fold 7).version ≠ (e.fold 7).entry := by
  decide

/-- Past a closed cursor `(T, K)`, `K` past every place of `T`, are exactly the lines after `T`. -/
theorem closed_after (log : List Line) (T K : Nat) (closed : ∀ l ∈ log, l.ts = T → l.place ≤ K) :
    ∀ l ∈ log, l.within T K = false ↔ T < l.ts := by
  intro l hl
  have := closed l hl
  simp only [Line.within, decide_eq_false_iff_not]
  constructor
  · intro h; omega
  · intro h; omega

/-! ### Seeks: one held field moved, a row of rich and held fields (`oracle seeks`)

Counted per job by function (`fields:driving` twice, `fields:fold`, `fields:hand`, `chunks:fold`,
`steps:retire`); main's held settle spends 9. A design passes at most 1.6 times it. -/

structure Seeks where
  driving : Nat
  walk : Nat
  hand : Nat
  chunks : Nat
  retire : Nat

def Seeks.total (s : Seeks) : Nat := 2 * s.driving + s.walk + s.hand + s.chunks + s.retire

def Seeks.within (s : Seeks) (floor : Nat) : Bool := 10 * s.total ≤ 16 * floor

/-- Lane wrowhold, measured: the control and two ranges of `fieldLog` and one of `chunkRows` a
driving read; the walk's control, contracts, two and one; `hand`'s control; the chunk fold's
control, names, rows and contracts. -/
def lane : Seeks := ⟨4, 5, 1, 4, 1⟩
/-- C1 and C3, measured in the spike: each `fieldLog` walk one range, `hand` by id. -/
def spike : Seeks := ⟨3, 4, 0, 4, 1⟩
/-- Revision 5: the chunk folds inside the row's one component call (no second contracts read),
over the chunk rows its walk read (no `by_cursor` range). -/
def revision5 : Seeks := ⟨3, 4, 0, 2, 1⟩

theorem lane_over : lane.total = 19 ∧ lane.within 9 = false := by decide
theorem spike_over : spike.total = 15 ∧ spike.within 9 = false := by decide
theorem revision5_within : revision5.total = 13 ∧ revision5.within 9 = true := by decide

/-! ## Removal under a waiting round (lane wrowremove)

A record leaves a field's fold after it showed: a member's record the deployment refused unlogged,
a device's own record refused, a member's frames dropped when its session closes. While the row
waits, a field with rows filed past the row's rendered frontier `R` is unrendered and its
document shows its fold through `R`; a field with none shows its fold's head. Each field `f`'s fold
holds `K f`, complete through `R` (`Filed`). The removal takes `r` out of every fold it wrote
(`gone`) and leaves `known'`, `r`'s writer at its row before `r` (`known' w < c r`): the known rows
a dropped frame leaves, or the refused row's own frontier of its writer.

- `skip_torn`: rendering each field as it stands (an unrendered one skipped, a rendered one shown
  at its head) shows `r` in one field and not the other.
- `wait_lens`: waiting for the round keeps `r` in every document, but the fold through `R` no
  longer holds it, so a write positioned at `R` diffs the handler's value, which read `r`, against
  a view without it, and authors `r`'s content again as its own.
- `kept_readmits`: keeping `R` past `r`, `r` filed again (a dropped frame's record the feed brings)
  reads as shown in the lens while no document shows it; and a write positioned at `R` names `r`,
  a row the log never holds, so the deployment refuses it (`docs/spec/fields/log.yaml, Stated`).
- The rule taken: the removal renders at once, in every field it wrote, at `R ⊓ known'`.
  `removal_whole`: `r`, and every other record, shows in every field it wrote or in none;
  `removal_closed`: the documents' set is closed per writer over the log without `r`;
  `meet_readmits_nothing`: a record filed again past the meet stays unrendered, so the lens and
  the documents agree until the round renders it.
-/

section Removal

/-- A field's document at the row frontier `R`: the records of its fold that wrote it, at or below
`R`. -/
def shows (K : Field → Rec → Bool) (R : Nat → Nat) (f : Field) (q : Rec) : Bool :=
  K f q && q.wrote f && decide (q.counter ≤ R q.writer)

/-- Each field's fold holds every record that wrote it through the rendered frontier. -/
def Filed (log : List Rec) (K : Field → Rec → Bool) (R : Nat → Nat) : Prop :=
  ∀ q ∈ log, ∀ f, q.wrote f = true → q.counter ≤ R q.writer → K f q = true

/-- The folds once `r` is removed from every field it wrote. -/
def gone (K : Field → Rec → Bool) (r : Rec) : Field → Rec → Bool :=
  fun f q => K f q && decide (q ≠ r)

/-- The rendered frontier met with what the removal leaves known. -/
def meet (R known : Nat → Nat) : Nat → Nat := fun w => min (R w) (known w)

/-- The removal rendered at the meet: every record of the log shows in every field it wrote or in
none, `r` in none. -/
theorem removal_whole (log : List Rec) (K : Field → Rec → Bool) (R known : Nat → Nat) (r : Rec)
    (filed : Filed log K R) (q : Rec) (hq : q ∈ log) (ha : q.a = true) (hb : q.b = true) :
    (shows (gone K r) (meet R known) .a q = shows (gone K r) (meet R known) .b q) ∧
      shows (gone K r) (meet R known) .a r = false := by
  refine ⟨?_, by simp [shows, gone]⟩
  by_cases hle : q.counter ≤ meet R known q.writer
  · have hR : q.counter ≤ R q.writer := Nat.le_trans hle (Nat.min_le_left _ _)
    have ka := filed q hq .a (by simpa [Rec.wrote] using ha) hR
    have kb := filed q hq .b (by simpa [Rec.wrote] using hb) hR
    simp [shows, gone, ka, kb, Rec.wrote, ha, hb]
  · simp [shows, hle]

/-- The documents' records after the removal, closed per writer over the log without `r`. -/
theorem removal_closed (log : List Rec) (R known : Nat → Nat) (r : Rec) :
    Closed (log.filter fun q => decide (q ≠ r)) Rec.writer Rec.counter
      (fun q => decide (q.counter ≤ meet R known q.writer)) := by
  intro p _ q _ hin hout hw
  simp only [decide_eq_true_eq, decide_eq_false_iff_not] at hin hout
  rw [hw] at hin
  omega

/-- A record filed again past what the folds knew of its writer lies past the meet: no document
shows it and neither does the lens, until the round renders it. -/
theorem meet_readmits_nothing (K : Field → Rec → Bool) (R known : Nat → Nat) (r : Rec) (f : Field)
    (fallen : known r.writer < r.counter) : shows K (meet R known) f r = false := by
  have : ¬ r.counter ≤ meet R known r.writer := fun h =>
    absurd (Nat.le_trans h (Nat.min_le_right _ _)) (by omega)
  simp [shows, this]

/-- Writer 1's record 1 wrote both fields and shows in both at `R`; field `a` has writer 2's record
1 filed past `R`, so it is unrendered, `b` is not. -/
def removed : Rec := ⟨1, 1, true, true⟩
def filedPast : Rec := ⟨2, 1, true, false⟩
def heldBefore : Field → Rec → Bool := fun f q =>
  (q == removed) || (f == .a && q == filedPast)
def roundR : Nat → Nat := fun w => if w = 1 then 1 else 0
def head : Nat → Nat := fun _ => 100

/-- Each field rendered as it stands, `a` skipped as unrendered and `b` at its head: the removed
record shows in `a` and not in `b`. -/
theorem skip_torn :
    shows heldBefore roundR .a removed = true ∧
      shows (gone heldBefore removed) head .b removed = false := by decide

/-- The removal waits for the round: `a`'s document shows the removed record, the fold through
`R`, a write's lens, does not. -/
theorem wait_lens :
    shows heldBefore roundR .a removed = true ∧
      shows (gone heldBefore removed) roundR .a removed = false := by decide

/-- `R` kept past the removed record: once it is filed again (the folds as before the removal), the
lens through `R` holds it, while the documents, rendered without it at the meet, do not. -/
theorem kept_readmits :
    shows heldBefore roundR .a removed = true ∧
      shows (gone heldBefore removed) (meet roundR fun _ => 0) .a removed = false := by decide

end Removal

/-! ## Removal cascades and chained refusals (lane wrowcascade)

A removal takes a set `G` of records out of every field (`left`). A record `q`'s row in field `f`
stands on `p`'s where both wrote `f` and the frontier of `q`'s row there, `base q f`, names `p`.

- `per_field_torn`: closing `G` under standing one field at a time takes a record standing on a
  gone one in `a` and not in `b` out of `a` alone.
- The rule taken: a record leaves every field it wrote when any of its rows loses its base, so `G`
  is a set of records closed upward (`Upward`). `cascade_whole`: every record shows in every field
  it wrote or in none; `cascade_closed`: no row left stands on a row that went.
- `close_upward`: the session's close takes every other member's record the member holds, a set
  closed upward among them whatever they stand on, so the close needs no walk of what stands on
  what: dropping each such row in each field is the record-level cascade.

A writer's refused rows (`refused`), each naming the writer's row before it (`prev c < c`): when
the writer's last row the field holds is refused, what the field knows and last rendered of the
writer falls to `fall`, its row before, past every refused row to the one before that.
`fall_unrefused`: the frontier then names no refused row, or none of the writer;
`chained_names`: falling to the row before alone names the earlier refused row.
-/

section Cascade

/-- `q`'s row in `f` stands on `p`'s: both wrote `f` and the frontier of `q`'s row names `p`. -/
def stands (base : Rec → Field → Nat → Nat) (q p : Rec) (f : Field) : Bool :=
  q.wrote f && p.wrote f && decide (p.counter ≤ base q f p.writer) && decide (q ≠ p)

/-- What field `f` shows of `q` once the records of `G` are taken out. -/
def left (G : Rec → Bool) (f : Field) (q : Rec) : Bool := q.wrote f && !G q

/-- A record standing in any field on a record of `G` is in `G`. -/
def Upward (log : List Rec) (base : Rec → Field → Nat → Nat) (G : Rec → Bool) : Prop :=
  ∀ q ∈ log, ∀ p ∈ log, ∀ f, G p = true → stands base q p f = true → G q = true

theorem cascade_whole (G : Rec → Bool) (q : Rec) (ha : q.a = true) (hb : q.b = true) :
    left G .a q = left G .b q := by
  simp [left, Rec.wrote, ha, hb]

theorem cascade_closed (log : List Rec) (base : Rec → Field → Nat → Nat) (G : Rec → Bool)
    (up : Upward log base G) (q p : Rec) (hq : q ∈ log) (hp : p ∈ log) (f : Field)
    (hl : left G f q = true) (hs : stands base q p f = true) : left G f p = true := by
  have hw : p.wrote f = true := by
    simp only [stands, Bool.and_eq_true] at hs
    exact hs.1.1.2
  cases hG : G p
  · simp [left, hw, hG]
  · have := up q hq p hp f hG hs
    simp [left, this] at hl

theorem close_upward (log : List Rec) (base : Rec → Field → Nat → Nat) (own : Nat) :
    Upward (log.filter fun q => decide (q.writer ≠ own)) base
      (fun q => decide (q.writer ≠ own)) := by
  intro q hq _ _ _ _ _
  simpa using (List.mem_filter.mp hq).2

/-- The first member's record, and a second member's standing on it in `a` and not in `b`. -/
def first : Rec := ⟨6, 1, true, true⟩
def second : Rec := ⟨5, 1, true, true⟩
def secondBase : Rec → Field → Nat → Nat := fun q f w =>
  if q = second ∧ f = .a ∧ w = 6 then 1 else 0

/-- The cascade one field at a time, from `first` alone: in `a` it takes `second`, in `b` not. -/
def perField : Field → Rec → Bool := fun f q =>
  q == first || (q == second && stands secondBase second first f)

theorem per_field_torn :
    left (perField .a) .a second = false ∧ left (perField .b) .b second = true := by decide

end Cascade

section Chained

/-- The writer's frontier after its last row `c` the field holds is refused: its row before,
past each refused row. -/
def fall (prev : Nat → Nat) (refused : Nat → Bool) : Nat → Nat → Nat
  | 0, c => c
  | fuel + 1, c => if c ≠ 0 ∧ refused c = true then fall prev refused fuel (prev c) else c

theorem fall_unrefused (prev : Nat → Nat) (refused : Nat → Bool)
    (hprev : ∀ c, c ≠ 0 → prev c < c) :
    ∀ fuel c, c ≤ fuel → fall prev refused fuel c = 0 ∨ refused (fall prev refused fuel c) = false
  | 0, c, h => by simp [fall]; omega
  | fuel + 1, c, h => by
    by_cases hc : c ≠ 0 ∧ refused c = true
    · have := hprev c hc.1
      simpa [fall, hc] using fall_unrefused prev refused hprev fuel (prev c) (by omega)
    · simp only [fall, hc, ite_false]
      by_cases h0 : c = 0
      · exact Or.inl h0
      · right
        cases hr : refused c
        · rfl
        · exact absurd ⟨h0, hr⟩ hc

/-- Rows 1 and 2 of a writer, each naming the row before, both refused. -/
def chainedRefused : Nat → Bool := fun c => c == 1 || c == 2

theorem chained_names :
    chainedRefused ((fun c => c - 1) 2) = true ∧ fall (fun c => c - 1) chainedRefused 2 2 = 0 := by
  decide

end Chained

/-! ## One trial a run, the run whole (lane wheldwait3)

`fields/log.yaml, Hold`: a record whose run renders a row of a held field commits only on a
hold that holds it, for the call's hold at its end folds the row with every record of the call
that wrote it and a hold that rolls back would leave a committed record's rows to the settle. A
row's hold is any function of the records that wrote it (`hold`), a held field's ops or any other
column, for the hold folds the field beside every column the call's records left in the row:
nothing makes it monotone, for a record may grow the row past a document's bytes, by its held
field or by a plain column, and a later one shrink it, and a record may flip on what an earlier one
left.

A call runs records in runs. A run, after its records ran and before it ends, tries the hold of
the rows of each record the call tries (`Pushed.judging`, the deployment's `Call.#judging`): its
held rows no record of the call inserts and the rows the call tried that it writes (`Run.tried`),
each with the records the call committed to it and the run's own it commits, and ends only on a
trial that holds; a record that renders a row untried throws, its run rolled back whole, and is
tried when it runs again; a trial that does not hold throws, rolled back whole, and the call
runs a shorter one (a run committing a prefix is a step whose run is that prefix). Then every
row the call tried holds with exactly the records committed to it (`call_holds`), so the hold at
the call's end, which folds each row on its own, holds every tried row, and every rendering
record's held rows are tried rows (`rendered_tried`): no record commits whose hold rolls back.

- `untried_torn`: a record of a row the call tried, run untried (candidate b, a trial only for a
  row the call has not judged), leaves the row's hold failing under a committed record. The
  record may write only a plain column of the row (lane wjudgeplain): a row its records write is
  every row it writes any column of, so `judging` tries it.
- `parted_torn`: a run that commits fewer records than its trial held leaves it failing too.
- `per_record_applies`, `per_run_applies`: a trial for each record of a row re-folds the call's
  earlier records of it, `n (n + 1) / 2` applies for `n` (candidate a, 36 at 8 records, 3240 at
  80); a trial a run folds each record once a run it rides in.
-/

section Trial

variable {Row : Type} [DecidableEq Row]

/-- A record: its counter; every row it writes any column of, a held field's or a plain one, for
the row's hold folds its held fields beside them all; the rows of the collaborative fields its
entry names; its held fields' rows no record of the call inserts (`Call.#unborn`); whether it
inserts a row; and whether its run renders a row of `held`. -/
structure Pushed (Row : Type) where
  id : Nat
  rows : List Row
  fields : List Row
  held : List Row
  inserts : Bool
  renders : Bool

/-- The records of `done` that wrote `r`, in order: what the call's hold folds into `r`. -/
def logged (done : List (Pushed Row)) (r : Row) : List Nat :=
  (done.filter (fun p => decide (r ∈ p.rows))).map (·.id)

/-- A call part way: whether its rows have heads to try (`Call.#heads`), the records committed,
the rows tried, and the records whose run rendered a row untried (`Call.#unjudged`). -/
structure Call (Row : Type) where
  heads : Bool
  done : List (Pushed Row)
  tried : List Row
  unjudged : List Nat

/-- Whether `p`'s entry names two rows' collaborative fields, its held rows among them. -/
def Pushed.twoRows (p : Pushed Row) : Bool :=
  (p.fields ++ p.held).any (fun r => (p.fields ++ p.held).any (fun s => decide (r ≠ s)))

/-- Whether the call tries `p`'s rows with its run (`Call.#judging`): never without heads; where
its run wrote a row the call tried (`#touched`); otherwise only where it has a held row no record
of the call inserts, and its run rendered untried once (`#unjudged`), it inserts a row, one of
those rows is one the call tried, or it names two rows' fields. -/
def Pushed.judging (c : Call Row) (p : Pushed Row) : Bool :=
  c.heads &&
    (p.rows.any (fun r => decide (r ∈ c.tried)) ||
      (!p.held.isEmpty &&
        (decide (p.id ∈ c.unjudged) || p.inserts || p.held.any (fun r => decide (r ∈ c.tried)) ||
          p.twoRows)))

/-- The rows a run's trial folds (`Call.#trying`): of each record the call tries, its held rows
and the rows the call tried that it writes. -/
def Run.tried (c : Call Row) (run : List (Pushed Row)) : List Row :=
  run.flatMap (fun p =>
    if p.judging c then p.held ++ p.rows.filter (fun r => decide (r ∈ c.tried)) else [])

/-- The records of `run` that render a row the call does not try with them: each throws, its run
rolled back whole, and is tried when it runs again (`#unjudged`). -/
def Run.unjudged (c : Call Row) (run : List (Pushed Row)) : List (Pushed Row) :=
  run.filter (fun p => p.renders && !p.judging c)

/-- One run: thrown back where a record renders untried, else committed whole where its trial
holds every row it folds, else not at all. -/
def Call.step (hold : Row → List Nat → Bool) (c : Call Row) (run : List (Pushed Row)) :
    Call Row :=
  if (Run.unjudged c run).isEmpty then
    if (Run.tried c run).all (fun r => hold r (logged (c.done ++ run) r)) then
      { c with done := c.done ++ run, tried := Run.tried c run ++ c.tried }
    else c
  else { c with unjudged := (Run.unjudged c run).map (·.id) ++ c.unjudged }

/-- Every row the call tried holds with the records committed to it. -/
def Holds (hold : Row → List Nat → Bool) (c : Call Row) : Prop :=
  ∀ r ∈ c.tried, hold r (logged c.done r) = true

/-- A call without heads has tried no row. -/
def Headless (c : Call Row) : Prop := c.heads = false → c.tried = []

theorem judging_headless (c : Call Row) (p : Pushed Row) (h : c.heads = false) :
    p.judging c = false := by
  simp [Pushed.judging, h]

/-- A record with no held row no record of the call inserts, and no row the call tried, is not
tried. -/
theorem judging_unborn (c : Call Row) (p : Pushed Row) (hu : p.held = [])
    (ht : p.rows.any (fun r => decide (r ∈ c.tried)) = false) : p.judging c = false := by
  simp [Pushed.judging, hu, ht]

theorem judging_touched (c : Call Row) (p : Pushed Row) (r : Row) (heads : c.heads = true)
    (hr : r ∈ p.rows) (ht : r ∈ c.tried) : p.judging c = true := by
  have touched : p.rows.any (fun r => decide (r ∈ c.tried)) = true :=
    List.any_eq_true.mpr ⟨r, hr, decide_eq_true ht⟩
  simp [Pushed.judging, heads, touched]

theorem tried_headless (c : Call Row) (run : List (Pushed Row)) (h : c.heads = false) :
    Run.tried c run = [] := by
  unfold Run.tried
  induction run with
  | nil => rfl
  | cons p rest ih => simp [List.flatMap_cons, judging_headless c p h, ih]

theorem step_heads (hold : Row → List Nat → Bool) (c : Call Row) (run : List (Pushed Row)) :
    (c.step hold run).heads = c.heads := by
  unfold Call.step
  split
  · split <;> rfl
  · rfl

theorem step_headless (hold : Row → List Nat → Bool) (c : Call Row) (run : List (Pushed Row))
    (h : Headless c) : Headless (c.step hold run) := by
  intro hh
  have hc : c.heads = false := by rw [← step_heads hold c run]; exact hh
  unfold Call.step
  split
  · split
    · show Run.tried c run ++ c.tried = []
      rw [tried_headless c run hc, h hc]
      rfl
    · exact h hc
  · exact h hc

theorem logged_untouched (done run : List (Pushed Row)) (r : Row)
    (h : ∀ p ∈ run, r ∉ p.rows) : logged (done ++ run) r = logged done r := by
  unfold logged
  rw [List.filter_append, List.map_append]
  have : run.filter (fun p => decide (r ∈ p.rows)) = [] :=
    List.filter_eq_nil_iff.mpr (fun p hp => by simpa using h p hp)
  simp [this]

theorem step_holds (hold : Row → List Nat → Bool) (c : Call Row) (run : List (Pushed Row))
    (hh : Headless c) (h : Holds hold c) : Holds hold (c.step hold run) := by
  unfold Call.step
  split
  · split
    · rename_i trial
      intro r hr
      rcases List.mem_append.mp hr with ht | ht
      · exact List.all_eq_true.mp trial r ht
      · by_cases touched : ∃ p ∈ run, r ∈ p.rows
        · obtain ⟨p, hp, hr'⟩ := touched
          have heads : c.heads = true := by
            cases hc : c.heads
            · rw [hh hc] at ht
              exact absurd ht List.not_mem_nil
            · rfl
          have judging := judging_touched c p r heads hr' ht
          have : r ∈ Run.tried c run :=
            List.mem_flatMap.mpr ⟨p, hp, by simp [judging, hr', ht]⟩
          exact List.all_eq_true.mp trial r this
        · have untouched : ∀ p ∈ run, r ∉ p.rows := fun p hp hr' => touched ⟨p, hp, hr'⟩
          show hold r (logged (c.done ++ run) r) = true
          rw [logged_untouched c.done run r untouched]
          exact h r ht
    · exact h
  · exact h

/-- A call of any runs, from none committed: every row it tried holds with exactly the records
committed to it. -/
theorem call_holds (hold : Row → List Nat → Bool) (heads : Bool)
    (runs : List (List (Pushed Row))) :
    Holds hold (runs.foldl (Call.step hold) ⟨heads, [], [], []⟩) := by
  suffices ∀ (c : Call Row), Headless c → Holds hold c →
      Holds hold (runs.foldl (Call.step hold) c) from
    this _ (fun _ => rfl) (fun _ h => absurd h List.not_mem_nil)
  induction runs with
  | nil => intro c _ h; exact h
  | cons run rest ih =>
    intro c hh h
    exact ih _ (step_headless hold c run hh) (step_holds hold c run hh h)

theorem step_rendered (hold : Row → List Nat → Bool) (c : Call Row) (run : List (Pushed Row))
    (h : ∀ p ∈ c.done, p.renders = true → ∀ r ∈ p.held, r ∈ c.tried) :
    ∀ p ∈ (c.step hold run).done, p.renders = true → ∀ r ∈ p.held,
      r ∈ (c.step hold run).tried := by
  unfold Call.step
  split
  · rename_i quiet
    split
    · intro p hp hr r hrow
      rcases List.mem_append.mp hp with hd | hn
      · exact List.mem_append_right _ (h p hd hr r hrow)
      · have judging : p.judging c = true := by
          cases hj : p.judging c
          · have hu : p ∈ Run.unjudged c run := List.mem_filter.mpr ⟨hn, by simp [hr, hj]⟩
            rw [List.isEmpty_iff.mp quiet] at hu
            exact absurd hu List.not_mem_nil
          · rfl
        exact List.mem_append_left _ (List.mem_flatMap.mpr ⟨p, hn, by simp [judging, hrow]⟩)
    · exact h
  · exact h

/-- Every committed record that renders has its held rows among the tried, so by `call_holds`
its hold holds at the call's end. -/
theorem rendered_tried (hold : Row → List Nat → Bool) (heads : Bool)
    (runs : List (List (Pushed Row))) :
    ∀ p ∈ (runs.foldl (Call.step hold) ⟨heads, [], [], []⟩).done, p.renders = true →
      ∀ r ∈ p.held, r ∈ (runs.foldl (Call.step hold) ⟨heads, [], [], []⟩).tried := by
  suffices ∀ (c : Call Row), (∀ p ∈ c.done, p.renders = true → ∀ r ∈ p.held, r ∈ c.tried) →
      ∀ p ∈ (runs.foldl (Call.step hold) c).done, p.renders = true →
        ∀ r ∈ p.held, r ∈ (runs.foldl (Call.step hold) c).tried from
    this _ (fun _ h => absurd h List.not_mem_nil)
  induction runs with
  | nil => intro c h; exact h
  | cons run rest ih => intro c h; exact ih _ (step_rendered hold c run h)

/-- A record rendering row 0, its held row. -/
def renderer : Pushed Nat := ⟨1, [0], [0], [0], false, true⟩

/-- A record writing only a plain column of row 0. -/
def plainer : Pushed Nat := ⟨2, [0], [], [], false, false⟩

/-- A record of row 0's held field alone, inserting nothing, and one naming rows 0 and 1. -/
def lone : Pushed Nat := ⟨3, [0], [0], [0], false, true⟩
def twin : Pushed Nat := ⟨4, [0, 1], [0, 1], [0], false, true⟩

/-- `Call.#judging` on cases: no heads tries nothing; a record alone on an untried row is tried
only once its run rendered untried; one naming two rows' fields, or a plain write of a tried row,
is tried at once. -/
theorem judging_cases :
    lone.judging (⟨false, [], [], [3]⟩ : Call Nat) = false ∧
      lone.judging (⟨true, [], [], []⟩ : Call Nat) = false ∧
      lone.judging (⟨true, [], [], [3]⟩ : Call Nat) = true ∧
      twin.judging (⟨true, [], [], []⟩ : Call Nat) = true ∧
      plainer.judging (⟨true, [], [1], []⟩ : Call Nat) = false ∧
      plainer.judging (⟨true, [renderer], [0], []⟩ : Call Nat) = true := by
  decide

/-- A row whose hold holds one record and not two: the second grows it past a document's bytes. -/
def grows : Nat → List Nat → Bool := fun _ ids => ids.length < 2

/-- Candidate (b): the second record of a row the first one's trial judged runs untried, and the
row's hold fails under both committed; `judging` tries it, a plain write of a tried row. -/
theorem untried_torn :
    grows 0 [1] = true ∧ grows 0 (logged [renderer, plainer] 0) = false ∧
      plainer.judging (⟨true, [renderer], [0], []⟩ : Call Nat) = true := by
  decide

/-- A run that commits a prefix of what its trial held: the trial held both records, and the row
fails under the first alone. -/
def shrinks : Nat → List Nat → Bool := fun _ ids => ids.length != 1

theorem parted_torn :
    shrinks 0 (logged [renderer, ⟨2, [0], [0], [0], false, true⟩] 0) = true ∧
      shrinks 0 (logged [renderer] 0) = false := by
  decide

/-- The records a call's trials fold when each record of a row is tried with the call's earlier
ones (candidate a): `1 + 2 + ... + n`. -/
def perRecord : Nat → Nat
  | 0 => 0
  | n + 1 => perRecord n + (n + 1)

theorem per_record_applies : perRecord 8 = 36 ∧ perRecord 80 = 3240 := by decide

/-- A trial a run, runs of `k` records: each trial folds the call's records so far, so a call of
`n = k * m` records in `m` runs folds `k * m (m + 1) / 2`; one run, `n`. -/
def perRun (k : Nat) : Nat → Nat
  | 0 => 0
  | m + 1 => perRun k m + k * (m + 1)

theorem per_run_applies : perRun 8 1 = 8 ∧ perRun 80 1 = 80 ∧ perRun 8 10 = 440 := by decide

end Trial

/-! ## The hold at the call's end: room and corrections (lane wheldwait4)

`fields/log.yaml, Hold` stated two gaps between a run's trial and the hold at the call's end.

**Room.** The trial holds back none of what the call writes after it (`keep` 0), so the hold at
the end, which does, can find less room and log the call's rows for the settle. Room decides only
where a fold commits, never a record's verdict: a fold is a step a record (`foldOps`), answering the
state it reaches or none where it flips that record, and the end hold commits that fold where its
room holds it and leaves the rows to the settle otherwise (`endHold`), which folds the same rows
in the same order in a transaction of its own (`settleOps`). So a fold that holds every record is
committed by the hold or by the settle, and flips none (`room_never_flips`); a hold left for room
is no tear.

**Corrections.** A record its judge corrects folds at the end other ops than the trial folded (its
ops as authored), so the trial's verdict does not carry over by itself (`authored_apart`). What
carries it is the judge: a record's ops at the end render, on the state the fold reaches before
it, the value its run wrote (`fields/merge.yaml, Merged`: its edits render it; `Head`: its ops are
the compile of that value).

**The row, not the field.** The state is the row: the held field's value beside every other
column, for a step's checks are the checks of the row it leaves, a document's bytes among them.
No run makes them: a run writes a held field's value nowhere in the row, the hold at the call's
end does (`fields/log.yaml, Hold`), so Convex never checked the value as a document beside a
plain column a later record of the call wrote. A record writing that column is a step of the row
too, its op the column's value, and the premise ranges over every record of the call that writes
the row, plain ones among them (`Pushed.rows`): a premise over the held field's records alone
holds where the row's fold flips (`plain_apart`). Where every record of the row agrees so
(`Judges`), the fold reaches each run's row in turn and flips none, corrected or not
(`judged_holds`); a plain write whose row would not agree is tried with the row, its trial
measuring the row as its run left it, and refused as Convex refuses it.
-/

section Ends

variable {St Op : Type}

/-- A fold of `ops` from `s`: each step answers the state it reaches, or none where it flips. -/
def foldOps (step : St → Op → Option St) : St → List Op → Option St
  | s, [] => some s
  | s, o :: os => (step s o).bind (fun t => foldOps step t os)

/-- What the hold at the call's end does with a row: folds it, flips a record, or, its room
short, leaves the rows to the settle. -/
inductive HoldEnd (St : Type) where
  | folded (t : St)
  | flipped
  | left

def endHold (room : Bool) (step : St → Op → Option St) (s : St) (ops : List Op) : HoldEnd St :=
  if room then
    match foldOps step s ops with
    | some t => .folded t
    | none => .flipped
  else .left

/-- The settle folds the rows the hold left, the same rows in the same order. -/
def settleOps (step : St → Op → Option St) (s : St) (ops : List Op) : Option St :=
  foldOps step s ops

theorem room_never_flips (room : Bool) (step : St → Op → Option St) (s t : St) (ops : List Op)
    (held : foldOps step s ops = some t) :
    endHold room step s ops = .folded t ∨
      (endHold room step s ops = .left ∧ settleOps step s ops = some t) := by
  cases room with
  | false => exact Or.inr ⟨rfl, held⟩
  | true => left; simp [endHold, held]

/-- The judge's law over a call's records of a row, every record writing any column of it: each
record's op, stepped from the row the record before it left (`s` first), reaches the row its run
left. -/
def Judges (step : St → Op → Option St) : St → List (Op × St) → Prop
  | _, [] => True
  | s, (o, v) :: rest => step s o = some v ∧ Judges step v rest

/-- The last value a call's records of a row wrote, `s` where none did. -/
def lastWritten : St → List (Op × St) → St
  | s, [] => s
  | _, (_, v) :: rest => lastWritten v rest

theorem judged_holds (step : St → Op → Option St) (s : St) (records : List (Op × St))
    (agrees : Judges step s records) :
    foldOps step s (records.map (·.1)) = some (lastWritten s records) := by
  induction records generalizing s with
  | nil => rfl
  | cons r rest ih =>
    obtain ⟨o, v⟩ := r
    obtain ⟨stepped, tail⟩ := agrees
    simp [foldOps, stepped, lastWritten, ih v tail]

/-- A text of `n` characters past a bound of 2: an op appends its count, and a step past the bound
flips. -/
def capped (s : Nat) (o : Nat) : Option Nat := if s + o ≤ 2 then some (s + o) else none

/-- A record authored as two characters on a device's view and corrected to one by its judge:
the trial's fold of the authored ops flips where the end's fold of the correction holds, and the
end holds by the judge's law, not by the trial. -/
theorem authored_apart :
    foldOps capped 1 [2] = none ∧ foldOps capped 1 [1] = some 2 ∧ Judges capped 1 [(1, 2)] :=
  ⟨by decide, by decide, by simp [Judges, capped]⟩

/-- A row of a held text's length beside a plain column's, past a bound of 2 together: a held op
sets the text's length, a plain write the column, and a step past the bound flips. -/
def rowStep : Nat × Nat → Sum Nat Nat → Option (Nat × Nat)
  | (_, p), .inl h => if h + p ≤ 2 then some (h, p) else none
  | (h, _), .inr p => if h + p ≤ 2 then some (h, p) else none

/-- A record sets the text to 2 on a row whose column is 0, and a later record of the call sets the
column to 1, its run leaving the text it found, which the hold has not folded yet: the judge's law
over the held record alone holds, the fold of the row's records flips at the plain write, and the
law over every record of the row fails there, so the plain write is the one refused. -/
theorem plain_apart :
    Judges rowStep (0, 0) [(.inl 2, (2, 0))] ∧
      foldOps rowStep (0, 0) [.inl 2, .inr 1] = none ∧
      ¬ Judges rowStep (0, 0) [(.inl 2, (2, 0)), (.inr 1, (0, 1))] :=
  ⟨by simp [Judges, rowStep], by simp [foldOps, rowStep], by simp [Judges, rowStep]⟩

/-- The held record of `plain_apart` defers its fold (`fields/log.yaml, Deferred`), so no trial
judged its row before the later record's plain write. Run untried, the plain write passes on the
row its run met, which holds no held value yet, and the hold at the call's end folds the held op on
the row the plain write left and flips the earlier record; tried with the deferred record's
pending fold counted and the row as its run left it, the plain write is the step that flips, the
record Convex refuses (lane wjudgelate). -/
theorem deferred_apart :
    rowStep (0, 0) (.inr 1) = some (0, 1) ∧ rowStep (0, 1) (.inl 2) = none ∧
      foldOps rowStep (0, 0) [.inl 2] = some (2, 0) ∧
      foldOps rowStep (0, 0) [.inl 2, .inr 1] = none :=
  ⟨by simp [rowStep], by simp [rowStep], by simp [foldOps, rowStep], by simp [foldOps, rowStep]⟩

end Ends

/-! ## A write after a reopen while a held view waits filed (lane wheldreopen)

A held field whose row waits keeps its moved view filed unrendered: its document shows the state at
the sequence `s` it last rendered, its head every landing since (`docs/spec/fields/merge.yaml,
Holds`). A write of it diffs at `s` with the device's own records, the state the handler read
(`docs/spec/fields/base.yaml, Device`). The field is a set of members, each landing adding one
(`ls`, in sequence order); `own` the device's records pending, `mine` the member the write adds.

- `based_keeps` (P5): diffed at `s`, the write takes out no member the head holds, and adds its
  own.
- `forgotten_drops`: a reopen that forgets `s` diffs at the head: the write takes out the member
  the filed landing added, a lost update.
- `written_one` (P4): diffed at `s`, the document after the write holds no landing past `s`, so it
  stays the row's one state with the logged fields read through the round's bound.
- `render_torn`: rendering the filed view at the reopen instead (option b) shows the transition in
  the held field and not in a logged field it also wrote (`whole`): no one state.
- The rule taken (option a): the store keeps `s` with the field and every landing past it, so a
  reopen reads the same base (`reopen_kept`): one base path, the one `based_keeps` holds.
-/

section Reopen

/-- The field's state through sequence `s`: the members its first `s` landings added. -/
def through (ls : List Nat) (s : Nat) (m : Nat) : Bool := (ls.take s).contains m

/-- What the device holds of the field at `s`: the state through `s` with its own records. -/
def holding (ls own : List Nat) (s : Nat) (m : Nat) : Bool := through ls s m || own.contains m

/-- A write of `w` diffed against `base`, applied to the view `v`: each member `w` holds and the
base does not is added, each the base holds and `w` does not is taken out. -/
def applied (v base w : Nat → Bool) (m : Nat) : Bool :=
  (v m && !(base m && !w m)) || (w m && !base m)

/-- The handler read the document, the state at `s`, and added `mine`. -/
def wrote (ls own : List Nat) (s mine : Nat) (m : Nat) : Bool := holding ls own s m || m == mine

/-- A state through `s` is held through the head too: landings only add. -/
theorem through_head (ls : List Nat) (s m : Nat) (h : through ls s m = true) :
    through ls ls.length m = true := by
  simp only [through, List.take_length, List.contains_iff_mem] at h ⊢
  exact List.mem_of_mem_take h

theorem based_keeps (ls own : List Nat) (s mine m : Nat) (hv : holding ls own ls.length m = true) :
    applied (holding ls own ls.length) (holding ls own s) (wrote ls own s mine) m = true ∧
      applied (holding ls own ls.length) (holding ls own s) (wrote ls own s mine) mine = true := by
  constructor
  · cases hb : holding ls own s m <;> simp [applied, wrote, hv, hb]
  · cases hb : holding ls own s mine
    · simp [applied, wrote, hb]
    · have hv : holding ls own ls.length mine = true := by
        simp only [holding, Bool.or_eq_true] at hb ⊢
        exact hb.imp (through_head ls s mine) id
      simp [applied, wrote, hb, hv]

/-- The record pending adds 1, a filed landing adds 2 past `s = 0`, the write adds 3: diffed at the
head, the write takes 2 out. -/
theorem forgotten_drops :
    applied (holding [2] [1] 1) (holding [2] [1] 1) (wrote [2] [1] 0 3) 2 = false ∧
      applied (holding [2] [1] 1) (holding [2] [1] 0) (wrote [2] [1] 0 3) 2 = true := by decide

/-- The document after a write diffed at `s` shows the write: the state through `s`, the device's
own records and its member, no landing past `s`. -/
theorem written_one (ls own : List Nat) (s mine m : Nat)
    (shown : wrote ls own s mine m = true) : through ls s m = true ∨ own.contains m = true ∨
      m = mine := by
  simp only [wrote, holding, Bool.or_eq_true, beq_iff_eq] at shown
  rcases shown with (h | h) | h
  · exact Or.inl h
  · exact Or.inr (Or.inl h)
  · exact Or.inr (Or.inr h)

/-- Writer 2's transition wrote the holding field `a` and the logged field `b`; rendered at the reopen,
`a` shows it while `b` waits through the round's bound below it. -/
theorem render_torn : ¬ OneState [⟨2, 1, true, true⟩] (fun _ => 1) (fun _ => 0) :=
  whole _ _ _ ⟨2, 1, true, true⟩ (by simp) rfl rfl (by decide) (by decide)

/-- What a store keeps of a holding field: its landings, and the sequence its document shows while
its view waits filed, none once it renders. -/
structure Stored where
  ls : List Nat
  shown : Option Nat

/-- The base a write diffs at: the shown state while one is kept, else the head. -/
def Stored.base (k : Stored) (own : List Nat) : Nat → Bool :=
  holding k.ls own (k.shown.getD k.ls.length)

/-- A reopen reads back what the store kept: the same base. Forgetting `shown` is
`forgotten_drops`. -/
theorem reopen_kept (k : Stored) (own : List Nat) :
    Stored.base { ls := k.ls, shown := k.shown } own = k.base own := rfl

/-! ### A token handed before the reopen (lane wstaletoken)

A landing a client was handed is the store's token, which outlasts the reopen; the field's landings
of the last open took tokens `ts`, rising. The token `T` names the state through the landings at or
before it (`named`). A reopen knows no token below the one it reads back, so reading every token
before the field's first landing since as the sequence it reopened at diffs a write from an older
token at the head: the write takes out what the landings past `T` added (`reopened_drops`), a lost
update of a set, map or list; a count's write is the handler's own value and names no token.

- Option a, the store keeps each landing's token with the landing, recovers `named ts T` only for a
  token past the oldest landing it keeps: a token the client holds across the reopen has no bound
  below, so it would keep every landing of the field for good, a write on each landing and none
  ever reclaimed.
- Option b, taken: the store keeps the token of the field's last landing `k`, in an entry of its
  own written as it changes, with its sequence.
  A token at or past `k` names the sequence it reopened at exactly (`resolve_exact`), which
  `based_keeps` holds (P5); one before it names a state the device no longer holds, and the write
  is refused `EMBEDDED_UNHELD` as a trailing head's is (`resolve_older`): online the deployment
  runs the call, offline the client writes again from a fresh read, and no document shows a state
  it was not (P4).
-/

/-- The state a token names: the landings at or before it. -/
def named (ts : List Nat) (T : Nat) : Nat := (ts.filter (· ≤ T)).length

/-- What the reopen reads for the token `T`: the sequence `s` it reopened at, for a token at or
past the token `k` of its last landing; none before it. -/
def resolve (k s T : Nat) : Option Nat := if k ≤ T then some s else none

theorem resolve_exact (ts : List Nat) (k T v : Nat) (last : ∀ t ∈ ts, t ≤ k)
    (h : resolve k ts.length T = some v) : v = named ts T := by
  unfold resolve at h
  split at h
  · rename_i hk
    injection h with h
    subst h
    have all : ts.filter (· ≤ T) = ts :=
      List.filter_eq_self.mpr (fun t ht => decide_eq_true (Nat.le_trans (last t ht) hk))
    simp [named, all]
  · contradiction

theorem resolve_older (k s T : Nat) (h : T < k) : resolve k s T = none := by
  simp [resolve, Nat.not_le.mpr h]

/-- A landing at token 5 adds 2; the client was handed token 3 and writes 3 over the empty field.
Read at the sequence the field reopened at, the write takes 2 out; the kept token refuses it. -/
theorem reopened_drops :
    named [5] 3 = 0 ∧
      applied (holding [2] [] 1) (holding [2] [] 1) (wrote [2] [] 0 3) 2 = false ∧
      resolve 5 1 3 = none := by decide

end Reopen

/-! ## A window of pages (lane wwindow)

A field's row waits while a tail answer spans pages (`more`) or while another field of the row is
read on to the round's bound (`docs/spec/fields/log.yaml, Unrendered`). A device's own record `r`
is held as it authored it; its answer row in the log replaces that version with the deployment's
(`docs/spec/fields/merge.yaml, Answered`), here `true`. The document shows the version the row
last rendered; a write made meanwhile is positioned at the document and names the version's items
in the fold, so it holds only while the two agree. A page is whether it carries `r`'s answer row
and whether the row renders with it.

- `paged_torn`: filing each page as it comes (the rule before), a page of `more` carrying `r`'s
  answer moves the fold to the answered version while the document still shows the held one, so
  the write is refused (`principles.NoLoss`). A round held open by another field is the same page
  with `renders` false.
- The rule taken: a field's pages from the first that carries an own record's answer wait unfiled
  until the page the row renders with, then file with it (`window_agrees`): at every point the fold
  holds the version the document shows, and the render moves both (`window_renders`). What waits
  is the rows of the pages since that first one (`window_held`), none once the row renders.
-/

section Window

structure Page where
  answers : Bool
  renders : Bool

/-- Filed as it comes: the fold's version of `r`, the document's. -/
def pagedStep (s : Bool × Bool) (p : Page) : Bool × Bool :=
  let fold := s.1 || p.answers
  (fold, if p.renders then fold else s.2)

def paged (ps : List Page) : Bool × Bool := ps.foldl pagedStep (false, false)

/-- The window: the fold's version, the document's, and whether an answer waits unfiled. -/
def windowStep (s : Bool × Bool × Bool) (p : Page) : Bool × Bool × Bool :=
  let waiting := s.2.2 || p.answers
  if p.renders then (s.1 || waiting, s.1 || waiting, false) else (s.1, s.2.1, waiting)

def window (ps : List Page) : Bool × Bool × Bool := ps.foldl windowStep (false, false, false)

theorem paged_torn : paged [⟨true, false⟩] = (true, false) := by decide

theorem windowStep_agrees (s : Bool × Bool × Bool) (p : Page) (h : s.1 = s.2.1) :
    (windowStep s p).1 = (windowStep s p).2.1 := by
  unfold windowStep; split <;> simp [h]

theorem window_agrees_from (ps : List Page) (s : Bool × Bool × Bool) (h : s.1 = s.2.1) :
    (ps.foldl windowStep s).1 = (ps.foldl windowStep s).2.1 := by
  induction ps generalizing s with
  | nil => exact h
  | cons p ps ih => exact ih _ (windowStep_agrees s p h)

theorem window_agrees (ps : List Page) : (window ps).1 = (window ps).2.1 :=
  window_agrees_from ps _ rfl

/-- The page the row renders with files every answer the window kept. -/
theorem window_renders (ps : List Page) (p : Page) (r : p.renders = true) :
    (window (ps ++ [p])).2.2 = false ∧
      (window (ps ++ [p])).1 = ((window ps).1 || (window ps).2.2 || p.answers) := by
  simp [window, List.foldl_append, windowStep, r, Bool.or_assoc]

/-- The rows a window keeps: each page's rows from the first carrying an answer until a render. -/
def heldStep (s : Bool × Nat) (q : Page × Nat) : Bool × Nat :=
  let opens := s.1 || q.1.answers
  if q.1.renders then (false, 0) else if opens then (true, s.2 + q.2) else (false, 0)

theorem window_held : (([(⟨false, false⟩, 3), (⟨true, false⟩, 2), (⟨false, false⟩, 4)] :
    List (Page × Nat)).foldl heldStep (false, 0)) = (true, 6) ∧
    (([(⟨true, false⟩, 2), (⟨false, true⟩, 4)] : List (Page × Nat)).foldl heldStep (false, 0)) =
      (false, 0) := by decide

end Window

end Embedded.Snapshot
