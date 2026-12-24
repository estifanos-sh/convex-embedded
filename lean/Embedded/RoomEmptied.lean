/-!
# What an emptying keeps of a room

A store empties on a contract rotation (`docs/spec/sync/reset.md`, Emptied) or on corrupt bytes
(`docs/spec/storage/end.md`, Corrupt), and its outbox replays every call it had not settled. This
model is one room author, the deployment and one member holding the author's frames, over one unit
(`docs/spec/sync/peers.yaml`, Headed, Marked, Forked, Unsigned). A member shows a frame it holds
until the unit's mark it landed passes the frame's turn or it holds the author's `rejected` of it.
The deployment moves the mark only for a record whose push carries its frame, and keeps it, with
its receipts, through a reset (`docs/spec/sync/reset.md`, Kept). Two room frames convict their
author as a fork when they share a turn, or stand at adjacent turns and the later does not continue
the earlier (`docs/spec/sync/peers.yaml`, Forked).

The store's records of its own frames are dropped by an emptying. Under `kept` each is also an
outbox item, written with it, a later `restore` step files the items back, and the store signs no
frame until it has (`docs/spec/storage/outbox.md`, Restored), so a frame signed after still names
its author's last one and ranks above it (`docs/spec/sync/peers.yaml`, Ranked). An item may rot, so
turns do not rest on the items: the store's count of sends already outlives an emptying
(`docs/spec/storage/durability.md`, Marker) and every frame adds one to it. Each emptying adds two
to a second number it carries beside the count, the lift, and starts every room at their sum, so no
turn it signs after is one it signed before or follows one. The count itself takes no lift: the
platform's marker is compared with it (`docs/spec/sync/keys.yaml`, Slot), and a lift in it would
pass a backup rolled back by as many sends. A header may then name an own frame at any earlier turn,
where `Header::malformed` in `crates/sequence/src/room.rs` takes the previous turn alone; an own
reference at its turn or past it stays refused, and a lying author may branch at turns that are not
adjacent with no proof. Ranking is not modelled, and neither is a count that cannot be read, which
a corrupt store reads as none: with its items also lost, a host with no marker signs again from 0.

Four designs over the same histories:

- `dropped`, the product: no items and no lift. A frame a member hands back moves the turn past it
  and stays untied to its record, so the replay goes without it, no mark ever covers it and the
  member shows it over the deployment's answer for good (`dropped_stands`); a verdict not yet heard
  is lost (`dropped_refused`); and a write before any hand-back signs a second frame at a turn
  (`dropped_forks`).
- `returned`, no format change: a frame handed back is also attached to the queued record it names.
  A write before the hand-back forks (`returned_forks`) and a push before it leaves the frame
  standing (`returned_stands`).
- `unlifted`: the items without the lift. An item that rots forks (`unlifted_forks`).
- `kept`: the items and the lift. Over every history, an item that rots and a restore that never
  runs among them, the author never forks (`kept_unforked`). While no item rots, once the queue
  drained, the restore ran and the member landed the mark and heard the verdicts, it shows none of
  the author's frames (`kept_drains`). An item that rots leaves its frame shown
  (`rot_stands`) until a later write of the unit is applied (`rot_passed`).
-/

namespace Embedded.RoomEmptied

inductive Design
  | dropped
  | returned
  | unlifted
  | kept
deriving DecidableEq, Repr

def Design.keeps : Design → Bool
  | .unlifted | .kept => true
  | _ => false

/-- A room frame: its author's turn, the record whose write it shows, which a header names by its
`(writer, counter)`, and the turn of the frame its chain continues. -/
structure Frame where
  turn : Nat
  record : Nat
  prev : Option Nat
deriving DecidableEq, Repr

structure St where
  /-- The store: the next room turn, the turn of its last own frame, its records of its own
  frames, the frames its queued pushes carry and the turns of the refused ones whose `rejected` it
  owes. An emptying drops these. -/
  turn : Nat := 0
  last : Option Nat := none
  records : List Frame := []
  /-- The store's: the frames its queued pushes carry, a row beside each push. -/
  carried : List Frame := []
  owed : List Nat := []
  /-- The store owes a restore of its items. -/
  owes : Bool := false
  /-- The turn an emptying started the room at, the count of sends and the lift: all three outlive
  emptyings. -/
  floor : Nat := 0
  count : Nat := 0
  lift : Nat := 0
  /-- The outbox: each unsettled record, and the items. -/
  queue : List Nat := []
  items : List Frame := []
  owedItems : List Nat := []
  /-- The deployment: the unit's mark, one past the greatest turn a push's run took in, and each
  record it ran with whether it applied it. -/
  mark : Nat := 0
  ran : List (Nat × Bool) := []
  /-- The member: the author's frames it holds, the mark it last landed and the turns it holds the
  author's `rejected` of. -/
  peer : List Frame := []
  known : Nat := 0
  told : List Nat := []
  /-- Every frame the author ever signed: nothing holds it. -/
  signed : List Frame := []
deriving Repr

inductive Event
  | write (record : Nat)
  /-- The member takes the author's frame at `turn`. -/
  | send (turn : Nat)
  /-- The deployment runs the queue's head, and its answer is lost. -/
  | run (applies : Bool)
  /-- The deployment answers the queue's head, running it first if it has not. -/
  | push (applies : Bool)
  | land
  | tell (turn : Nat)
  | empty
  | restore
  /-- The item of the frame at `turn` no longer reads (`docs/spec/storage/outbox.md`, Damaged). -/
  | rot (turn : Nat)
  /-- The author takes its own frame at `turn` back from the member. -/
  | back (turn : Nat)
deriving Repr

def write (design : Design) (s : St) (record : Nat) : St :=
  if record ∈ s.queue ∨ (s.ran.lookup record).isSome ∨ s.owes then s
  else
    let turn := max s.turn s.floor
    let frame : Frame := ⟨turn, record, s.last⟩
    { s with
      turn := turn + 1
      last := some turn
      records := s.records ++ [frame]
      carried := s.carried ++ [frame]
      items := if design.keeps then s.items ++ [frame] else s.items
      count := s.count + 1
      queue := s.queue ++ [record]
      signed := s.signed ++ [frame] }

/-- The deployment's side of a push: a record it holds a receipt for runs nothing. A store that
owes a restore sends none. -/
def run (s : St) (applies : Bool) : St :=
  match s.owes, s.queue with
  | false, record :: _ =>
    match s.ran.lookup record with
    | some _ => s
    | none =>
      { s with
        ran := (record, applies) :: s.ran
        mark :=
          if applies then
            max s.mark ((s.carried.find? (·.record == record)).elim 0 (·.turn + 1))
          else s.mark }
  | _, _ => s

/-- The store's side of its answer, one commit with what it then owes. -/
def settle (design : Design) (s : St) : St :=
  match s.owes, s.queue with
  | false, record :: rest =>
    match s.ran.lookup record with
    | none => s
    | some applied =>
      let refused := if applied then []
        else ((s.carried.find? (·.record == record)).map Frame.turn).toList
      { s with
        queue := rest
        owed := refused ++ s.owed
        owedItems := if design.keeps then refused ++ s.owedItems else s.owedItems }
  | _, _ => s

def empty (design : Design) (s : St) : St :=
  { s with
    turn := 0
    last := none
    records := []
    carried := []
    owed := []
    owes := design.keeps
    floor := if design = .kept then s.count + (s.lift + 2) else s.floor
    lift := s.lift + 2 }

/-- Taking a record of its own frame moves the author's turn past it
(`docs/spec/sync/peers.yaml`, Forked). -/
def file (s : St) (frame : Frame) : St :=
  { s with
    turn := max s.turn (frame.turn + 1)
    last := some (s.last.elim frame.turn (max · frame.turn))
    records := s.records ++ [frame] }

def restore (s : St) : St :=
  { s.items.foldl file s with
    carried := s.carried ++ s.items
    owed := s.owedItems
    owes := false }

def back (design : Design) (s : St) (turn : Nat) : St :=
  let held := s.peer.filter (·.turn == turn)
  match design with
  | .returned => held.foldl (fun s frame => file
      { s with carried := s.carried ++ [frame] } frame) s
  | _ => held.foldl file s

def step (design : Design) (s : St) : Event → St
  | .write record => write design s record
  | .send turn => { s with peer := s.peer ++ s.records.filter (·.turn == turn) }
  | .run applies => run s applies
  | .push applies => settle design (run s applies)
  | .land => { s with known := s.mark }
  | .tell turn => if turn ∈ s.owed then { s with told := turn :: s.told } else s
  | .empty => empty design s
  | .restore => restore s
  | .rot turn =>
    { s with
      items := s.items.filter (·.turn != turn)
      owedItems := s.owedItems.filter (· != turn) }
  | .back turn => back design s turn

def reach (design : Design) (events : List Event) : St :=
  events.foldl (step design) {}

/-- Whether the member shows the frame over the deployment's answer. -/
def stands (s : St) (frame : Frame) : Bool :=
  decide (s.known ≤ frame.turn) && !s.told.contains frame.turn

/-- Everything delivered: nothing queued or left to restore, the mark landed and every owed verdict
heard. -/
def quiet (s : St) : Bool :=
  s.queue.isEmpty && !s.owes && s.known == s.mark && s.owedItems.all (s.told.contains ·)

def stuck (s : St) : Bool := quiet s && s.peer.any (stands s)

def forked (s : St) : Bool :=
  s.signed.any fun one => s.signed.any fun two =>
    (one.turn == two.turn && one != two) ||
      (two.turn == one.turn + 1 && two.prev != some one.turn)

theorem dropped_stands :
    stuck (reach .dropped [.write 1, .send 0, .empty, .back 0, .push true, .land]) = true := by
  decide

theorem dropped_refused :
    stuck (reach .dropped [.write 1, .send 0, .push false, .empty, .tell 0, .land]) = true := by
  decide

theorem dropped_forks : forked (reach .dropped [.write 1, .send 0, .empty, .write 2]) = true := by
  decide

theorem returned_forks : forked (reach .returned [.write 1, .send 0, .empty, .write 2]) = true := by
  decide

theorem returned_stands :
    stuck (reach .returned [.write 1, .send 0, .empty, .push true, .back 0, .land]) = true := by
  decide

theorem unlifted_forks :
    forked (reach .unlifted [.write 1, .send 0, .rot 0, .empty, .restore, .write 2]) = true := by
  decide

/-- The same histories under `kept`. -/
theorem kept_histories :
    stuck (reach .kept [.write 1, .send 0, .empty, .restore, .back 0, .push true, .land]) = false ∧
    stuck (reach .kept
      [.write 1, .send 0, .push false, .empty, .restore, .tell 0, .land]) = false ∧
    forked (reach .kept [.write 1, .send 0, .empty, .write 2, .restore, .write 3]) = false := by
  decide

/-- A write during the owed restore waits; the one after names the frame the restore filed. -/
theorem kept_named :
    ((reach .kept [.write 1, .empty, .write 2, .restore, .write 2]).signed.map
      fun frame => (frame.record, frame.prev)) = [(1, none), (2, some 0)] := by
  decide

theorem rot_stands :
    stuck (reach .kept [.write 1, .send 0, .rot 0, .empty, .restore, .push true, .land]) = true := by
  decide

theorem rot_passed :
    stuck (reach .kept [.write 1, .send 0, .rot 0, .empty, .restore, .push true, .write 2,
      .push true, .land]) = false := by
  decide

/-! ## No fork, over every history -/

/-- What keeps turns apart: nothing here reads an item's presence. -/
structure Turns (s : St) : Prop where
  records : ∀ frame ∈ s.records, frame ∈ s.signed
  carried : ∀ frame ∈ s.carried, frame ∈ s.signed
  items : ∀ frame ∈ s.items, frame ∈ s.signed
  peer : ∀ frame ∈ s.peer, frame ∈ s.signed
  next : ∀ frame ∈ s.signed, frame.turn < max s.turn s.floor
  counted : ∀ frame ∈ s.signed, frame.turn < s.count + s.lift
  turn : s.turn ≤ s.count + s.lift
  floor : s.floor ≤ s.count + s.lift
  last : ∀ frame ∈ s.signed, frame.turn + 1 = max s.turn s.floor → s.last = some frame.turn
  apart : ∀ one ∈ s.signed, ∀ two ∈ s.signed, one.turn = two.turn → one = two
  chain : ∀ one ∈ s.signed, ∀ two ∈ s.signed, two.turn = one.turn + 1 → two.prev = some one.turn

theorem turns_start : Turns {} := by
  constructor <;> simp

/-- A step that touches none of what `Turns` reads keeps it. -/
theorem turns_of {s t : St} (turns : Turns s) (signed : t.signed = s.signed)
    (records : ∀ frame ∈ t.records, frame ∈ s.signed)
    (carried : ∀ frame ∈ t.carried, frame ∈ s.signed) (items : ∀ frame ∈ t.items, frame ∈ s.signed)
    (peer : ∀ frame ∈ t.peer, frame ∈ s.signed) (turn : t.turn = s.turn) (floor : t.floor = s.floor)
    (count : t.count = s.count) (lift : t.lift = s.lift) (last : t.last = s.last) : Turns t := by
  constructor
  · rw [signed]; exact records
  · rw [signed]; exact carried
  · rw [signed]; exact items
  · rw [signed]; exact peer
  · rw [signed, turn, floor]; exact turns.next
  · rw [signed, count, lift]; exact turns.counted
  · rw [turn, count, lift]; exact turns.turn
  · rw [floor, count, lift]; exact turns.floor
  · rw [signed, turn, floor, last]; exact turns.last
  · rw [signed]; exact turns.apart
  · rw [signed]; exact turns.chain

theorem turns_file {s : St} (turns : Turns s) {frame : Frame} (signed : frame ∈ s.signed) :
    Turns (file s frame) := by
  have below := turns.next frame signed
  have counted := turns.counted frame signed
  have same : max (max s.turn (frame.turn + 1)) s.floor = max s.turn s.floor := by omega
  refine ⟨?_, turns.carried, turns.items, turns.peer, ?_, turns.counted, ?_, turns.floor, ?_, turns.apart,
    turns.chain⟩
  · intro one mem
    rcases List.mem_append.mp mem with old | new
    · exact turns.records one old
    · cases List.mem_singleton.mp new
      exact signed
  · show ∀ one ∈ s.signed, one.turn < max (max s.turn (frame.turn + 1)) s.floor
    rw [same]
    exact turns.next
  · show max s.turn (frame.turn + 1) ≤ s.count + s.lift
    have := turns.turn
    omega
  · intro one mem top
    have top : one.turn + 1 = max s.turn s.floor := same ▸ top
    have was := turns.last one mem top
    show some (s.last.elim frame.turn (max · frame.turn)) = some one.turn
    rw [was]
    show some (max one.turn frame.turn) = some one.turn
    congr 1
    omega

theorem turns_files (frames : List Frame) {s : St} (turns : Turns s)
    (signed : ∀ frame ∈ frames, frame ∈ s.signed) : Turns (frames.foldl file s) := by
  induction frames generalizing s with
  | nil => exact turns
  | cons frame rest ih =>
    exact ih (turns_file turns (signed frame List.mem_cons_self))
      (fun other mem => signed other (List.mem_cons_of_mem _ mem))

theorem turns_files_signed (frames : List Frame) (s : St) (frame : Frame) (mem : frame ∈ s.signed) :
    frame ∈ (frames.foldl file s).signed := by
  induction frames generalizing s with
  | nil => exact mem
  | cons first rest ih => exact ih (file s first) mem

theorem turns_write {s : St} (turns : Turns s) (record : Nat) : Turns (write .kept s record) := by
  unfold write
  split
  · exact turns
  · have reached : max s.turn s.floor ≤ s.count + s.lift := by
      have := turns.turn
      have := turns.floor
      omega
    have top : max (max s.turn s.floor + 1) s.floor = max s.turn s.floor + 1 := by omega
    have grow : ∀ frames : List Frame, (∀ one ∈ frames, one ∈ s.signed) →
        ∀ one ∈ frames ++ [⟨max s.turn s.floor, record, s.last⟩],
          one ∈ s.signed ++ [⟨max s.turn s.floor, record, s.last⟩] := by
      intro frames sub one mem
      rcases List.mem_append.mp mem with old | new
      · exact List.mem_append_left _ (sub one old)
      · exact List.mem_append_right _ new
    refine ⟨grow _ turns.records, grow _ turns.carried, grow _ turns.items,
      fun one mem => List.mem_append_left _ (turns.peer one mem), ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
    · intro one mem
      show one.turn < max (max s.turn s.floor + 1) s.floor
      rw [top]
      rcases List.mem_append.mp mem with old | new
      · exact Nat.lt_succ_of_lt (turns.next one old)
      · cases List.mem_singleton.mp new
        exact Nat.lt_succ_self _
    · intro one mem
      show one.turn < s.count + 1 + s.lift
      rcases List.mem_append.mp mem with old | new
      · have := turns.counted one old
        omega
      · cases List.mem_singleton.mp new
        show max s.turn s.floor < s.count + 1 + s.lift
        omega
    · show max s.turn s.floor + 1 ≤ s.count + 1 + s.lift
      omega
    · show s.floor ≤ s.count + 1 + s.lift
      have := turns.floor
      omega
    · intro one mem next
      have next : one.turn + 1 = max s.turn s.floor + 1 := top ▸ next
      show some (max s.turn s.floor) = some one.turn
      congr 1
      omega
    · intro one first two second same
      rcases List.mem_append.mp first with old | new <;>
        rcases List.mem_append.mp second with older | newer
      · exact turns.apart one old two older same
      · cases List.mem_singleton.mp newer
        have := turns.next one old
        simp only at same
        omega
      · cases List.mem_singleton.mp new
        have := turns.next two older
        simp only at same
        omega
      · rw [List.mem_singleton.mp new, List.mem_singleton.mp newer]
    · intro one first two second adjacent
      rcases List.mem_append.mp first with old | new <;>
        rcases List.mem_append.mp second with older | newer
      · exact turns.chain one old two older adjacent
      · cases List.mem_singleton.mp newer
        exact turns.last one old adjacent.symm
      · cases List.mem_singleton.mp new
        have := turns.next two older
        simp only at adjacent
        omega
      · cases List.mem_singleton.mp new
        cases List.mem_singleton.mp newer
        simp only at adjacent
        omega

theorem turns_run {s : St} (turns : Turns s) (applies : Bool) : Turns (run s applies) := by
  unfold run
  split
  · split
    · exact turns
    · exact turns_of turns rfl turns.records turns.carried turns.items turns.peer rfl rfl rfl rfl rfl
  · exact turns

theorem turns_settle {s : St} (turns : Turns s) : Turns (settle .kept s) := by
  unfold settle
  split
  · split
    · exact turns
    · exact turns_of turns rfl turns.records turns.carried turns.items turns.peer rfl rfl rfl rfl rfl
  · exact turns

theorem turns_step {s : St} (turns : Turns s) (event : Event) : Turns (step .kept s event) := by
  cases event with
  | write record => exact turns_write turns record
  | send turn =>
    refine turns_of turns rfl turns.records turns.carried turns.items ?_ rfl rfl rfl rfl rfl
    intro frame mem
    rcases List.mem_append.mp mem with old | new
    · exact turns.peer frame old
    · exact turns.records frame (List.mem_filter.mp new).1
  | run applies => exact turns_run turns applies
  | push applies => exact turns_settle (turns_run turns applies)
  | land => exact turns_of turns rfl turns.records turns.carried turns.items turns.peer rfl rfl rfl rfl rfl
  | tell turn =>
    simp only [step]
    split
    · exact turns_of turns rfl turns.records turns.carried turns.items turns.peer rfl rfl rfl rfl rfl
    · exact turns
  | empty =>
    refine ⟨fun _ mem => (nomatch mem), fun _ mem => (nomatch mem), turns.items, turns.peer, ?_, ?_,
      Nat.zero_le _, ?_, ?_, turns.apart, turns.chain⟩
    · intro frame mem
      show frame.turn < max 0 (s.count + (s.lift + 2))
      have := turns.counted frame mem
      omega
    · intro frame mem
      show frame.turn < s.count + (s.lift + 2)
      have := turns.counted frame mem
      omega
    · show s.count + (s.lift + 2) ≤ s.count + (s.lift + 2)
      exact Nat.le_refl _
    · intro frame mem top
      have top : frame.turn + 1 = max 0 (s.count + (s.lift + 2)) := top
      have := turns.counted frame mem
      omega
  | restore =>
    have filed := turns_files s.items turns turns.items
    refine turns_of filed rfl filed.records ?_ filed.items filed.peer rfl rfl rfl rfl rfl
    intro frame mem
    rcases List.mem_append.mp mem with old | new
    · exact turns_files_signed s.items s _ (turns.carried frame old)
    · exact turns_files_signed s.items s _ (turns.items frame new)
  | rot turn =>
    exact turns_of turns rfl turns.records turns.carried
      (fun frame mem => turns.items frame (List.mem_filter.mp mem).1) turns.peer rfl rfl rfl rfl rfl
  | back turn =>
    exact turns_files _ turns (fun frame mem => turns.peer frame (List.mem_filter.mp mem).1)

theorem turns_reach (events : List Event) : Turns (reach .kept events) := by
  have over : ∀ s, Turns s → Turns (events.foldl (step .kept) s) := by
    induction events with
    | nil => exact fun _ turns => turns
    | cons event rest ih => exact fun s turns => ih _ (turns_step turns event)
  exact over _ turns_start

/-- Whatever empties the store, rots or fails to restore, no two frames the author signed share a
turn, and a frame at the turn after another continues it. -/
theorem kept_unforked (events : List Event) :
    ∀ one ∈ (reach .kept events).signed, ∀ two ∈ (reach .kept events).signed,
      (one.turn = two.turn → one = two) ∧ (two.turn = one.turn + 1 → two.prev = some one.turn) :=
  fun one first two second =>
    ⟨(turns_reach events).apart one first two second,
      (turns_reach events).chain one first two second⟩

/-! ## Nothing stands, while no item rots -/

/-- What still ends a frame's standing: a verdict held or owed, the deployment's mark, or a queued
push whose frame the outbox keeps. -/
def Decides (s : St) (frame : Frame) : Prop :=
  frame.turn ∈ s.told ∨ frame.turn < s.mark ∨ frame.turn ∈ s.owedItems ∨
    (frame.record ∈ s.queue ∧ frame ∈ s.items)

structure Good (s : St) : Prop where
  decided : ∀ frame ∈ s.items, Decides s frame
  records : ∀ frame ∈ s.records, frame ∈ s.items
  carried : ∀ frame ∈ s.carried, frame ∈ s.items
  peer : ∀ frame ∈ s.peer, frame ∈ s.items
  restored : s.owes = false → ∀ frame ∈ s.items, frame ∈ s.carried
  spent : ∀ frame ∈ s.items, frame.record ∈ s.queue ∨ (s.ran.lookup frame.record).isSome
  unique : ∀ one ∈ s.items, ∀ two ∈ s.items, one.record = two.record → one = two
  /-- A queued record the deployment applied is marked already. -/
  taken : ∀ frame ∈ s.items, frame.record ∈ s.queue → s.ran.lookup frame.record = some true →
    frame.turn < s.mark
  once : s.queue.Nodup
  owed : ∀ turn ∈ s.owed, turn ∈ s.owedItems

theorem good_start : Good {} := by
  constructor <;> simp

theorem good_write {s : St} (good : Good s) (record : Nat) : Good (write .kept s record) := by
  unfold write
  split
  · exact good
  · rename_i fresh
    have unqueued : record ∉ s.queue := fun h => fresh (Or.inl h)
    have unran : s.ran.lookup record = none := by
      cases h : s.ran.lookup record with
      | none => rfl
      | some applied => exact absurd (Or.inr (Or.inl (by simp [h]))) fresh
    have unheld : ∀ one ∈ s.items, one.record ≠ record := by
      intro one mem same
      rcases good.spent one mem with queued | ran
      · exact unqueued (same ▸ queued)
      · rw [same, unran] at ran
        cases ran
    refine ⟨?_, ?_, ?_, fun one mem => List.mem_append_left _ (good.peer one mem), ?_, ?_, ?_, ?_,
      ?_, good.owed⟩
    · intro one mem
      rcases List.mem_append.mp mem with old | new
      · rcases good.decided one old with h | h | h | h
        · exact Or.inl h
        · exact Or.inr (Or.inl h)
        · exact Or.inr (Or.inr (Or.inl h))
        · exact Or.inr (Or.inr (Or.inr
            ⟨List.mem_append_left _ h.1, List.mem_append_left _ h.2⟩))
      · exact Or.inr (Or.inr (Or.inr
          ⟨by simp [List.mem_singleton.mp new], List.mem_append_right _ new⟩))
    · intro one mem
      rcases List.mem_append.mp mem with old | new
      · exact List.mem_append_left _ (good.records one old)
      · exact List.mem_append_right _ new
    · intro one mem
      rcases List.mem_append.mp mem with old | new
      · exact List.mem_append_left _ (good.carried one old)
      · exact List.mem_append_right _ new
    · intro restored one mem
      rcases List.mem_append.mp mem with old | new
      · exact List.mem_append_left _ (good.restored restored one old)
      · exact List.mem_append_right _ new
    · intro one mem
      rcases List.mem_append.mp mem with old | new
      · exact (good.spent one old).imp (List.mem_append_left _) id
      · exact Or.inl (by simp [List.mem_singleton.mp new])
    · intro one first two second same
      rcases List.mem_append.mp first with old | new <;>
        rcases List.mem_append.mp second with older | newer
      · exact good.unique one old two older same
      · cases List.mem_singleton.mp newer
        exact absurd same (unheld one old)
      · cases List.mem_singleton.mp new
        exact absurd same.symm (unheld two older)
      · rw [List.mem_singleton.mp new, List.mem_singleton.mp newer]
    · intro one mem queued ran
      rcases List.mem_append.mp mem with old | new
      · rcases List.mem_append.mp queued with q | q
        · exact good.taken one old q ran
        · exact absurd (List.mem_singleton.mp q) (unheld one old)
      · cases List.mem_singleton.mp new
        have ran : s.ran.lookup record = some true := ran
        rw [unran] at ran
        cases ran
    · refine List.nodup_append.mpr ⟨good.once, by simp, ?_⟩
      intro one mem two only same
      cases List.mem_singleton.mp only
      exact unqueued (same ▸ mem)

theorem found {s : St} (good : Good s) (restored : s.owes = false) {frame : Frame}
    (mem : frame ∈ s.items) :
    s.carried.find? (·.record == frame.record) = some frame := by
  have held := good.restored restored frame mem
  cases h : s.carried.find? (·.record == frame.record) with
  | none => exact absurd (List.find?_eq_none.mp h frame held) (by simp)
  | some other =>
    have among := good.carried other (List.mem_of_find?_eq_some h)
    have same : other.record = frame.record := by simpa using List.find?_some h
    rw [good.unique other among frame mem same]

theorem good_run {s : St} (good : Good s) (applies : Bool) : Good (run s applies) := by
  unfold run
  split
  · rename_i record rest restored queued
    split
    · exact good
    · refine ⟨?_, good.records, good.carried, good.peer, good.restored, ?_, good.unique, ?_,
        good.once, good.owed⟩
      · intro one mem
        rcases good.decided one mem with h | h | h | h
        · exact Or.inl h
        · refine Or.inr (Or.inl ?_)
          show one.turn < if applies then _ else _
          split <;> omega
        · exact Or.inr (Or.inr (Or.inl h))
        · exact Or.inr (Or.inr (Or.inr h))
      · intro one mem
        refine (good.spent one mem).imp id fun ran => ?_
        simp only [List.lookup_cons]
        split
        · rfl
        · exact ran
      · intro one mem held ran
        simp only [List.lookup_cons] at ran
        show one.turn < if applies then _ else _
        split at ran
        · rename_i same
          have same : one.record = record := by simpa using same
          cases ran
          have filed := found good restored mem
          rw [same] at filed
          simp only [ite_true, filed, Option.elim]
          omega
        · have := good.taken one mem held ran
          split <;> omega
  · exact good

theorem good_settle {s : St} (good : Good s) : Good (settle .kept s) := by
  unfold settle
  split
  · rename_i record rest restored queued
    split
    · exact good
    · rename_i applied ran
      have once := good.once
      rw [queued] at once
      simp only [List.nodup_cons] at once
      have stays : ∀ turns : List Nat, ∀ turn ∈ s.owedItems, turn ∈ turns ++ s.owedItems :=
        fun _ _ mem => List.mem_append_right _ mem
      refine ⟨?_, good.records, good.carried, good.peer, good.restored, ?_, good.unique, ?_, once.2,
        ?_⟩
      · intro one mem
        rcases good.decided one mem with h | h | h | h
        · exact Or.inl h
        · exact Or.inr (Or.inl h)
        · exact Or.inr (Or.inr (Or.inl (stays _ _ h)))
        · have held := h.1
          rw [queued] at held
          rcases List.mem_cons.mp held with head | later
          · cases applied with
            | true =>
              exact Or.inr (Or.inl (good.taken one mem h.1 (head ▸ ran)))
            | false =>
              have filed := found good restored mem
              rw [head] at filed
              refine Or.inr (Or.inr (Or.inl (List.mem_append_left _ ?_)))
              simp [filed]
          · exact Or.inr (Or.inr (Or.inr ⟨later, h.2⟩))
      · intro one mem
        rcases good.spent one mem with held | ran'
        · rw [queued] at held
          rcases List.mem_cons.mp held with head | later
          · exact Or.inr (by simp [head, ran])
          · exact Or.inl later
        · exact Or.inr ran'
      · intro one mem held ran'
        exact good.taken one mem (queued ▸ List.mem_cons_of_mem _ held) ran'
      · intro turn mem
        have mem : turn ∈ (if applied = true then []
            else ((s.carried.find? (·.record == record)).map Frame.turn).toList) ++ s.owed := mem
        simp only [Design.keeps, ite_true]
        rcases List.mem_append.mp mem with new | old
        · exact List.mem_append_left _ new
        · exact List.mem_append_right _ (good.owed turn old)
  · exact good

theorem files_keep (frames : List Frame) (s : St) :
    let t := frames.foldl file s
    t.items = s.items ∧ t.peer = s.peer ∧ t.queue = s.queue ∧ t.ran = s.ran ∧ t.mark = s.mark ∧
      t.told = s.told ∧ t.owed = s.owed ∧ t.owedItems = s.owedItems ∧ t.owes = s.owes ∧
      t.records = s.records ++ frames ∧ t.carried = s.carried := by
  induction frames generalizing s with
  | nil => simp
  | cons frame rest ih =>
    have := ih (file s frame)
    simp only [List.foldl_cons]
    simpa [file, List.append_assoc] using this

theorem good_back {s : St} (good : Good s) (turn : Nat) : Good (back .kept s turn) := by
  have kept := files_keep (s.peer.filter (·.turn == turn)) s
  obtain ⟨items, peer, queue, ran, mark, told, owed, owedItems, owes, records, carried⟩ := kept
  show Good ((s.peer.filter (·.turn == turn)).foldl file s)
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, queue ▸ good.once, ?_⟩
  · intro one mem
    rw [items] at mem
    unfold Decides
    rw [told, mark, owedItems, queue, items]
    exact good.decided one mem
  · intro one mem
    rw [records] at mem
    rw [items]
    rcases List.mem_append.mp mem with old | new
    · exact good.records one old
    · exact good.peer one (List.mem_filter.mp new).1
  · rw [carried, items]; exact good.carried
  · rw [peer, items]; exact good.peer
  · intro restored one mem
    rw [owes] at restored
    rw [items] at mem
    rw [carried]
    exact good.restored restored one mem
  · rw [items, queue, ran]; exact good.spent
  · rw [items]; exact good.unique
  · rw [items, queue, ran, mark]; exact good.taken
  · rw [owed, owedItems]; exact good.owed

theorem good_step {s : St} (good : Good s) (event : Event) (sound : ∀ turn, event ≠ .rot turn) :
    Good (step .kept s event) := by
  cases event with
  | write record => exact good_write good record
  | send turn =>
    refine ⟨good.decided, good.records, good.carried, ?_, good.restored, good.spent, good.unique,
      good.taken, good.once, good.owed⟩
    intro frame mem
    rcases List.mem_append.mp mem with old | new
    · exact good.peer frame old
    · exact good.records frame (List.mem_filter.mp new).1
  | run applies => exact good_run good applies
  | push applies => exact good_settle (good_run good applies)
  | land =>
    exact ⟨good.decided, good.records, good.carried, good.peer, good.restored, good.spent,
      good.unique, good.taken, good.once, good.owed⟩
  | tell turn =>
    simp only [step]
    split
    · refine ⟨?_, good.records, good.carried, good.peer, good.restored, good.spent, good.unique,
        good.taken, good.once, good.owed⟩
      intro one mem
      rcases good.decided one mem with h | h
      · exact Or.inl (List.mem_cons_of_mem _ h)
      · exact Or.inr h
    · exact good
  | empty =>
    refine ⟨good.decided, fun _ mem => (nomatch mem), fun _ mem => (nomatch mem), good.peer, ?_,
      good.spent, good.unique, good.taken, good.once, fun _ mem => (nomatch mem)⟩
    intro restored
    cases restored
  | restore =>
    have kept := files_keep s.items s
    obtain ⟨items, peer, queue, ran, mark, told, _, owedItems, _, records, _⟩ := kept
    show Good { s.items.foldl file s with
      carried := s.carried ++ s.items, owed := s.owedItems, owes := false }
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, queue ▸ good.once, ?_⟩
    · intro one mem
      have mem : one ∈ s.items := items ▸ mem
      show one.turn ∈ (s.items.foldl file s).told ∨ one.turn < (s.items.foldl file s).mark ∨
        one.turn ∈ (s.items.foldl file s).owedItems ∨
          (one.record ∈ (s.items.foldl file s).queue ∧ one ∈ (s.items.foldl file s).items)
      rw [told, mark, owedItems, queue, items]
      exact good.decided one mem
    · intro one mem
      have mem : one ∈ s.records ++ s.items := records ▸ mem
      show one ∈ (s.items.foldl file s).items
      rw [items]
      exact (List.mem_append.mp mem).elim (good.records one) id
    · intro one mem
      show one ∈ (s.items.foldl file s).items
      rw [items]
      exact (List.mem_append.mp mem).elim (good.carried one) id
    · show ∀ one ∈ (s.items.foldl file s).peer, one ∈ (s.items.foldl file s).items
      rw [peer, items]
      exact good.peer
    · intro _ one mem
      have mem : one ∈ s.items := items ▸ mem
      exact List.mem_append_right _ mem
    · show ∀ one ∈ (s.items.foldl file s).items, one.record ∈ (s.items.foldl file s).queue ∨
        ((s.items.foldl file s).ran.lookup one.record).isSome
      rw [items, queue, ran]
      exact good.spent
    · show ∀ one ∈ (s.items.foldl file s).items, ∀ two ∈ (s.items.foldl file s).items,
        one.record = two.record → one = two
      rw [items]
      exact good.unique
    · show ∀ one ∈ (s.items.foldl file s).items, one.record ∈ (s.items.foldl file s).queue →
        (s.items.foldl file s).ran.lookup one.record = some true →
          one.turn < (s.items.foldl file s).mark
      rw [items, queue, ran, mark]
      exact good.taken
    · show ∀ turn ∈ s.owedItems, turn ∈ (s.items.foldl file s).owedItems
      rw [owedItems]
      exact fun _ mem => mem
  | rot turn => exact absurd rfl (sound turn)
  | back turn => exact good_back good turn

/-- While no item rots: once everything is delivered, the member shows none of the author's
frames. -/
theorem kept_drains (events : List Event) (sound : ∀ turn, Event.rot turn ∉ events)
    (drained : quiet (reach .kept events) = true) :
    ∀ frame ∈ (reach .kept events).peer, stands (reach .kept events) frame = false := by
  have over : ∀ (rest : List Event), (∀ turn, Event.rot turn ∉ rest) → ∀ s, Good s →
      Good (rest.foldl (step .kept) s) := by
    intro rest
    induction rest with
    | nil => exact fun _ _ good => good
    | cons event rest ih =>
      intro sound s good
      refine ih (fun turn mem => sound turn (List.mem_cons_of_mem _ mem)) _
        (good_step good event fun turn same => sound turn ?_)
      simp [same]
  intro frame mem
  have good : Good (reach .kept events) := over events sound _ good_start
  simp only [quiet, Bool.and_eq_true, List.isEmpty_iff, Bool.not_eq_true', beq_iff_eq,
    List.all_eq_true] at drained
  obtain ⟨⟨⟨empty, _⟩, landed⟩, heard⟩ := drained
  unfold stands
  rcases good.decided frame (good.peer frame mem) with told | marked | owed | queued
  · simp [told]
  · rw [← landed] at marked
    have : ¬ (reach .kept events).known ≤ frame.turn := by omega
    simp [this]
  · have : frame.turn ∈ (reach .kept events).told := by simpa using heard _ owed
    simp [this]
  · have queued := queued.1
    rw [empty] at queued
    cases queued

end Embedded.RoomEmptied
