/-!
# A held field written by the run that writes its row

The model of `docs/spec/fields/log.yaml`, Rendered, Coupled and Adopted, under the rulings that a
handler's patch of a collaborative field is its own read and write of the row, as Convex's
`patch_inner` is, and that no hosted reader sees a mixed record partially.

The rules it models:

- Rendered: a run, a device's record or a hosted run alike, that writes a held field folds it and
  writes its row in its own transaction, or is refused whole.
- Coupled: a transaction writes a held field's state only where its handler wrote the row, and
  holds it in its read set only where its handler read the row.
- Adopted: a row whose value is not the one the state renders was written outside; the next run
  that writes the field adopts it in its transaction, a function of the state and the row.

1. `run_parity`: two runs conflict only where plain Convex conflicts their handlers;
   `coupled_parity`: the same from Coupled's two halves as hypotheses; `refusal_spared`: a
   refusal in a transaction of its own conflicts with no other writer. `settle`, `named` and the
   fold-first example: the component transactions the rule deletes, each a conflict Convex does
   not make.
2. `Sys`: the real view (the row at the run's snapshot), the published value (`row`) beside the
   fold's (`head`), outside writes and whole records. `view_whole`: a run that commits began on
   the state it commits over, so its view is every record committed before it. `row_unique`: the
   row and the plain effects are a function of the committed log. `run_fresh`: published and
   fold are one value after every run.
3. `V1`: the reviewed design's own model, and the reviews' counterexamples in it.
-/

namespace Embedded.Ledger

/-! ## 1. Conflicts -/

/-- What a transaction can hold in its read set or write. `state r` stands for every component
document of the held fields of row `r`: heads, chunks and names. -/
inductive Key where
  | row (r : Nat)
  | other (k : Nat)
  | admit (w : Nat)
  | receipt (w c : Nat)
  | state (r : Nat)
deriving DecidableEq, Repr

/-- A key the application's handler can name. -/
def Key.app : Key → Prop
  | .row _ | .other _ => True
  | _ => False

structure Txn where
  reads : List Key
  writes : List Key

/-- `b` committed inside `a`'s window conflicts `a`: a key `a` read is a key `b` wrote
(convex-backend `reads.rs`, `writes_overlap_by_index`). -/
def Conflict (a b : Txn) : Prop := ∃ k, k ∈ a.reads ∧ k ∈ b.writes

/-- A handler's footprint: the application keys it reads and plainly writes, and `held`, the rows
whose held field it patches to a value other than the row holds. -/
structure Handler where
  gets : List Key
  puts : List Key
  held : List Nat

def Handler.App (h : Handler) : Prop := (∀ k ∈ h.gets, k.app) ∧ (∀ k ∈ h.puts, k.app)

/-- Plain Convex's transaction of the handler, ruling (a): a patch reads its row (`patch_inner`
calls `get_inner`) and writes it. -/
def convex (h : Handler) : Txn where
  reads := h.gets ++ h.held.map .row
  writes := h.puts ++ h.held.map .row

/-- A run under Rendered and Coupled: Convex's own transaction, its writer's admission row and
receipt, and the state of exactly the rows its handler patched a held field of. -/
def run (h : Handler) (w c : Nat) : Txn where
  reads := (convex h).reads ++ [.admit w] ++ h.held.map .state
  writes := (convex h).writes ++ [.admit w, .receipt w c] ++ h.held.map .state

/-- Parity: two writers' runs conflict only where plain Convex conflicts their handlers. -/
theorem run_parity (h₁ h₂ : Handler) (w₁ w₂ c₁ c₂ : Nat) (H₁ : h₁.App) (H₂ : h₂.App)
    (hw : w₁ ≠ w₂) (hc : Conflict (run h₁ w₁ c₁) (run h₂ w₂ c₂)) :
    Conflict (convex h₁) (convex h₂) := by
  obtain ⟨k, hr, hwr⟩ := hc
  simp only [run, convex, List.mem_append, List.mem_map, List.mem_cons,
    List.not_mem_nil, or_false] at hr hwr
  rcases hr with ((hg | ⟨r, hr, rfl⟩) | rfl) | ⟨r, hr, rfl⟩
  · rcases hwr with ((hp | ⟨r', hr', rfl⟩) | rfl | rfl) | ⟨r', _, rfl⟩
    · exact ⟨k, List.mem_append.mpr (.inl hg), List.mem_append.mpr (.inl hp)⟩
    · exact ⟨_, List.mem_append.mpr (.inl hg),
        List.mem_append.mpr (.inr (List.mem_map.mpr ⟨r', hr', rfl⟩))⟩
    · exact absurd (H₁.1 _ hg) (by simp [Key.app])
    · exact absurd (H₁.1 _ hg) (by simp [Key.app])
    · exact absurd (H₁.1 _ hg) (by simp [Key.app])
  · rcases hwr with ((hp | ⟨r', hr', h⟩) | h | h) | ⟨r', _, h⟩
    · exact ⟨_, List.mem_append.mpr (.inr (List.mem_map.mpr ⟨r, hr, rfl⟩)),
        List.mem_append.mpr (.inl hp)⟩
    · cases h
      exact ⟨_, List.mem_append.mpr (.inr (List.mem_map.mpr ⟨r, hr, rfl⟩)),
        List.mem_append.mpr (.inr (List.mem_map.mpr ⟨r, hr', rfl⟩))⟩
    · cases h
    · cases h
    · cases h
  · rcases hwr with ((hp | ⟨r', _, h⟩) | h | h) | ⟨r', _, h⟩
    · exact absurd (H₂.2 _ hp) (by simp [Key.app])
    · cases h
    · exact absurd (Key.admit.inj h) hw
    · cases h
    · cases h
  · rcases hwr with ((hp | ⟨r', _, h⟩) | h | h) | ⟨r', hr', h⟩
    · exact absurd (H₂.2 _ hp) (by simp [Key.app])
    · cases h
    · cases h
    · cases h
    · cases h
      exact ⟨_, List.mem_append.mpr (.inr (List.mem_map.mpr ⟨r, hr, rfl⟩)),
        List.mem_append.mpr (.inr (List.mem_map.mpr ⟨r, hr', rfl⟩))⟩

/-- Pushes into disjoint rows: where Convex conflicts neither handler with the other, the runs
do not conflict. -/
theorem disjoint_spared (h₁ h₂ : Handler) (w₁ w₂ c₁ c₂ : Nat) (H₁ : h₁.App) (H₂ : h₂.App)
    (hw : w₁ ≠ w₂) (hn : ¬Conflict (convex h₁) (convex h₂)) :
    ¬Conflict (run h₁ w₁ c₁) (run h₂ w₂ c₂) :=
  fun hc => hn (run_parity h₁ h₂ w₁ w₂ c₁ c₂ H₁ H₂ hw hc)

/-- A run whose component holds the state of rows `rs` in its read set and writes the state of
rows `ws`, whatever they are. -/
def runOn (h : Handler) (w c : Nat) (rs ws : List Nat) : Txn where
  reads := (convex h).reads ++ [.admit w] ++ rs.map .state
  writes := (convex h).writes ++ [.admit w, .receipt w c] ++ ws.map .state

theorem convex_reads_app (h : Handler) (H : h.App) : ∀ k ∈ (convex h).reads, k.app := by
  intro k hk
  simp only [convex, List.mem_append, List.mem_map] at hk
  rcases hk with hk | ⟨r, _, rfl⟩
  · exact H.1 _ hk
  · simp [Key.app]

theorem convex_writes_app (h : Handler) (H : h.App) : ∀ k ∈ (convex h).writes, k.app := by
  intro k hk
  simp only [convex, List.mem_append, List.mem_map] at hk
  rcases hk with hk | ⟨r, _, rfl⟩
  · exact H.2 _ hk
  · simp [Key.app]

/-- Coupled as two hypotheses, both halves: the reader holds a row's state only where Convex's
transaction of its handler reads that row, and the writer writes a row's state only where
Convex's transaction of its handler writes that row. Then two writers' runs conflict only where
plain Convex conflicts their handlers. `run_parity` is the case of exactly the patched rows. -/
theorem coupled_parity (h₁ h₂ : Handler) (w₁ w₂ c₁ c₂ : Nat) (rs₁ ws₁ rs₂ ws₂ : List Nat)
    (H₁ : h₁.App) (H₂ : h₂.App) (hw : w₁ ≠ w₂)
    (hr : ∀ r ∈ rs₁, Key.row r ∈ (convex h₁).reads)
    (hws : ∀ r ∈ ws₂, Key.row r ∈ (convex h₂).writes)
    (hc : Conflict (runOn h₁ w₁ c₁ rs₁ ws₁) (runOn h₂ w₂ c₂ rs₂ ws₂)) :
    Conflict (convex h₁) (convex h₂) := by
  obtain ⟨k, hrd, hwr⟩ := hc
  simp only [runOn, List.mem_append, List.mem_map, List.mem_cons, List.not_mem_nil,
    or_false] at hrd hwr
  rcases hrd with (hg | rfl) | ⟨r, hrs, rfl⟩
  · rcases hwr with (hp | rfl | rfl) | ⟨r', _, rfl⟩
    · exact ⟨k, hg, hp⟩
    · exact absurd (convex_reads_app h₁ H₁ _ hg) (by simp [Key.app])
    · exact absurd (convex_reads_app h₁ H₁ _ hg) (by simp [Key.app])
    · exact absurd (convex_reads_app h₁ H₁ _ hg) (by simp [Key.app])
  · rcases hwr with (hp | h | h) | ⟨r', _, h⟩
    · exact absurd (convex_writes_app h₂ H₂ _ hp) (by simp [Key.app])
    · exact absurd (Key.admit.inj h) hw
    · cases h
    · cases h
  · rcases hwr with (hp | h | h) | ⟨r', hr', h⟩
    · exact absurd (convex_writes_app h₂ H₂ _ hp) (by simp [Key.app])
    · cases h
    · cases h
    · cases h
      exact ⟨.row r, hr r hrs, hws r hr'⟩

/-- The fold-first shape. Measured on a local backend at `precompiled-2026-11-30-e48d3c8`: a
nested call that read and then threw leaves every read in its caller's read set (12 of 12 rounds
a variant). So a push that folded row `r` in the component before its handler refused holds
`state r`, and conflicts with a writer of row `r` where Convex, whose refused mutation commits
nothing, conflicts nothing. `coupled_parity`'s first hypothesis is what it breaks. -/
example :
    Conflict (runOn ⟨[], [], []⟩ 0 1 [7] []) (run ⟨[], [], [7]⟩ 1 1) ∧
      ¬Conflict (convex ⟨[], [], []⟩) (convex ⟨[], [], [7]⟩) :=
  ⟨⟨.state 7, by simp [runOn, convex], by simp [run, convex]⟩,
    fun ⟨_, h, _⟩ => by simp [convex] at h⟩

/-- A refusal's own transaction (Refused): it files the receipt under its writer's admission row
and runs no handler, so it holds none of the handler's reads. -/
def refusal (w c : Nat) : Txn where
  reads := [.admit w]
  writes := [.admit w, .receipt w c]

/-- A refusal conflicts with no other writer's run, in either order, as plain Convex's mutation
that throws commits nothing and conflicts with nothing. -/
theorem refusal_spared (h : Handler) (w₁ w₂ c₁ c₂ : Nat) (H : h.App) (hw : w₁ ≠ w₂) :
    ¬Conflict (refusal w₁ c₁) (run h w₂ c₂) ∧ ¬Conflict (run h w₂ c₂) (refusal w₁ c₁) := by
  constructor
  · rintro ⟨k, hr, hwr⟩
    simp only [refusal, run, List.mem_append, List.mem_map, List.mem_cons, List.not_mem_nil,
      or_false] at hr hwr
    subst hr
    rcases hwr with (hp | h' | h') | ⟨r, _, h'⟩
    · exact absurd (convex_writes_app h H _ hp) (by simp [Key.app])
    · exact hw (Key.admit.inj h')
    · cases h'
    · cases h'
  · rintro ⟨k, hr, hwr⟩
    simp only [refusal, run, List.mem_append, List.mem_map, List.mem_cons, List.not_mem_nil,
      or_false] at hr hwr
    rcases hwr with rfl | rfl
    · rcases hr with (hg | h') | ⟨r, _, h'⟩
      · exact absurd (convex_reads_app h H _ hg) (by simp [Key.app])
      · exact hw (Key.admit.inj h')
      · cases h'
    · rcases hr with (hg | h') | ⟨r, _, h'⟩
      · exact absurd (convex_reads_app h H _ hg) (by simp [Key.app])
      · cases h'
      · cases h'

/-- Why the refusal leaves the push. Measured: a handler that read row 7 and threw leaves
`row 7` in the read set of the transaction that ran it. A push that commits its receipt there
conflicts with a writer of row 7; the refusal in a transaction of its own does not. -/
example :
    Conflict (run ⟨[.row 7], [], []⟩ 0 1) (run ⟨[], [], [7]⟩ 1 1) ∧
      ¬Conflict (refusal 0 1) (run ⟨[], [], [7]⟩ 1 1) :=
  ⟨⟨.row 7, by simp [run, convex], by simp [run, convex]⟩,
    (refusal_spared ⟨[], [], [7]⟩ 0 1 1 1 ⟨by simp, by simp⟩ (by decide)).1⟩

/-- One writer's two calls meet on its admission row: the theorem needs two writers. A replica
has one call on its session at a time (`docs/spec/sync/push.yaml`, Serial), as Convex orders one
client's mutations, so no two such transactions overlap. -/
example : Conflict (run ⟨[], [], []⟩ 0 1) (run ⟨[], [], []⟩ 0 2) :=
  ⟨.admit 0, by simp [run, convex], by simp [run, convex]⟩

/-- A component job that renders a row, the settle Rendered deletes. -/
def settle (r : Nat) : Txn where
  reads := [.state r, .row r]
  writes := [.state r, .row r]

/-- A handler that only reads a row conflicts with that row's settle, a transaction plain Convex
never runs: so no component job may write a row or its state. -/
example :
    let h : Handler := ⟨[.row 0], [], []⟩
    Conflict (run h 0 1) (settle 0) ∧ h.puts = [] ∧ h.held = [] :=
  ⟨⟨.row 0, by simp [run, convex], by simp [settle]⟩, rfl, rfl⟩

/-- Today's push: it also reads the row and state of each row its device's record names, and
seats and stores back a row the deployment's handler never wrote
(`docs/spec/mutations/nested.yaml`, Seated). -/
def named (h : Handler) (w c : Nat) (rows : List Nat) : Txn where
  reads := (run h w c).reads ++ rows.map .row ++ rows.map .state
  writes := (run h w c).writes ++ rows.map .row

/-- Two such pushes conflict on a row neither handler read or wrote. -/
example :
    Conflict (named ⟨[], [], []⟩ 0 1 [7]) (named ⟨[], [], []⟩ 1 1 [7]) ∧
      ¬Conflict (convex ⟨[], [], []⟩) (convex ⟨[], [], []⟩) :=
  ⟨⟨.row 7, by simp [named, run, convex], by simp [named, run, convex]⟩,
    fun ⟨_, h, _⟩ => by simp [convex] at h⟩

/-! ## 2. The view, the published value, adoption and whole records -/

/-- An op of a held value, here a list of items: an insert at its end, or a delete. -/
inductive Op where
  | add (x : Nat)
  | drop (x : Nat)
deriving DecidableEq, Repr

def Op.apply : Op → List Nat → List Nat
  | .add x, v => v ++ [x]
  | .drop x, v => v.erase x

def fold (ops : List Op) (v : List Nat) : List Nat := ops.foldl (fun v o => o.apply v) v

/-- A record: its held ops, and `plain`, every other effect it has (a plain column, another row,
a scheduled function). -/
structure Rec where
  plain : Nat
  ops : List Op
deriving DecidableEq, Repr

/-- What commits to a row: a run's record, or a write outside the replicated functions. -/
inductive Ev where
  | ran (r : Rec)
  | outside (v : List Nat)
deriving DecidableEq, Repr

/-- One row. `ver` counts its commits, the version Convex's OCC compares; `row` is the published
value, what the application's document holds; `head` is the fold's, what the chunks render;
`plain` the records' other effects; `log` every commit in order. -/
structure Sys where
  ver : Nat
  row : List Nat
  head : List Nat
  plain : List Nat
  log : List Ev
deriving DecidableEq, Repr

inductive Verdict where
  | applied
  | refused
  | conflict
deriving DecidableEq, Repr

/-- A run's judgment on its view, the row as its snapshot holds it: the value it leaves is
within the bound. The row stands for the state too, adopted where an outside write moved it. -/
def judge (L : Nat) (σ : Sys) (r : Rec) : Bool := (fold r.ops σ.row).length ≤ L

inductive Act where
  /-- A run, a device's record or a hosted run, begun on snapshot `σ`. -/
  | run (σ : Sys) (r : Rec)
  /-- A plain write of the column. -/
  | outside (v : List Nat)

/-- A step. A run whose row moved since its snapshot conflicts, by its handler's own read of the
row, and Convex runs it again; one judged within the bound writes the row, the state and its
other effects together; one judged past it writes nothing. An outside write moves the row and
leaves the state. -/
def step (L : Nat) (s : Sys) : Act → Sys × Verdict
  | .run σ r =>
    if s.ver ≠ σ.ver then (s, .conflict)
    else if judge L σ r then
      ({ ver := s.ver + 1, row := fold r.ops σ.row, head := fold r.ops σ.row,
         plain := s.plain ++ [r.plain], log := s.log ++ [.ran r] }, .applied)
    else (s, .refused)
  | .outside v =>
    if v.length ≤ L then
      ({ s with ver := s.ver + 1, row := v, log := s.log ++ [.outside v] }, .applied)
    else (s, .refused)

def exec (L : Nat) (s : Sys) (as : List Act) : Sys := as.foldl (fun s a => (step L s a).1) s

/-- `s` follows `σ`: some steps take `σ` to it. -/
def Past (L : Nat) (σ s : Sys) : Prop := ∃ as, s = exec L σ as

theorem step_ver (L : Nat) (s : Sys) (a : Act) : s.ver ≤ (step L s a).1.ver := by
  cases a with
  | run σ r =>
    simp only [step]
    split
    · exact Nat.le_refl _
    · split
      · exact Nat.le_succ _
      · exact Nat.le_refl _
  | outside v =>
    simp only [step]
    split
    · exact Nat.le_succ _
    · exact Nat.le_refl _

/-- A step that leaves the row's version leaves everything. -/
theorem step_same (L : Nat) (s : Sys) (a : Act) (h : (step L s a).1.ver = s.ver) :
    (step L s a).1 = s := by
  cases a with
  | run σ r =>
    simp only [step] at h ⊢
    split
    · rfl
    · split
      · next hc hj => simp [hc, hj] at h
      · rfl
  | outside v =>
    simp only [step] at h ⊢
    split
    · next hv => simp [hv] at h
    · rfl

theorem exec_ver (L : Nat) (as : List Act) : ∀ s : Sys, s.ver ≤ (exec L s as).ver := by
  induction as with
  | nil => intro s; exact Nat.le_refl _
  | cons a as ih =>
    intro s
    exact Nat.le_trans (step_ver L s a) (ih (step L s a).1)

theorem exec_same (L : Nat) (as : List Act) :
    ∀ s : Sys, (exec L s as).ver = s.ver → exec L s as = s := by
  induction as with
  | nil => intro s _; rfl
  | cons a as ih =>
    intro s h
    have h₁ := step_ver L s a
    have h₂ := exec_ver L as (step L s a).1
    have e : exec L s (a :: as) = exec L (step L s a).1 as := rfl
    rw [e] at h ⊢
    have hs : (step L s a).1.ver = s.ver := by omega
    rw [ih _ (by omega)]
    exact step_same L s a hs

/-- The real view. A run that does not conflict began on the very state it commits over: its
view holds every record committed before it, whoever wrote it, and nothing of a log prefix is
assumed. -/
theorem view_whole (L : Nat) (σ s : Sys) (r : Rec) (hp : Past L σ s)
    (hc : (step L s (.run σ r)).2 ≠ .conflict) : s = σ := by
  obtain ⟨as, rfl⟩ := hp
  apply exec_same
  simp only [step] at hc
  split at hc
  · exact absurd rfl hc
  · next h => simpa using h

/-- Final and whole at once: an applied run was judged on the state it commits over, and the row
holds that state with its record. -/
theorem final (L : Nat) (σ s : Sys) (r : Rec) (hp : Past L σ s)
    (ha : (step L s (.run σ r)).2 = .applied) :
    judge L s r = true ∧ (step L s (.run σ r)).1.row = fold r.ops s.row := by
  have hs : s = σ := view_whole L σ s r hp (by rw [ha]; decide)
  subst hs
  simp only [step] at ha ⊢
  split at ha
  · cases ha
  · split at ha
    · next hj => simp [hj]
    · cases ha

/-- Published and fold are one value after every applied run, an adopting one included, so the
renderer's base (`component/chunked/part.ts`, `spliced`) is always the row it splices. -/
theorem run_fresh (L : Nat) (σ s : Sys) (r : Rec) (ha : (step L s (.run σ r)).2 = .applied) :
    (step L s (.run σ r)).1.head = (step L s (.run σ r)).1.row := by
  simp only [step] at ha ⊢
  split
  · next hc => simp [hc] at ha
  · split
    · rfl
    · next hc hj => simp [hc, hj] at ha

/-- Two runs on one snapshot: once the first is applied the second conflicts, as Convex
conflicts two patches of one document, and runs again on what the first left. Neither is
admitted blind, so no merge passes a bound unseen (the trilemma's way out under ruling (a)). -/
theorem serial (L : Nat) (σ : Sys) (r₁ r₂ : Rec) (ha : (step L σ (.run σ r₁)).2 = .applied) :
    (step L (step L σ (.run σ r₁)).1 (.run σ r₂)).2 = .conflict := by
  simp only [step] at ha ⊢
  split at ha
  · cases ha
  · split at ha
    · next hj => simp [hj]
    · cases ha

/-- No fork. A reader on snapshot `σ` and the run that commits at the same row version hold the
same state and the same row, so the adoption each derives from them is the same one; a run at
another version conflicts (`view_whole`). Nothing is logged for them to agree on. -/
theorem adopt_same (L : Nat) (σ s : Sys) (hp : Past L σ s) (hv : s.ver = σ.ver) :
    s.head = σ.head ∧ s.row = σ.row := by
  obtain ⟨as, rfl⟩ := hp
  rw [exec_same L as σ hv]
  exact ⟨rfl, rfl⟩

/-- A refusal and a conflict write nothing. -/
theorem unapplied_writes_nothing (L : Nat) (s : Sys) (a : Act) (h : (step L s a).2 ≠ .applied) :
    (step L s a).1 = s := by
  cases a with
  | run σ r =>
    simp only [step] at h ⊢
    split
    · rfl
    · split
      · next hc hj => simp [hc, hj] at h
      · rfl
  | outside v =>
    simp only [step] at h ⊢
    split
    · next hv => simp [hv] at h
    · rfl

/-- The value a log renders: each record's ops on what the log before it renders, an outside
write whole. -/
def render (log : List Ev) : List Nat :=
  log.foldl (fun v e => match e with | .ran r => fold r.ops v | .outside w => w) []

/-- The other effects a log holds. -/
def effects (log : List Ev) : List Nat :=
  log.filterMap fun e => match e with | .ran r => some r.plain | .outside _ => none

/-- The states a deployment reaches: each run begins on a state reached before it. -/
inductive Reach (L : Nat) : Sys → Prop
  | init : Reach L ⟨0, [], [], [], []⟩
  | run (σ s : Sys) (r : Rec) : Reach L σ → Reach L s → Past L σ s →
      Reach L (step L s (.run σ r)).1
  | outside (s : Sys) (v : List Nat) : Reach L s → Reach L (step L s (.outside v)).1

/-- Whole: the row is within the bound and renders the log, and the plain effects are that same
log's, so a reader of the row and of anything else a record wrote reads one set of records. -/
def Good (L : Nat) (s : Sys) : Prop :=
  s.row.length ≤ L ∧ s.row = render s.log ∧ s.plain = effects s.log

theorem reach_good (L : Nat) (s : Sys) (h : Reach L s) : Good L s := by
  induction h with
  | init => exact ⟨Nat.zero_le _, rfl, rfl⟩
  | run σ s r _ _ hp _ ih =>
    by_cases hc : (step L s (.run σ r)).2 = .applied
    · have hs : s = σ := view_whole L σ s r hp (by rw [hc]; decide)
      subst hs
      obtain ⟨_, hrow, hplain⟩ := ih
      simp only [step] at hc ⊢
      split at hc
      · cases hc
      · split at hc
        · next hj =>
          simp only [hj, ite_true]
          split
          · next hne => exact absurd rfl hne
          · refine ⟨by simpa [judge] using hj, ?_, ?_⟩
            · simp [render, List.foldl_append]
              rw [hrow]; rfl
            · simp [effects, List.filterMap_append]
              rw [hplain]; rfl
        · cases hc
    · rw [unapplied_writes_nothing L s _ hc]
      exact ih
  | outside s v _ ih =>
    obtain ⟨hb, hrow, hplain⟩ := ih
    simp only [step]
    split
    · next hv =>
      refine ⟨hv, ?_, ?_⟩
      · simp [render, List.foldl_append]
      · simp [effects, List.filterMap_append]
        rw [hplain]; rfl
    · exact ⟨hb, hrow, hplain⟩

/-- The row is a function of the log, by uniqueness and not by idempotence: two states a
deployment reaches with one committed log hold one row and one set of plain effects, whatever
order their transactions began, conflicted and ran again in. -/
theorem row_unique (L : Nat) (s t : Sys) (hs : Reach L s) (ht : Reach L t) (h : s.log = t.log) :
    s.row = t.row ∧ s.plain = t.plain := by
  obtain ⟨_, hr, hp⟩ := reach_good L s hs
  obtain ⟨_, hr', hp'⟩ := reach_good L t ht
  exact ⟨by rw [hr, hr', h], by rw [hp, hp', h]⟩

/-- A record is applied whole: its ops in the row and its other effect, in one step. -/
theorem whole_record (L : Nat) (σ s : Sys) (r : Rec) (ha : (step L s (.run σ r)).2 = .applied) :
    (step L s (.run σ r)).1.log = s.log ++ [.ran r] ∧
      (step L s (.run σ r)).1.plain = s.plain ++ [r.plain] := by
  simp only [step] at ha ⊢
  split
  · next hc => simp [hc] at ha
  · split
    · exact ⟨rfl, rfl⟩
    · next hc hj => simp [hc, hj] at ha

/-- Two writers cross the bound on one snapshot: the first is applied, the second conflicts,
runs again on what the first left and is refused there, whole; the row never stands behind. -/
example :
    let s₀ : Sys := ⟨1, [1, 2], [1, 2], [], [.outside [1, 2]]⟩
    let a : Rec := ⟨10, [.add 3]⟩
    let b : Rec := ⟨11, [.add 4]⟩
    let s₁ := (step 3 s₀ (.run s₀ a)).1
    (step 3 s₀ (.run s₀ a)).2 = .applied ∧ (step 3 s₁ (.run s₀ b)).2 = .conflict ∧
      (step 3 s₁ (.run s₁ b)).2 = .refused ∧ s₁.row = [1, 2, 3] ∧ s₁.head = s₁.row ∧
      s₁.plain = [10] := by decide

/-- An outside write of the same size: the state and the row differ, which the value's digest
shows and its bytes do not; the next run adopts it and folds on it. -/
example :
    let s₀ : Sys := ⟨1, [1, 2], [1, 2], [], [.outside [1, 2]]⟩
    let s₁ := (step 3 s₀ (.outside [5, 6])).1
    let s₂ := (step 3 s₁ (.run s₁ ⟨10, [.drop 5]⟩)).1
    s₁.head ≠ s₁.row ∧ s₁.head.length = s₁.row.length ∧ s₂.row = [6] ∧ s₂.head = s₂.row := by
  decide

/-! ## 3. The reviewed design in its own model -/

namespace V1

def total : List Int → Int
  | [] => 0
  | d :: ds => d + total ds

/-- Revision 1's system, with each record's plain effect beside its growth. -/
structure Sys where
  log : List Int
  shown : List Int
  plain : List Nat
deriving DecidableEq, Repr

/-- Revision 1's push: judged on the first `view` records, any prefix, and applied blind. -/
def pushed (L : Int) (s : Sys) (view : Nat) (d : Int) (p : Nat) : Sys × Bool :=
  if total (s.log.take view) + d ≤ L then
    ({ s with log := s.log ++ [d], plain := s.plain ++ [p] }, true)
  else (s, false)

/-- Revision 1's settle: the row moves only where the whole fold fits (Stands). -/
def settled (L : Int) (s : Sys) : Sys :=
  if total s.log ≤ L then { s with shown := s.log } else s

/-- `settle_again` was idempotence. The row is no function of the log: one log, settled early or
late, leaves two rows. -/
example :
    let a : Sys := ⟨[8], [8], []⟩
    let first := (pushed 10 a 1 2 1).1
    let early := settled 10 (pushed 10 (settled 10 first) 1 2 2).1
    let late := settled 10 (pushed 10 first 1 2 2).1
    early.log = late.log ∧ early.shown ≠ late.shown := by decide

/-- A mixed record is torn: both records' plain effects are committed and the row shows neither
record's growth, for as long as the fold stands past the bound. -/
example :
    let a : Sys := ⟨[8], [8], []⟩
    let s := settled 10 (pushed 10 (pushed 10 a 1 2 1).1 1 2 2).1
    s.plain = [1, 2] ∧ s.shown = [8] ∧ settled 10 s = s := by decide

/-- The view is no log prefix at commit, so `over_refuses` bounds nothing: commits one after
another on a lagging view pass the bound without end. -/
example :
    let a : Sys := ⟨[8], [8], []⟩
    let c := (pushed 10 (pushed 10 (pushed 10 a 1 2 1).1 1 2 2).1 1 2 3).1
    c.log = [8, 2, 2, 2] ∧ total c.log = 14 := by decide

/-- A write that shrinks a standing fold is refused unless it alone brings it under the bound. -/
example : (pushed 10 ⟨[8, 2, 2], [8], []⟩ 3 (-1) 3).2 = false := by decide

end V1

end Embedded.Ledger

#print axioms Embedded.Ledger.run_parity
#print axioms Embedded.Ledger.coupled_parity
#print axioms Embedded.Ledger.refusal_spared
#print axioms Embedded.Ledger.view_whole
#print axioms Embedded.Ledger.final
#print axioms Embedded.Ledger.adopt_same
#print axioms Embedded.Ledger.reach_good
#print axioms Embedded.Ledger.row_unique
