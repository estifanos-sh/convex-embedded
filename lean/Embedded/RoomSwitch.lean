import Embedded.RoomOrder

/-!
# Online and offline: the switch, re-placement, one snapshot, superseded, leases

The executable model of `docs/spec/sync/peers.yaml` Released, Waited, Ranked, Superseded and
Projected as revision 7 states them.

* **The switch** (`reconnect_holds`, `switch_lands`, `switch_once`): reaching the deployment or a
  stale answer moves no row; the row's fresh answer moves it once, to the answer under own writes.
* **Going offline** (`offline_replaces`, `offline_history_free`, `decided_stays_gone`): every held
  foreign record the answer has not decided places again, so two ends holding one answer and one
  set of records render alike whatever their online histories (causal's `switch_splits`, repair's
  `dropped_splits`); a record the answer decided, committed or refused, never returns.
* **The by-id read** (`reconnect_ends_waits`): at reconnect an end reads by id every row holding a
  foreign cell, so every row switches and every wait ends: revision 3's `hrows` is discharged.
* **One snapshot** (`same_snapshot_once`, `thru_ahead_hides`, `thru_behind_doubles`): a cell's
  content and its unit's fold mark land from one snapshot, or a sum is hidden or counted twice;
  `RoomOrder.counter_exact` is the mark that does.
* **Superseded** (`superseded_power`, `superseded_whole`, `superseded_no_move`, `superseded_kept`).
* **Leases** (`lease_edit_exact`, `lease_insert_exact`, `touched_splits`, `take_splits`).
* **The render is the order's view** (`place_sorted`, `run_sorted`, `render_view`, `shown_live`,
  `fork_by_rank`, `floor_absorbs`): every run keeps the held cells in rank order, and shows only
  those above their row's landed floor and below every proof it holds, so a row's shown foreign
  cells, the placed resets above the floor in any arrival order, render what `RoomOrder.view`
  folds.
* **The anchor wait** (`anchor_no_wait`, `entry_releases`, `read_ends_wait`).
* **The row's render is a fold** (`View.fold_history_free`, `View.fold_equal_kept`,
  `View.fold_archive_own`, `View.fold_delete_stays`): a row's document is its landed copy with the
  standing write of each cell over it, whoever wrote it, so it is a function of the landed copy and
  the writes alone; an own write equal to a foreign one stands once that one is rejected; a
  rejected record's revision is the landed copy under the account's own writes; and a row stays
  gone while any delete stands.
-/

set_option linter.unusedSectionVars false

namespace Embedded
namespace RoomSwitch

/-! ## The switch and going offline -/

/-- A foreign cell a held room record writes: its record, its row, its value and its write's rank
(review 5, N1). -/
structure FCell where
  record : Nat
  row : Nat
  val : Nat
  k : RoomOrder.Key
deriving DecidableEq, Repr

/-- Place a cell by its rank: a key names one write, so a cell at a held key is that write
again. -/
def insF (c : FCell) : List FCell → List FCell
  | [] => [c]
  | x :: xs => if c.k < x.k then c :: x :: xs else if c.k = x.k then x :: xs else x :: insF c xs

def SortedF (l : List FCell) : Prop := l.Pairwise (fun a b => a.k < b.k)

structure End where
  /-- The deployment's last answer for each row. -/
  base : Nat → Nat
  /-- Records the landed answers decided: committed or refused (by the fold mark and the signed
  facts). Only answers and facts grow it. -/
  dec : Nat → Bool
  /-- Every foreign cell of a held room record, kept in rank order (`run_sorted`); never dropped
  by history. -/
  held : List FCell
  own : List (Nat × Nat)
  /-- Foreign records an own record waits on (peers.yaml, Waited). -/
  waits : List Nat
  /-- Rows whose answer read at or past this end's last reconnect has landed. -/
  settled : List Nat
  /-- Each row's floor, the rank of the source its last landed answer carries (review 6, N2). -/
  floor : Nat → Option RoomOrder.Key
  /-- The `(author, turn)` of each proof this end holds: that author's cells from that turn on are
  cut, whichever branch arrived first (review 6, N2). -/
  cuts : List (Nat × Nat)

inductive Ev where
  | place (c : FCell)
  | read (r : Nat)
  | write (row v : Nat)
  | down
  | reconnect
  /-- An answer for `rows`, `fresh` when read at or past this end's reconnect, their floors `fl`,
  deciding `d`. -/
  | land (fresh : Bool) (rows : List Nat) (ans : Nat → Nat) (fl : Nat → Option RoomOrder.Key)
      (d : Nat → Bool)
  /-- A proof against author `a` at turn `t` (peers.yaml, Checked, Forked), a fork's second branch
  arriving among them. -/
  | proof (a t : Nat)

/-- The floor admits a write ranked above it. -/
def aboveF (o : Option RoomOrder.Key) (k : RoomOrder.Key) : Bool :=
  match o with
  | some f => decide (f < k)
  | none => true

/-- A cell stands above its row's floor and below every cut of its author. -/
def End.live (e : End) (c : FCell) : Bool :=
  aboveF (e.floor c.row) c.k && !e.cuts.any (fun p => p.1 == c.k.author && decide (p.2 ≤ c.k.turn))

/-- A foreign cell shows while its record is undecided, its row has not switched, and it is live. -/
def vis (dec : Nat → Bool) (settled : List Nat) (live : FCell → Bool) (c : FCell) : Bool :=
  !dec c.record && !settled.contains c.row && live c

def End.shown (e : End) : List FCell := e.held.filter (vis e.dec e.settled e.live)

/-- A fresh answer lands: the rows' content and floors, the decided set, the rows switched. -/
def End.landed (e : End) (rows : List Nat) (ans : Nat → Nat) (fl : Nat → Option RoomOrder.Key)
    (d : Nat → Bool) : End :=
  { e with base := fun r => if r ∈ rows then ans r else e.base r,
           floor := fun r => if r ∈ rows then fl r else e.floor r,
           dec := fun r => e.dec r || d r, settled := e.settled ++ rows }

def End.step (e : End) : Ev → End
  | .place c => { e with held := insF c e.held }
  | .read r => if e.shown.any (·.record == r) then { e with waits := e.waits ++ [r] } else e
  | .write row v => { e with own := e.own ++ [(row, v)] }
  | .down => { e with settled := [] }
  | .reconnect => e
  | .land fresh rows ans fl d =>
    if fresh then
      { e.landed rows ans fl d with
        waits := e.waits.filter fun r => (e.landed rows ans fl d).shown.any (·.record == r) }
    else e
  | .proof a t => { e with cuts := e.cuts ++ [(a, t)] }

def End.run (e : End) (es : List Ev) : End := es.foldl End.step e

/-- A row renders its last own write, else its last shown foreign cell, else the answer. -/
def End.render (e : End) (row : Nat) : Nat :=
  match (e.own.filter (·.1 == row)).getLast? with
  | some w => w.2
  | none =>
    match (e.shown.filter (·.row == row)).getLast? with
    | some c => c.val
    | none => e.base row

/-- An event that leaves a row's shown cells and own writes as they are. -/
def Quiet (row : Nat) : Ev → Prop
  | .place c => c.row ≠ row
  | .read _ => True
  | .write r _ => r ≠ row
  | .down => False
  | .reconnect => True
  | .land fresh rows _ _ d => fresh = false ∨ (row ∉ rows ∧ ∀ r, d r = false)
  | .proof _ _ => False

theorem filter_insF (c : FCell) (p : FCell → Bool) (hp : p c = false) :
    ∀ l : List FCell, (insF c l).filter p = l.filter p
  | [] => by simp [insF, hp]
  | x :: xs => by
    simp only [insF]
    split
    · simp [hp]
    · split
      · rfl
      · simp only [List.filter_cons]
        rw [filter_insF c p hp xs]

theorem mem_insF {c y : FCell} : ∀ {l : List FCell}, y ∈ insF c l → y = c ∨ y ∈ l
  | [], h => by simp [insF] at h; exact Or.inl h
  | x :: xs, h => by
    simp only [insF] at h
    split at h
    · simpa using h
    · split at h
      · exact Or.inr h
      · rcases List.mem_cons.1 h with rfl | h
        · exact Or.inr (by simp)
        · rcases mem_insF h with h | h
          · exact Or.inl h
          · exact Or.inr (by simp [h])

/-- **Place sorted.** Placing a cell by rank keeps a held list in strict rank order. -/
theorem place_sorted (c : FCell) : ∀ {l : List FCell}, SortedF l → SortedF (insF c l)
  | [], _ => by simp [insF, SortedF]
  | x :: xs, hs => by
    simp only [SortedF, List.pairwise_cons] at hs
    simp only [insF]
    split
    · rename_i hcx
      simp only [SortedF, List.pairwise_cons, List.mem_cons]
      refine ⟨?_, hs.1, hs.2⟩
      rintro y (rfl | hy)
      · exact hcx
      · exact RoomOrder.Key.lt_trans hcx (hs.1 y hy)
    · split
      · simpa [SortedF] using hs
      · rename_i hcx hne
        have hxc : x.k < c.k := by
          rcases RoomOrder.Key.lt_total c.k x.k hne with h | h
          · exact absurd h hcx
          · exact h
        simp only [SortedF, List.pairwise_cons]
        refine ⟨?_, place_sorted c hs.2⟩
        intro y hy
        rcases mem_insF hy with rfl | hy
        · exact hxc
        · exact hs.1 y hy

/-- **Run sorted** (review 5, N1). Every run keeps the held cells in strict rank order, whatever
order they arrived in: only a placement moves them, and it inserts by rank. -/
theorem run_sorted : ∀ (es : List Ev) (e : End), SortedF e.held → SortedF (e.run es).held
  | [], _, h => h
  | ev :: es, e, h => by
    apply run_sorted es
    cases ev with
    | place c => exact place_sorted c h
    | read r => simp only [End.step]; split <;> exact h
    | write _ _ => exact h
    | down => exact h
    | reconnect => exact h
    | land fresh rows ans fl d => cases fresh <;> exact h
    | proof _ _ => exact h

theorem shown_row_step (row : Nat) (e : End) (ev : Ev) (hq : Quiet row ev) :
    (e.step ev).own.filter (·.1 == row) = e.own.filter (·.1 == row) ∧
    (e.step ev).shown.filter (·.row == row) = e.shown.filter (·.row == row) := by
  cases ev with
  | place c =>
    simp only [Quiet] at hq
    refine ⟨rfl, ?_⟩
    have : (c.row == row) = false := by simpa using hq
    show ((insF c e.held).filter (vis e.dec e.settled e.live)).filter (·.row == row) =
      (e.held.filter (vis e.dec e.settled e.live)).filter (·.row == row)
    rw [List.filter_filter, List.filter_filter]
    exact filter_insF _ _ (by simp [this]) _
  | read r => simp only [End.step]; split <;> exact ⟨rfl, rfl⟩
  | write r v =>
    simp only [Quiet] at hq
    refine ⟨?_, rfl⟩
    simp [End.step, List.filter_append, hq]
  | down => simp [Quiet] at hq
  | reconnect => exact ⟨rfl, rfl⟩
  | land fresh rows ans fl d =>
    simp only [Quiet] at hq
    cases fresh with
    | false => exact ⟨rfl, rfl⟩
    | true =>
      rcases hq with hq | ⟨hr, hd⟩
      · cases hq
      refine ⟨rfl, ?_⟩
      simp only [End.step, ite_true, End.shown, End.landed, End.live, vis, List.filter_filter, hd,
        Bool.or_false]
      congr 1
      funext c
      by_cases hc : c.row = row
      · simp [hc, hr]
      · have : (c.row == row) = false := by simpa using hc
        simp [this]
  | proof _ _ => simp [Quiet] at hq

theorem render_of (row : Nat) (e e' : End)
    (ho : e'.own.filter (·.1 == row) = e.own.filter (·.1 == row))
    (hc : e'.shown.filter (·.row == row) = e.shown.filter (·.row == row))
    (hf : e.shown.filter (·.row == row) ≠ []) : e'.render row = e.render row := by
  unfold End.render
  rw [ho, hc]
  cases (e.own.filter (·.1 == row)).getLast? with
  | some w => rfl
  | none =>
    cases h : (e.shown.filter (·.row == row)).getLast? with
    | some c => rfl
    | none => exact absurd (List.getLast?_eq_none_iff.mp h) hf

/-- **Reconnect holds.** A row showing a foreign cell keeps what it shows through reaching the
deployment, a stale answer, and every event on other rows: no row renders an answer older than
what it showed. -/
theorem reconnect_holds (row : Nat) : ∀ (es : List Ev) (e : End), (∀ ev ∈ es, Quiet row ev) →
    e.shown.filter (·.row == row) ≠ [] → (e.run es).render row = e.render row
  | [], _, _, _ => rfl
  | ev :: es, e, hq, hf => by
    have ⟨ho, hc⟩ := shown_row_step row e ev (hq ev (by simp))
    have hf' : (e.step ev).shown.filter (·.row == row) ≠ [] := by rw [hc]; exact hf
    have ih := reconnect_holds row es (e.step ev) (fun x hx => hq x (by simp [hx])) hf'
    simp only [End.run, List.foldl_cons] at ih ⊢
    rw [ih]
    exact render_of row e _ ho hc hf

/-- **Switch lands.** The fresh answer for a row leaves no foreign cell shown on it, and the row
renders the answer under the end's own pending writes. -/
theorem switch_lands (row : Nat) (e : End) (rows : List Nat) (ans : Nat → Nat)
    (fl : Nat → Option RoomOrder.Key) (d : Nat → Bool)
    (hr : row ∈ rows) (ho : e.own.filter (·.1 == row) = []) :
    (e.step (.land true rows ans fl d)).shown.filter (·.row == row) = [] ∧
      (e.step (.land true rows ans fl d)).render row = ans row := by
  have hc : (e.step (.land true rows ans fl d)).shown.filter (·.row == row) = [] := by
    simp only [End.step, ite_true, End.shown, End.landed, vis, List.filter_filter]
    rw [List.filter_eq_nil_iff]
    intro c _
    by_cases h : c.row = row
    · simp [h, hr]
    · have : (c.row == row) = false := by simpa using h
      simp [this]
  refine ⟨hc, ?_⟩
  unfold End.render
  rw [hc]
  simp only [End.step, ite_true, End.landed] at ho ⊢
  rw [ho]
  simp [hr]

/-- **Switch once.** Online, a row showing the room's value keeps it through quiet events, then
shows the fresh answer: one move, never a stale answer between. -/
theorem switch_once (row : Nat) (e : End) (es : List Ev) (hq : ∀ ev ∈ es, Quiet row ev)
    (hf : e.shown.filter (·.row == row) ≠ []) (ho : e.own.filter (·.1 == row) = [])
    (rows : List Nat) (ans : Nat → Nat) (fl : Nat → Option RoomOrder.Key) (d : Nat → Bool)
    (hr : row ∈ rows) :
    (e.run es).render row = e.render row ∧
      ((e.run es).step (.land true rows ans fl d)).render row = ans row := by
  refine ⟨reconnect_holds row es e hq hf, ?_⟩
  have ho' : (e.run es).own.filter (·.1 == row) = [] := by
    have : ∀ (es : List Ev) (e : End), (∀ ev ∈ es, Quiet row ev) →
        (e.run es).own.filter (·.1 == row) = e.own.filter (·.1 == row) := by
      intro es
      induction es with
      | nil => intro e _; rfl
      | cons ev es ih =>
        intro e hq
        simp only [End.run, List.foldl_cons] at ih ⊢
        rw [ih (e.step ev) (fun x hx => hq x (by simp [hx]))]
        exact (shown_row_step row e ev (hq ev (by simp))).1
    rw [this es e hq, ho]
  exact (switch_lands row (e.run es) rows ans fl d hr ho').2

/-- **Offline replaces.** Going offline, every held foreign cell the answers have not decided shows
again on its row, the switch's included, where it stands above its row's floor and no proof cuts it:
the offline render reads the answer, its floors, the decided set, the proofs and the held records
alone. Revision 3 dropped them for good (`dropped_stays`), which split an end
that switched from one that never did (causal's `switch_splits`, repair's `dropped_splits`). -/
theorem offline_replaces (e : End) :
    (e.step .down).shown = e.held.filter (fun c => !e.dec c.record && e.live c) := by
  simp only [End.step, End.shown]
  congr 1
  funext c
  simp [vis, End.live]

/-- **Offline, history free.** Two ends that went offline holding the same answers and floors,
decided set, proofs, held records and own writes render every row alike, whatever each did online: which rows switched,
which stale answers landed, when each reconnected. -/
theorem offline_history_free (e f : End) (es fs : List Ev) (row : Nat)
    (hb : (e.run es).base = (f.run fs).base) (hd : (e.run es).dec = (f.run fs).dec)
    (hh : (e.run es).held = (f.run fs).held) (ho : (e.run es).own = (f.run fs).own)
    (hfl : (e.run es).floor = (f.run fs).floor) (hc : (e.run es).cuts = (f.run fs).cuts) :
    ((e.run es).step .down).render row = ((f.run fs).step .down).render row := by
  have hs : ((e.run es).step .down).shown = ((f.run fs).step .down).shown := by
    rw [offline_replaces, offline_replaces, hh, hd]
    simp only [End.live, hfl, hc]
  unfold End.render
  rw [hs]
  simp only [End.step, ho, hb]

/-- The one in `RoomOrder`'s probe for `switch_splits`: A read the row online and switched off the
undecided `fx`; B never did. Offline both show it. -/
def eA : End := ⟨fun _ => 1, fun _ => false, [⟨50, 0, 7, ⟨0, 1, 5, 0, 0⟩⟩], [], [], [0], fun _ => none, []⟩
def eB : End := ⟨fun _ => 1, fun _ => false, [⟨50, 0, 7, ⟨0, 1, 5, 0, 0⟩⟩], [], [], [], fun _ => none, []⟩

theorem switch_heals : eA.render 0 = 1 ∧ eB.render 0 = 7 ∧
    (eA.step .down).render 0 = 7 ∧ (eB.step .down).render 0 = 7 := by
  decide

/-- **Decided stays gone.** A record an answer decided, committed or refused, never shows again,
offline or online, whoever sends its cells: answers only grow the decided set. Its author keeps a
refused one as a `rejected` revision (`superseded_kept`), so nothing is lost. -/
theorem decided_stays_gone (r : Nat) : ∀ (es : List Ev) (e : End), e.dec r = true →
    (e.run es).dec r = true ∧ ∀ c ∈ (e.run es).shown, c.record ≠ r
  | [], e, h => ⟨h, fun c hc hcr => by
      have := (List.mem_filter.1 hc).2
      simp only [End.run, List.foldl_nil, vis] at this
      simp [hcr, h] at this⟩
  | ev :: es, e, h => by
    have h' : (e.step ev).dec r = true := by
      cases ev with
      | read _ => simp only [End.step]; split <;> exact h
      | land fresh _ _ _ _ =>
        cases fresh
        · exact h
        · simp [End.step, End.landed, h]
      | _ => exact h
    exact decided_stays_gone r es (e.step ev) h'

/-! ## The by-id read at reconnect -/

/-- What an end reads by id at reconnect: every row a shown foreign cell is on. -/
def End.reads (e : End) : List Nat := e.shown.map (·.row)

theorem read_lands_all (e : End) (ans : Nat → Nat) (fl : Nat → Option RoomOrder.Key)
    (d : Nat → Bool) : (e.landed e.reads ans fl d).shown = [] := by
  unfold End.shown
  rw [List.filter_eq_nil_iff]
  intro c hc hv
  by_cases hm : c.row ∈ e.reads
  · simp [vis, End.landed] at hv
    exact hv.1.2.2 hm
  · have hb : vis e.dec e.settled e.live c = false := by
      cases h : vis e.dec e.settled e.live c
      · rfl
      · exact absurd (List.mem_map.2 ⟨c, List.mem_filter.2 ⟨hc, h⟩, rfl⟩) hm
    have hlive : (e.landed e.reads ans fl d).live c = e.live c := by
      simp [End.live, End.landed, hm]
    have h1 : e.dec c.record = false := by
      cases h : e.dec c.record
      · rfl
      · simp [vis, End.landed, h] at hv
    have h2 : e.settled.contains c.row = false := by
      cases h : e.settled.contains c.row
      · rfl
      · simp [vis, End.landed] at hv h
        exact absurd h hv.1.2.1
    have h3 : e.live c = true := by
      cases h : e.live c
      · simp [vis, hlive, h] at hv
      · rfl
    simp [vis, h1, h3] at hb
    simp at h2
    exact h2 hb

/-- **Reconnect ends waits.** The landing of the reconnect's by-id read switches every row a shown
foreign cell is on, so no own record waits on any foreign record after it, whatever the
co-members do: the wait no event ended (review 3, R5) is gone, and revision 3's `waits_end`
needed no hypothesis on which rows land. -/
theorem reconnect_ends_waits (e : End) (ans : Nat → Nat) (fl : Nat → Option RoomOrder.Key)
    (d : Nat → Bool) :
    ((e.step .reconnect).step (.land true (e.step .reconnect).reads ans fl d)).waits = [] := by
  show (e.step (.land true e.reads ans fl d)).waits = []
  simp only [End.step, ite_true]
  rw [read_lands_all]
  simp

/-! ## One snapshot

A cell's content and its unit's fold mark come from one Convex snapshot. Here one author
committed the sums `ds` in turn order; a snapshot at `n` holds the first `n` in the content and says
decided through turn `n`; the end holds every frame and renders the content plus its undecided
sums. -/

def snapRender (ds : List Nat) (content thru : Nat) : Nat :=
  (ds.take content).sum + (ds.drop thru).sum

theorem sum_take_drop : ∀ (ds : List Nat) (n : Nat), (ds.take n).sum + (ds.drop n).sum = ds.sum
  | [], _ => by simp
  | _ :: _, 0 => by simp
  | d :: ds, n + 1 => by
    simp only [List.take_succ_cons, List.drop_succ_cons, List.sum_cons]
    have := sum_take_drop ds n
    omega

/-- **Same snapshot once.** Read from one snapshot, every sum counts exactly once, wherever the
snapshot falls among the commits. -/
theorem same_snapshot_once (ds : List Nat) (n : Nat) : snapRender ds n n = ds.sum :=
  sum_take_drop ds n

/-- A mark read after the content hides the sums committed in between. -/
theorem thru_ahead_hides : snapRender [1, 1, 1] 1 2 = 2 := by decide

/-- A mark read before the content counts them twice. -/
theorem thru_behind_doubles : snapRender [1, 1, 1] 2 1 = 4 := by decide

/-! ## Superseded (L09)

The deployment refuses a late room record `A` whose every write a causally later, blind record `R`
overwrote, at admission, whole. -/

abbrev St := Nat → Nat

/-- Writes applied in order, the last to a cell winning. -/
def upd (s : St) (w : List (Nat × Nat)) : St := fun c =>
  match (w.filter (·.1 == c)).getLast? with
  | some p => p.2
  | none => s c

/-- A record run: what it writes is a function of the state, and of `reads` alone. -/
structure Run where
  reads : List Nat
  out : St → List (Nat × Nat)
  blind : ∀ s s', (∀ c ∈ reads, s c = s' c) → out s = out s'

def Run.apply (r : Run) (s : St) : St := upd s (r.out s)

/-- A plain record: fixed writes, plus whether it inserts, deletes, schedules or writes files. -/
structure Rec where
  writes : List (Nat × Nat)
  other : Bool

/-- The claim stands and `A` is refused: no other op, every write a cell `R` wrote, and `R` read
none of them. -/
def refused (a : Rec) (r : Run) (s : St) : Bool :=
  !a.other && a.writes.all fun w => (r.out s).any (·.1 == w.1) && !r.reads.contains w.1

/-- The deployment admits `A` after `R`: refused, or committed whole. -/
def late (a : Rec) (r : Run) (s : St) : St :=
  if refused a r s then r.apply s else upd (r.apply s) a.writes

theorem upd_out (s : St) (w : List (Nat × Nat)) (c : Nat) (h : ¬ w.any (·.1 == c)) : upd s w c = s c := by
  unfold upd
  have : w.filter (·.1 == c) = [] := by
    rw [List.filter_eq_nil_iff]
    intro x hx he
    exact h (List.any_eq_true.2 ⟨x, hx, he⟩)
  rw [this]; rfl

theorem upd_in (s s' : St) (w : List (Nat × Nat)) (c : Nat) (h : w.any (·.1 == c)) :
    upd s w c = upd s' w c := by
  unfold upd
  cases hl : (w.filter (·.1 == c)).getLast? with
  | some p => rfl
  | none =>
    rw [List.getLast?_eq_none_iff, List.filter_eq_nil_iff] at hl
    obtain ⟨x, hx, he⟩ := List.any_eq_true.1 h
    exact absurd he (hl x hx)

/-- **Superseded power.** What the refusal leaves is what `R`'s author reaches with `A` committed
first: `R`'s run reads none of `A`'s cells, so it writes the same, and it overwrites every one. The
deployment needs no room rank, only two facts it observed itself. -/
theorem superseded_power (a : Rec) (r : Run) (s : St) (h : refused a r s = true) :
    r.apply (upd s a.writes) = r.apply s := by
  unfold refused at h
  simp only [Bool.and_eq_true, Bool.not_eq_true', List.all_eq_true] at h
  have hr : ∀ c ∈ r.reads, upd s a.writes c = s c := by
    intro c hc
    apply upd_out
    intro hany
    obtain ⟨w, hw, he⟩ := List.any_eq_true.1 hany
    have := (h.2 w hw).2
    simp only [beq_iff_eq] at he
    subst he
    simp [hc] at this
  have ho : r.out (upd s a.writes) = r.out s := r.blind _ _ hr
  funext c
  unfold Run.apply
  rw [ho]
  by_cases hc : (r.out s).any (·.1 == c)
  · exact upd_in _ _ _ c hc
  · rw [upd_out _ _ c hc, upd_out _ _ c hc]
    apply upd_out
    intro hany
    obtain ⟨w, hw, he⟩ := List.any_eq_true.1 hany
    have := (h.2 w hw).1
    simp only [beq_iff_eq] at he
    subst he
    exact hc this

/-- **Superseded agrees** (o10 S5). The room agreed on `R`'s value; whether `A` reaches the
deployment before `R` or after it, the deployment ends in one state, so no view moves when Ana
returns. -/
theorem superseded_agrees (a : Rec) (r : Run) (s : St) (h : refused a r s = true) :
    late a r s = r.apply (upd s a.writes) := by
  rw [superseded_power a r s h]; simp [late, h]

/-- An own record on its author's device: pending, then answered. -/
inductive Verdict where
  | pending
  | applied
  | rejected (reason : String)
deriving DecidableEq

structure Revision where
  body : List (Nat × Nat)
  verdict : Verdict

def answer (out : List Revision) (i : Nat) (ref : Bool) : List Revision :=
  out.modify i fun r => { r with verdict := if ref then .rejected "superseded" else .applied }

/-- **Superseded kept** (P5). The refusal keeps `A` on its author's device, body unchanged, as a
`rejected` revision with reason `superseded`: answered, never lost, never retried. -/
theorem superseded_kept (out : List Revision) (i : Nat) (hi : i < out.length) :
    ∃ r ∈ answer out i true, r.body = (out[i]'hi).body ∧ r.verdict = .rejected "superseded" := by
  refine ⟨(answer out i true)[i]'(by simp [answer, hi]), List.getElem_mem _, ?_, ?_⟩ <;>
    simp [answer]

def cellRun (rd : List Nat) (w : List (Nat × Nat)) : Run := ⟨rd, fun _ => w, fun _ _ _ => rfl⟩

/-- **Mixed commits whole.** Ana's `A` writes cells 1 and 2, Ben's `R` overwrote only 1: refusing
would veto 2, which nobody superseded, so `A` commits whole, both cells. -/
theorem mixed_commits_whole :
    refused ⟨[(1, 5), (2, 6)], false⟩ (cellRun [] [(1, 9)]) (fun _ => 0) = false ∧
      late ⟨[(1, 5), (2, 6)], false⟩ (cellRun [] [(1, 9)]) (fun _ => 0) 1 = 5 ∧
      late ⟨[(1, 5), (2, 6)], false⟩ (cellRun [] [(1, 9)]) (fun _ => 0) 2 = 6 := by
  decide

/-- **The ticket.** Ben's reopen read the status Ana's close writes; refusing the close would let
Ben reopen what he could not after it committed, so the claim does not stand. -/
theorem ticket_not_refused :
    refused ⟨[(1, 0)], false⟩ (cellRun [1] [(1, 1)]) (fun _ => 1) = false := by
  decide

/-! ## Leases (L10)

The deployment's last answer is the disclosure: a record's body crosses to an end only when the
end's query over the new state is its answer with the record applied, which Convex's read-set
test decides at field grain. -/

abbrev Row := Nat × (Nat → Nat)

def setF (id f v : Nat) (s : List Row) : List Row :=
  s.map fun r => if r.1 = id then (r.1, fun g => if g = f then v else r.2 g) else r

/-- An untouched stream: the handler passed the stream through by a predicate on `reads`. -/
structure Stream where
  reads : List Nat
  p : (Nat → Nat) → Bool
  only : ∀ x y, (∀ f ∈ reads, x f = y f) → p x = p y

def Stream.q (st : Stream) (s : List Row) : List Row := s.filter (st.p ·.2)

/-- **Lease edit exact.** An edit to a field the stream's handler did not read crosses: the end's
answer with it applied is the query over the new state. -/
theorem lease_edit_exact (st : Stream) (s : List Row) (id f v : Nat) (hf : f ∉ st.reads) :
    st.q (setF id f v s) = setF id f v (st.q s) := by
  unfold Stream.q setF
  rw [List.filter_map]
  congr 1
  apply List.filter_congr
  intro r _
  simp only [Function.comp]
  split
  · apply st.only
    intro g hg
    have : g ≠ f := fun e => hf (e ▸ hg)
    simp [this]
  · rfl

/-- **Lease insert exact.** An insert into an untouched stream crosses with its predicate. -/
theorem lease_insert_exact (st : Stream) (s : List Row) (r : Row) :
    st.q (s ++ [r]) = st.q s ++ (if st.p r.2 then [r] else []) := by
  unfold Stream.q
  rw [List.filter_append]
  cases h : st.p r.2 <;> simp [h]

/-- **Touched splits** (L10 T4). `all` and `noEve` answer alike on every state seen so far; eve's
offline insert splits them, so a write whose inclusion depends on values never crosses. -/
def allRows (s : List Row) : List Nat := s.map (·.1)
def noEve (s : List Row) : List Nat := (s.filter (·.2 0 != 7)).map (·.1)
def seen : List Row := [(1, fun _ => 3)]
def eveRow : Row := (2, fun _ => 7)

theorem touched_splits :
    allRows seen = noEve seen ∧ allRows (seen ++ [eveRow]) ≠ noEve (seen ++ [eveRow]) := by
  decide

/-- **Take splits.** A `take(n)` stream is never untouched: an insert evicts a row the answer
held, so the answer plus the insert is not the query. -/
def ids (s : List Row) : List Nat := s.map (·.1)
def held2 : List Row := [(1, fun _ => 0), (2, fun _ => 0)]
def front : Row := (5, fun _ => 0)

theorem take_splits : ids ((front :: held2).take 2) ≠ ids (held2.take 2 ++ [front]) := by
  decide

/-! ## The render is the order's RoomOrder.view

`End.render` shows a row's last shown foreign cell; `RoomOrder.view` folds the RoomOrder.placed writes sorted
by rank over the answer. They are one value where the end keeps a cell's shown foreign writes in
rank order, those at or below the answer's floor absorbed (peers.yaml, Ranked): a sorted fold of
resets ends on its greatest write above the floor, or on the answer where none is above it. -/

/-- A reset's value, as `End` holds a foreign cell's. -/
def wval (w : RoomOrder.W Nat) : Nat :=
  match w.act with
  | .reset (.val v) => v
  | _ => 0

theorem fold_sorted_last : ∀ (l : List (RoomOrder.W Nat)) (s : RoomOrder.Cell Nat), RoomOrder.Sorted l →
    (∀ w ∈ l, ∃ v, w.act = .reset (.val v)) →
    l.foldl RoomOrder.step s = match l.getLast? with
      | none => s
      | some w => if aboveF s.floor w.k then { content := .val (wval w), floor := some w.k } else s
  | [], _, _, _ => rfl
  | x :: xs, s, hs, hr => by
    simp only [RoomOrder.Sorted, List.pairwise_cons] at hs
    obtain ⟨v, hv⟩ := hr x (by simp)
    have hstep : RoomOrder.step s x = if aboveF s.floor x.k then
        { content := .val (wval x), floor := some x.k } else s := by
      unfold RoomOrder.step aboveF wval
      rw [hv]
      cases s.floor <;> simp
    simp only [List.foldl_cons]
    cases xs with
    | nil => simp [hstep]
    | cons y ys =>
      have ih := fold_sorted_last (y :: ys) (RoomOrder.step s x) hs.2 (fun w hw => hr w (by simp [hw]))
      rw [ih]
      have hlast : (y :: ys).getLast? = some ((y :: ys).getLast (by simp)) :=
        List.getLast?_eq_some_getLast (by simp)
      have hxl : x.k < ((y :: ys).getLast (by simp)).k := hs.1 _ (List.getLast_mem _)
      rw [hlast, List.getLast?_cons_cons, hlast]
      simp only
      rw [hstep]
      by_cases hx : aboveF s.floor x.k = true
      · have hl : aboveF s.floor ((y :: ys).getLast (by simp)).k = true := by
          unfold aboveF at hx ⊢
          cases hf : s.floor with
          | none => rfl
          | some f =>
            rw [hf] at hx
            simp only [decide_eq_true_eq] at hx ⊢
            exact RoomOrder.Key.lt_trans hx hxl
        have h2 : aboveF (some x.k) ((y :: ys).getLast (by simp)).k = true := by
          simp [aboveF, hxl]
        simp only [hx, ite_true, h2, hl]
      · simp only [Bool.not_eq_true] at hx
        simp [hx]

theorem getLast_filter {α : Type} {l : List α} {p : α → Bool} {w : α} (hl : l.getLast? = some w)
    (hp : p w = true) : (l.filter p).getLast? = some w := by
  obtain ⟨ys, rfl⟩ := List.getLast?_eq_some_iff.1 hl
  simp [List.filter_append, hp]

theorem filter_below {l : List (RoomOrder.W Nat)} {s : Option RoomOrder.Key} {w : RoomOrder.W Nat} (hs : RoomOrder.Sorted l)
    (hl : l.getLast? = some w) (hn : aboveF s w.k = false) :
    l.filter (fun x => aboveF s x.k) = [] := by
  obtain ⟨ys, rfl⟩ := List.getLast?_eq_some_iff.1 hl
  rw [List.filter_eq_nil_iff]
  intro x hx hxa
  unfold aboveF at hn hxa
  cases s with
  | none => cases hn
  | some f =>
    simp only [decide_eq_true_eq, decide_eq_false_iff_not] at hn hxa
    rcases List.mem_append.1 hx with hx | hx
    · have hxw : x.k < w.k := (List.pairwise_append.1 hs).2.2 x hx w (by simp)
      have : w.k ≠ f := fun e => RoomOrder.Key.lt_irrefl f (RoomOrder.Key.lt_trans hxa (e ▸ hxw))
      rcases RoomOrder.Key.lt_total w.k f this with h | h
      · exact RoomOrder.Key.lt_irrefl _ (RoomOrder.Key.lt_trans (RoomOrder.Key.lt_trans hxa hxw) h)
      · exact hn h
    · simp at hx; subst hx; exact hn hxa

/-- The render over a row's shown cells listed in the order's rank order. -/
theorem render_view_of (k : RoomOrder.Known Nat) (S : List (RoomOrder.Frame Nat)) (c : Nat) (e : End)
    (hr : ∀ w ∈ RoomOrder.wsort (RoomOrder.writesAt k c (RoomOrder.placed k S c)), ∃ v, w.act = .reset (.val v))
    (hb : (k.cell c).content = .val (e.base c))
    (hs : (e.shown.filter (·.row == c)).map (·.val) =
      ((RoomOrder.wsort (RoomOrder.writesAt k c (RoomOrder.placed k S c))).filter (fun w => aboveF (k.cell c).floor w.k)).map wval)
    (ho : e.own.filter (·.1 == c) = []) (hn : S.Nodup) :
    (RoomOrder.view k S c).content = .val (e.render c) := by
  have hsort := RoomOrder.sorted_wsort _ (RoomOrder.placed_distinct (k := k) hn c)
  unfold RoomOrder.view
  rw [fold_sorted_last _ _ hsort hr]
  unfold End.render
  rw [ho]
  simp only [List.getLast?_nil]
  have hm := congrArg List.getLast? hs
  rw [List.getLast?_map, List.getLast?_map] at hm
  cases hw : (RoomOrder.wsort (RoomOrder.writesAt k c (RoomOrder.placed k S c))).getLast? with
  | none =>
    have : (RoomOrder.wsort (RoomOrder.writesAt k c (RoomOrder.placed k S c))) = [] := List.getLast?_eq_none_iff.1 hw
    rw [this] at hm
    simp only [List.filter_nil, List.getLast?_nil, Option.map_none] at hm
    have : (e.shown.filter (·.row == c)).getLast? = none := by
      cases h : (e.shown.filter (·.row == c)).getLast? with
      | none => rfl
      | some _ => rw [h] at hm; cases hm
    simp [this, hb]
  | some w =>
    by_cases ha : aboveF (k.cell c).floor w.k = true
    · rw [getLast_filter hw ha] at hm
      cases h : (e.shown.filter (·.row == c)).getLast? with
      | none => rw [h] at hm; cases hm
      | some x =>
        rw [h] at hm
        simp only [Option.map_some, Option.some.injEq] at hm
        simp [ha, hm]
    · simp only [Bool.not_eq_true] at ha
      rw [filter_below hsort hw ha] at hm
      simp only [List.getLast?_nil, Option.map_none] at hm
      have : (e.shown.filter (·.row == c)).getLast? = none := by
        cases h : (e.shown.filter (·.row == c)).getLast? with
        | none => rfl
        | some _ => rw [h] at hm; cases hm
      simp [this, ha, hb]

/-! ## The anchor wait (review 4, N12)

A frame states its anchor, the audience log's length its author held; an end places it only once its
own log reaches that length, for the frame's removal count is read there (peers.yaml, Room). A
relayer streams the log's entries before the first frame anchored past what the far end's `hello`
showed held (named before namer), so on an honest link no frame waits, and on any link the entry
that brings the log to a frame's anchor places it: the wait ends on that event, never a clock. -/

structure AEnd where
  log : Nat
  waiting : List (Nat × Nat)
  placed : List Nat

inductive AEv where
  /-- An audience log entry lands. -/
  | entry
  /-- A frame arrives with its id and anchor. -/
  | frame (id anchor : Nat)

def AEnd.step (e : AEnd) : AEv → AEnd
  | .entry =>
    { log := e.log + 1, waiting := e.waiting.filter (fun p => decide (e.log + 1 < p.2)),
      placed := e.placed ++ (e.waiting.filter (fun p => decide (p.2 ≤ e.log + 1))).map (·.1) }
  | .frame i a =>
    if a ≤ e.log then { e with placed := e.placed ++ [i] } else { e with waiting := e.waiting ++ [(i, a)] }

def AEnd.run (e : AEnd) (es : List AEv) : AEnd := es.foldl AEnd.step e

/-- A link that streams each frame after the entries its anchor needs, from log length `l`. -/
def Streamed : Nat → List AEv → Prop
  | _, [] => True
  | l, .entry :: es => Streamed (l + 1) es
  | l, .frame _ a :: es => a ≤ l ∧ Streamed l es

/-- **Anchor no wait.** On a link that streams the log before the frames anchored past it, no frame
ever waits: each places in the commit that takes it. -/
theorem anchor_no_wait : ∀ (es : List AEv) (e : AEnd), e.waiting = [] → Streamed e.log es →
    (e.run es).waiting = []
  | [], _, hw, _ => hw
  | .entry :: es, e, hw, hs => by
    apply anchor_no_wait es
    · simp [AEnd.step, hw]
    · exact hs
  | .frame i a :: es, e, hw, ⟨ha, hs⟩ => by
    apply anchor_no_wait es
    · simp [AEnd.step, ha, hw]
    · simp only [AEnd.step, ha, ite_true]; exact hs

/-- **Entry releases.** The entry that brings the log to a waiting frame's anchor places it, in that
event: every frame still waiting after it is anchored past the log. -/
theorem entry_releases (e : AEnd) :
    ∀ p ∈ (e.step .entry).waiting, (e.step .entry).log < p.2 := by
  intro p hp
  simp only [AEnd.step, List.mem_filter, decide_eq_true_eq] at hp
  exact hp.2

/-! ## The render is the order's view, established (review 5, N1) -/

/-- A shown cell as the write the order folds. -/
def toW (x : FCell) : RoomOrder.W Nat := ⟨x.k, .reset (.val x.val)⟩

/-- **The render is the view.** An end whose held cells are in rank order, as every run keeps them
(`run_sorted`), and whose shown cells on a row are the placed resets above the answer's floor, in
any order, with no own write on the row, renders the content `RoomOrder.view` folds. -/
theorem render_view (k : RoomOrder.Known Nat) (S : List (RoomOrder.Frame Nat)) (c : Nat) (e : End)
    (hr : ∀ w ∈ RoomOrder.wsort (RoomOrder.writesAt k c (RoomOrder.placed k S c)),
      ∃ v, w.act = .reset (.val v))
    (hb : (k.cell c).content = .val (e.base c)) (hsort : SortedF e.held)
    (hs : ((e.shown.filter (·.row == c)).map toW).Perm
      ((RoomOrder.wsort (RoomOrder.writesAt k c (RoomOrder.placed k S c))).filter
        (fun w => aboveF (k.cell c).floor w.k)))
    (ho : e.own.filter (·.1 == c) = []) (hn : S.Nodup) :
    (RoomOrder.view k S c).content = .val (e.render c) := by
  have h1 : RoomOrder.Sorted ((e.shown.filter (·.row == c)).map toW) := by
    unfold RoomOrder.Sorted
    rw [List.pairwise_map]
    exact ((hsort.filter _).filter _)
  have h2 : RoomOrder.Sorted ((RoomOrder.wsort (RoomOrder.writesAt k c
      (RoomOrder.placed k S c))).filter (fun w => aboveF (k.cell c).floor w.k)) :=
    (RoomOrder.sorted_wsort _ (RoomOrder.placed_distinct (k := k) hn c)).filter _
  have heq := RoomOrder.eq_of_perm_sorted hs h1 h2
  apply render_view_of k S c e hr hb _ ho hn
  rw [← heq, List.map_map]
  rfl

/-! ## The floor and the cut, in `End` (review 6, N2)

`End` keeps each row's landed floor and the proofs it holds, so a foreign cell ranked at or below
its row's source, or of an author a proof cuts at or below its turn, never shows, whichever branch of
a fork arrived first: `render_view`'s floor and cut clauses are `End`'s own. -/

/-- **Shown is live.** Every shown cell stands above its row's landed floor and below every proof
against its author. -/
theorem shown_live (e : End) (c : FCell) (h : c ∈ e.shown) :
    aboveF (e.floor c.row) c.k = true ∧ ∀ p ∈ e.cuts, p.1 = c.k.author → c.k.turn < p.2 := by
  have hv := (List.mem_filter.1 h).2
  simp only [vis, End.live, Bool.and_eq_true, Bool.not_eq_true', List.any_eq_false] at hv
  refine ⟨hv.2.1, fun p hp ha => ?_⟩
  have := hv.2.2 p hp
  rw [ha] at this
  simp at this
  omega

def e0 : End := ⟨fun _ => 0, fun _ => false, [], [], [], [], fun _ => none, []⟩
def fa : FCell := ⟨1, 0, 5, ⟨0, 1, 3, 4, 0⟩⟩
def fb : FCell := ⟨2, 0, 7, ⟨0, 1, 3, 4, 0⟩⟩

/-- **Fork by rank** (review 6, S4). A fork's two branches at one author and turn, in either
arrival order, with the proof their meeting is: neither shows, as the order cuts both. -/
theorem fork_by_rank :
    (e0.run [.place fa, .place fb, .proof 3 4]).render 0 = 0 ∧
      (e0.run [.place fb, .place fa, .proof 3 4]).render 0 = 0 := by
  decide

def low : FCell := ⟨3, 0, 4, ⟨0, 1, 2, 0, 0⟩⟩
def eAns : End := ⟨fun _ => 20, fun _ => false, [], [], [], [], fun _ => some ⟨0, 9, 1, 0, 0⟩, []⟩

/-- **Floor absorbs** (review 6, S5). A placed reset ranked below the answer's source is absorbed
in `End`, as in `RoomOrder.view`. -/
theorem floor_absorbs : (eAns.run [.place low]).render 0 = 20 := by decide

/-! ## A frame anchored past the log (review 5, N6) -/

/-- An online log read answering length `n` lands the entries to `n` and refuses each waiting
frame anchored past it: the shorter length is the deployment's word, so no one is convicted. -/
def AEnd.read (e : AEnd) (n : Nat) : AEnd × List Nat :=
  ({ log := max e.log n, waiting := [],
     placed := e.placed ++ (e.waiting.filter (fun p => decide (p.2 ≤ max e.log n))).map (·.1) },
   (e.waiting.filter (fun p => decide (max e.log n < p.2))).map (·.1))

/-- **Read ends the wait.** After a log read, no frame waits: each waiting frame is placed or
refused. -/
theorem read_ends_wait (e : AEnd) (n : Nat) :
    (e.read n).1.waiting = [] ∧
      ∀ p ∈ e.waiting, p.1 ∈ (e.read n).1.placed ∨ p.1 ∈ (e.read n).2 := by
  refine ⟨rfl, fun p hp => ?_⟩
  by_cases h : p.2 ≤ max e.log n
  · exact Or.inl (List.mem_append_right _ (List.mem_map.2 ⟨p, List.mem_filter.2 ⟨hp, by simp [h]⟩, rfl⟩))
  · exact Or.inr (List.mem_map.2 ⟨p, List.mem_filter.2 ⟨hp, by simp; omega⟩, rfl⟩)

/-! ## The row's render (docs/spec/sync/peers.yaml, Released; mutations/revisions.yaml, Archive)

One cell's placed writes, each with its rank, whether this account wrote it and what it sets
(`none` on the row's own cell is a delete); ranks distinct. Values are `Nat`. Marks, floors, epochs
and sums stay `RoomOrder`'s: the fold here is what the document holds once they decided which
writes stand. -/

namespace View

structure W where
  rank : Nat
  own : Bool
  val : Option Nat
deriving DecidableEq, Repr

/-- The standing write: the greatest rank. -/
def top : List W → Option W
  | [] => none
  | w :: ws =>
    match top ws with
    | none => some w
    | some t => if t.rank < w.rank then some w else some t

/-- A field renders its standing write's value, else the landed copy's. -/
def field (landed : Option Nat) (ws : List W) : Option Nat :=
  match top ws with
  | none => landed
  | some w => w.val

/-- The row is present where it landed and no delete stands: a delete is final (`Placed`). -/
def present (landed : Bool) (deletes : List W) : Bool :=
  landed && deletes.isEmpty

/-- A rejected own record's archive: the landed copy under this account's writes alone. -/
def archive (landed : Option Nat) (ws : List W) : Option Nat :=
  field landed (ws.filter (·.own))

/-- Two writes of distinct ranks render alike in either arrival order. -/
theorem fold_history_free (landed : Option Nat) (a b : W) (h : a.rank ≠ b.rank) :
    field landed [a, b] = field landed [b, a] := by
  unfold field top
  simp only [top]
  by_cases hab : a.rank < b.rank
  · have : ¬ b.rank < a.rank := Nat.lt_asymm hab
    simp [hab, this]
  · have hba : b.rank < a.rank := by omega
    simp [hab, hba]

/-- Landed 0; another account sets 5 (rank 1); this account, reading 5, writes 5 (rank 2), framed
from its write set; the other's record is rejected: the field is this account's 5. -/
theorem fold_equal_kept :
    field (some 0) [⟨2, true, some 5⟩, ⟨1, false, some 5⟩] = some 5 ∧
      field (some 0) [⟨2, true, some 5⟩] = some 5 := by
  decide

/-- This account writes 7 at rank 0 under another's 5 at rank 1: the row shows 5, and the
rejected record's revision holds 7. -/
theorem fold_archive_own :
    field (some 0) [⟨1, false, some 5⟩, ⟨0, true, some 7⟩] = some 5 ∧
      archive (some 0) [⟨1, false, some 5⟩, ⟨0, true, some 7⟩] = some 7 := by
  decide

/-- Another account's delete and this account's other device's: the row is gone, and stays gone
once either is retracted. -/
theorem fold_delete_stays :
    present true [⟨2, true, none⟩, ⟨1, false, none⟩] = false ∧
      present true [⟨1, false, none⟩] = false ∧ present true [⟨2, true, none⟩] = false := by
  decide

end View

end RoomSwitch
end Embedded
