import Std.Data.HashSet

/-!
# What an outbox's calls survive

The survival function of `docs/spec/storage/outbox.md`, not its I/O: the frames a store's outbox
holds, in the order they were appended, each a call (`Call`) or the `settled` record that answers
one (`Live`), and how many of them a sync made durable (`Order`, `Synced`). A trace of a store's
life steps it:

- a call or an answer appends its frame (`Append`), unless the disk is full, when the append is
  withdrawn whole (`Withdrawn`): nothing of it is held, whether the instance serves on or the cut
  of what its write may have laid failed too and ended it, and the open once space returns
  serves;
- a sync, a reopen and a return of space make every frame held durable;
- a power cut keeps the durable frames and the first `k` appended after them, and cuts the rest,
  a frame it tore among them (`Cut`, `Tail`);
- rot of a frame mid-file passes it by its length, every other frame kept (`Rot`), its store
  refused corrupt and emptied, so every live call the image still proves replays (`Recovery`,
  `Kept`, `Restored`).

The calls that survive a reopen are the live calls of the frames held: every call whose frame is
held and whose `settled` is not. `cut_prefix`, `cut_synced`, `cut_sound`, `rot_kept` and
`full_withdrawn` prove what `docs/spec/storage/outbox.md, Invariant` asks of them: the survivors of
a cut are the live calls of a prefix of the log holding every durable frame, so each call
acknowledged durable and not answered survives, exactly once and in its order, an unsynced one
survives whole or not at all, and a call a full disk withdrew is never held.
-/

namespace Embedded.Outbox

/-- A frame of the file of calls: a call, by its number, or the `settled` record answering one. -/
inductive Frame where
  | call (c : Nat)
  | settled (c : Nat)
deriving DecidableEq, Repr

/-- The calls the frames hold, in their order. -/
def calls : List Frame → List Nat
  | [] => []
  | .call c :: t => c :: calls t
  | .settled _ :: t => calls t

/-- The live calls (`Live`): each call whose frame is held and whose `settled` is not. -/
def live (fs : List Frame) : List Nat :=
  (calls fs).filter fun c => decide (Frame.settled c ∉ fs)

theorem mem_calls {c : Nat} : ∀ {fs : List Frame}, c ∈ calls fs ↔ Frame.call c ∈ fs
  | [] => by simp [calls]
  | .call d :: t => by
    simp only [calls, List.mem_cons, mem_calls, Frame.call.injEq]
  | .settled d :: t => by simp [calls, mem_calls]

theorem calls_append : ∀ (a b : List Frame), calls (a ++ b) = calls a ++ calls b
  | [], _ => rfl
  | .call c :: t, b => by simp [calls, calls_append t b]
  | .settled _ :: t, b => by simp [calls, calls_append t b]

theorem calls_prefix {p q : List Frame} (h : p <+: q) : calls p <+: calls q := by
  obtain ⟨t, rfl⟩ := h
  exact ⟨calls t, (calls_append p t).symm⟩

/-- A call survives exactly when its frame is held and its answer is not. -/
theorem mem_live {c : Nat} {fs : List Frame} :
    c ∈ live fs ↔ Frame.call c ∈ fs ∧ Frame.settled c ∉ fs := by
  simp [live, List.mem_filter, mem_calls]

theorem live_sublist (fs : List Frame) : (live fs).Sublist (calls fs) := List.filter_sublist

/-- No call survives twice: a trace names each call once. -/
theorem live_nodup {fs : List Frame} (h : (calls fs).Nodup) : (live fs).Nodup :=
  h.sublist (live_sublist fs)

/-- One frame folded into the set of calls answered. -/
def answered (s : Std.HashSet Nat) : Frame → Std.HashSet Nat
  | .settled c => s.insert c
  | .call _ => s

theorem answered_contains : ∀ (fs : List Frame) (s : Std.HashSet Nat) (c : Nat),
    (fs.foldl answered s).contains c = (s.contains c || decide (Frame.settled c ∈ fs))
  | [], s, c => by simp
  | f :: t, s, c => by
    rw [List.foldl_cons, answered_contains t]
    cases f with
    | call d => simp [answered]
    | settled d =>
      simp only [answered, Std.HashSet.contains_insert, List.mem_cons, Frame.settled.injEq]
      by_cases h : d = c
      · subst h; simp
      · have h' : (d == c) = false := by simpa using h
        have h'' : ¬c = d := fun e => h e.symm
        simp [h', h'']

/-- `live`, its answered calls gathered once: what a reopen costs is the frames it holds. -/
def liveOnce (fs : List Frame) : List Nat :=
  let s := fs.foldl answered ∅
  (calls fs).filter fun c => !s.contains c

theorem liveOnce_eq (fs : List Frame) : liveOnce fs = live fs := by
  unfold liveOnce live
  refine List.filter_congr fun c _ => ?_
  simp [answered_contains]

/-- One store's outbox: its frames, how many a sync made durable, and whether its disk is full. -/
structure Box where
  log : List Frame := []
  durable : Nat := 0
  full : Bool := false

/-- What reaches the store. -/
inductive Op where
  /-- A replicated write queued, its call numbered by the trace. -/
  | call (c : Nat)
  /-- The deployment's answer to a call: its `settled` rides the settlement's commit. -/
  | ack (c : Nat)
  /-- A fence: every frame held is durable. -/
  | sync
  /-- A power cut keeping the first `k` frames past the durable ones, the next torn when `torn`;
  then a reopen. -/
  | cut (k : Nat) (torn : Bool)
  /-- The last frame but one rots, every other frame kept; then a reopen. -/
  | rot
  /-- The disk refuses every append. -/
  | full
  /-- Space returns; then a reopen. -/
  | free
  /-- A close and an open. -/
  | reopen
deriving DecidableEq, Repr

def Box.step (b : Box) : Op → Box
  | .call c => if b.full then b else { b with log := b.log ++ [.call c] }
  | .ack c => if b.full then b else { b with log := b.log ++ [.settled c] }
  | .sync => { b with durable := b.log.length }
  | .cut k _ =>
    let l := b.log.take (b.durable + k)
    { b with log := l, durable := l.length }
  | .rot =>
    let l := b.log.eraseIdx (b.log.length - 2)
    { b with log := l, durable := l.length }
  | .full => { b with full := true }
  | .free => { b with full := false, durable := b.log.length }
  | .reopen => { b with durable := b.log.length }

def Box.run (b : Box) (ops : List Op) : Box := ops.foldl Box.step b

/-- The calls a reopen finds. -/
def Box.survivors (b : Box) : List Nat := live b.log

/-- A cut keeps a prefix of the log holding every durable frame. -/
theorem cut_prefix (b : Box) (k : Nat) (torn : Bool) :
    (b.step (.cut k torn)).log <+: b.log ∧
      b.log.take b.durable <+: (b.step (.cut k torn)).log := by
  refine ⟨List.take_prefix _ _, ?_⟩
  simp only [Box.step]
  have : b.log.take b.durable = (b.log.take (b.durable + k)).take b.durable := by
    rw [List.take_take]; congr 1; omega
  rw [this]
  exact List.take_prefix _ _

/-- **Every call acknowledged durable and not answered survives a cut** (`Kept`, `Restored`). -/
theorem cut_synced (b : Box) (k : Nat) (torn : Bool) (c : Nat)
    (hc : Frame.call c ∈ b.log.take b.durable)
    (hs : Frame.settled c ∉ (b.step (.cut k torn)).log) :
    c ∈ (b.step (.cut k torn)).survivors :=
  mem_live.mpr ⟨(cut_prefix b k torn).2.subset hc, hs⟩

/-- **The survivors of a cut are the log's calls, in order, at most once, with no hole**: a
subsequence of the calls appended, duplicate free when the trace names each call once, and every
call the kept prefix holds unanswered among them, so an unsynced call survives whole or not at
all and none after it survives without it. -/
theorem cut_sound (b : Box) (k : Nat) (torn : Bool) (h : (calls b.log).Nodup) :
    let s := (b.step (.cut k torn)).survivors
    s.Sublist (calls b.log) ∧ s.Nodup ∧
      ∀ c, Frame.call c ∈ (b.step (.cut k torn)).log →
        Frame.settled c ∉ (b.step (.cut k torn)).log → c ∈ s := by
  have hp := (calls_prefix (cut_prefix b k torn).1).sublist
  refine ⟨(live_sublist _).trans hp, live_nodup (h.sublist hp), fun c hc hs => mem_live.mpr ⟨hc, hs⟩⟩

/-- **Rot loses its frame alone** (`Rot`): every other call held and unanswered replays. -/
theorem rot_kept (b : Box) (c : Nat)
    (hc : Frame.call c ∈ b.log.take (b.log.length - 2) ++ b.log.drop (b.log.length - 2 + 1))
    (hs : Frame.settled c ∉ b.log) :
    c ∈ (b.step .rot).survivors := by
  refine mem_live.mpr ⟨?_, fun h => hs (List.mem_of_mem_eraseIdx h)⟩
  simp only [Box.step]
  rw [List.eraseIdx_eq_take_drop_succ]
  exact hc

/-- A call a reopen finds after rot was appended before it. -/
theorem rot_sound (b : Box) (h : (calls b.log).Nodup) :
    (b.step .rot).survivors.Sublist (calls b.log) ∧ (b.step .rot).survivors.Nodup := by
  have hs : (calls (b.step .rot).log).Sublist (calls b.log) := by
    simp only [Box.step]
    rw [List.eraseIdx_eq_take_drop_succ]
    have hl := calls_append (b.log.take (b.log.length - 2)) (b.log.drop (b.log.length - 2 + 1))
    have hb := calls_append (b.log.take (b.log.length - 2)) (b.log.drop (b.log.length - 2))
    rw [List.take_append_drop] at hb
    rw [hl, hb]
    refine List.Sublist.append (List.Sublist.refl _) ?_
    rw [List.drop_add_one_eq_tail_drop]
    generalize b.log.drop (b.log.length - 2) = d
    cases d with
    | nil => exact List.Sublist.refl _
    | cons x t => cases x <;> simp [calls]
  exact ⟨(live_sublist _).trans hs, live_nodup (h.sublist hs)⟩

/-- **A full disk withdraws an append whole** (`Withdrawn`): nothing of the call or the answer is
held, and the store takes the next op. -/
theorem full_withdrawn (b : Box) (c : Nat) (h : b.full = true) :
    b.step (.call c) = b ∧ b.step (.ack c) = b := by
  simp [Box.step, h]

/-- Small cases: an unsynced call a cut keeps survives, one it tears does not, a rotted call is
lost while the call after it survives, and a rotted answer revives its call. -/
example :
    (Box.run {} [.call 0, .sync, .call 1, .call 2, .cut 1 true]).survivors = [0, 1] ∧
    (Box.run {} [.call 0, .call 1, .call 2, .rot]).survivors = [0, 2] ∧
    (Box.run {} [.call 0, .call 1, .ack 0, .call 2, .rot]).survivors = [0, 1, 2] ∧
    (Box.run {} [.call 0, .full, .call 1, .free, .call 2]).survivors = [0, 2] := by
  decide

end Embedded.Outbox
