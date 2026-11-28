/-!
# A member's frames across its author's rotations, and a push answer's release

Executable models of three rules of `docs/spec/sync/peers.yaml`:

- **Stamp** (a frame's counter): a store writes records under its writer, and a rotation
  (`docs/spec/sync/reclaim.yaml, Rotate`) moves the unanswered suffix of them to a fresh writer,
  renumbered from 0, each keeping the frame it took. Numbering a frame by its record's counter
  alone (`old`) gives the fresh writer's push `k` frame `k + 1`, which a retired writer's frame
  already holds (`old_collides`), an equivocation at every member. Numbering it past every
  counter the store's earlier writers took (`frame`: `base + push + 1`, `base` growing at each
  rotation by the retired writer's push the fresh writer's push 0 took over, or by its next where
  none moved) holds no two records at one frame in any trace (`frames_unique`), and every record
  of the current writer, moved or written after, is at `base + push + 1` (`frames_follow`), so a
  moved record keeps the frame its successor's numbering gives it.
- **Chain** (a carried push's chain): a chain is read at the record's own frame. Reading it at
  `push + 1` (`old`) reads another record's chain once a rotation numbered the fresh writer past
  the frames (`old_misreads`); reading it at the frame the session keyed the record by reads its
  own in every trace (`chain_whole`).
- **Indexed, Released** (a push answer's members): a push answer lands the deployment's fold of a
  member's placed record. Where the push names only the writers the field's dictionary has not
  indexed (`old`), an indexed writer's record stays pending over the chunks that fold it, and the
  member shows it twice until the next status transition (`old_doubles`); naming every writer
  with a record pending unfolded (`named`), the answer releases it in the transition that lands
  its fold: no order shows it twice (`named_once`) and every order ends showing it once
  (`named_ends`).
-/

namespace Embedded.Session

/-! ## Frames -/

/-- A record: the writer it is pushed as (0 the store's first), its push under it, its frame. -/
structure Record where
  writer : Nat
  push : Nat
  frame : Nat
deriving DecidableEq, Repr

/-- The store: its writer, that writer's next push, the frames earlier writers took, and its
records. -/
structure Store where
  writer : Nat := 0
  next : Nat := 0
  base : Nat := 0
  records : List Record := []
deriving DecidableEq, Repr

inductive Rule
  | old
  | frame
deriving DecidableEq, Repr

inductive Event
  /-- A record queued under the current writer. -/
  | write
  /-- A rotation moving the last `m` records of the current writer, those still unanswered. -/
  | rotate (m : Nat)
deriving DecidableEq, Repr

def numbered (rule : Rule) (s : Store) (push : Nat) : Nat :=
  match rule with
  | .old => push + 1
  | .frame => s.base + push + 1

def step (rule : Rule) (s : Store) : Event → Store
  | .write =>
    { s with
      next := s.next + 1,
      records := s.records ++ [⟨s.writer, s.next, numbered rule s s.next⟩] }
  | .rotate m =>
    let moved := min m s.next
    let taken := s.next - moved
    let fresh := s.writer + 1
    { writer := fresh,
      next := moved,
      base := s.base + taken,
      records := s.records.map fun r =>
        if r.writer = s.writer && taken ≤ r.push then { r with writer := fresh, push := r.push - taken }
        else r }

def run (rule : Rule) (trace : List Event) : Store :=
  trace.foldl (step rule) {}

def frames (s : Store) : List Nat := s.records.map (·.frame)

def unique (s : Store) : Bool := (frames s).Nodup

/-- Every record of the current writer sits at `base + push + 1`. -/
def follows (s : Store) : Bool :=
  s.records.all fun r => r.writer != s.writer || r.frame == s.base + r.push + 1

/-- Every trace of three events over a write and rotations moving 0, 1 or 2 records, after two
writes and before two more. -/
def traces : List (List Event) :=
  let events := [Event.write, .rotate 0, .rotate 1, .rotate 2]
  events.flatMap fun a => events.flatMap fun b =>
    events.map fun c => [.write, .write, a, b, c, .write, .write]

set_option maxRecDepth 100000

theorem old_collides :
    frames (run .old [.write, .write, .rotate 0, .write]) = [1, 2, 1] := by decide

theorem old_moved_collides :
    frames (run .old [.write, .write, .rotate 1, .write]) = [1, 2, 2] := by decide

theorem frames_unique : traces.all (fun t => unique (run .frame t)) = true := by decide

theorem frames_follow : traces.all (fun t => follows (run .frame t)) = true := by decide

/-! ## Chain -/

/-- A record's chain: the frames its author wrote through its own, in order. -/
def chain (s : Store) (frame : Nat) : List Nat :=
  (frames s).filter (· ≤ frame)

/-- The chain a carrier reads for record `r`: at `push + 1`, or at the frame it was keyed by. -/
def read (rule : Rule) (s : Store) (r : Record) : List Nat :=
  match rule with
  | .old => chain s (r.push + 1)
  | .frame => chain s r.frame

/-- Whether every record's chain as read is its own. -/
def whole (rule : Rule) (s : Store) : Bool :=
  s.records.all fun r => read rule s r == chain s r.frame

theorem old_misreads :
    whole .old (run .frame [.write, .write, .rotate 0, .write]) = false := by decide

theorem chain_whole : traces.all (fun t => whole .frame (run .frame t)) = true := by decide

/-! ## A push answer's members -/

/-- Which writers a push names: those the dictionary has not indexed, or every one pending. -/
inductive Members
  | old
  | named
deriving DecidableEq, Repr

inductive Seen
  /-- The member places the frame: the record is pending under its writer. -/
  | place
  /-- The member's own push answer lands chunks carrying the fold of the placed record. -/
  | answer
  /-- A status transition of the record's writer, after the deployment folded it. -/
  | status
deriving DecidableEq, Repr

structure Member where
  pending : Bool := false
  placed : Bool := false
  landed : Bool := false
deriving DecidableEq, Repr

def view (m : Member) : Nat := (if m.landed then 1 else 0) + (if m.pending then 1 else 0)

/-- `indexed`: the dictionary had indexed the record's writer before the push. -/
def seen (rule : Members) (indexed : Bool) (m : Member) : Seen → Member
  | .place =>
    if m.placed then m
    else { m with placed := true, pending := !m.landed }
  | .answer =>
    let named := rule = .named || !indexed
    { m with landed := true, pending := m.pending && !named }
  | .status => { m with pending := m.pending && !m.landed }

def shown (rule : Members) (indexed : Bool) (trace : List Seen) : List Nat :=
  (trace.foldl (fun (acc : Member × List Nat) e =>
    let m := seen rule indexed acc.1 e
    (m, acc.2 ++ [view m])) ({}, [])).2

def last (rule : Members) (indexed : Bool) (trace : List Seen) : Nat :=
  view (trace.foldl (seen rule indexed) {})

def orders : List (List Seen) :=
  [[.place, .answer, .status], [.place, .status, .answer], [.answer, .place, .status],
   [.answer, .status, .place], [.status, .place, .answer], [.status, .answer, .place]]

theorem old_doubles : shown .old true [.place, .answer, .status] = [1, 2, 1] := by decide

theorem named_once :
    orders.all (fun t => [true, false].all fun i => !(shown .named i t).contains 2) = true := by
  decide

theorem named_ends :
    orders.all (fun t => [true, false].all fun i => last .named i t == 1) = true := by decide

end Embedded.Session
