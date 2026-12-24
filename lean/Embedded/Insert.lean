/-!
# A pure record's push: what its crossing reads and writes, each counter filed once

The model of the crossing of a record that holds no collaborative field (`component/crossing.ts`,
`Cross.run`), against `docs/spec/sync/push.yaml, Behind` and `docs/spec/fields/log.yaml, Hold`.
Today such a push makes ten index ranges in its crossing and writes `2 + 2n` documents for `n`
inserts; plain Convex writes `n`. This model is the design that takes it to `4 + r` ranges for `r`
runs of minted ids and `1 + n + r` documents, and proves each read it skips could only have come
back empty.

- **Counters** (`Log`), for normal contiguous admission. A writer's admission row files counter
  `ready` and no other. There the record runs, or the gate stops it without filing (a clock or
  sealed stop: `stopped_writes_nothing`). A record that runs files its counter whether its handler
  returned or it was refused, and a refusal files its receipt alone, no frame and no row
  (`refused_receipt_only`). A lower counter is answered from its receipt and writes nothing
  (`resend_writes_nothing`), a higher one `behind`. The counters filed are exactly those below
  `ready`, each once (`filed_exact`, `filed_once`), whatever the device resends (`run_inv`). A
  replay's first record admitted past counters a rotation lost (admission.yaml, Gap) leaves those
  counters unfiled; the filing theorems do not cover it, and the read skips below hold for it
  (`admit`, `admit_fence`).
- **Room frames** (`docs/spec/sync/peers.yaml, Filed`). A held field's fold ranks the one record
  its crossing carries by the reference in that record's room frame. A row a frame (`Framed`), read
  back by the record's counter, answers every fold of every run of pushes what the crossing's own
  frames answer (`carried_exact`): a counter is filed once, so the read finds the rows its own
  transaction wrote and no other (`tabled_reads_own`). The rows are one a frame for ever
  (`tabled_grows`) and no later push reads one, so none is kept: a push of `f` frames reads and
  writes `f` documents less (`frame_cost`). A fold that ranked an earlier record would need them
  (`earlier_needs_row`).
- **Claims** (`docs/spec/sync/peers.yaml, Superseded`). A `superseded` or `passed` row naming the
  writer's counter is written by another writer's push, which raises a mark on the claimed
  writer's own admission row past the counter. Every path that creates the row primes the mark
  from both tables' greatest counters, one `by_claimed` read each (`Mark.step_inv`); primed from
  one table it skips a claim the other filed first (`one_table_misses`). A record's two
  `by_digest` reads run only at a counter below the mark (`mark_skip`). A moved record's frame
  signs its predecessor's writer and counter while it files under the successor's, so its reads
  always run (`moved_unbounded`).
- **Receipt pages** (`docs/spec/mutations/admission.yaml, Retired`). The writer's own transactions
  write its pages, raising a mark on its row; the `Retired` read of pages past `retiredThrough`
  runs only below the mark (`Mark`, `mark_skip`).
- **The writer's own `passed` rows** (`#taken`). Only its own pushes file them, so a flag on its row
  that only they raise, and only a read finding none lowers, skips the read when it is down
  (`Gate.skip_exact`).
- **Forwarded receipts and amends** (admission.yaml, Twice and Amended) keep their reads: they are
  filed outside the writer's push, and the edit slice deletes what files them.
- **Mints** (`docs/spec/sync/push.yaml, Chained`; `docs/spec/fields/lineage.yaml, Filed`;
  `docs/spec/sync/retention.yaml, Lineage`). A maximal run of consecutive counters a record claims
  under one table and prefix is filed as documents of at most `block` (32) ids, each keyed by its
  last counter, in place of one a claim. The block is the layout's, never a limit: a longer run is
  filed as the next document (`blocks`, `blocks_within`). The index read `last ≥ lo ∧ last ≤ hi +
  31`, ascending, first (`nextIn`), bounded by the block's width, decides a run's overlap exactly
  as the per-key reads: the run overlaps exactly when the block it finds starts at or before `hi`
  (`check_next`). It may find a block starting past `hi`, another writer's under a shared prefix
  (E5's gap, the example), which is read and charged but no overlap, so each run reads at most one
  document (`one_candidate`), and a run past every run its writer filed reads none
  (`next_above`). Its read set is the keys from `lo` to the block it finds, or to `hi + 31`. Filing
  a free run's blocks keeps the runs apart and every counter it claimed reads the id it took
  (`blocks_file`), a run of 33 is two documents and both edges of the split read their own ids
  (the examples), and a lookup of a counter no run holds reads none (`lookup_last_none`). Keyed by
  the first counter instead (`last`, `check_exact`, `lookup_exact`), the claim's read returns the
  writer's previous run, a document every push would read. `Embedded.Mints` shows a high-water
  counter cannot replace the read; this keeps the read.
- **Cost** (`Cost`). With every skip taken, a pure push of `n` inserts in `r` mints documents
  (one a run of at most 32) makes `4 + r`
  ranges, reads `3 + r` documents and writes `1 + n + r` (`gated_cost`), against `9 + r`,
  `4 + n` and `2 + 2n` today (`today`, measured on main 4ccd464d): five ranges, `n + 1 - r` writes and
  `n + 1 - r` reads fewer (`saved`).
-/

namespace Embedded.Insert

/-! ## Counters -/

/-- What a push is answered. -/
inductive Answer
  | filed
  | stopped
  | resent
  | behind
deriving DecidableEq

/-- What the admission decides for the record at its next counter: it runs, or the gate stops it
there without filing (a clock or sealed stop). A replay's first record admitted past counters a
rotation lost (`docs/spec/mutations/admission.yaml, Gap`) is `admit`, below. -/
inductive Admit
  | runs
  | stops
deriving DecidableEq

/-- How a record that runs ends: its handler returned and its run writes its rows and frames, or it
was refused and files its receipt alone. -/
inductive Ends
  | ran
  | refused
deriving DecidableEq

/-- A writer's admission row as a pure push reads it: `ready` is `readyThrough + 1`, `filed` the
counters its pushes filed, newest first, `frames` the counters its `roomRecords` rows name, and
`rows` the counters whose run wrote rows. -/
structure Log where
  ready : Nat
  filed : List Nat
  frames : List Nat
  rows : List Nat

/-- Any admission of record `c` at or past `ready`: the next counter, or a replay's first record
admitted past counters lost to a rotation (`docs/spec/mutations/admission.yaml, Gap`), which
files it and leaves those counters unfiled. -/
def admit (s : Log) (c : Nat) (e : Ends) : Log :=
  match e with
  | .ran => { ready := c + 1, filed := c :: s.filed, frames := c :: s.frames, rows := c :: s.rows }
  | .refused => { s with ready := c + 1, filed := c :: s.filed }

/-- The crossing of record `c`: at `ready` it runs and files, or the gate stops it; below, its
receipt answers; above, `behind`. -/
def push (s : Log) (c : Nat) (d : Admit) (e : Ends) : Log × Answer :=
  if c = s.ready then
    match d with
    | .stops => (s, .stopped)
    | .runs => (admit s c e, .filed)
  else if c < s.ready then (s, .resent)
  else (s, .behind)

def Log.Inv (s : Log) : Prop :=
  s.filed = (List.range s.ready).reverse ∧ (∀ c ∈ s.frames, c < s.ready) ∧ ∀ c ∈ s.rows, c < s.ready

theorem Log.empty_inv : Log.Inv ⟨0, [], [], []⟩ := by
  simp [Log.Inv]

theorem push_inv (s : Log) (c : Nat) (d : Admit) (e : Ends) (h : s.Inv) : (push s c d e).1.Inv := by
  obtain ⟨hf, hr, hw⟩ := h
  unfold push
  by_cases q : c = s.ready
  · subst q
    have hs : s.filed = (List.range s.ready).reverse := hf
    cases d <;> cases e <;> simp only [ite_true, admit]
    · show s.ready :: s.filed = (List.range (s.ready + 1)).reverse ∧
          (∀ x ∈ s.ready :: s.frames, x < s.ready + 1) ∧ ∀ x ∈ s.ready :: s.rows, x < s.ready + 1
      refine ⟨?_, ?_, ?_⟩
      · rw [List.range_succ, List.reverse_append, hs]
        rfl
      · intro x hx
        rcases List.mem_cons.mp hx with rfl | hx
        · omega
        · have := hr x hx
          omega
      · intro x hx
        rcases List.mem_cons.mp hx with rfl | hx
        · omega
        · have := hw x hx
          omega
    · show s.ready :: s.filed = (List.range (s.ready + 1)).reverse ∧
          (∀ x ∈ s.frames, x < s.ready + 1) ∧ ∀ x ∈ s.rows, x < s.ready + 1
      refine ⟨?_, ?_, ?_⟩
      · rw [List.range_succ, List.reverse_append, hs]
        rfl
      · intro x hx
        have := hr x hx
        omega
      · intro x hx
        have := hw x hx
        omega
    · exact ⟨hf, hr, hw⟩
    · exact ⟨hf, hr, hw⟩
  · by_cases l : c < s.ready
    · simp only [q, l, ite_false, ite_true]
      exact ⟨hf, hr, hw⟩
    · simp only [q, l, ite_false]
      exact ⟨hf, hr, hw⟩

/-- A refusal files its receipt alone: no frame, no row. -/
theorem refused_receipt_only (s : Log) :
    (push s s.ready .runs .refused).1.frames = s.frames ∧
      (push s s.ready .runs .refused).1.rows = s.rows ∧
      (push s s.ready .runs .refused).1.ready = s.ready + 1 := by
  simp [push, admit]

/-- A record the gate stops at its next counter writes nothing and files nothing. -/
theorem stopped_writes_nothing (s : Log) (e : Ends) : push s s.ready .stops e = (s, .stopped) := by
  simp [push]

/-- Every resend of a filed counter writes nothing. -/
theorem resend_writes_nothing (s : Log) (c : Nat) (d : Admit) (e : Ends) (h : c < s.ready) :
    push s c d e = (s, .resent) := by
  unfold push
  have : c ≠ s.ready := by omega
  simp [this, h]

/-- The counters filed are exactly those below `ready`: nothing pushed below it is lost. -/
theorem filed_exact (s : Log) (h : s.Inv) (c : Nat) : c ∈ s.filed ↔ c < s.ready := by
  rw [h.1, List.mem_reverse, List.mem_range]

/-- No counter is filed twice. -/
theorem filed_once (s : Log) (h : s.Inv) : s.filed.Nodup := by
  rw [h.1]
  unfold List.Nodup
  rw [List.pairwise_reverse]
  exact List.nodup_range.imp fun h e => h e.symm

/-- Pushes in any order, resends, stops and refusals among them, keep both. -/
def run (s : Log) : List (Nat × Admit × Ends) → Log
  | [] => s
  | (c, d, e) :: cs => run (push s c d e).1 cs

theorem run_inv (s : Log) (cs : List (Nat × Admit × Ends)) (h : s.Inv) : (run s cs).Inv := by
  induction cs generalizing s with
  | nil => exact h
  | cons x cs ih =>
    obtain ⟨c, d, e⟩ := x
    exact ih _ (push_inv s c d e h)

/-- No frame or row names a counter at or past `ready`; Gap admissions included. -/
def Fence (s : Log) : Prop := (∀ c ∈ s.frames, c < s.ready) ∧ ∀ c ∈ s.rows, c < s.ready

/-- A replay's first record admitted past a lost counter files itself and not the lost one,
whether it ran or was refused. -/
theorem admit_files_past_gap :
    let s : Log := ⟨3, [2, 1, 0], [], []⟩
    (4 ∈ (admit s 4 .ran).filed ∧ 3 ∉ (admit s 4 .ran).filed) ∧
      (4 ∈ (admit s 4 .refused).filed ∧ 3 ∉ (admit s 4 .refused).filed) := by
  decide

theorem admit_fence (s : Log) (c : Nat) (e : Ends) (hc : s.ready ≤ c) (h : Fence s) :
    Fence (admit s c e) := by
  obtain ⟨hr, hw⟩ := h
  cases e
  · refine ⟨?_, ?_⟩
    · intro x hx
      show x < c + 1
      rcases List.mem_cons.mp hx with rfl | hx
      · omega
      · have := hr x hx
        omega
    · intro x hx
      show x < c + 1
      rcases List.mem_cons.mp hx with rfl | hx
      · omega
      · have := hw x hx
        omega
  · refine ⟨fun x hx => ?_, fun x hx => ?_⟩
    · have := hr x hx
      show x < c + 1
      omega
    · have := hw x hx
      show x < c + 1
      omega

theorem Inv.fence (s : Log) (h : s.Inv) : Fence s := h.2

/-- The counter an admission files has no `roomRecords` row before it, Gap admissions included:
the `by_record` read is empty. -/
theorem frames_unfiled (s : Log) (h : Fence s) (c : Nat) (hc : s.ready ≤ c) : c ∉ s.frames := by
  intro m
  have := h.1 c m
  omega

/-! ## Room frames: a fold reads its own crossing's -/

/-- One writer's admission with a row a frame: `ready` as `Log` has it, and each frame filed under
its record's counter, oldest first. -/
structure Framed (F : Type) where
  ready : Nat
  table : List (Nat × F)

/-- What a crossing carries: its record's counter, that record's verified frames and the held fields
of a room row it wrote. A refusal carries neither frames nor fields. -/
structure Call (F : Type) where
  counter : Nat
  frames : List F
  fields : Nat

/-- The `by_record` read: the frames filed under a counter. -/
def framesAt {F : Type} (t : List (Nat × F)) (c : Nat) : List F :=
  (t.filter (·.1 = c)).map (·.2)

/-- A crossing that files a row a frame, and what each held field's fold reads back. A counter below
`ready` is answered from its receipt and folds nothing. -/
def tabled {F : Type} (s : Framed F) (x : Call F) : Framed F × List (List F) :=
  if x.counter < s.ready then (s, [])
  else
    let t := s.table ++ x.frames.map (x.counter, ·)
    (⟨x.counter + 1, t⟩, List.replicate x.fields (framesAt t x.counter))

/-- The same crossing filing no row, each fold handed the crossing's own frames. -/
def carried {F : Type} (ready : Nat) (x : Call F) : Nat × List (List F) :=
  if x.counter < ready then (ready, []) else (x.counter + 1, List.replicate x.fields x.frames)

def Framed.Fence {F : Type} (s : Framed F) : Prop := ∀ r ∈ s.table, r.1 < s.ready

theorem framesAt_unfiled {F : Type} (t : List (Nat × F)) (c : Nat) (h : ∀ r ∈ t, r.1 < c) :
    framesAt t c = [] := by
  have : t.filter (·.1 = c) = [] := by
    rw [List.filter_eq_nil_iff]
    intro r hr
    have := h r hr
    simp only [decide_eq_true_eq]
    omega
  simp [framesAt, this]

theorem framesAt_own {F : Type} (c : Nat) (fs : List F) : framesAt (fs.map (c, ·)) c = fs := by
  induction fs with
  | nil => rfl
  | cons f fs ih => simpa [framesAt] using ih

/-- The read a fold makes finds its own transaction's rows and no other's. -/
theorem tabled_reads_own {F : Type} (s : Framed F) (h : s.Fence) (c : Nat) (hc : s.ready ≤ c)
    (fs : List F) : framesAt (s.table ++ fs.map (c, ·)) c = fs := by
  have := framesAt_unfiled s.table c fun r hr => Nat.lt_of_lt_of_le (h r hr) hc
  have own := framesAt_own c fs
  simp only [framesAt] at this own ⊢
  rw [List.filter_append, List.map_append, this, own, List.nil_append]

theorem tabled_fence {F : Type} (s : Framed F) (x : Call F) (h : s.Fence) :
    (tabled s x).1.Fence := by
  unfold tabled
  by_cases l : x.counter < s.ready
  · simpa [l] using h
  · simp only [l, ite_false]
    intro r hr
    rcases List.mem_append.mp hr with hr | hr
    · have := h r hr
      show r.1 < x.counter + 1
      omega
    · obtain ⟨f, _, rfl⟩ := List.mem_map.mp hr
      exact Nat.lt_succ_self _

/-- What the folds of a run of pushes read, in order, with a row a frame. -/
def tabledRun {F : Type} (s : Framed F) : List (Call F) → List (List (List F))
  | [] => []
  | x :: xs => (tabled s x).2 :: tabledRun (tabled s x).1 xs

/-- What they are handed with none. -/
def carriedRun {F : Type} (ready : Nat) : List (Call F) → List (List (List F))
  | [] => []
  | x :: xs => (carried ready x).2 :: carriedRun (carried ready x).1 xs

/-- Every fold of every run, resends, refusals and Gap admissions among its pushes, is handed what
it read back, for records that carry one frame a room, sent once or repeated: a record carrying two
that differ is refused (`docs/spec/sync/peers.yaml, Verified`), and is no call here. -/
theorem carried_exact {F : Type} (s : Framed F) (h : s.Fence) (xs : List (Call F)) :
    tabledRun s xs = carriedRun s.ready xs := by
  induction xs generalizing s with
  | nil => rfl
  | cons x xs ih =>
    have same : (tabled s x).2 = (carried s.ready x).2 ∧
        (tabled s x).1.ready = (carried s.ready x).1 := by
      unfold tabled carried
      by_cases l : x.counter < s.ready
      · simp [l]
      · simp only [l, ite_false, and_true]
        rw [tabled_reads_own s h x.counter (by omega) x.frames]
    simp only [tabledRun, carriedRun]
    rw [ih _ (tabled_fence s x h), same.1, same.2]

/-- Each filed push leaves its frames' rows for ever. -/
theorem tabled_grows {F : Type} (s : Framed F) (x : Call F) (h : s.ready ≤ x.counter) :
    (tabled s x).1.table.length = s.table.length + x.frames.length := by
  have : ¬x.counter < s.ready := by omega
  simp [tabled, this]

/-- A fold that ranked a record of an earlier crossing could not be handed its frames: the rule
stands on a crossing folding the one record it carries (`docs/spec/sync/push.yaml, Batch`), and the
component refuses any other as an invariant broken, never ranking it unframed. -/
theorem earlier_needs_row :
    let s := (tabled (tabled ⟨0, []⟩ ⟨0, ["a"], 1⟩).1 ⟨1, ["b"], 1⟩).1
    framesAt s.table 0 = ["a"] ∧ (carried 1 ⟨1, ["b"], 1⟩).2 = [["b"]] := by
  decide

/-! ## Marks: a maximum on the writer's own row -/

/-- One past the greatest of `l`. -/
def top : List Nat → Nat
  | [] => 0
  | c :: cs => max (c + 1) (top cs)

theorem lt_top (l : List Nat) (c : Nat) (h : c ∈ l) : c < top l := by
  induction l with
  | nil => simp at h
  | cons x xs ih =>
    simp only [List.mem_cons] at h
    simp only [top]
    rcases h with rfl | h
    · omega
    · have := ih h
      omega

/-- Counters in the writer's rows of two tables, whether its admission row exists, and the row's
mark: one past the greatest counter it has seen filed in either. For claims, the tables are
`superseded` and `passed` read by `by_claimed`; for receipt pages, `receipts` by `through` alone. -/
structure Mark where
  row : Bool
  one : List Nat
  two : List Nat
  mark : Nat

inductive Table
  | one
  | two
deriving DecidableEq

inductive MarkOp
  /-- Anyone files counter `c` in a table; once the row exists, the filing raises the mark. -/
  | add (t : Table) (c : Nat)
  /-- A row deleted; the mark stays. -/
  | drop (t : Table) (c : Nat)
  /-- The row is created, on any path: the mark is primed from both tables' greatest counters,
  one `by_claimed` read each, descending, first. -/
  | create

def Mark.step (s : Mark) : MarkOp → Mark
  | .add t c =>
    let m := if s.row then max s.mark (c + 1) else s.mark
    match t with
    | .one => { s with one := c :: s.one, mark := m }
    | .two => { s with two := c :: s.two, mark := m }
  | .drop .one c => { s with one := s.one.erase c }
  | .drop .two c => { s with two := s.two.erase c }
  | .create => if s.row then s else { s with row := true, mark := max (top s.one) (top s.two) }

def Mark.Inv (s : Mark) : Prop := s.row = true → ∀ c, c ∈ s.one ∨ c ∈ s.two → c < s.mark

theorem Mark.step_inv (s : Mark) (o : MarkOp) (h : s.Inv) : (s.step o).Inv := by
  cases o with
  | add t c =>
    intro hr x hx
    have r : s.row = true := by cases t <;> simpa [Mark.step] using hr
    cases t with
    | one =>
      simp only [Mark.step, r, ite_true] at hx ⊢
      rcases hx with hx | hx
      · rcases List.mem_cons.mp hx with rfl | hx
        · omega
        · have := h r x (Or.inl hx)
          omega
      · have := h r x (Or.inr hx)
        omega
    | two =>
      simp only [Mark.step, r, ite_true] at hx ⊢
      rcases hx with hx | hx
      · have := h r x (Or.inl hx)
        omega
      · rcases List.mem_cons.mp hx with rfl | hx
        · omega
        · have := h r x (Or.inr hx)
          omega
  | drop t c =>
    intro hr x hx
    cases t with
    | one =>
      simp only [Mark.step] at hr hx ⊢
      rcases hx with hx | hx
      · exact h hr x (Or.inl (List.mem_of_mem_erase hx))
      · exact h hr x (Or.inr hx)
    | two =>
      simp only [Mark.step] at hr hx ⊢
      rcases hx with hx | hx
      · exact h hr x (Or.inl hx)
      · exact h hr x (Or.inr (List.mem_of_mem_erase hx))
  | create =>
    simp only [Mark.step]
    by_cases r : s.row = true
    · simp only [r, ite_true]
      exact h
    · simp only [r, ite_false, Bool.false_eq_true]
      intro _ x hx
      show x < max (top s.one) (top s.two)
      change x ∈ s.one ∨ x ∈ s.two at hx
      rcases hx with hx | hx
      · have := lt_top _ x hx
        omega
      · have := lt_top _ x hx
        omega

/-- At or past the mark, neither table holds the counter: the reads are empty. -/
theorem mark_skip (s : Mark) (h : s.Inv) (hr : s.row = true) (c : Nat) (hc : s.mark ≤ c) :
    c ∉ s.one ∧ c ∉ s.two := by
  refine ⟨fun m => ?_, fun m => ?_⟩
  · have := h hr c (Or.inl m)
    omega
  · have := h hr c (Or.inr m)
    omega

/-- Primed from one table alone, the mark skips a claim the other filed before the row existed. -/
theorem one_table_misses :
    let s : Mark := Mark.step ⟨false, [], [], 0⟩ (.add .two 5)
    let primed : Mark := { s with row := true, mark := top s.one }
    5 ∈ primed.two ∧ primed.mark ≤ 5 := by
  decide

/-- A moved record's frame signs its predecessor's writer and counter and files under its
successor's: the predecessor's claims are not the successor's, so the successor's mark says
nothing of them and the digest reads stay. -/
theorem moved_unbounded :
    let successor : Mark := ⟨true, [], [], 0⟩
    let predecessor : Mark := Mark.step ⟨true, [], [], 0⟩ (.add .one 3)
    successor.mark ≤ 3 ∧ 3 ∈ predecessor.one := by
  decide

/-! ## The writer's own passed rows: a flag -/

/-- The `passed` rows a writer's own pushes filed (`Rooms.claim`, `Rooms.pass`), which `#taken`
reads in full: whether its row exists, its entries, and the row's flag. Only the writer's own
transactions raise or lower it; another writer's `supersede` or `release` deletes entries and
leaves it up, costing one empty read later. -/
structure Gate where
  row : Bool
  entries : Nat
  flag : Bool

inductive GateOp
  /-- The writer's push files an entry, raising the flag once its row exists. -/
  | add
  /-- An entry deleted, by anyone; the flag stays. -/
  | remove
  /-- The owner's first push creates its row, reading the set once. -/
  | create
  /-- The owner's push reads the set because the flag is up, and lowers it if it is empty. -/
  | read

def Gate.step (g : Gate) : GateOp → Gate
  | .add => { g with entries := g.entries + 1, flag := g.flag || g.row }
  | .remove => { g with entries := g.entries - 1 }
  | .create => if g.row then g else { g with row := true, flag := decide (0 < g.entries) }
  | .read => if g.row = true ∧ g.entries = 0 then { g with flag := false } else g

def Gate.Inv (g : Gate) : Prop := g.row = true → 0 < g.entries → g.flag = true

theorem Gate.step_inv (g : Gate) (o : GateOp) (h : g.Inv) : (g.step o).Inv := by
  cases o with
  | add =>
    intro hr _
    simp only [Gate.step] at hr ⊢
    simp [hr]
  | remove =>
    intro hr hp
    simp only [Gate.step] at hr hp ⊢
    exact h hr (by omega)
  | create =>
    simp only [Gate.step]
    by_cases r : g.row = true
    · simp only [r, ite_true]
      exact h
    · simp only [r, ite_false, Bool.false_eq_true]
      intro _ hp
      simpa using hp
  | read =>
    simp only [Gate.step]
    by_cases c : g.row = true ∧ g.entries = 0
    · simp only [c, and_self, ite_true]
      intro _ hp
      simp only at hp
      omega
    · simp only [c, ite_false]
      exact h

/-- A push that finds the flag down skips a read that would have found nothing. -/
theorem Gate.skip_exact (g : Gate) (h : g.Inv) (hr : g.row = true) (hf : g.flag = false) :
    g.entries = 0 := by
  cases e : g.entries with
  | zero => rfl
  | succ n =>
    have := h hr (by omega)
    rw [hf] at this
    cases this

/-! ## Mints: one document a run -/

/-- A run of consecutive counters one record claimed under one table and prefix: its first
counter and the hosted ids its inserts took, in counter order. -/
structure Run where
  lo : Nat
  ids : List Nat
deriving DecidableEq

/-- Runs that share no counter. -/
def Apart (rs : List Run) : Prop :=
  ∀ r ∈ rs, ∀ s ∈ rs, r ≠ s → r.lo + r.ids.length ≤ s.lo ∨ s.lo + s.ids.length ≤ r.lo

def Filled (rs : List Run) : Prop := ∀ r ∈ rs, 0 < r.ids.length

/-- The index read `by_table_and_prefix_and_counter`, `counter ≤ x`, descending, first. -/
def last (x : Nat) : List Run → Option Run
  | [] => none
  | r :: rs =>
    match last x rs with
    | none => if r.lo ≤ x then some r else none
    | some b => if r.lo ≤ x ∧ b.lo < r.lo then some r else some b

theorem last_mem (x : Nat) (rs : List Run) (b : Run) (h : last x rs = some b) :
    b ∈ rs ∧ b.lo ≤ x := by
  induction rs generalizing b with
  | nil => simp [last] at h
  | cons r rs ih =>
    simp only [last] at h
    cases e : last x rs with
    | none =>
      rw [e] at h
      by_cases l : r.lo ≤ x
      · simp only [l, ite_true, Option.some.injEq] at h
        subst h
        exact ⟨List.mem_cons_self .., l⟩
      · simp [l] at h
    | some c =>
      rw [e] at h
      obtain ⟨cm, cl⟩ := ih c e
      by_cases l : r.lo ≤ x ∧ c.lo < r.lo
      · simp only [l, and_self, ite_true, Option.some.injEq] at h
        subst h
        exact ⟨List.mem_cons_self .., l.1⟩
      · simp only [l, ite_false, Option.some.injEq] at h
        subst h
        exact ⟨List.mem_cons_of_mem _ cm, cl⟩

theorem last_max (x : Nat) (rs : List Run) (r : Run) (m : r ∈ rs) (l : r.lo ≤ x) :
    ∃ b, last x rs = some b ∧ r.lo ≤ b.lo := by
  induction rs with
  | nil => simp at m
  | cons s rs ih =>
    simp only [last]
    simp only [List.mem_cons] at m
    cases e : last x rs with
    | none =>
      rcases m with rfl | m
      · exact ⟨r, by simp [l], Nat.le_refl _⟩
      · obtain ⟨b, hb, _⟩ := ih m
        rw [e] at hb
        cases hb
    | some c =>
      by_cases g : s.lo ≤ x ∧ c.lo < s.lo
      · refine ⟨s, by simp [g], ?_⟩
        rcases m with rfl | m
        · exact Nat.le_refl _
        · obtain ⟨b, hb, hl⟩ := ih m
          rw [e] at hb
          cases hb
          omega
      · refine ⟨c, by simp [g], ?_⟩
        rcases m with rfl | m
        · have := (last_mem x rs c e).2
          omega
        · obtain ⟨b, hb, hl⟩ := ih m
          rw [e] at hb
          cases hb
          exact hl

/-- Run `r` holds a counter of `[lo, hi]`. -/
def Overlaps (r : Run) (lo hi : Nat) : Prop := r.lo ≤ hi ∧ lo < r.lo + r.ids.length

/-- The one read decides a run's claim as the per-key reads do. -/
theorem check_exact (rs : List Run) (ha : Apart rs) (hf : Filled rs) (lo hi : Nat) :
    (∃ r ∈ rs, Overlaps r lo hi) ↔ ∃ b, last hi rs = some b ∧ lo < b.lo + b.ids.length := by
  constructor
  · rintro ⟨r, m, rl, rh⟩
    obtain ⟨b, hb, le⟩ := last_max hi rs r m rl
    refine ⟨b, hb, ?_⟩
    have bm := (last_mem hi rs b hb).1
    by_cases e : b = r
    · subst e
      exact rh
    · have := hf b bm
      rcases ha b bm r m e with s | s <;> omega
  · rintro ⟨b, hb, h⟩
    obtain ⟨bm, bl⟩ := last_mem hi rs b hb
    exact ⟨b, bm, bl, h⟩

/-- A run filed where the read found no overlap keeps the runs apart. -/
theorem file_apart (rs : List Run) (ha : Apart rs) (hf : Filled rs) (r : Run)
    (hr : 0 < r.ids.length) (free : ∀ s ∈ rs, ¬Overlaps s r.lo (r.lo + r.ids.length - 1)) :
    Apart (r :: rs) ∧ Filled (r :: rs) := by
  have sep : ∀ s ∈ rs, r.lo + r.ids.length ≤ s.lo ∨ s.lo + s.ids.length ≤ r.lo := by
    intro s m
    have := free s m
    unfold Overlaps at this
    omega
  refine ⟨?_, ?_⟩
  · intro a am b bm ne
    simp only [List.mem_cons] at am bm
    rcases am with rfl | am <;> rcases bm with rfl | bm
    · exact absurd rfl ne
    · exact sep b bm
    · rcases sep a am with s | s <;> omega
    · exact ha a am b bm ne
  · intro s m
    simp only [List.mem_cons] at m
    rcases m with rfl | m
    · exact hr
    · exact hf s m

/-- A minted id's hosted row: the run the descending read finds, if it holds the counter. -/
def lookup (rs : List Run) (k : Nat) : Option Nat :=
  match last k rs with
  | some b => if k < b.lo + b.ids.length then b.ids[k - b.lo]? else none
  | none => none

theorem lookup_exact (rs : List Run) (ha : Apart rs) (hf : Filled rs) (r : Run) (m : r ∈ rs)
    (k : Nat) (lk : r.lo ≤ k) (hk : k < r.lo + r.ids.length) : lookup rs k = r.ids[k - r.lo]? := by
  obtain ⟨b, hb, le⟩ := last_max k rs r m lk
  obtain ⟨bm, bl⟩ := last_mem k rs b hb
  have e : b = r := by
    apply Classical.byContradiction
    intro ne
    have := hf b bm
    rcases ha b bm r m ne with s | s <;> omega
  subst e
  simp [lookup, hb, hk]

theorem lookup_none (rs : List Run) (k : Nat)
    (h : ∀ r ∈ rs, ¬(r.lo ≤ k ∧ k < r.lo + r.ids.length)) : lookup rs k = none := by
  unfold lookup
  cases e : last k rs with
  | none => rfl
  | some b =>
    obtain ⟨bm, bl⟩ := last_mem k rs b e
    have := h b bm
    simp only
    have : ¬k < b.lo + b.ids.length := fun l => this ⟨bl, l⟩
    simp [this]

/-! ## Mints keyed by their last counter, in blocks of 32 -/

/-- One past a run's last counter. -/
def ends (r : Run) : Nat := r.lo + r.ids.length

/-- The index read `by_table_and_prefix_and_last`, `last ≥ x`, ascending, first: the run whose last
counter is the least at or past `x`. -/
def next (x : Nat) : List Run → Option Run
  | [] => none
  | r :: rs =>
    match next x rs with
    | none => if x < ends r then some r else none
    | some b => if x < ends r ∧ ends r < ends b then some r else some b

theorem next_mem (x : Nat) (rs : List Run) (b : Run) (h : next x rs = some b) :
    b ∈ rs ∧ x < ends b := by
  induction rs generalizing b with
  | nil => simp [next] at h
  | cons r rs ih =>
    simp only [next] at h
    cases e : next x rs with
    | none =>
      rw [e] at h
      by_cases l : x < ends r
      · simp only [l, ite_true, Option.some.injEq] at h
        subst h
        exact ⟨List.mem_cons_self .., l⟩
      · simp [l] at h
    | some c =>
      rw [e] at h
      obtain ⟨cm, cl⟩ := ih c e
      by_cases l : x < ends r ∧ ends r < ends c
      · simp only [l, and_self, ite_true, Option.some.injEq] at h
        subst h
        exact ⟨List.mem_cons_self .., l.1⟩
      · simp only [l, ite_false, Option.some.injEq] at h
        subst h
        exact ⟨List.mem_cons_of_mem _ cm, cl⟩

theorem next_min (x : Nat) (rs : List Run) (r : Run) (m : r ∈ rs) (l : x < ends r) :
    ∃ b, next x rs = some b ∧ ends b ≤ ends r := by
  induction rs with
  | nil => simp at m
  | cons s rs ih =>
    simp only [next]
    simp only [List.mem_cons] at m
    cases e : next x rs with
    | none =>
      rcases m with rfl | m
      · exact ⟨r, by simp [l], Nat.le_refl _⟩
      · obtain ⟨b, hb, _⟩ := ih m
        rw [e] at hb
        cases hb
    | some c =>
      by_cases g : x < ends s ∧ ends s < ends c
      · refine ⟨s, by simp [g], ?_⟩
        rcases m with rfl | m
        · exact Nat.le_refl _
        · obtain ⟨b, hb, hl⟩ := ih m
          rw [e] at hb
          cases hb
          omega
      · refine ⟨c, by simp [g], ?_⟩
        rcases m with rfl | m
        · have := (next_mem x rs c e).2
          omega
        · obtain ⟨b, hb, hl⟩ := ih m
          rw [e] at hb
          cases hb
          exact hl

/-- The ids a mints document holds at most: a block of the layout, never a limit on a record. -/
def block : Nat := 32

/-- Runs of at most `block` ids, as the layout files them. -/
def Blocked (rs : List Run) : Prop := ∀ r ∈ rs, r.ids.length ≤ block

/-- The index read `last ≥ x ∧ last < y`, ascending, first: the run of least last counter in
`[x, y)`. Its read set is the keys from `x` to the run it finds, or to `y` where it finds none. -/
def nextIn (x y : Nat) (rs : List Run) : Option Run :=
  match next x rs with
  | some b => if ends b ≤ y then some b else none
  | none => none

theorem nextIn_mem (x y : Nat) (rs : List Run) (b : Run) (h : nextIn x y rs = some b) :
    b ∈ rs ∧ x < ends b ∧ ends b ≤ y := by
  unfold nextIn at h
  cases e : next x rs with
  | none => rw [e] at h; cases h
  | some c =>
    rw [e] at h
    by_cases l : ends c ≤ y
    · simp only [l, ite_true, Option.some.injEq] at h
      subst h
      exact ⟨(next_mem x rs c e).1, (next_mem x rs c e).2, l⟩
    · simp [l] at h

theorem nextIn_min (x y : Nat) (rs : List Run) (r : Run) (m : r ∈ rs) (l : x < ends r)
    (u : ends r ≤ y) : ∃ b, nextIn x y rs = some b ∧ ends b ≤ ends r := by
  obtain ⟨b, hb, le⟩ := next_min x rs r m l
  exact ⟨b, by simp [nextIn, hb, show ends b ≤ y by omega], le⟩

/-- One read a run, so at most one document a run, whatever it finds. -/
theorem one_candidate (x y : Nat) (rs : List Run) : (nextIn x y rs).toList.length ≤ 1 := by
  cases nextIn x y rs <;> simp

/-- A writer mints its counters upward, so a run past every run it filed reads no document. -/
theorem next_above (rs : List Run) (lo y : Nat) (h : ∀ r ∈ rs, ends r ≤ lo) :
    nextIn lo y rs = none := by
  cases e : nextIn lo y rs with
  | none => rfl
  | some b =>
    obtain ⟨bm, bl, -⟩ := nextIn_mem lo y rs b e
    have := h b bm
    omega

/-- Keyed by the last counter and bounded by the block, the one read decides a run's claim as the
per-key reads do: the run overlaps a filed run exactly when the read finds one starting at or
before its last counter. A run it finds starting past that is read, but no overlap. -/
theorem check_next (rs : List Run) (ha : Apart rs) (hf : Filled rs) (hb : Blocked rs)
    (lo hi : Nat) :
    (∃ r ∈ rs, Overlaps r lo hi) ↔ ∃ b, nextIn lo (hi + block) rs = some b ∧ b.lo ≤ hi := by
  constructor
  · rintro ⟨r, m, rl, rh⟩
    have := hb r m
    obtain ⟨b, hb', le⟩ := nextIn_min lo (hi + block) rs r m (by unfold ends; omega)
      (by unfold ends; omega)
    refine ⟨b, hb', ?_⟩
    have bm := (nextIn_mem _ _ rs b hb').1
    by_cases e : b = r
    · subst e
      exact rl
    · have := hf b bm
      unfold ends at le
      rcases ha b bm r m e with s | s <;> omega
  · rintro ⟨b, hb', h⟩
    obtain ⟨bm, bl, -⟩ := nextIn_mem _ _ rs b hb'
    exact ⟨b, bm, h, bl⟩

/-- A minted id's hosted row: the run the bounded read finds, if it holds the counter. -/
def lookupLast (rs : List Run) (k : Nat) : Option Nat :=
  match nextIn k (k + block) rs with
  | some b => if b.lo ≤ k then b.ids[k - b.lo]? else none
  | none => none

theorem lookup_last_exact (rs : List Run) (ha : Apart rs) (hf : Filled rs) (hb : Blocked rs)
    (r : Run) (m : r ∈ rs) (k : Nat) (lk : r.lo ≤ k) (hk : k < ends r) :
    lookupLast rs k = r.ids[k - r.lo]? := by
  have := hb r m
  obtain ⟨b, hb', le⟩ := nextIn_min k (k + block) rs r m hk (by unfold ends at hk ⊢; omega)
  obtain ⟨bm, bl, -⟩ := nextIn_mem _ _ rs b hb'
  have e : b = r := by
    apply Classical.byContradiction
    intro ne
    have := hf b bm
    unfold ends at le bl hk
    rcases ha b bm r m ne with s | s <;> omega
  subst e
  simp [lookupLast, hb', lk]

theorem lookup_last_none (rs : List Run) (k : Nat)
    (h : ∀ r ∈ rs, ¬(r.lo ≤ k ∧ k < ends r)) : lookupLast rs k = none := by
  unfold lookupLast
  cases e : nextIn k (k + block) rs with
  | none => rfl
  | some b =>
    obtain ⟨bm, bl, -⟩ := nextIn_mem _ _ rs b e
    have := h b bm
    simp only
    have : ¬b.lo ≤ k := fun l => this ⟨l, bl⟩
    simp [this]

/-- E5's gap: copy A filed `P:1`, and copy B claims `P:0` and `P:2`. B's read at 0 finds A's block,
a document charged, which starts past 0, so no overlap; its read at 2 finds none; B files both. -/
example :
    nextIn 0 (0 + block) [⟨1, [7]⟩] = some ⟨1, [7]⟩ ∧ ¬(1 ≤ 0) ∧
      nextIn 2 (2 + block) [⟨1, [7]⟩] = none := by
  decide

/-- At most `fuel` documents of a run's ids in blocks of `block`, each keyed by its last counter. -/
def blocksOf : Nat → Nat → List Nat → List Run
  | 0, _, _ => []
  | fuel + 1, lo, ids =>
    if ids = [] then [] else ⟨lo, ids.take block⟩ :: blocksOf fuel (lo + block) (ids.drop block)

/-- A run's documents: a block takes at least one id, so its length is fuel enough. -/
def blocks (lo : Nat) (ids : List Nat) : List Run := blocksOf ids.length lo ids

theorem blocks_within (fuel lo : Nat) (ids : List Nat) :
    ∀ d ∈ blocksOf fuel lo ids, lo ≤ d.lo ∧ ends d ≤ lo + ids.length ∧ 0 < d.ids.length ∧
      d.ids.length ≤ block := by
  induction fuel generalizing lo ids with
  | zero => simp [blocksOf]
  | succ f ih =>
    intro d m
    simp only [blocksOf] at m
    split at m
    · simp at m
    · rename_i h
      have : 0 < ids.length := List.length_pos_iff.mpr h
      simp only [List.mem_cons] at m
      rcases m with rfl | m
      · simp only [ends, List.length_take, block]
        omega
      · obtain ⟨l, e, p, b⟩ := ih (lo + block) (ids.drop block) d m
        simp only [List.length_drop] at e
        simp only [block, ends] at l e p ⊢
        exact ⟨by omega, by omega, p, b⟩

theorem blocks_apart (fuel lo : Nat) (ids : List Nat) : Apart (blocksOf fuel lo ids) := by
  induction fuel generalizing lo ids with
  | zero => intro a am; simp [blocksOf] at am
  | succ f ih =>
    simp only [blocksOf]
    split
    · intro a am; simp at am
    · have within := blocks_within f (lo + block) (ids.drop block)
      intro a am b bm ne
      simp only [List.mem_cons] at am bm
      rcases am with rfl | am <;> rcases bm with rfl | bm
      · exact absurd rfl ne
      · left
        have := (within b bm).1
        simp only [List.length_take, block] at this ⊢
        omega
      · right
        have := (within a am).1
        simp only [List.length_take, block] at this ⊢
        omega
      · exact ih (lo + block) (ids.drop block) a am b bm ne

/-- Each counter of the run reads, from its block, the id the run took. -/
theorem blocks_get (fuel lo : Nat) (ids : List Nat) (hf : ids.length ≤ fuel) (c : Nat)
    (l : lo ≤ c) (h : c < lo + ids.length) :
    ∃ d ∈ blocksOf fuel lo ids, d.lo ≤ c ∧ c < ends d ∧ d.ids[c - d.lo]? = ids[c - lo]? := by
  induction fuel generalizing lo ids with
  | zero => omega
  | succ f ih =>
    simp only [blocksOf]
    split
    · rename_i e
      subst e
      simp only [List.length_nil] at h
      omega
    · rename_i ne
      have : 0 < ids.length := List.length_pos_iff.mpr ne
      by_cases s : c < lo + block
      · refine ⟨⟨lo, ids.take block⟩, List.mem_cons_self .., l, ?_, ?_⟩
        · simp only [ends, List.length_take]
          omega
        · simp only [List.getElem?_take]
          simp [show c - lo < block by omega]
      · obtain ⟨d, m, dl, dh, dg⟩ :=
          ih (lo + block) (ids.drop block) (by simp only [List.length_drop, block] at s ⊢; omega)
            (by omega) (by simp only [List.length_drop]; omega)
        refine ⟨d, List.mem_cons_of_mem _ m, dl, dh, ?_⟩
        rw [dg, List.getElem?_drop]
        congr 1
        omega

/-- A record's run, its claim found no overlap, filed in blocks keeps the runs apart, and every
counter it claimed reads the id it took through the one ascending read. -/
theorem blocks_file (rs : List Run) (ha : Apart rs) (hf : Filled rs) (hb : Blocked rs) (lo : Nat)
    (ids : List Nat) (free : ∀ s ∈ rs, ¬Overlaps s lo (lo + ids.length - 1)) (hn : 0 < ids.length) :
    Apart (blocks lo ids ++ rs) ∧ Filled (blocks lo ids ++ rs) ∧ Blocked (blocks lo ids ++ rs) ∧
      ∀ c, lo ≤ c → c < lo + ids.length → lookupLast (blocks lo ids ++ rs) c = ids[c - lo]? := by
  have within := blocks_within ids.length lo ids
  have sep : ∀ d ∈ blocks lo ids, ∀ s ∈ rs,
      d.lo + d.ids.length ≤ s.lo ∨ s.lo + s.ids.length ≤ d.lo := by
    intro d dm s sm
    have := free s sm
    obtain ⟨dl, de, -, -⟩ := within d dm
    unfold Overlaps at this
    unfold ends at de
    omega
  have apart : Apart (blocks lo ids ++ rs) := by
    intro a am b bm ne
    simp only [List.mem_append] at am bm
    rcases am with am | am <;> rcases bm with bm | bm
    · exact blocks_apart ids.length lo ids a am b bm ne
    · exact sep a am b bm
    · rcases sep b bm a am with s | s <;> omega
    · exact ha a am b bm ne
  have filled : Filled (blocks lo ids ++ rs) := by
    intro s m
    simp only [List.mem_append] at m
    rcases m with m | m
    · exact (within s m).2.2.1
    · exact hf s m
  have blocked : Blocked (blocks lo ids ++ rs) := by
    intro s m
    simp only [List.mem_append] at m
    rcases m with m | m
    · exact (within s m).2.2.2
    · exact hb s m
  refine ⟨apart, filled, blocked, ?_⟩
  intro c l h
  obtain ⟨d, dm, dl, dh, dg⟩ := blocks_get ids.length lo ids (Nat.le_refl _) c l h
  rw [lookup_last_exact _ apart filled blocked d (List.mem_append_left _ dm) c dl dh, dg]

/-- A run of 33 is two documents, of 32 ids and of one. -/
example : (blocks 100 (List.range 33)).map (fun d => (d.lo, d.ids.length)) = [(100, 32), (132, 1)] := by
  decide

/-- Both edges of that split read their own ids, and the counters past it none. -/
example :
    lookupLast (blocks 100 (List.range' 500 33)) 131 = some 531 ∧
      lookupLast (blocks 100 (List.range' 500 33)) 132 = some 532 ∧
      lookupLast (blocks 100 (List.range' 500 33)) 100 = some 500 ∧
      lookupLast (blocks 100 (List.range' 500 33)) 133 = none ∧
      lookupLast (blocks 100 (List.range' 500 33)) 99 = none := by
  decide

/-! ## Cost of one pure push -/

structure Cost where
  ranges : Nat
  read : Nat
  written : Nat
deriving DecidableEq

/-- Today, measured on main 4ccd464d for `n` inserts in `r` runs (`r = 1` there): ten crossing
ranges, the session, admission and contracts documents beside one read a born row's fold patch
makes, and two writes an insert (its row, its `mints` row) beside `roomRecords` and the admission. -/
def today (n r : Nat) : Cost := ⟨9 + r, 4 + n, 2 + 2 * n⟩

/-- A crossing range of the gated push. -/
inductive Range
  | admission
  | contracts
  | forwards
  | amends
  | claims
  | passed
  | pages
  | mint
deriving DecidableEq

/-- Which reads the pushing record cannot skip: a moved record, or a counter below the claims mark,
reads both `by_digest` indexes; the `passed` flag up reads `#taken`'s; the pages mark past
`retiredThrough` reads the pages. -/
structure Up where
  claims : Bool
  passed : Bool
  pages : Bool

/-- The ranges the gated crossing makes for a record of `r` runs. Forwarded receipts and amends
keep their reads: the edit slice deletes what files them. -/
def ranges (u : Up) (r : Nat) : List Range :=
  [.admission, .contracts, .forwards, .amends] ++ (if u.claims then [.claims, .claims] else [])
    ++ (if u.passed then [.passed] else []) ++ (if u.pages then [.pages] else [])
    ++ List.replicate r .mint

/-- What a crossing of `f` room frames and `h` held fields of room rows spends on the frames' rows:
one range and `f` documents read back where a fold ranks by them, once a crossing however many
fields it folds, and `f` written. -/
def frameRows (f h : Nat) : Cost := ⟨min h 1, f * min h 1, f⟩

/-- A keystroke into one held text of a room row: one range, one document read and one written, none
of which a push carrying its own frames makes. -/
theorem frame_cost : frameRows 1 1 = ⟨1, 1, 1⟩ := by decide

/-- The gated push with every skip taken: the session, admission and contracts documents and the
run before each of its runs; its rows, one `mints` document a run and the admission. -/
def gated (n r : Nat) : Cost := ⟨(ranges ⟨false, false, false⟩ r).length, 3 + r, 1 + n + r⟩

theorem gated_cost (n r : Nat) : gated n r = ⟨4 + r, 3 + r, 1 + n + r⟩ := by
  simp [gated, ranges]
  omega

/-- Against today: five ranges, `n + 1 - r` writes and
`n + 1 - r` reads fewer. -/
theorem saved (n r : Nat) :
    (today n r).ranges = (gated n r).ranges + 5 ∧
      (today n r).written + r = (gated n r).written + n + 1 ∧
      (today n r).read + r = (gated n r).read + n + 1 := by
  simp only [today, gated_cost]
  omega

end Embedded.Insert
