/-!
# A held list's pages over a relaunch

Whether the pages of a held list still meet once the process that held them has ended: each page
keeps, beside the copy it landed, the journal of the answer that landed it, and a fresh process
subscribes the page with it (`docs/spec/queries/pagination.yaml`, Journal, Complete). The
deployment's run ends where the journal it is sent ends, or with none at the page's `size`
(`run`), and the page after it starts where that page ended when it was chained, which no rerun
moves (Pin).

`step` is one total step over whether the page's record `keeps` the journal. The theorems hold the
design built, which does: the pages meet across every write, relaunch and rerun (`stepped_same`,
`run_once`), pages that meet list every row past the first start in exactly one page
(`chained_once`), a refused journal leaves the session at once and the record with the next
landing (`refused_live`, `refused_replaced`), and a rerun opens each page once (`opened_once`).
`gap` is the design that stored no journal, which fails.
-/

namespace Embedded.Tiled

/-- Where a page ends: at a row's key, or at the range's end (Pin). -/
inductive Stop where
  | key (k : Nat)
  | done
deriving DecidableEq, Repr

/-- A page past the row its cursor stands after; `0` is the first page's start. -/
structure Page where
  start : Nat
  size : Nat
  /-- Where the copy it landed ends. -/
  stop : Stop
  /-- The journal its session sends. -/
  live : Option Stop
  /-- The journal its record holds. -/
  stored : Option Stop
deriving DecidableEq, Repr

structure State where
  rows : List Nat
  pages : List Page
  opens : Nat
deriving DecidableEq, Repr

inductive Event where
  /-- A row lands. -/
  | write (k : Nat)
  /-- The process ends and a fresh one restores the pages its store holds. -/
  | relaunch
  /-- Every page's watch runs and its answer lands. -/
  | rerun
  /-- The deployment refuses every page's run, reading none of the journals. -/
  | refuse
deriving DecidableEq, Repr

def Page.holds (p : Page) (k : Nat) : Bool :=
  decide (p.start < k) && match p.stop with
    | .key e => decide (k ≤ e)
    | .done => true

/-- The deployment's `paginate`: to the journal's end, else to the `size`th row past the start. -/
def run (rows : List Nat) (p : Page) : Stop :=
  match p.live with
  | some stop => stop
  | none =>
    match (rows.filter (fun k => decide (p.start < k)))[p.size - 1]? with
    | some k => .key k
    | none => .done

def insert (k : Nat) : List Nat → List Nat
  | [] => [k]
  | r :: rows => if k < r then k :: r :: rows else if k = r then r :: rows else r :: insert k rows

def Page.relaunched (keeps : Bool) (p : Page) : Page :=
  { p with live := if keeps then p.stored else none }

def Page.landed (keeps : Bool) (rows : List Nat) (p : Page) : Page :=
  let stop := run rows p
  { p with stop, live := some stop, stored := if keeps then some stop else none }

/-- The refusal drops the journal from the session alone. -/
def Page.refused (p : Page) : Page :=
  { p with live := none }

def step (keeps : Bool) (s : State) : Event → State
  | .write k => { s with rows := insert k s.rows }
  | .relaunch => { s with pages := s.pages.map (Page.relaunched keeps) }
  | .rerun =>
    { s with pages := s.pages.map (Page.landed keeps s.rows), opens := s.opens + s.pages.length }
  | .refuse => { s with pages := s.pages.map Page.refused }

/-- Each page starts where the one before it ends, and the last ends at the range's end. -/
def Chained : Nat → List Page → Prop
  | _, [] => False
  | s, [p] => p.start = s ∧ p.stop = .done
  | s, p :: q :: rest => p.start = s ∧ ∃ e, p.stop = .key e ∧ s ≤ e ∧ Chained e (q :: rest)

/-- Each page's journals name the end of the copy it landed. -/
def Pinned (pages : List Page) : Prop :=
  ∀ p ∈ pages, p.live = some p.stop ∧ p.stored = some p.stop

/-! ## Pages that meet -/

theorem chained_none (pages : List Page) :
    ∀ s k, Chained s pages → k ≤ s → pages.countP (·.holds k) = 0 := by
  induction pages with
  | nil => intro s k h; exact h.elim
  | cons p rest ih =>
    intro s k h hk
    cases rest with
    | nil =>
      obtain ⟨hs, -⟩ := h
      have : ¬ p.start < k := by omega
      simp [Page.holds, this]
    | cons q rest =>
      obtain ⟨hs, e, -, he, hr⟩ := h
      have : ¬ p.start < k := by omega
      rw [List.countP_cons, ih e k hr (by omega)]
      simp [Page.holds, this]

/-- Pages that meet list every row past the first start in exactly one page. -/
theorem chained_once (pages : List Page) :
    ∀ s k, Chained s pages → s < k → pages.countP (·.holds k) = 1 := by
  induction pages with
  | nil => intro s k h; exact h.elim
  | cons p rest ih =>
    intro s k h hk
    cases rest with
    | nil =>
      obtain ⟨hs, hd⟩ := h
      have : p.start < k := by omega
      simp [Page.holds, this, hd]
    | cons q rest =>
      obtain ⟨hs, e, hp, he, hr⟩ := h
      have hstart : p.start < k := by omega
      by_cases hke : k ≤ e
      · rw [List.countP_cons, chained_none _ e k hr hke]
        simp [Page.holds, hstart, hp, hke]
      · rw [List.countP_cons, ih e k hr (by omega)]
        simp [Page.holds, hp, hke]

/-! ## The design built -/

theorem mapped_same (f : Page → Page) (pages : List Page) (h : ∀ p ∈ pages, f p = p) :
    pages.map f = pages := by
  induction pages with
  | nil => rfl
  | cons p rest ih =>
    rw [List.map_cons, h p (by simp), ih (fun q hq => h q (by simp [hq]))]

/-- No write, relaunch or rerun moves a page whose journals name its end. -/
theorem stepped_same (s : State) (e : Event) (h : Pinned s.pages) (he : e ≠ .refuse) :
    (step true s e).pages = s.pages := by
  cases e with
  | write k => rfl
  | relaunch =>
    refine mapped_same _ _ (fun p hp => ?_)
    obtain ⟨hl, hs⟩ := h p hp
    cases p; simp_all [Page.relaunched]
  | rerun =>
    refine mapped_same _ _ (fun p hp => ?_)
    obtain ⟨hl, hs⟩ := h p hp
    cases p; simp_all [Page.landed, run]
  | refuse => exact absurd rfl he

theorem run_same (events : List Event) :
    ∀ s : State, Pinned s.pages → .refuse ∉ events →
      (events.foldl (step true) s).pages = s.pages := by
  induction events with
  | nil => intro s _ _; rfl
  | cons e rest ih =>
    intro s h he
    have hs := stepped_same s e h (fun hr => he (by simp [hr]))
    rw [List.foldl_cons, ih _ (by rw [hs]; exact h) (fun hr => he (by simp [hr])), hs]

/-- Pages that met list every row past the first start once, after any run of writes, relaunches
and reruns. -/
theorem run_once (events : List Event) (s : State) (first k : Nat) (h : Pinned s.pages)
    (he : .refuse ∉ events) (hc : Chained first s.pages) (hk : first < k) :
    (events.foldl (step true) s).pages.countP (·.holds k) = 1 := by
  rw [run_same events s h he]
  exact chained_once _ first k hc hk

/-- A session sends no journal the deployment refused it. -/
theorem refused_live (s : State) : ∀ p ∈ (step true s .refuse).pages, p.live = none := by
  intro p hp
  simp only [step, List.mem_map] at hp
  obtain ⟨q, -, rfl⟩ := hp
  rfl

/-- Once a refused page lands again, a later process sends the journal of that landing. -/
theorem refused_replaced (s : State) :
    ∀ p ∈ (step true (step true (step true s .refuse) .rerun) .relaunch).pages,
      p.live = some p.stop := by
  intro p hp
  simp only [step, List.map_map, List.mem_map] at hp
  obtain ⟨q, -, rfl⟩ := hp
  rfl

/-- A rerun opens each page once. -/
theorem opened_once (keeps : Bool) (s : State) :
    (step keeps s .rerun).opens = s.opens + s.pages.length := rfl

/-! ## The designs that fail -/

/-- `grown tiled` as it relaunches: three pages of 4, the first pinned past its size by a row that
landed in it. -/
def list (keeps : Bool) : State :=
  let page (start : Nat) (stop : Stop) : Page :=
    ⟨start, 4, stop, some stop, if keeps then some stop else none⟩
  ⟨List.range' 9 21, [page 0 (.key 13), page 13 (.key 17), page 17 .done], 0⟩

/-- With no journal stored, the first page ends at its size and rows 12 and 13 stand in no page. -/
theorem gap :
    let after := [.relaunch, .write 8, .rerun].foldl (step false) (list false)
    [11, 12, 13, 14].map (fun k => after.pages.countP (·.holds k)) = [1, 0, 0, 1] := by
  decide

theorem met :
    let after := [.relaunch, .write 8, .rerun].foldl (step true) (list true)
    [8, 11, 12, 13, 14].map (fun k => after.pages.countP (·.holds k)) = [1, 1, 1, 1, 1] := by
  decide

end Embedded.Tiled
