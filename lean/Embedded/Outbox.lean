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
- an answer to a call that is not live (`Live`: its frame cut or rotted, or a `settled` already
  holds it) finds no push to drop, so it appends nothing and is answered absent (`Stale`);
- a sync, a reopen and a return of space make every frame held durable;
- a power cut keeps the durable frames and the first `k` appended after them, and cuts the rest,
  a frame it tore among them (`Cut`, `Tail`);
- rot of a frame mid-file passes it by its length, every other frame kept (`Rot`); its store
  reads on unless the rot may hold a batch its replay needs, when it is refused corrupt and
  emptied (`docs/spec/storage/end.md, Torn`), so every live call the image still proves survives,
  pushed from the whole store or replayed into the emptied one (`Recovery`, `Kept`, `Restored`);
- a compaction lays the live calls as the region of the other file and the append that ran it
  after them (`Compact`): rot strikes only past the region, so rot of the last frame but one
  finds no such frame when the last append compacted, and changes nothing.

When a compaction runs is the store's byte count (dead bytes matching the live ones and a
reserve), which no op of a trace fixes: a call's frame and an answer's differ by the store's own
sequence numbers and batches. A trace therefore records each compaction an append ran as a
`compact` op after it, the port's own observation, as a cut records which frames a power cut
kept.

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
  /-- The frames a compaction laid as the region: rot strikes only past them. -/
  region : Nat := 0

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
  /-- The append before it compacted: every frame but its own lies in the region. -/
  | compact
deriving DecidableEq, Repr

/-- Whether call `c` is live in the box's frames (`Live`): an answer to it drops its push. -/
def Box.holds (b : Box) (c : Nat) : Bool :=
  decide (Frame.call c ∈ b.log ∧ Frame.settled c ∉ b.log)

theorem holds_live (b : Box) (c : Nat) : b.holds c = true ↔ c ∈ live b.log := by
  simp [Box.holds, mem_live]

/-- Whether rot of the last frame but one strikes past the region (`Rot`). -/
def Box.rots (b : Box) : Bool := b.region + 2 ≤ b.log.length

def Box.step (b : Box) : Op → Box
  | .call c => if b.full then b else { b with log := b.log ++ [.call c] }
  | .ack c => if !b.full && b.holds c then { b with log := b.log ++ [.settled c] } else b
  | .sync => { b with durable := b.log.length }
  | .cut k _ =>
    let l := b.log.take (b.durable + k)
    { b with log := l, durable := l.length, region := min b.region l.length }
  | .rot =>
    if b.rots then
      let l := b.log.eraseIdx (b.log.length - 2)
      { b with log := l, durable := l.length }
    else b
  | .full => { b with full := true }
  | .free => { b with full := false, durable := b.log.length }
  | .reopen => { b with durable := b.log.length }
  | .compact => { b with region := b.log.length - 1 }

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
theorem rot_kept (b : Box) (c : Nat) (hr : b.rots = true)
    (hc : Frame.call c ∈ b.log.take (b.log.length - 2) ++ b.log.drop (b.log.length - 2 + 1))
    (hs : Frame.settled c ∉ b.log) :
    c ∈ (b.step .rot).survivors := by
  refine mem_live.mpr ⟨?_, fun h => hs ?_⟩
  · simp only [Box.step, hr, ↓reduceIte]
    rw [List.eraseIdx_eq_take_drop_succ]
    exact hc
  · simp only [Box.step, hr, ↓reduceIte] at h
    exact List.mem_of_mem_eraseIdx h

/-- **Rot that finds no frame past the region changes nothing** (`Rot`, `Compact`): the last
append compacted, so every call it held survives as it was. -/
theorem rot_compacted (b : Box) (hr : b.rots = false) : b.step .rot = b := by
  simp [Box.step, hr]

/-- A call a reopen finds after rot was appended before it. -/
theorem rot_sound (b : Box) (h : (calls b.log).Nodup) :
    (b.step .rot).survivors.Sublist (calls b.log) ∧ (b.step .rot).survivors.Nodup := by
  have hs : (calls (b.step .rot).log).Sublist (calls b.log) := by
    cases hr : b.rots
    · rw [rot_compacted b hr]; exact List.Sublist.refl _
    simp only [Box.step, hr, ↓reduceIte]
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

/-- **An answer to a call that is not live appends nothing** (`Live`, `Stale`): the store holds
no push of it to drop, whether its frame was never held, a cut or rot took it, or a `settled`
already answered it. -/
theorem ack_absent (b : Box) (c : Nat) (h : c ∉ live b.log) : b.step (.ack c) = b := by
  have : b.holds c = false := by
    cases e : b.holds c
    · rfl
    · exact absurd ((holds_live b c).mp e) h
  simp [Box.step, this]

/-- Small cases: an unsynced call a cut keeps survives, one it tears does not, a rotted call is
lost while the call after it survives, a rotted answer revives its call, rot after an append
that compacted changes nothing, and a second answer to a call, or one a cut left unheld,
appends nothing. -/
example :
    (Box.run {} [.call 0, .sync, .call 1, .call 2, .cut 1 true]).survivors = [0, 1] ∧
    (Box.run {} [.call 0, .call 1, .call 2, .rot]).survivors = [0, 2] ∧
    (Box.run {} [.call 0, .call 1, .ack 0, .call 2, .rot]).survivors = [0, 1, 2] ∧
    (Box.run {} [.call 0, .full, .call 1, .free, .call 2]).survivors = [0, 2] ∧
    (Box.run {} [.call 0, .call 1, .ack 0, .call 2, .compact, .rot]).survivors = [1, 2] ∧
    (Box.run {} [.call 0, .ack 0, .ack 0]).log = [.call 0, .settled 0] ∧
    (Box.run {} [.call 0, .call 1, .cut 0 false, .ack 0, .call 2]).log = [.call 2] := by
  decide

/-! ## Bases (`Base`, `Coded`)

A call's image of a row its partition's queue already held is what its write changed against the
row's base, laid once in an earlier frame; the call stands on the newest base of the row laid before
it. A base carries the content it was laid with (`o`), which a compaction copies, so a call stands
on the same content wherever it lies. `outlives` proves a base outlives every live call standing on
it, and `patched` that the store's next write of a row, which stands on the row's newest base while
any call lives, finds it live; `compact` lays the stood bases before the first call standing on
them and the other live ones after every call, and the examples check it keeps what each live call
stands on.
-/

namespace Based

/-- A frame with bases: base `o` of row `r`, a call standing on the newest base of each row in
`rows`, or the `settled` record answering a call. -/
inductive Laid where
  | base (r o : Nat)
  | call (c : Nat) (rows : List Nat)
  | settled (c : Nat)
deriving DecidableEq, Repr

/-- The place of the newest base of row `r` among the first `i` frames. -/
def newest (fs : List Laid) (i r : Nat) : Option Nat :=
  (((fs.take i).zipIdx.filter fun (f, _) => match f with
    | .base s _ => s == r
    | _ => false).getLast?).map (·.2)

def answered (fs : List Laid) (c : Nat) : Bool := fs.contains (.settled c)

/-- Whether the frame at `i` is a live call. -/
def liveAt (fs : List Laid) (i : Nat) : Bool :=
  match fs[i]? with
  | some (.call c _) => !answered fs c
  | _ => false

/-- The bases the frame at `i` stands on, by place, `none` where no base was laid. -/
def stands (fs : List Laid) (i : Nat) : List (Option Nat) :=
  match fs[i]? with
  | some (.call _ rows) => rows.map (newest fs i)
  | _ => []

def anyLive (fs : List Laid) : Bool := (List.range fs.length).any (liveAt fs)

/-- `Base`: a base lives while a live call stands on it, or while it is its row's newest and a call
lives. -/
def baseLive (fs : List Laid) (j : Nat) : Bool :=
  match fs[j]? with
  | some (.base r _) =>
    (List.range fs.length).any (fun i => liveAt fs i && (stands fs i).contains (some j)) ||
      (newest fs fs.length r == some j && anyLive fs)
  | _ => false

theorem liveAt_lt {fs : List Laid} {i : Nat} (h : liveAt fs i = true) : i < fs.length := by
  unfold liveAt at h
  cases e : fs[i]? with
  | none => simp [e] at h
  | some f => exact (List.getElem?_eq_some_iff.mp e).1

/-- **A base outlives every live call standing on it.** -/
theorem outlives (fs : List Laid) (i j r o : Nat) (hb : fs[j]? = some (.base r o))
    (hl : liveAt fs i = true) (hs : (stands fs i).contains (some j) = true) :
    baseLive fs j = true := by
  unfold baseLive
  rw [hb]
  simp only [Bool.or_eq_true, List.any_eq_true, List.mem_range, Bool.and_eq_true]
  exact Or.inl ⟨i, liveAt_lt hl, hl, hs⟩

/-- **The store's next write of a row finds its base live**: while a call lives, the row's newest
base does. -/
theorem patched (fs : List Laid) (j r o : Nat) (hb : fs[j]? = some (.base r o))
    (hn : newest fs fs.length r = some j) (ha : anyLive fs = true) : baseLive fs j = true := by
  unfold baseLive
  rw [hb]
  simp [hn, ha]

/-- What the frame at `i` stands on, by the content of each base. -/
def stood (fs : List Laid) (i : Nat) : List (Option Nat) :=
  (stands fs i).map fun j => j.bind fun j => match (fs[j]? : Option Laid) with
    | some (Laid.base _ o) => some o
    | _ => none

/-- Each live call and what it stands on, in order. -/
def standing (fs : List Laid) : List (Nat × List (Option Nat)) :=
  (List.range fs.length).filterMap fun i => match (fs[i]? : Option Laid) with
    | some (Laid.call c _) => if liveAt fs i then some (c, stood fs i) else none
    | _ => none

/-- `Compact`: each live call after the bases it stands on not yet laid, then every other live
base. -/
def compact (fs : List Laid) : List Laid := Id.run do
  let mut out : List Laid := []
  let mut laid : List Nat := []
  for i in List.range fs.length do
    if liveAt fs i then
      for j in stands fs i do
        match j with
        | some j =>
          if !laid.contains j then
            if let some f := fs[j]? then
              out := out ++ [f]
              laid := laid ++ [j]
        | none => pure ()
      if let some f := fs[i]? then out := out ++ [f]
  for j in List.range fs.length do
    if baseLive fs j && !laid.contains j then
      if let some f := fs[j]? then out := out ++ [f]
  return out

/-- Small cases: a compaction keeps what each live call stands on, a base whose calls were all
answered while another call lives stays its row's newest, a base an emptied queue left goes, and
a newer base of a row a later call stands on stays newest past an older one an earlier call
keeps. -/
example :
    let a := [Laid.base 0 10, .call 0 [0], .call 1 [0], .settled 0, .call 2 [0]]
    let b := [Laid.base 0 10, .call 0 [0], .base 1 11, .call 1 [1], .settled 0, .call 2 [0]]
    let c := [Laid.base 0 10, .call 0 [0], .settled 0, .base 0 12, .call 1 [0]]
    let d := [Laid.base 0 10, .call 0 [0], .call 5 [], .base 0 12, .call 1 [0], .settled 5]
    standing (compact a) = standing a ∧ standing (compact b) = standing b ∧
      standing (compact c) = standing c ∧ standing (compact d) = standing d ∧
      baseLive b 0 = true ∧ baseLive c 0 = false ∧ compact c = [.base 0 12, .call 1 [0]] ∧
      newest (compact d) (compact d).length 0 = some 2 := by
  decide

end Based

end Embedded.Outbox
