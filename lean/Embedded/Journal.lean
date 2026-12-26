/-!
# Where a cut call's mark lives

`docs/spec/storage/migration.md, Policy` and `docs/spec/storage/outbox.md, Reconcile`: a cutover
cuts a suffix of a partition's queue, and the next carry keeps each cut call as a refusal. Three
designs step the same ops:

- `old`: the store owns the mark. A cut call's queue row and push are replaced by a store record,
  and the outbox holds an ordinary live call.
- `marked`: the outbox's `cut` record alone decides the carry, which reads the store's room frames
  alone. A refusal writes no receipt.
- `new`: the store keeps its cut record beside a queue row, the outbox lays `cut`, and the carry
  cuts a call either one marks. It writes the receipt of every call it keeps, cut or queued, and
  tells peers of a refusal whose frames the store holds. One whose frames an emptying took keeps
  its `pushed` item, and the partition's restore tells them from it.

Each op is one commit, so one frame: a power cut keeps it whole or not at all, and which frames it
keeps is `Embedded.Outbox`'s. One partition, every call framing a room. `base` is the store's
queued base, which a cut call's images are diffs against and which goes when the queue of pushes
empties: a refusal from a store without it holds the outbox's arguments, its images not whole.
Rot of a kept `pushed` item (`docs/spec/storage/outbox.md, Items`) is not stepped.

The kernel holds a commit and a client's resend while a carry is owed (`crates/kernel/src/step.rs`
returns before it serves calls while reconciling). Rot is found by an open's scan, and an open owes
a carry. A mark is lost only where rot takes the outbox's record and an emptying the store's row
(`unmarked`), and a call where rot takes its record and an emptying its push (`lost`), the
exception `docs/spec/storage/outbox.md, Rot` names.
-/

namespace Embedded.Journal

inductive Design where
  | old
  | marked
  | new
deriving DecidableEq, Repr

structure State where
  /-- Outbox: every call appended, in order. -/
  log : List Nat := []
  /-- Outbox: the calls a `settled` names. -/
  done : List Nat := []
  /-- Outbox: the calls a `cut` names. -/
  mark : List Nat := []
  /-- Outbox: the calls whose record rot took while the store held them. -/
  rotten : List Nat := []
  /-- Store: the queue rows. -/
  rows : List Nat := []
  /-- Store: the calls it holds a cut record of. -/
  flagged : List Nat := []
  /-- Store: the receipts its clients' resends are answered from. -/
  receipts : List Nat := []
  /-- Store: the calls whose queued push holds room frames. -/
  frames : List Nat := []
  /-- A restore is owed. -/
  restoring : Bool := false
  /-- Outbox: the calls whose `pushed` item stands. -/
  kept : List Nat := []
  /-- The deployment applied these, answered or not. -/
  applied : List Nat := []
  /-- The calls whose peers a carry owed a `rejected`. -/
  told : List Nat := []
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
  /-- The resends a device ran again. -/
  reran : List Nat := []
  /-- History: every call a cutover cut. -/
  cut : List Nat := []
  /-- History: the calls whose mark both sides lost. -/
  unmarked : List Nat := []
  /-- History: the calls both sides lost. -/
  lost : List Nat := []
  /-- History: the calls settled before an emptying, whose receipts it took. -/
  forgot : List Nat := []
deriving DecidableEq, Repr

inductive Op where
  | commit (c : Nat)
  /-- A migration cuts over, keeping the first `keep` calls still sendable. -/
  | cutover (keep : Nat)
  | settle (c : Nat)
  /-- The deployment applies a call, its answer lost. -/
  | apply (c : Nat)
  | empty
  | carry
  /-- The partition's restore, after its carry (`docs/spec/storage/outbox.md, Restored`). -/
  | restore
  /-- A client sends its call again. -/
  | resend (c : Nat)
  /-- Rot takes the record of a live call, whose batch the store folded. -/
  | rotCall (c : Nat)
  /-- Rot takes the `cut` record of a live call, whose batch the store folded. -/
  | rotCut (c : Nat)
deriving DecidableEq, Repr

/-- The calls the push may send. -/
def sendable : Design → State → List Nat
  | .old, s => s.rows
  | _, s => s.rows.filter fun c => decide (c ∉ s.flagged)

/-- The status count (`docs/spec/sync/status.yaml`, Inflight), read off the store alone. -/
def count (s : State) : Nat := s.rows.length

def live (s : State) : List Nat := s.log.filter fun c => decide (c ∉ s.done ∧ c ∉ s.lost)

/-- What a `new` carry cuts. -/
def doomed (s : State) : List Nat := (live s).filter fun c => decide (c ∈ s.mark ∨ c ∈ s.flagged)

/-- The base after a carry: a store not emptied keeps its own, an emptied one lays one with each
call it queues again. -/
def rebased (s : State) (queued : List Nat) : Bool :=
  if s.emptied = true then !queued.isEmpty else s.base && !queued.isEmpty

def step (d : Design) (s : State) : Op → State
  | .commit c =>
    if c ∈ s.log ∨ s.owed = true then s
    else
      { s with
        log := s.log ++ [c], rows := s.rows ++ [c], receipts := s.receipts ++ [c], base := true
        frames := s.frames ++ [c], kept := s.kept ++ [c] }
  | .cutover keep =>
    if s.emptied = true then s
    else
      let tail := (sendable d s).drop keep
      let s := { s with cut := s.cut ++ tail, owed := s.owed || !tail.isEmpty }
      match d with
      | .old => { s with flagged := s.flagged ++ tail, rows := s.rows.take keep }
      | _ => { s with flagged := s.flagged ++ tail, mark := s.mark ++ tail }
  | .settle c =>
    if c ∈ sendable d s then
      let rows := s.rows.filter fun x => decide (x ≠ c)
      { s with
        done := s.done ++ [c]
        answered := s.answered ++ [c]
        rows := rows
        rotten := s.rotten.filter fun x => decide (x ≠ c)
        frames := s.frames.filter fun x => decide (x ≠ c)
        kept := s.kept.filter fun x => decide (x ≠ c)
        applied := s.applied ++ [c]
        base := s.base && !rows.isEmpty }
    else s
  | .apply c => if c ∈ sendable d s then { s with applied := s.applied ++ [c] } else s
  | .empty =>
    { s with
      rows := [], flagged := [], frames := [], receipts := [], rotten := [], base := false
      emptied := true
      restoring := true
      owed := true
      forgot := s.forgot ++ s.done
      lost := s.lost ++ s.rotten
      unmarked := s.unmarked ++ s.flagged.filter fun c => decide (c ∉ s.mark) }
  | .carry =>
    match d with
    | .old =>
      let done := s.done ++ s.flagged
      let queued := s.log.filter fun c => decide (c ∉ done)
      { s with
        done := done
        refused := s.refused ++ s.flagged.map (·, s.base)
        told := s.told ++ s.flagged.filter fun c => decide (c ∈ s.frames)
        kept := s.kept.filter fun c => decide (c ∉ s.flagged)
        rows := queued, receipts := s.receipts ++ queued
        base := rebased s queued
        flagged := [], rotten := [], emptied := false, owed := false }
    | .marked =>
      let cut := (live s).filter fun c => decide (c ∈ s.mark)
      let queued := (live s).filter fun c => decide (c ∉ s.mark)
      { s with
        done := s.done ++ cut
        refused := s.refused ++ cut.map (·, s.base)
        told := s.told ++ cut.filter fun c => decide (c ∈ s.frames)
        kept := s.kept.filter fun c => decide (c ∉ cut)
        rows := queued, receipts := s.receipts ++ queued
        base := rebased s queued
        flagged := s.flagged.filter fun c => decide (c ∉ cut)
        rotten := [], emptied := false, owed := false }
    | .new =>
      { s with
        done := s.done ++ doomed s
        refused := s.refused ++ (doomed s).map (·, s.base)
        told := s.told ++ (doomed s).filter fun c => decide (c ∈ s.frames)
        rows := (live s).filter fun c => decide (c ∉ doomed s)
        frames := s.frames.filter fun c => decide (c ∉ doomed s)
        kept := s.kept.filter fun c => decide (¬(c ∈ doomed s ∧ c ∈ s.frames))
        receipts := s.receipts ++ live s
        base := rebased s ((live s).filter fun c => decide (c ∉ doomed s))
        flagged := [], rotten := [], emptied := false, owed := false }
  | .restore =>
    if s.restoring = true ∧ s.owed = false then
      { s with
        told := s.told ++ s.kept.filter fun c => decide (c ∈ s.done)
        kept := s.kept.filter fun c => decide (c ∉ s.done)
        frames := s.rows, restoring := false }
    else s
  | .resend c =>
    if c ∈ s.log ∧ s.owed = false ∧ c ∉ s.receipts then { s with reran := s.reran ++ [c] } else s
  | .rotCall c =>
    if c ∈ live s then
      if s.emptied = true then { s with lost := s.lost ++ [c], owed := true }
      else { s with rotten := s.rotten ++ [c], owed := true }
    else s
  | .rotCut c =>
    if c ∈ s.mark ∧ c ∈ live s then
      { s with
        mark := s.mark.filter fun x => decide (x ≠ c)
        unmarked := if s.emptied = true then s.unmarked ++ [c] else s.unmarked
        owed := true }
    else s

def run (d : Design) (ops : List Op) : State := ops.foldl (step d) {}

/-! ## What `old` does and `new` does not -/

/-- Cut, emptied before the carry: `old` sends the call again as live. -/
theorem old_emptied_sends_cut :
    sendable .old (run .old [.commit 1, .cutover 0, .empty, .carry]) = [1] := by decide

theorem new_emptied_refuses_cut :
    let s := run .new [.commit 1, .cutover 0, .empty, .carry]
    sendable .new s = [] ∧ s.refused = [(1, false)] := by decide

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

/-! ## What the outbox's mark alone does not hold -/

/-- Rot takes the mark of a folded cutover: the call is never sent and never refused. -/
theorem marked_rot_strands :
    let s := run .marked [.commit 1, .commit 2, .cutover 1, .rotCut 2, .carry]
    s.rows = [1, 2] ∧ sendable .marked s = [1] ∧ s.refused = [] := by decide

theorem new_rot_refuses :
    (run .new [.commit 1, .commit 2, .cutover 1, .rotCut 2, .carry]).refused = [(2, true)] := by
  decide

/-- A refusal from an emptied store without a receipt: the resend runs the refused call. -/
theorem marked_resend_reruns :
    let s := run .marked [.commit 1, .cutover 0, .empty, .carry, .resend 1]
    s.refused = [(1, false)] ∧ s.reran = [1] := by decide

theorem new_resend_answered :
    let s := run .new [.commit 1, .cutover 0, .empty, .carry, .resend 1]
    s.refused = [(1, false)] ∧ s.reran = [] := by decide

/-- A refusal from an emptied store that reads store frames alone tells no peer. -/
theorem marked_emptied_untold :
    (run .marked [.commit 1, .cutover 0, .empty, .carry, .restore]).told = [] := by decide

theorem new_emptied_tells :
    (run .new [.commit 1, .cutover 0, .empty, .carry, .restore]).told = [1] := by decide

/-- A migration between an emptied store's carry and its restore: the restore tells that one too. -/
theorem new_cut_before_restore_tells :
    (run .new [.commit 1, .empty, .carry, .cutover 0, .carry, .restore]).told = [1] := by decide

/-- A call the deployment applied, its answer lost, is refused all the same, by a store that stood
and by an emptied one alike. -/
theorem new_cut_applied_refused :
    let stood := run .new [.commit 1, .apply 1, .cutover 0, .carry]
    let emptied := run .new [.commit 1, .apply 1, .cutover 0, .empty, .carry]
    stood.applied = [1] ∧ stood.refused = [(1, true)] ∧ emptied.refused = [(1, false)] := by decide

/-- The exception left: rot and an emptying take both marks, and the call is sent as live. -/
theorem new_rot_emptied_sends_cut :
    sendable .new (run .new [.commit 1, .cutover 0, .rotCut 1, .empty, .carry]) = [1] := by decide

/-! ## What `new` keeps on every trace -/

structure Holds (s : State) : Prop where
  logNodup : s.log.Nodup
  cutLogged : ∀ c ∈ s.cut, c ∈ s.log
  doneLogged : ∀ c ∈ s.done, c ∈ s.log
  lostLogged : ∀ c ∈ s.lost, c ∈ s.log
  rottenLogged : ∀ c ∈ s.rotten, c ∈ s.log
  markCut : ∀ c ∈ s.mark, c ∈ s.cut
  flaggedCut : ∀ c ∈ s.flagged, c ∈ s.cut
  flaggedRows : ∀ c ∈ s.flagged, c ∈ s.rows
  /-- A store not emptied queues exactly the live calls, in their order. -/
  exact : s.emptied = false → s.rows = live s
  emptiedBare : s.emptied = true → s.rows = [] ∧ s.receipts = []
  emptiedOwes : s.emptied = true → s.owed = true
  carriedFlag : s.owed = false → s.flagged = []
  stood : s.emptied = false → ∀ c ∈ s.cut, c ∈ live s → c ∈ s.flagged ∨ c ∈ s.unmarked
  outboxed : s.emptied = true → ∀ c ∈ s.cut, c ∈ live s → c ∈ s.mark ∨ c ∈ s.unmarked
  carried : s.owed = false → ∀ c ∈ s.cut, c ∈ live s → c ∈ s.unmarked
  answeredDone : ∀ c ∈ s.answered, c ∈ s.done
  answeredCut : ∀ c ∈ s.answered, c ∈ s.cut → c ∈ s.unmarked
  apart : ∀ c ∈ s.answered, ∀ b, (c, b) ∉ s.refused
  refusedCut : ∀ c b, (c, b) ∈ s.refused → c ∈ s.cut ∧ c ∈ s.done
  heard : ∀ c b, (c, b) ∈ s.refused → c ∈ s.told ∨ c ∈ s.kept ∧ s.restoring = true
  emptiedRestoring : s.emptied = true → s.restoring = true
  reframed : s.restoring = false → ∀ c ∈ s.rows, c ∈ s.frames
  framed : ∀ c ∈ live s, c ∈ s.kept
  based : s.emptied = false → s.rows ≠ [] → s.base = true
  refusedOnce : (s.refused.map Prod.fst).Nodup
  ended : ∀ c ∈ s.done, c ∈ s.answered ∨ ∃ b, (c, b) ∈ s.refused
  receipted : ∀ c ∈ s.log,
    c ∈ s.receipts ∨ c ∈ s.forgot ∨ c ∈ s.lost ∨ s.emptied = true ∧ c ∈ live s
  rerun : ∀ c ∈ s.reran, c ∈ s.forgot ∨ c ∈ s.lost

theorem holds_start : Holds {} := by
  constructor <;> simp [live]

theorem mem_live {s : State} {c : Nat} : c ∈ live s ↔ c ∈ s.log ∧ c ∉ s.done ∧ c ∉ s.lost := by
  simp [live]

theorem sendable_new {s : State} {c : Nat} :
    c ∈ sendable .new s ↔ c ∈ s.rows ∧ c ∉ s.flagged := by
  simp [sendable]

theorem mem_doomed {s : State} {c : Nat} :
    c ∈ doomed s ↔ c ∈ live s ∧ (c ∈ s.mark ∨ c ∈ s.flagged) := by
  simp [doomed]

theorem holds_commit (s : State) (c : Nat) (h : Holds s) : Holds (step .new s (.commit c)) := by
  simp only [step]
  split
  · exact h
  · rename_i ready
    have fresh : c ∉ s.log := fun hc => ready (Or.inl hc)
    have owed : s.owed = false := by
      cases e : s.owed
      · rfl
      · exact absurd (Or.inr e) ready
    have stands : s.emptied = false := by
      cases e : s.emptied
      · rfl
      · have := h.emptiedOwes e
        simp [owed] at this
    have undone : c ∉ s.done := fun hd => fresh (h.doneLogged c hd)
    have unlost : c ∉ s.lost := fun hd => fresh (h.lostLogged c hd)
    have uncut : c ∉ s.cut := fun hd => fresh (h.cutLogged c hd)
    have grown : (s.log ++ [c]).filter (fun x => decide (x ∉ s.done ∧ x ∉ s.lost))
        = live s ++ [c] := by
      simp [live, List.filter_append, undone, unlost]
    have old : ∀ x ∈ s.cut, x ∈ live s ++ [c] → x ∈ live s := by
      intro x hx hl
      rcases List.mem_append.1 hl with hl | hl
      · exact hl
      · simp only [List.mem_singleton] at hl
        exact absurd (hl ▸ hx) uncut
    have more : ∀ x, x ∈ s.log → x ∈ s.log ++ [c] := fun x hx => List.mem_append_left _ hx
    exact {
      logNodup := List.nodup_append.2 ⟨h.logNodup, by simp, by
        intro a ha b hb e
        simp only [List.mem_singleton] at hb
        exact fresh (hb ▸ e ▸ ha)⟩
      cutLogged := fun x hx => more x (h.cutLogged x hx)
      doneLogged := fun x hx => more x (h.doneLogged x hx)
      lostLogged := fun x hx => more x (h.lostLogged x hx)
      rottenLogged := fun x hx => more x (h.rottenLogged x hx)
      markCut := h.markCut
      flaggedCut := h.flaggedCut
      flaggedRows := fun x hx => List.mem_append_left _ (h.flaggedRows x hx)
      exact := fun _ => by
        show s.rows ++ [c] = (s.log ++ [c]).filter fun x => decide (x ∉ s.done ∧ x ∉ s.lost)
        rw [grown, h.exact stands]
      emptiedBare := fun e => by simp [stands] at e
      emptiedOwes := h.emptiedOwes
      carriedFlag := h.carriedFlag
      stood := fun _ x hx hl => h.stood stands x hx (old x hx (grown ▸ hl))
      outboxed := fun e => by simp [stands] at e
      carried := fun _ x hx hl => h.carried owed x hx (old x hx (grown ▸ hl))
      answeredDone := h.answeredDone
      answeredCut := h.answeredCut
      apart := h.apart
      refusedCut := h.refusedCut
      heard := fun x b hx =>
        (h.heard x b hx).imp_right fun k => ⟨List.mem_append_left _ k.1, k.2⟩
      emptiedRestoring := h.emptiedRestoring
      reframed := fun r x hx => by
        rcases List.mem_append.1 hx with hx | hx
        · exact List.mem_append_left _ (h.reframed r x hx)
        · exact List.mem_append_right _ hx
      framed := fun x hx => by
        have hx' : x ∈ live s ++ [c] := grown ▸ hx
        rcases List.mem_append.1 hx' with hx' | hx'
        · exact List.mem_append_left _ (h.framed x hx')
        · exact List.mem_append_right _ hx'
      based := fun _ _ => rfl
      refusedOnce := h.refusedOnce
      ended := h.ended
      receipted := fun x hx => by
        rcases List.mem_append.1 hx with hx | hx
        · rcases h.receipted x hx with a | a | a | a
          · exact Or.inl (List.mem_append_left _ a)
          · exact Or.inr (Or.inl a)
          · exact Or.inr (Or.inr (Or.inl a))
          · simp [stands] at a
        · exact Or.inl (List.mem_append_right _ hx)
      rerun := h.rerun }

theorem holds_cutover (s : State) (keep : Nat) (h : Holds s) :
    Holds (step .new s (.cutover keep)) := by
  simp only [step]
  split
  · exact h
  · rename_i e
    have stands : s.emptied = false := by simpa using e
    have tail : ∀ x ∈ (sendable .new s).drop keep, x ∈ s.rows ∧ x ∈ live s ∧ x ∈ s.log ∧
        x ∉ s.done := by
      intro x hx
      have hr := (sendable_new.1 (List.mem_of_mem_drop hx)).1
      have hl : x ∈ live s := h.exact stands ▸ hr
      exact ⟨hr, hl, (mem_live.1 hl).1, (mem_live.1 hl).2.1⟩
    have both : ∀ (l : List Nat), (∀ x ∈ l, x ∈ s.cut) →
        ∀ x ∈ l ++ (sendable .new s).drop keep, x ∈ s.cut ++ (sendable .new s).drop keep := by
      intro l hl x hx
      rcases List.mem_append.1 hx with hx | hx
      · exact List.mem_append_left _ (hl x hx)
      · exact List.mem_append_right _ hx
    exact {
      logNodup := h.logNodup
      cutLogged := fun x hx => by
        rcases List.mem_append.1 hx with hx | hx
        · exact h.cutLogged x hx
        · exact (tail x hx).2.2.1
      doneLogged := h.doneLogged
      lostLogged := h.lostLogged
      rottenLogged := h.rottenLogged
      markCut := both _ h.markCut
      flaggedCut := both _ h.flaggedCut
      flaggedRows := fun x hx => by
        rcases List.mem_append.1 hx with hx | hx
        · exact h.flaggedRows x hx
        · exact (tail x hx).1
      exact := h.exact
      emptiedBare := h.emptiedBare
      emptiedOwes := fun e => by
        have : s.emptied = true := e
        simp [stands] at this
      carriedFlag := fun o => by
        simp only [Bool.or_eq_false_iff, Bool.not_eq_false', List.isEmpty_iff] at o
        show s.flagged ++ (sendable .new s).drop keep = []
        rw [o.2, h.carriedFlag o.1, List.append_nil]
      stood := fun _ x hx hl => by
        rcases List.mem_append.1 hx with hx | hx
        · exact (h.stood stands x hx hl).imp_left (List.mem_append_left _)
        · exact Or.inl (List.mem_append_right _ hx)
      outboxed := fun e => by
        have : s.emptied = true := e
        simp [stands] at this
      carried := fun o x hx hl => by
        simp only [Bool.or_eq_false_iff, Bool.not_eq_false', List.isEmpty_iff] at o
        have hx' : x ∈ s.cut ++ (sendable .new s).drop keep := hx
        rw [o.2, List.append_nil] at hx'
        exact h.carried o.1 x hx' hl
      answeredDone := h.answeredDone
      answeredCut := fun x ha hx => by
        rcases List.mem_append.1 hx with hx | hx
        · exact h.answeredCut x ha hx
        · exact absurd (h.answeredDone x ha) (tail x hx).2.2.2
      apart := h.apart
      refusedCut := fun x b hx =>
        have this := h.refusedCut x b hx
        ⟨List.mem_append_left _ this.1, this.2⟩
      heard := h.heard
      emptiedRestoring := h.emptiedRestoring
      reframed := h.reframed
      framed := h.framed
      based := h.based
      refusedOnce := h.refusedOnce
      ended := h.ended
      receipted := h.receipted
      rerun := h.rerun }

theorem holds_settle (s : State) (c : Nat) (h : Holds s) : Holds (step .new s (.settle c)) := by
  simp only [step]
  split
  · rename_i sent
    have ⟨inRows, unflagged⟩ := sendable_new.1 sent
    have stands : s.emptied = false := by
      cases e : s.emptied
      · rfl
      · rw [(h.emptiedBare e).1] at inRows
        cases inRows
    have alive : c ∈ live s := h.exact stands ▸ inRows
    have ⟨inLog, undone, _⟩ := mem_live.1 alive
    have shrunk : s.log.filter (fun x => decide (x ∉ s.done ++ [c] ∧ x ∉ s.lost))
        = (live s).filter fun x => decide (x ≠ c) := by
      rw [live, List.filter_filter]
      apply List.filter_congr
      intro x _
      by_cases a : x = c <;> by_cases b : x ∈ s.done <;> by_cases d : x ∈ s.lost <;>
        simp [a, b, d]
    have less : ∀ x, x ∈ s.log.filter (fun x => decide (x ∉ s.done ++ [c] ∧ x ∉ s.lost)) →
        x ∈ live s ∧ x ≠ c := by
      intro x hx
      rw [shrunk] at hx
      simpa using hx
    have more : ∀ x, x ∈ s.done → x ∈ s.done ++ [c] := fun x hx => List.mem_append_left _ hx
    exact {
      logNodup := h.logNodup
      cutLogged := h.cutLogged
      doneLogged := fun x hx => by
        rcases List.mem_append.1 hx with hx | hx
        · exact h.doneLogged x hx
        · simp only [List.mem_singleton] at hx
          exact hx ▸ inLog
      lostLogged := h.lostLogged
      rottenLogged := fun x hx => h.rottenLogged x (List.mem_filter.1 hx).1
      markCut := h.markCut
      flaggedCut := h.flaggedCut
      flaggedRows := fun x hx => by
        refine List.mem_filter.2 ⟨h.flaggedRows x hx, ?_⟩
        simp only [decide_eq_true_eq]
        exact fun e => unflagged (e ▸ hx)
      exact := fun _ => by
        show s.rows.filter _ = s.log.filter fun x => decide (x ∉ s.done ++ [c] ∧ x ∉ s.lost)
        rw [shrunk, h.exact stands]
      emptiedBare := fun e => by
        have : s.emptied = true := e
        simp [stands] at this
      emptiedOwes := h.emptiedOwes
      carriedFlag := h.carriedFlag
      stood := fun _ x hx hl => h.stood stands x hx (less x hl).1
      outboxed := fun e => by
        have : s.emptied = true := e
        simp [stands] at this
      carried := fun o x hx hl => h.carried o x hx (less x hl).1
      answeredDone := fun x hx => by
        rcases List.mem_append.1 hx with hx | hx
        · exact more x (h.answeredDone x hx)
        · exact List.mem_append_right _ hx
      answeredCut := fun x hx hc => by
        rcases List.mem_append.1 hx with hx | hx
        · exact h.answeredCut x hx hc
        · simp only [List.mem_singleton] at hx
          subst hx
          rcases h.stood stands x hc alive with f | u
          · exact absurd f unflagged
          · exact u
      apart := fun x hx b hr => by
        rcases List.mem_append.1 hx with hx | hx
        · exact h.apart x hx b hr
        · simp only [List.mem_singleton] at hx
          exact undone (hx ▸ (h.refusedCut x b hr).2)
      refusedCut := fun x b hx =>
        have this := h.refusedCut x b hx
        ⟨this.1, more x this.2⟩
      heard := fun x b hx => (h.heard x b hx).imp_right fun k => by
        refine ⟨List.mem_filter.2 ⟨k.1, ?_⟩, k.2⟩
        simp only [decide_eq_true_eq]
        exact fun e => undone (e ▸ (h.refusedCut x b hx).2)
      emptiedRestoring := h.emptiedRestoring
      reframed := fun r x hx => by
        have ⟨row, ne⟩ := List.mem_filter.1 hx
        exact List.mem_filter.2 ⟨h.reframed r x row, ne⟩
      framed := fun x hx => by
        have ⟨l, ne⟩ := less x hx
        exact List.mem_filter.2 ⟨h.framed x l, by simpa using ne⟩
      based := fun _ rows => by
        have was : s.rows ≠ [] := List.ne_nil_of_mem inRows
        show (s.base && !(s.rows.filter fun x => decide (x ≠ c)).isEmpty) = true
        have rows' : (s.rows.filter fun x => decide (x ≠ c)) ≠ [] := rows
        rw [h.based stands was, Bool.true_and, Bool.not_eq_true', List.isEmpty_eq_false_iff]
        exact rows'
      refusedOnce := h.refusedOnce
      ended := fun x hx => by
        rcases List.mem_append.1 hx with hx | hx
        · exact (h.ended x hx).imp_left (List.mem_append_left _)
        · exact Or.inl (List.mem_append_right _ hx)
      receipted := fun x hx => by
        rcases h.receipted x hx with a | a | a | a
        · exact Or.inl a
        · exact Or.inr (Or.inl a)
        · exact Or.inr (Or.inr (Or.inl a))
        · simp [stands] at a
      rerun := h.rerun }
  · exact h

theorem holds_empty (s : State) (h : Holds s) : Holds (step .new s .empty) := by
  have less : ∀ x, x ∈ live (step .new s .empty) → x ∈ live s ∧ x ∉ s.rotten := by
    intro x hx
    simp only [step, mem_live, List.mem_append, not_or] at hx
    exact ⟨mem_live.2 ⟨hx.1, hx.2.1, hx.2.2.1⟩, hx.2.2.2⟩
  exact {
    logNodup := h.logNodup
    cutLogged := h.cutLogged
    doneLogged := h.doneLogged
    lostLogged := fun x hx => by
      rcases List.mem_append.1 hx with hx | hx
      · exact h.lostLogged x hx
      · exact h.rottenLogged x hx
    rottenLogged := by simp [step]
    markCut := h.markCut
    flaggedCut := by simp [step]
    flaggedRows := by simp [step]
    exact := by simp [step]
    emptiedBare := by simp [step]
    emptiedOwes := by simp [step]
    carriedFlag := by simp [step]
    stood := by simp [step]
    outboxed := fun _ x hx hl => by
      have alive := (less x hl).1
      cases e : s.emptied
      · rcases h.stood e x hx alive with f | u
        · by_cases m : x ∈ s.mark
          · exact Or.inl m
          · exact Or.inr (List.mem_append_right _ (List.mem_filter.2 ⟨f, by simpa using m⟩))
        · exact Or.inr (List.mem_append_left _ u)
      · exact (h.outboxed e x hx alive).imp_right (List.mem_append_left _)
    carried := by simp [step]
    answeredDone := h.answeredDone
    answeredCut := fun x ha hx => List.mem_append_left _ (h.answeredCut x ha hx)
    apart := h.apart
    refusedCut := h.refusedCut
    heard := fun x b hx => (h.heard x b hx).imp_right fun k => ⟨k.1, rfl⟩
    emptiedRestoring := by simp [step]
    reframed := by simp [step]
    framed := fun x hx => h.framed x (less x hx).1
    based := by simp [step]
    refusedOnce := h.refusedOnce
    ended := h.ended
    receipted := fun x hx => by
      by_cases d : x ∈ s.done
      · exact Or.inr (Or.inl (List.mem_append_right _ d))
      · by_cases l : x ∈ s.lost ++ s.rotten
        · exact Or.inr (Or.inr (Or.inl l))
        · refine Or.inr (Or.inr (Or.inr ⟨rfl, ?_⟩))
          exact mem_live.2 ⟨hx, d, l⟩
    rerun := fun x hx => by
      rcases h.rerun x hx with a | a
      · exact Or.inl (List.mem_append_left _ a)
      · exact Or.inr (List.mem_append_left _ a) }

theorem holds_carry (s : State) (h : Holds s) : Holds (step .new s .carry) := by
  have less : ∀ x, x ∈ live (step .new s .carry) → x ∈ live s ∧ x ∉ doomed s := by
    intro x hx
    simp only [step, mem_live, List.mem_append, not_or] at hx
    exact ⟨mem_live.2 ⟨hx.1, hx.2.1.1, hx.2.2⟩, hx.2.1.2⟩
  have spared : ∀ c ∈ s.cut, c ∈ live (step .new s .carry) → c ∈ s.unmarked := by
    intro c hc hl
    have ⟨alive, kept⟩ := less c hl
    have unmarked : c ∉ s.mark ∧ c ∉ s.flagged := by
      refine ⟨fun m => kept (mem_doomed.2 ⟨alive, Or.inl m⟩),
        fun f => kept (mem_doomed.2 ⟨alive, Or.inr f⟩)⟩
    cases e : s.emptied
    · exact (h.stood e c hc alive).resolve_left unmarked.2
    · exact (h.outboxed e c hc alive).resolve_left unmarked.1
  have cutOf : ∀ c ∈ doomed s, c ∈ s.cut := by
    intro c hc
    rcases (mem_doomed.1 hc).2 with m | f
    · exact h.markCut c m
    · exact h.flaggedCut c f
  have more : ∀ x, x ∈ s.done → x ∈ s.done ++ doomed s := fun x hx => List.mem_append_left _ hx
  have names : ∀ l : List Nat, (l.map fun c => (c, s.base)).map Prod.fst = l := by
    intro l
    induction l <;> simp_all
  have kept : ∀ x b, (x, b) ∈ (doomed s).map (fun c => (c, s.base)) → x ∈ doomed s := by
    intro x b hx
    obtain ⟨y, hy, e⟩ := List.mem_map.1 hx
    cases e
    exact hy
  have stays : ∀ x, x ∈ live (step .new s .carry) →
      x ∈ (live s).filter fun c => decide (c ∉ doomed s) := fun x hx =>
    List.mem_filter.2 ⟨(less x hx).1, by simpa using (less x hx).2⟩
  exact {
    logNodup := h.logNodup
    cutLogged := h.cutLogged
    doneLogged := fun x hx => by
      rcases List.mem_append.1 hx with hx | hx
      · exact h.doneLogged x hx
      · exact (mem_live.1 (mem_doomed.1 hx).1).1
    lostLogged := h.lostLogged
    rottenLogged := by simp [step]
    markCut := h.markCut
    flaggedCut := by simp [step]
    flaggedRows := by simp [step]
    exact := fun _ => by
      show (live s).filter _
        = s.log.filter fun x => decide (x ∉ s.done ++ doomed s ∧ x ∉ s.lost)
      rw [live, List.filter_filter]
      apply List.filter_congr
      intro x _
      by_cases a : x ∈ doomed s <;> by_cases b : x ∈ s.done <;> by_cases d : x ∈ s.lost <;>
        simp [a, b, d]
    emptiedBare := by simp [step]
    emptiedOwes := by simp [step]
    carriedFlag := by simp [step]
    stood := fun _ c hc hl => Or.inr (spared c hc hl)
    outboxed := by simp [step]
    carried := fun _ c hc hl => spared c hc hl
    answeredDone := fun x hx => more x (h.answeredDone x hx)
    answeredCut := h.answeredCut
    apart := fun x hx b hr => by
      rcases List.mem_append.1 hr with hr | hr
      · exact h.apart x hx b hr
      · exact (mem_live.1 (mem_doomed.1 (kept x b hr)).1).2.1 (h.answeredDone x hx)
    refusedCut := fun x b hx => by
      rcases List.mem_append.1 hx with hx | hx
      · have := h.refusedCut x b hx
        exact ⟨this.1, more x this.2⟩
      · have d := kept x b hx
        exact ⟨cutOf x d, List.mem_append_right _ d⟩
    heard := fun x b hx => by
      rcases List.mem_append.1 hx with hx | hx
      · rcases h.heard x b hx with t | k
        · exact Or.inl (List.mem_append_left _ t)
        · refine Or.inr ⟨List.mem_filter.2 ⟨k.1, ?_⟩, k.2⟩
          simp only [decide_eq_true_eq]
          exact fun d => (mem_live.1 (mem_doomed.1 d.1).1).2.1 (h.refusedCut x b hx).2
      · have d := kept x b hx
        by_cases f : x ∈ s.frames
        · exact Or.inl (List.mem_append_right _ (List.mem_filter.2 ⟨d, by simpa using f⟩))
        have alive := (mem_doomed.1 d).1
        refine Or.inr ⟨List.mem_filter.2 ⟨h.framed x alive, by simp [f]⟩, ?_⟩
        show s.restoring = true
        cases e : s.emptied
        · cases r : s.restoring
          · exact absurd (h.reframed r x (h.exact e ▸ alive)) f
          · rfl
        · exact h.emptiedRestoring e
    emptiedRestoring := by simp [step]
    reframed := fun r x hx => by
      have ⟨alive, spare⟩ := List.mem_filter.1 hx
      have r' : s.restoring = false := r
      have stands : s.emptied = false := by
        cases e : s.emptied
        · rfl
        · have := h.emptiedRestoring e
          simp [r'] at this
      exact List.mem_filter.2 ⟨h.reframed r' x (h.exact stands ▸ alive), spare⟩
    framed := fun x hx => by
      have ⟨l, ne⟩ := less x hx
      exact List.mem_filter.2 ⟨h.framed x l, by simp [ne]⟩
    based := fun _ rows => by
      have queued : ((live s).filter fun c => decide (c ∉ doomed s)) ≠ [] := rows
      have full : (!((live s).filter fun c => decide (c ∉ doomed s)).isEmpty) = true := by
        rw [Bool.not_eq_true', List.isEmpty_eq_false_iff]
        exact queued
      show rebased s ((live s).filter fun c => decide (c ∉ doomed s)) = true
      unfold rebased
      split
      · exact full
      · rename_i e
        have stands : s.emptied = false := by simpa using e
        obtain ⟨x, hx⟩ := List.exists_mem_of_ne_nil _ queued
        have was : s.rows ≠ [] := by
          rw [h.exact stands]
          exact List.ne_nil_of_mem (List.mem_filter.1 hx).1
        rw [h.based stands was, full]
        rfl
    refusedOnce := by
      show ((s.refused ++ (doomed s).map fun c => (c, s.base)).map Prod.fst).Nodup
      rw [List.map_append, names]
      refine List.nodup_append.2 ⟨h.refusedOnce,
        List.Pairwise.filter _ (List.Pairwise.filter _ h.logNodup), ?_⟩
      intro a ha b hb e
      obtain ⟨⟨x, f⟩, hx, rfl⟩ := List.mem_map.1 ha
      exact (mem_live.1 (mem_doomed.1 hb).1).2.1 (e ▸ (h.refusedCut x f hx).2)
    ended := fun x hx => by
      rcases List.mem_append.1 hx with hx | hx
      · exact (h.ended x hx).imp_right fun ⟨b, r⟩ => ⟨b, List.mem_append_left _ r⟩
      · exact Or.inr ⟨s.base, List.mem_append_right _ (List.mem_map.2 ⟨x, hx, rfl⟩)⟩
    receipted := fun x hx => by
      rcases h.receipted x hx with a | a | a | a
      · exact Or.inl (List.mem_append_left _ a)
      · exact Or.inr (Or.inl a)
      · exact Or.inr (Or.inr (Or.inl a))
      · exact Or.inl (List.mem_append_right _ a.2)
    rerun := h.rerun }

theorem holds_restore (s : State) (h : Holds s) : Holds (step .new s .restore) := by
  simp only [step]
  split
  · rename_i due
    have stands : s.emptied = false := by
      cases e : s.emptied
      · rfl
      · have := h.emptiedOwes e
        simp [due.2] at this
    exact { h with
      heard := fun x b hx => Or.inl <| by
        rcases h.heard x b hx with t | k
        · exact List.mem_append_left _ t
        · exact List.mem_append_right _
            (List.mem_filter.2 ⟨k.1, by simpa using (h.refusedCut x b hx).2⟩)
      emptiedRestoring := fun e => by
        have : s.emptied = true := e
        simp [stands] at this
      reframed := fun _ x hx => hx
      framed := fun x hx =>
        List.mem_filter.2 ⟨h.framed x hx, by simpa using (mem_live.1 hx).2.1⟩ }
  · exact h

theorem holds_resend (s : State) (c : Nat) (h : Holds s) : Holds (step .new s (.resend c)) := by
  simp only [step]
  split
  · rename_i again
    obtain ⟨logged, owed, unanswered⟩ := again
    refine { h with rerun := fun x hx => ?_ }
    rcases List.mem_append.1 hx with hx | hx
    · exact h.rerun x hx
    · simp only [List.mem_singleton] at hx
      subst hx
      rcases h.receipted x logged with a | a | a | a
      · exact absurd a unanswered
      · exact Or.inl a
      · exact Or.inr a
      · have := h.emptiedOwes a.1
        simp [owed] at this
  · exact h

theorem holds_rotCall (s : State) (c : Nat) (h : Holds s) : Holds (step .new s (.rotCall c)) := by
  simp only [step]
  split
  · rename_i alive
    have inLog := (mem_live.1 alive).1
    split
    · rename_i gone
      have less : ∀ x, x ∈ s.log.filter (fun x => decide (x ∉ s.done ∧ x ∉ s.lost ++ [c])) →
          x ∈ live s := by
        intro x hx
        simp only [List.mem_filter, decide_eq_true_eq, List.mem_append, not_or] at hx
        exact mem_live.2 ⟨hx.1, hx.2.1, hx.2.2.1⟩
      exact { h with
        lostLogged := fun x hx => by
          rcases List.mem_append.1 hx with hx | hx
          · exact h.lostLogged x hx
          · simp only [List.mem_singleton] at hx
            exact hx ▸ inLog
        exact := fun e => by
          have : s.emptied = false := e
          simp [gone] at this
        emptiedOwes := fun _ => rfl
        carriedFlag := fun o => by cases o
        stood := fun e => by
          have : s.emptied = false := e
          simp [gone] at this
        outboxed := fun _ x hx hl => h.outboxed gone x hx (less x hl)
        carried := fun o => by cases o
        framed := fun x hx => h.framed x (less x hx)
        receipted := fun x hx => by
          rcases h.receipted x hx with a | a | a | a
          · exact Or.inl a
          · exact Or.inr (Or.inl a)
          · exact Or.inr (Or.inr (Or.inl (List.mem_append_left _ a)))
          · by_cases e : x = c
            · exact Or.inr (Or.inr (Or.inl (List.mem_append_right _ (by simpa using e))))
            · refine Or.inr (Or.inr (Or.inr ⟨a.1, ?_⟩))
              have ⟨l, d, n⟩ := mem_live.1 a.2
              exact mem_live.2 ⟨l, d, by simp [n, e]⟩
        rerun := fun x hx => (h.rerun x hx).imp_right (List.mem_append_left _) }
    · exact { h with
        rottenLogged := fun x hx => by
          rcases List.mem_append.1 hx with hx | hx
          · exact h.rottenLogged x hx
          · simp only [List.mem_singleton] at hx
            exact hx ▸ inLog
        emptiedOwes := fun _ => rfl
        carriedFlag := fun o => by cases o
        carried := fun o => by cases o }
  · exact h

theorem holds_rotCut (s : State) (c : Nat) (h : Holds s) : Holds (step .new s (.rotCut c)) := by
  simp only [step]
  split
  · have grown : ∀ x, x ∈ s.unmarked →
        x ∈ (if s.emptied = true then s.unmarked ++ [c] else s.unmarked) := by
      intro x hx
      split
      · exact List.mem_append_left _ hx
      · exact hx
    exact { h with
      markCut := fun x hx => h.markCut x (List.mem_filter.1 hx).1
      emptiedOwes := fun _ => rfl
      carriedFlag := fun o => by cases o
      stood := fun e x hx hl => (h.stood e x hx hl).imp_right (grown x)
      outboxed := fun e x hx hl => by
        have e' : s.emptied = true := e
        by_cases a : x = c
        · refine Or.inr ?_
          show x ∈ (if s.emptied = true then s.unmarked ++ [c] else s.unmarked)
          simp [e', a]
        · rcases h.outboxed e' x hx hl with m | u
          · exact Or.inl (List.mem_filter.2 ⟨m, by simpa using a⟩)
          · exact Or.inr (grown x u)
      carried := fun o => by cases o
      answeredCut := fun x ha hx => grown x (h.answeredCut x ha hx) }
  · exact h

theorem holds_step (s : State) (o : Op) (h : Holds s) : Holds (step .new s o) := by
  cases o with
  | commit c => exact holds_commit s c h
  | cutover keep => exact holds_cutover s keep h
  | settle c => exact holds_settle s c h
  | apply c =>
    simp only [step]
    split
    · exact { h with }
    · exact h
  | empty => exact holds_empty s h
  | carry => exact holds_carry s h
  | restore => exact holds_restore s h
  | resend c => exact holds_resend s c h
  | rotCall c => exact holds_rotCall s c h
  | rotCut c => exact holds_rotCut s c h

theorem holds_run (ops : List Op) : Holds (run .new ops) := by
  unfold run
  suffices ∀ s, Holds s → Holds (ops.foldl (step .new) s) from this _ holds_start
  induction ops with
  | nil => exact fun _ h => h
  | cons o ops ih => exact fun s h => ih _ (holds_step s o h)

/-- A call is refused at most once, and never one the deployment answered. -/
theorem once (ops : List Op) :
    let s := run .new ops
    (s.refused.map Prod.fst).Nodup ∧ ∀ c ∈ s.answered, ∀ b, (c, b) ∉ s.refused :=
  ⟨(holds_run ops).refusedOnce, (holds_run ops).apart⟩

/-- A cut call is sent again only where both its marks were lost. -/
theorem cut_never_sent (ops : List Op) :
    let s := run .new ops
    ∀ c ∈ s.cut, c ∈ sendable .new s → c ∈ s.unmarked := by
  intro s c hc hs
  have h : Holds s := holds_run ops
  have ⟨inRows, unflagged⟩ := sendable_new.1 hs
  have stands : s.emptied = false := by
    cases e : s.emptied
    · rfl
    · rw [(h.emptiedBare e).1] at inRows
      cases inRows
  exact (h.stood stands c hc (h.exact stands ▸ inRows)).resolve_left unflagged

/-- After a carry every cut call is kept as refused. -/
theorem cut_kept (ops : List Op) (carried : (run .new ops).owed = false) :
    let s := run .new ops
    ∀ c ∈ s.cut, (∃ b, (c, b) ∈ s.refused) ∨ c ∈ s.unmarked ∨ c ∈ s.lost := by
  intro s c hc
  have h : Holds s := holds_run ops
  by_cases u : c ∈ s.unmarked
  · exact Or.inr (Or.inl u)
  by_cases l : c ∈ s.lost
  · exact Or.inr (Or.inr l)
  by_cases d : c ∈ s.done
  · rcases h.ended c d with a | r
    · exact absurd (h.answeredCut c a hc) u
    · exact Or.inl r
  · exact absurd (h.carried carried c hc (mem_live.2 ⟨h.cutLogged c hc, d, l⟩)) u

/-- Every appended call is live, answered, refused or lost. -/
theorem no_loss (ops : List Op) :
    let s := run .new ops
    ∀ c ∈ s.log, c ∈ live s ∨ c ∈ s.answered ∨ (∃ b, (c, b) ∈ s.refused) ∨ c ∈ s.lost := by
  intro s c hc
  by_cases d : c ∈ s.done
  · rcases (holds_run ops).ended c d with a | r
    · exact Or.inr (Or.inl a)
    · exact Or.inr (Or.inr (Or.inl r))
  by_cases l : c ∈ s.lost
  · exact Or.inr (Or.inr (Or.inr l))
  · exact Or.inl (mem_live.2 ⟨hc, d, l⟩)

/-- A store that stood keeps the images of what its carry refuses whole. -/
theorem stood_whole (ops : List Op) (stands : (run .new ops).emptied = false) :
    ∀ c ∈ doomed (run .new ops), (c, true) ∈ (step .new (run .new ops) .carry).refused := by
  intro c hc
  have h := holds_run ops
  have was : (run .new ops).rows ≠ [] := by
    rw [h.exact stands]
    exact List.ne_nil_of_mem (mem_doomed.1 hc).1
  refine List.mem_append_right _ (List.mem_map.2 ⟨c, hc, ?_⟩)
  rw [h.based stands was]

/-- With no restore owed, the peers of every refusal were owed a `rejected`. -/
theorem refused_told (ops : List Op) (restored : (run .new ops).restoring = false) :
    ∀ c b, (c, b) ∈ (run .new ops).refused → c ∈ (run .new ops).told := by
  intro c b hx
  rcases (holds_run ops).heard c b hx with t | k
  · exact t
  · simp [restored] at k

theorem counted (ops : List Op) (stands : (run .new ops).emptied = false) :
    count (run .new ops) = (live (run .new ops)).length := by
  rw [count, (holds_run ops).exact stands]

/-- A resend runs again only a call that settled before an emptying took its receipt, or a lost
one. -/
theorem rerun_only_forgotten (ops : List Op) :
    let s := run .new ops
    ∀ c ∈ s.reran, c ∈ s.forgot ∨ c ∈ s.lost :=
  (holds_run ops).rerun

/-! ## Only rot loses a mark or a call -/

def Op.rots : Op → Bool
  | .rotCall _ | .rotCut _ => true
  | _ => false

structure Sound (s : State) : Prop where
  flagged : ∀ c ∈ s.flagged, c ∈ s.mark
  rotten : s.rotten = []
  unmarked : s.unmarked = []
  lost : s.lost = []

theorem sound_step (s : State) (o : Op) (dry : o.rots = false) (h : Sound s) :
    Sound (step .new s o) := by
  cases o with
  | rotCall c => cases dry
  | rotCut c => cases dry
  | commit c =>
    simp only [step]
    split
    · exact h
    · exact ⟨h.flagged, h.rotten, h.unmarked, h.lost⟩
  | cutover keep =>
    simp only [step]
    split
    · exact h
    · refine ⟨fun x hx => ?_, h.rotten, h.unmarked, h.lost⟩
      rcases List.mem_append.1 hx with hx | hx
      · exact List.mem_append_left _ (h.flagged x hx)
      · exact List.mem_append_right _ hx
  | settle c =>
    simp only [step]
    split
    · exact ⟨h.flagged, by simp [h.rotten], h.unmarked, h.lost⟩
    · exact h
  | apply c =>
    simp only [step]
    split
    · exact ⟨h.flagged, h.rotten, h.unmarked, h.lost⟩
    · exact h
  | empty =>
    refine ⟨by simp [step], by simp [step], ?_, by simp [step, h.lost, h.rotten]⟩
    simp only [step, h.unmarked, List.nil_append, List.filter_eq_nil_iff]
    intro x hx
    simpa using h.flagged x hx
  | carry => exact ⟨by simp [step], by simp [step], h.unmarked, h.lost⟩
  | restore =>
    simp only [step]
    split
    · exact ⟨h.flagged, h.rotten, h.unmarked, h.lost⟩
    · exact h
  | resend c =>
    simp only [step]
    split
    · exact ⟨h.flagged, h.rotten, h.unmarked, h.lost⟩
    · exact h

theorem sound_run (ops : List Op) (dry : ∀ o ∈ ops, o.rots = false) : Sound (run .new ops) := by
  unfold run
  suffices ∀ s, Sound s → Sound (ops.foldl (step .new) s) from
    this _ ⟨by simp, rfl, rfl, rfl⟩
  induction ops with
  | nil => exact fun _ h => h
  | cons o ops ih =>
    intro s h
    exact ih (fun x hx => dry x (List.mem_cons_of_mem _ hx)) _
      (sound_step s o (dry o (List.mem_cons_self ..)) h)

/-! ## The cut is a suffix of the queue -/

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

theorem suffix_step (s : State) (o : Op) (h : Holds s) (c : Suffix s.flagged s.rows) :
    Suffix (step .new s o).flagged (step .new s o).rows := by
  have bare : ∀ l, Suffix [] l := fun l =>
    List.pairwise_of_forall fun _ _ hm => absurd hm (by simp)
  cases o with
  | commit x =>
    simp only [step]
    split
    · exact c
    · rename_i ready
      have owed : s.owed = false := by
        cases e : s.owed
        · rfl
        · exact absurd (Or.inr e) ready
      show Suffix s.flagged _
      rw [h.carriedFlag owed]
      exact bare _
  | cutover keep =>
    simp only [step]
    split
    · exact c
    · rename_i e
      have stands : s.emptied = false := by simpa using e
      have nodup : s.rows.Nodup := h.exact stands ▸ List.Pairwise.filter _ h.logNodup
      exact suffix_cut s.flagged s.rows nodup c keep
  | settle x =>
    simp only [step]
    split
    · exact List.Pairwise.filter _ c
    · exact c
  | empty => exact List.Pairwise.nil
  | carry => exact bare _
  | restore =>
    simp only [step]
    split <;> exact c
  | resend x =>
    simp only [step]
    split <;> exact c
  | apply x =>
    simp only [step]
    split <;> exact c
  | rotCall x =>
    simp only [step]
    split
    · split <;> exact c
    · exact c
  | rotCut x =>
    simp only [step]
    split <;> exact c

/-- What a carry unmakes is the end of the queue. -/
theorem cut_suffix (ops : List Op) : Suffix (run .new ops).flagged (run .new ops).rows := by
  unfold run
  suffices ∀ s, Holds s → Suffix s.flagged s.rows →
      Suffix (ops.foldl (step .new) s).flagged (ops.foldl (step .new) s).rows from
    this _ holds_start List.Pairwise.nil
  induction ops with
  | nil => exact fun _ _ c => c
  | cons o ops ih => exact fun s h c => ih _ (holds_step s o h) (suffix_step s o h c)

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
