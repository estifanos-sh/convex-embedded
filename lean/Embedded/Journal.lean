/-!
# Where a cut call's mark lives

`docs/spec/storage/migration.md, Policy` and `docs/spec/storage/outbox.md, Reconcile`: a cutover
cuts a suffix of a partition's queue, and the next carry keeps each cut call as a refusal. Two
designs step the same ops:

- `old`: the store owns the mark. A cut call's queue row and push are replaced by a store record,
  and the outbox holds an ordinary live call.
- `new`: the outbox owns the mark, a `cut` record laid by the cutover's commit. The queue row stays,
  and the carry reads the call's status from the outbox alone.

Each op is one commit, so one frame: a power cut keeps it whole or not at all, and which frames it
keeps is `Embedded.Outbox`'s. One partition. `base` is the store's queued base, which a cut call's
images are diffs against in `old` and which goes when the queue of pushes empties.
-/

namespace Embedded.Journal

inductive Design where
  | old
  | new
deriving DecidableEq, Repr

structure State where
  /-- Outbox: every call appended, in order. -/
  log : List Nat := []
  /-- Outbox: the calls a `settled` names. -/
  done : List Nat := []
  /-- Outbox: the calls a `cut` names (`new`). -/
  mark : List Nat := []
  /-- Store: the queue rows. -/
  rows : List Nat := []
  /-- Store: the cut records (`old`). -/
  cuts : List Nat := []
  /-- Store: the queued base is held. -/
  base : Bool := false
  /-- The store was emptied and the partition not carried since. -/
  emptied : Bool := false
  /-- A carry is owed. -/
  owed : Bool := false
  /-- What the deployment answered. -/
  answered : List Nat := []
  /-- What a carry kept as refused, and whether its images were whole. -/
  refused : List (Nat × Bool) := []
deriving DecidableEq, Repr

inductive Op where
  | commit (c : Nat)
  /-- A migration cuts over, keeping the first `keep` calls still sendable. -/
  | cutover (keep : Nat)
  | settle (c : Nat)
  | empty
  | carry
deriving DecidableEq, Repr

/-- The calls the push may send. -/
def sendable : Design → State → List Nat
  | .old, s => s.rows
  | .new, s => s.rows.filter fun c => decide (c ∉ s.mark)

/-- The status count (`docs/spec/sync/status.yaml`, Inflight), read off the store alone. -/
def count (s : State) : Nat := s.rows.length

def live (s : State) : List Nat := s.log.filter fun c => decide (c ∉ s.done)

def step (d : Design) (s : State) : Op → State
  | .commit c =>
    if c ∈ s.log then s
    else { s with log := s.log ++ [c], rows := s.rows ++ [c], base := true }
  | .cutover keep =>
    if s.emptied then s
    else
      let tail := (sendable d s).drop keep
      match d with
      | .old =>
        { s with cuts := s.cuts ++ tail, rows := s.rows.take keep, owed := s.owed || !tail.isEmpty }
      | .new => { s with mark := s.mark ++ tail, owed := s.owed || !tail.isEmpty }
  | .settle c =>
    if c ∈ sendable d s then
      let rows := s.rows.filter fun x => decide (x ≠ c)
      { s with
        done := s.done ++ [c]
        answered := s.answered ++ [c]
        rows := rows
        base := match d with
          | .old => s.base && !rows.isEmpty
          | .new => s.base }
    else s
  | .empty => { s with rows := [], cuts := [], base := false, emptied := true, owed := true }
  | .carry =>
    match d with
    | .old =>
      let done := s.done ++ s.cuts
      { s with
        done := done
        refused := s.refused ++ s.cuts.map (·, s.base)
        rows := s.log.filter fun c => decide (c ∉ done)
        cuts := [], emptied := false, owed := false }
    | .new =>
      let doomed := (live s).filter fun c => decide (c ∈ s.mark)
      { s with
        done := s.done ++ doomed
        refused := s.refused ++ doomed.map (·, true)
        rows := (live s).filter fun c => decide (c ∉ s.mark)
        emptied := false, owed := false }

def run (d : Design) (ops : List Op) : State := ops.foldl (step d) {}

/-! ## What `old` does and `new` does not -/

/-- Cut, emptied before the carry: `old` sends the call again as live. -/
theorem old_emptied_sends_cut :
    sendable .old (run .old [.commit 1, .cutover 0, .empty, .carry]) = [1] := by decide

theorem new_emptied_refuses_cut :
    let s := run .new [.commit 1, .cutover 0, .empty, .carry]
    sendable .new s = [] ∧ s.refused = [(1, true)] := by decide

/-- Between a cutover and its carry `old` counts none of the cut calls. -/
theorem old_miscounts :
    let s := run .old [.commit 1, .commit 2, .cutover 0]
    count s = 0 ∧ (live s).length = 2 := by decide

/-- A call before the cut settles first: `old` drops the base the cut call's images stand on. -/
theorem old_drops_base :
    (run .old [.commit 1, .commit 2, .cutover 1, .settle 1, .carry]).refused = [(2, false)] := by
  decide

theorem new_keeps_base :
    (run .new [.commit 1, .commit 2, .cutover 1, .settle 1, .carry]).refused = [(2, true)] := by
  decide

/-- A second migration before the carry keeps the first one's cut. -/
theorem new_second_cutover :
    (run .new [.commit 1, .commit 2, .cutover 1, .cutover 0, .carry]).refused
      = [(1, true), (2, true)] := by decide

/-- A call committed between a cutover and its carry breaks the suffix: the kernel must hold it. -/
theorem commit_before_carry_parts_the_suffix :
    let s := run .new [.commit 1, .cutover 0, .commit 2]
    s.rows = [1, 2] ∧ s.mark = [1] := by decide

/-! ## What `new` keeps on every trace -/

structure Holds (s : State) : Prop where
  logNodup : s.log.Nodup
  logged : ∀ c ∈ s.mark, c ∈ s.log
  doneLogged : ∀ c ∈ s.done, c ∈ s.log
  queued : ∀ c ∈ s.rows, c ∈ s.log ∧ c ∉ s.done
  /-- A store not emptied holds exactly the outbox's live calls, in their order. -/
  exact : s.emptied = false → s.rows = live s
  answeredDone : ∀ c ∈ s.answered, c ∈ s.done
  answeredUncut : ∀ c ∈ s.answered, c ∉ s.mark
  refusedCut : ∀ c b, (c, b) ∈ s.refused → c ∈ s.mark ∧ c ∈ s.done ∧ b = true
  refusedOnce : (s.refused.map Prod.fst).Nodup
  ended : ∀ c ∈ s.done, c ∈ s.answered ∨ (c, true) ∈ s.refused
  carried : s.owed = false → ∀ c ∈ s.mark, c ∈ s.done
  emptiedOwes : s.emptied = true → s.owed = true

theorem holds_start : Holds {} := by
  constructor <;> simp [live]

theorem mem_live {s : State} {c : Nat} : c ∈ live s ↔ c ∈ s.log ∧ c ∉ s.done := by
  simp [live]

theorem filter_snoc_done (l done : List Nat) (c : Nat) :
    l.filter (fun x => decide (x ∉ done ++ [c]))
      = (l.filter fun x => decide (x ∉ done)).filter fun x => decide (x ≠ c) := by
  rw [List.filter_filter]
  apply List.filter_congr
  intro x _
  simp [and_comm]

theorem sendable_new {s : State} {c : Nat} (h : c ∈ sendable .new s) :
    c ∈ s.rows ∧ c ∉ s.mark := by
  simpa [sendable] using h

theorem holds_step (s : State) (o : Op) (h : Holds s) : Holds (step .new s o) := by
  cases o with
  | commit c =>
    simp only [step]
    split
    · exact h
    · rename_i fresh
      have undone : c ∉ s.done := fun hd => fresh (h.doneLogged c hd)
      refine ⟨?_, ?_, ?_, ?_, ?_, h.answeredDone, h.answeredUncut, h.refusedCut, h.refusedOnce,
        h.ended, h.carried, h.emptiedOwes⟩
      · exact List.nodup_append.2 ⟨h.logNodup, by simp, by
          intro a ha b hb e
          simp only [List.mem_singleton] at hb
          exact fresh (hb ▸ e ▸ ha)⟩
      · exact fun x hx => List.mem_append_left _ (h.logged x hx)
      · exact fun x hx => List.mem_append_left _ (h.doneLogged x hx)
      · intro x hx
        rcases List.mem_append.1 hx with hx | hx
        · exact ⟨List.mem_append_left _ (h.queued x hx).1, (h.queued x hx).2⟩
        · simp only [List.mem_singleton] at hx
          subst hx
          exact ⟨by simp, undone⟩
      · intro he
        have := h.exact he
        simp only [live] at this ⊢
        simp [List.filter_append, this, undone]
  | cutover keep =>
    simp only [step]
    split
    · exact h
    · rename_i stands
      have tail : ∀ x ∈ (sendable .new s).drop keep, x ∈ s.rows ∧ x ∉ s.mark :=
        fun x hx => sendable_new (List.mem_of_mem_drop hx)
      refine ⟨h.logNodup, ?_, h.doneLogged, h.queued, h.exact, h.answeredDone, ?_, ?_,
        h.refusedOnce, h.ended, ?_, fun he => absurd he stands⟩
      · intro x hx
        rcases List.mem_append.1 hx with hx | hx
        · exact h.logged x hx
        · exact (h.queued x (tail x hx).1).1
      · intro x hx hm
        rcases List.mem_append.1 hm with hm | hm
        · exact h.answeredUncut x hx hm
        · exact (h.queued x (tail x hm).1).2 (h.answeredDone x hx)
      · intro x b hx
        have := h.refusedCut x b hx
        exact ⟨List.mem_append_left _ this.1, this.2⟩
      · intro ho x hx
        simp only [Bool.or_eq_false_iff, Bool.not_eq_false', List.isEmpty_iff] at ho
        rw [ho.2, List.append_nil] at hx
        exact h.carried ho.1 x hx
  | settle c =>
    simp only [step]
    split
    · rename_i sent
      have ⟨inRows, uncut⟩ := sendable_new sent
      have ⟨inLog, _⟩ := h.queued c inRows
      refine ⟨h.logNodup, h.logged, ?_, ?_, ?_, ?_, ?_, ?_, h.refusedOnce, ?_, ?_,
        h.emptiedOwes⟩
      · intro x hx
        rcases List.mem_append.1 hx with hx | hx
        · exact h.doneLogged x hx
        · simp only [List.mem_singleton] at hx
          exact hx ▸ inLog
      · intro x hx
        simp only [List.mem_filter, decide_eq_true_eq] at hx
        refine ⟨(h.queued x hx.1).1, fun hd => ?_⟩
        rcases List.mem_append.1 hd with hd | hd
        · exact (h.queued x hx.1).2 hd
        · exact hx.2 (by simpa using hd)
      · intro he
        have := h.exact he
        simp only [live] at this ⊢
        rw [filter_snoc_done, ← this]
      · intro x hx
        rcases List.mem_append.1 hx with hx | hx
        · exact List.mem_append_left _ (h.answeredDone x hx)
        · exact List.mem_append_right _ hx
      · intro x hx
        rcases List.mem_append.1 hx with hx | hx
        · exact h.answeredUncut x hx
        · simp only [List.mem_singleton] at hx
          exact hx ▸ uncut
      · intro x b hx
        have := h.refusedCut x b hx
        exact ⟨this.1, List.mem_append_left _ this.2.1, this.2.2⟩
      · intro x hx
        rcases List.mem_append.1 hx with hx | hx
        · rcases h.ended x hx with ha | hr
          · exact Or.inl (List.mem_append_left _ ha)
          · exact Or.inr hr
        · exact Or.inl (List.mem_append_right _ hx)
      · exact fun ho x hx => List.mem_append_left _ (h.carried ho x hx)
    · exact h
  | empty =>
    exact ⟨h.logNodup, h.logged, h.doneLogged, by simp [step], by simp [step], h.answeredDone,
      h.answeredUncut, h.refusedCut, h.refusedOnce, h.ended, by simp [step], by simp [step]⟩
  | carry =>
    have doomed : ∀ x, x ∈ (live s).filter (fun c => decide (c ∈ s.mark))
        ↔ x ∈ s.log ∧ x ∉ s.done ∧ x ∈ s.mark := by
      intro x
      simp [live, and_comm]
    simp only [step]
    refine ⟨h.logNodup, h.logged, ?_, ?_, ?_, ?_, h.answeredUncut, ?_, ?_, ?_, ?_, by simp⟩
    · intro x hx
      rcases List.mem_append.1 hx with hx | hx
      · exact h.doneLogged x hx
      · exact ((doomed x).1 hx).1
    · intro x hx
      simp only [List.mem_filter, mem_live, decide_eq_true_eq] at hx
      refine ⟨hx.1.1, fun hd => ?_⟩
      rcases List.mem_append.1 hd with hd | hd
      · exact hx.1.2 hd
      · exact hx.2 ((doomed x).1 hd).2.2
    · intro _
      simp only [live, List.filter_filter]
      apply List.filter_congr
      intro x hx
      by_cases hd : x ∈ s.done <;> by_cases hm : x ∈ s.mark <;> simp [hd, hm, hx]
    · exact fun x hx => List.mem_append_left _ (h.answeredDone x hx)
    · intro x b hx
      rcases List.mem_append.1 hx with hx | hx
      · have := h.refusedCut x b hx
        exact ⟨this.1, List.mem_append_left _ this.2.1, this.2.2⟩
      · obtain ⟨y, hy, e⟩ := List.mem_map.1 hx
        cases e
        exact ⟨((doomed _).1 hy).2.2, List.mem_append_right _ hy, rfl⟩
    · have names : ∀ l : List Nat, (l.map fun c => (c, true)).map Prod.fst = l := by
        intro l
        induction l <;> simp_all
      rw [List.map_append, names]
      refine List.nodup_append.2 ⟨h.refusedOnce,
        List.Pairwise.filter _ (List.Pairwise.filter _ h.logNodup), ?_⟩
      intro a ha b hb e
      obtain ⟨⟨x, f⟩, hx, rfl⟩ := List.mem_map.1 ha
      exact ((doomed b).1 hb).2.1 (e ▸ (h.refusedCut x f hx).2.1)
    · intro x hx
      rcases List.mem_append.1 hx with hx | hx
      · rcases h.ended x hx with ha | hr
        · exact Or.inl ha
        · exact Or.inr (List.mem_append_left _ hr)
      · exact Or.inr (List.mem_append_right _ (List.mem_map.2 ⟨x, hx, rfl⟩))
    · intro _ x hx
      by_cases hd : x ∈ s.done
      · exact List.mem_append_left _ hd
      · exact List.mem_append_right _ ((doomed x).2 ⟨h.logged x hx, hd, hx⟩)

theorem holds_run (ops : List Op) : Holds (run .new ops) := by
  unfold run
  suffices ∀ s, Holds s → Holds (ops.foldl (step .new) s) from this _ holds_start
  induction ops with
  | nil => exact fun _ h => h
  | cons o ops ih => exact fun s h => ih _ (holds_step s o h)

/-- A call the deployment answered is never also kept as cut, and the other way round. -/
theorem once (ops : List Op) :
    let s := run .new ops
    (s.refused.map Prod.fst).Nodup ∧ ∀ c ∈ s.answered, ∀ b, (c, b) ∉ s.refused := by
  have h := holds_run ops
  exact ⟨h.refusedOnce, fun c ha b hr => h.answeredUncut c ha (h.refusedCut c b hr).1⟩

/-- A cut call is never sent again, whatever empties the store. -/
theorem cut_never_sent (ops : List Op) :
    ∀ c ∈ (run .new ops).mark, c ∉ sendable .new (run .new ops) :=
  fun _ hm hs => (sendable_new hs).2 hm

/-- After a carry every cut call is kept as refused, its images whole. -/
theorem cut_kept (ops : List Op) (carried : (run .new ops).owed = false) :
    ∀ c ∈ (run .new ops).mark, (c, true) ∈ (run .new ops).refused := by
  intro c hm
  have h := holds_run ops
  rcases h.ended c (h.carried carried c hm) with ha | hr
  · exact absurd hm (h.answeredUncut c ha)
  · exact hr

/-- Every appended call is live, answered or refused, and a store not emptied queues the live. -/
theorem no_loss (ops : List Op) :
    let s := run .new ops
    ∀ c ∈ s.log, c ∈ live s ∨ c ∈ s.answered ∨ (c, true) ∈ s.refused := by
  intro s c hc
  by_cases hd : c ∈ s.done
  · exact Or.inr ((holds_run ops).ended c hd)
  · exact Or.inl (mem_live.2 ⟨hc, hd⟩)

theorem counted (ops : List Op) (stands : (run .new ops).emptied = false) :
    count (run .new ops) = (live (run .new ops)).length := by
  rw [count, (holds_run ops).exact stands]

/-! ## The cut is a suffix, where no call is committed before its carry -/

def heldStep (s : State) : Op → State
  | .commit c => if s.owed then s else step .new s (.commit c)
  | o => step .new s o

def Suffix (mark l : List Nat) : Prop := l.Pairwise fun a b => a ∈ mark → b ∈ mark

theorem suffix_cut (mark : List Nat) :
    ∀ (l : List Nat), l.Nodup → Suffix mark l → ∀ keep,
      Suffix (mark ++ (l.filter fun c => decide (c ∉ mark)).drop keep) l
  | [], _, _, _ => List.Pairwise.nil
  | a :: l, nodup, closed, keep => by
    have ⟨fresh, rest⟩ := List.nodup_cons.1 nodup
    have ⟨head, tail⟩ := List.pairwise_cons.1 closed
    by_cases ha : a ∈ mark
    · have all : ∀ b ∈ l, b ∈ mark := fun b hb => head b hb ha
      refine List.pairwise_cons.2 ⟨fun b hb _ => List.mem_append_left _ (all b hb), ?_⟩
      exact List.Pairwise.imp_of_mem (fun _ hb _ _ => List.mem_append_left _ (all _ hb)) tail
    · rw [List.filter_cons_of_pos (by simpa using ha)]
      cases keep with
      | zero =>
        have all : ∀ b ∈ l, b ∈ mark ++ a :: l.filter fun c => decide (c ∉ mark) := by
          intro b hb
          by_cases hm : b ∈ mark
          · exact List.mem_append_left _ hm
          · exact List.mem_append_right _
              (List.mem_cons_of_mem _ (List.mem_filter.2 ⟨hb, by simpa using hm⟩))
        rw [List.drop_zero]
        refine List.pairwise_cons.2 ⟨fun b hb _ => all b hb, ?_⟩
        exact List.Pairwise.imp_of_mem (fun _ hb _ _ => all _ hb) tail
      | succ keep =>
        rw [List.drop_succ_cons]
        refine List.pairwise_cons.2 ⟨fun b _ hm => ?_, suffix_cut mark l rest tail keep⟩
        rcases List.mem_append.1 hm with hm | hm
        · exact absurd hm ha
        · exact absurd (List.mem_filter.1 (List.mem_of_mem_drop hm)).1 fresh

theorem suffix_step (s : State) (o : Op) (h : Holds s) (c : Suffix s.mark (live s)) :
    Holds (heldStep s o) ∧ Suffix (heldStep s o).mark (live (heldStep s o)) := by
  cases o with
  | commit x =>
    simp only [heldStep]
    split
    · exact ⟨h, c⟩
    · rename_i ready
      refine ⟨holds_step s _ h, ?_⟩
      have uncut : ∀ a ∈ live s, a ∉ s.mark := fun a ha hm =>
        (mem_live.1 ha).2 (h.carried (by simpa using ready) a hm)
      simp only [step]
      split
      · exact c
      · rename_i fresh
        have undone : x ∉ s.done := fun hd => fresh (h.doneLogged x hd)
        have : (s.log ++ [x]).filter (fun y => decide (y ∉ s.done)) = live s ++ [x] := by
          simp [live, List.filter_append, undone]
        show Suffix s.mark ((s.log ++ [x]).filter fun y => decide (y ∉ s.done))
        rw [this]
        exact List.pairwise_append.2 ⟨c, by simp,
          fun a ha _ _ hm => absurd hm (uncut a ha)⟩
  | cutover keep =>
    refine ⟨holds_step s (.cutover keep) h, ?_⟩
    simp only [heldStep, step]
    split
    · exact c
    · rename_i stands
      have nodup : (live s).Nodup := List.Pairwise.filter _ h.logNodup
      simp only [sendable, h.exact (by simpa using stands)]
      exact suffix_cut s.mark (live s) nodup c keep
  | settle x =>
    refine ⟨holds_step s (.settle x) h, ?_⟩
    simp only [heldStep, step]
    split
    · show Suffix s.mark (s.log.filter fun y => decide (y ∉ s.done ++ [x]))
      rw [filter_snoc_done]
      exact List.Pairwise.filter _ c
    · exact c
  | empty => exact ⟨holds_step s .empty h, c⟩
  | carry =>
    refine ⟨holds_step s .carry h, ?_⟩
    have carried := holds_step s .carry h
    refine List.Pairwise.imp_of_mem (R := fun _ _ => True) (fun ha _ _ hm => ?_) ?_
    · exact absurd (carried.carried (by simp [step]) _ hm) (mem_live.1 ha).2
    · exact List.pairwise_of_forall fun _ _ => trivial

theorem cut_suffix (ops : List Op) :
    let s := ops.foldl heldStep {}
    Suffix s.mark (live s) := by
  suffices ∀ s, Holds s → Suffix s.mark (live s) →
      Suffix (ops.foldl heldStep s).mark (live (ops.foldl heldStep s)) from
    this _ holds_start (by simp [Suffix, live])
  induction ops with
  | nil => exact fun _ _ c => c
  | cons o ops ih =>
    intro s h c
    have next := suffix_step s o h c
    exact ih _ next.1 next.2

/-! ## A compaction keeps a live call's mark

The frames themselves: a compaction lays each live call and, where it is cut, its `cut` after it
(`docs/spec/storage/outbox.md, Compact`), and drops every other record. -/

inductive Record where
  | call (c : Nat)
  | cut (c : Nat)
  | settled (c : Nat)
deriving DecidableEq, Repr

def liveIn (rs : List Record) (c : Nat) : Bool :=
  decide (Record.call c ∈ rs) && decide (Record.settled c ∉ rs)

def cutIn (rs : List Record) (c : Nat) : Bool := decide (Record.cut c ∈ rs)

def calls (rs : List Record) : List Nat :=
  rs.filterMap fun
    | .call c => some c
    | _ => none

def compact (rs : List Record) : List Record :=
  ((calls rs).filter (liveIn rs)).flatMap fun c =>
    if cutIn rs c then [.call c, .cut c] else [.call c]

theorem mem_calls {rs : List Record} {c : Nat} : c ∈ calls rs ↔ Record.call c ∈ rs := by
  simp only [calls, List.mem_filterMap]
  constructor
  · rintro ⟨r, hr, e⟩
    cases r <;> simp at e
    exact e ▸ hr
  · exact fun h => ⟨_, h, rfl⟩

theorem mem_compact {rs : List Record} {r : Record} :
    r ∈ compact rs ↔
      ∃ c, liveIn rs c = true ∧ (r = .call c ∨ r = .cut c ∧ cutIn rs c = true) := by
  simp only [compact, List.mem_flatMap, List.mem_filter, mem_calls]
  constructor
  · rintro ⟨c, ⟨_, alive⟩, hr⟩
    refine ⟨c, alive, ?_⟩
    split at hr <;> rename_i marked
    · rcases List.mem_cons.1 hr with e | hr
      · exact Or.inl e
      · exact Or.inr ⟨by simpa using hr, marked⟩
    · exact Or.inl (by simpa using hr)
  · rintro ⟨c, alive, hr⟩
    have held : Record.call c ∈ rs := by
      simp only [liveIn, Bool.and_eq_true, decide_eq_true_eq] at alive
      exact alive.1
    refine ⟨c, ⟨held, alive⟩, ?_⟩
    rcases hr with rfl | ⟨rfl, marked⟩
    · split <;> simp
    · simp [marked]

theorem compact_keeps (rs : List Record) (c : Nat) :
    liveIn (compact rs) c = liveIn rs c ∧
      (liveIn rs c = true → cutIn (compact rs) c = cutIn rs c) := by
  have called : Record.call c ∈ compact rs ↔ liveIn rs c = true := by
    rw [mem_compact]
    constructor
    · rintro ⟨d, alive, e | ⟨e, _⟩⟩
      · cases e; exact alive
      · cases e
    · exact fun alive => ⟨c, alive, Or.inl rfl⟩
  have settled : Record.settled c ∉ compact rs := by
    rw [mem_compact]
    rintro ⟨d, _, e | ⟨e, _⟩⟩ <;> cases e
  refine ⟨?_, fun alive => ?_⟩
  · have : liveIn (compact rs) c = decide (Record.call c ∈ compact rs) := by
      simp [liveIn, settled]
    rw [this, Bool.eq_iff_iff, decide_eq_true_eq, called]
  · rw [Bool.eq_iff_iff]
    simp only [cutIn, decide_eq_true_eq, mem_compact]
    constructor
    · rintro ⟨d, _, e | ⟨e, marked⟩⟩
      · cases e
      · cases e; exact marked
    · exact fun marked => ⟨c, alive, Or.inr ⟨rfl, by simpa using marked⟩⟩

end Embedded.Journal
