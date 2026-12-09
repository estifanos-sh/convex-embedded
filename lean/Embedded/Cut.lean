/-!
# A power cut: a fresh writer at the open, no record moved

One executable model of a power cut over a device, the deployment and a member of its session:
the device's queue and one held field (its own pending rows and the rows it landed), the
deployment's log of runs, the frames the device sent, and the member's placed records
(`docs/spec/sync/reclaim.yaml`, Taken, Wait, Rotate, Resent, Peered; `docs/spec/sync/peers.yaml`,
Moved, Signed, Released; `docs/spec/storage/durability.md`, Commit; `docs/spec/fields/log.yaml`,
Born). A record is its writer, its counter
and its seed, drawn fresh at its mint. A fence keeps the device's state and a cut takes the device
back to it, while what it sent, pushes the deployment ran and frames a member holds, stays sent.

Four designs are weighed over the same histories; the product is `sealed` over `fresh`
(`docs/spec/sync/reclaim.yaml`, Fresh, Sealed; `docs/spec/storage/durability.md`, Marker), and
`taken` stays only for a copy of a store (`docs/spec/sync/reclaim.yaml`, Copies;
`lean/Embedded/Remint.lean`):

- `taken`, the design the product retired: a record whose counter the deployment holds under another seed
  is answered `taken`, the store rotates and moves its queue to a fresh writer, fenced, and the
  held state takes the fresh writer over, waiting while it holds an answered row of the retired
  writer it has not landed. A landing in that wait reads the retired writer's rows as the
  device's own, and the copy's row lands over the moved record (`taken_clobbers`).
- `named`: the same, the takeover never waiting, so the moved record is re-keyed before any row
  of the retired writer lands (`named_clean`). It keeps the `taken` answer, the move, the
  rotation's fence and a second record framed at a counter the member holds (`taken_equivocates`).
- `fresh`: the first send after an open or an edge follows a fence that keeps a marker; a store
  that opens with the marker set takes a fresh writer for every record it writes from then on,
  before anything is written, landed or sent. The retired writer's queued records keep their
  writer, counter and seed and go first as they stand: the deployment ran each or runs it now.
  No record is minted at a counter that may hold another, so no `taken` is answered
  (`fresh_untaken`), a row at a dot the device holds a record at is that record (`fresh_clean`),
  nothing runs twice or is lost (`fresh_once`, `fresh_drains`), and no frame meets another at its
  counter (`fresh_unequivocal`). A frame the cut took back before its push went is still never
  decided on the member (`fresh_stuck`).
- `sealed`: `fresh`, and the fresh writer's first call names the writers its store retired, once
  none of their records is queued; the deployment admits nothing more of them, and a member
  releases a placed record of a sealed writer the log holds no row of, on the deployment's answer
  alone (`sealed_ends`, `sealed_final`).
- `unkept`: `fresh`, but an answer from a receipt names nothing a first answer named. A record
  that inserts the row with its field bare (`docs/spec/fields/log.yaml`, Born) runs as the
  field's adoption: its row stands at the index the judge gave the pusher, not at its own dot,
  and its answer names that index, under which the device holds the record's items. A cut
  that takes the answer back keeps the record queued under the fence the marker followed, so it
  goes again; answered from its receipt with no index, the device holds the record at its own
  dot beside the adoption's row, shown twice (`unkept_twice`). Every other design answers a
  resent record as its first push was answered (`sync/reclaim.yaml`, Resent): the device names
  the index again and the adoption's row is its record, once and in its place (`born_kept`,
  `born_drains`).

`costs` counts each design over the owner's scenario: `fresh` pays one fence in each stretch that
sends, where `taken` pays one a rotation, and the `taken` answer's call is gone; `sealed` names
the retired writer in a push it makes anyway, or in one call where the store has none to make.
-/

namespace Embedded.Cut

inductive Design
  | taken
  | named
  | fresh
  | sealed
  | unkept
deriving DecidableEq, Repr

def Design.opens : Design → Bool
  | .fresh | .sealed | .unkept => true
  | _ => false

/-- Whether an answer from a receipt names the index the record's first answer named. -/
def Design.keeps : Design → Bool
  | .unkept => false
  | _ => true

/-- The index the judge gives the pusher of a record that inserts the row with its field bare:
the adoption's, which no device writer reaches in these histories. -/
def adoption : Nat := 100

structure Rec where
  writer : Nat
  counter : Nat
  seed : Nat
deriving DecidableEq, Repr

def Rec.dot (r : Rec) (w c : Nat) : Bool := r.writer == w && r.counter == c

structure Device where
  writer : Nat := 0
  next : Nat := 0
  queue : List Rec := []
  /-- The marker: a send went since the last edge. -/
  armed : Bool := false
  /-- The writers the store retired and has not yet named to the deployment. -/
  retired : List Nat := []
  /-- The held field: own rows not yet landed, and the rows landed. -/
  pending : List Rec := []
  field : List Rec := []
  /-- `taken`: the retired writer the held state still stands on. -/
  waiting : Option Nat := none
deriving DecidableEq, Repr

structure Member where
  heard : Nat := 0
  placed : List Rec := []
  field : List Rec := []
deriving DecidableEq, Repr

structure System where
  /-- Every run, in order, as its writer pushed it: what a status shows admitted. -/
  ran : List Rec := []
  /-- The field's rows, in order: each run's, the born record's at the adoption's index. -/
  log : List Rec := []
  /-- The seed of the record that inserts the row with its field bare. -/
  born : Option Nat := none
  /-- The writers the deployment admits nothing more of. -/
  sealed : List Nat := []
  device : Device := {}
  fenced : Device := {}
  /-- Every frame sent. -/
  air : List Rec := []
  member : Member := {}
  seeds : Nat := 0
  writers : Nat := 1
  /-- A row landed as the device's own over a pending record of another seed. -/
  clobbered : Bool := false
  /-- A record ran under a sealed writer. -/
  late : Bool := false
  takens : Nat := 0
  /-- Fences a design adds: the marker's, or the rotation's. -/
  fences : Nat := 0
  calls : Nat := 0
deriving DecidableEq, Repr

def System.admitted (s : System) (w : Nat) : Nat := (s.ran.filter (·.writer == w)).length

/-- The row a run writes: the born record's stands at the adoption's index, the items its row
names kept there (`docs/spec/fields/merge.yaml`, Born). -/
def System.row (s : System) (r : Rec) : Rec :=
  if s.born == some r.seed then ⟨adoption, 0, r.seed⟩ else r

/-- The answer to `r`: the born record's names the adoption's index, and the device holds the
record's items under it. `first` is a push the deployment ran; otherwise the answer is the
receipt's. -/
def System.answer (s : System) (design : Design) (first : Bool) (r : Rec) (d : Device) : Device :=
  if s.born == some r.seed && (first || design.keeps) then
    { d with pending := d.pending.map fun p => if p.seed == r.seed then s.row r else p }
  else d

inductive Event
  | insert
  | write
  | push
  | land
  | fence
  | edge
  | cut
  | hear
  | read
deriving DecidableEq, Repr

/-- The marker's fence, before the first send since an open or an edge. -/
def arm (design : Design) (s : System) : System :=
  if design.opens && !s.device.armed then
    let d := { s.device with armed := true }
    { s with device := d, fenced := d, fences := s.fences + 1 }
  else s

/-- The rotation a `taken` answer makes: the queue moved to a fresh writer from counter 0. -/
def rotate (design : Design) (s : System) : System :=
  let d := s.device
  let fresh := s.writers
  let moved : List Rec := d.queue.mapIdx fun i q => ⟨fresh, i, q.seed⟩
  let rekey (p : Rec) : Rec := (moved.find? (·.seed == p.seed)).getD p
  let answered :=
    d.pending.any fun p => p.writer == d.writer && !d.queue.any (·.seed == p.seed)
  let waits := design == .taken && answered
  let d' : Device :=
    { d with writer := fresh, next := moved.length, queue := moved,
             pending := if waits then d.pending else d.pending.map rekey,
             waiting := if waits then some d.writer else none }
  { s with device := d', fenced := d', writers := fresh + 1, takens := s.takens + 1,
           fences := s.fences + 1 }

def push (design : Design) (s : System) : System :=
  let s := arm design s
  let d := s.device
  if d.waiting.isSome then s
  else
    let stated := d.retired.filter fun w => !d.queue.any (·.writer == w)
    let names := design == .sealed && !stated.isEmpty
    let s :=
      if names then
        { s with sealed := s.sealed ++ stated,
                 device := { d with retired := d.retired.filter (!stated.contains ·) } }
      else s
    let d := s.device
    match d.queue with
    | [] => if names then { s with calls := s.calls + 1 } else s
    | r :: rest =>
      let s := { s with calls := s.calls + 1 }
      if r.counter = s.admitted r.writer then
        { s with ran := s.ran ++ [r], log := s.log ++ [s.row r],
                 device := s.answer design true r { d with queue := rest },
                 late := s.late || s.sealed.contains r.writer }
      else match s.ran.find? (·.dot r.writer r.counter) with
        | none => s
        | some other =>
          if other.seed = r.seed then
            { s with device := s.answer design false r { d with queue := rest } }
          else if design.opens then { s with takens := s.takens + 1 }
          else rotate design s

/-- A chunk answer at the log's head. Under `taken` and `named` it waits while it is admitted
past the device's answers and the field holds a record unanswered (`sync/reclaim.Wait`), and
lands as the device's own once the store rotated. Under the designs that open a fresh writer it
waits while the store queues a record the deployment admitted, until that record's answer, from
its receipt, names where its row stands (`sync/reclaim.Resent`). Each row at a dot the field
holds a pending record at settles that record. -/
def land (design : Design) (s : System) : System :=
  let d := s.device
  let waits :=
    if design.opens then d.queue.any fun r => s.ran.any (·.dot r.writer r.counter)
    else
      d.waiting.isNone &&
        match d.queue with
        | [] => false
        | r :: _ => r.counter < s.admitted d.writer
  if waits then s
  else
    let rows := s.log.filter fun r => !d.field.contains r
    let (pending, clobbered) :=
      rows.foldl
        (fun (acc : List Rec × Bool) row =>
          match acc.1.find? (·.dot row.writer row.counter) with
          | some p => (acc.1.erase p, acc.2 || p.seed != row.seed)
          | none => acc)
        (d.pending, s.clobbered)
    let rekey (p : Rec) : Rec := (d.queue.find? (·.seed == p.seed)).getD p
    let pending := if d.waiting.isSome then pending.map rekey else pending
    { s with device := { d with pending := pending, field := s.log, waiting := none },
             clobbered := clobbered }

def write (design : Design) (s : System) : System :=
  let s := arm design s
  let d := s.device
  let r : Rec := ⟨d.writer, d.next, s.seeds⟩
  { s with device := { d with next := d.next + 1, queue := d.queue ++ [r],
                              pending := d.pending ++ [r] },
           air := s.air ++ [r], seeds := s.seeds + 1 }

def step (design : Design) (s : System) : Event → System
  | .insert => write design (if s.seeds = 0 then { s with born := some 0 } else s)
  | .write => write design s
  | .push => push design s
  | .land => land design s
  | .fence => { s with fenced := s.device }
  | .edge =>
    let d := { s.device with armed := false }
    { s with device := d, fenced := d }
  | .cut =>
    let d := s.fenced
    if design.opens && d.armed then
      { s with device := { d with writer := s.writers, next := 0, armed := false,
                                  retired := d.retired ++ [d.writer] },
               writers := s.writers + 1 }
    else { s with device := d }
  | .hear =>
    let m := s.member
    let frames := (s.air.drop m.heard).filter fun f => !m.field.contains f
    { s with member := { m with heard := s.air.length, placed := m.placed ++ frames } }
  | .read =>
    let m := s.member
    let void (p : Rec) : Bool := design == .sealed && s.sealed.contains p.writer
    { s with member := { m with field := s.log,
                                placed := m.placed.filter fun p =>
                                  !s.ran.any (·.dot p.writer p.counter) && !void p } }

def run (design : Design) (es : List Event) : System := es.foldl (step design) {}

/-! ## What a history must hold -/

def seeds (rs : List Rec) : List Nat := rs.map (·.seed)

/-- Nothing ran twice, and the device shows no record twice. -/
def once (s : System) : Bool :=
  (seeds s.ran).Nodup && (seeds s.log).Nodup &&
    (seeds (s.device.field ++ s.device.pending)).Nodup

/-- Two frames of two seeds at one writer and counter. -/
def equivocal (s : System) : Bool :=
  s.air.any fun f => s.air.any fun g => f.dot g.writer g.counter && f.seed != g.seed

/-- Every queued record goes, every answer lands, and the member hears and reads. -/
def drain : List Event := [.push, .push, .push, .push, .push, .push, .land, .hear, .read]

/-- After a drain: nothing queued, every record the device held ran, the device's field is the
log with nothing pending, and no wait stands. -/
def drained (design : Design) (es : List Event) : Bool :=
  let before := run design es
  let s := run design (es ++ drain)
  s.device.queue.isEmpty && s.device.pending.isEmpty && s.device.waiting.isNone &&
    s.device.field == s.log && s.member.field == s.log &&
    (seeds before.device.queue).all (seeds s.log).contains && once s

/-- After a drain the member holds no placed record. -/
def released (design : Design) (es : List Event) : Bool :=
  (run design (es ++ drain)).member.placed.isEmpty

/-- Every history of up to `n` of `events`. -/
def histories (events : List Event) : Nat → List (List Event)
  | 0 => [[]]
  | n + 1 => [] :: ((histories events n).flatMap fun es => events.map (· :: es))

def device : List Event := [.write, .push, .land, .fence, .cut]
def session : List Event := [.write, .push, .cut, .hear, .read]

/-- The histories of `n` device events whose first record inserts the row with its field bare. -/
def born (n : Nat) : List (List Event) := (histories device n).map (.insert :: ·)

/-- The histories of `n` of `events` that break `holds`, among how many. -/
def sweep (events : List Event) (n : Nat) (holds : List Event → Bool) : Nat × Nat :=
  let all := histories events n
  ((all.filter (!holds ·)).length, all.length)

/-! ## The owner's scenario

`W` (seed 0) is written and pushed and the deployment runs it; a cut takes it back; `W′`
(seed 1) is written. -/

def lost : List Event := [.write, .push, .cut, .write]

/-- An answered record `A` not yet landed, then the scenario: the oracle's class 136. -/
def ghost : List Event := [.write, .push, .fence, .write, .push, .cut, .write, .push, .land]

/-- The cut takes back a frame whose push never went. -/
def framed : List Event := [.write, .hear, .cut]

/-- The record that inserts the row is fenced and pushed, its field born bare; a cut takes the
answer back, and the record goes again: the oracle's born + cut classes. -/
def bornCut : List Event := [.insert, .fence, .push, .cut, .push, .land]

/-! ## Laws -/

/-- As the product stands: the landing in the takeover's wait lands the copy's row (seed 1)
over the moved record (seed 2). -/
theorem taken_clobbers : (run .taken ghost).clobbered = true := by decide

theorem named_ghost : (run .named ghost).clobbered = false := by decide

theorem fresh_ghost :
    (run .fresh ghost).clobbered = false ∧ (run .fresh ghost).takens = 0 ∧
      seeds (run .fresh (ghost ++ drain)).log = [0, 1, 2] := by
  decide

/-- Both records of the scenario run once, `W` first, under every design. -/
theorem lost_runs :
    seeds (run .taken (lost ++ drain)).log = [0, 1] ∧
      seeds (run .fresh (lost ++ drain)).log = [0, 1] ∧
      (run .fresh (lost ++ drain)).log = [⟨0, 0, 0⟩, ⟨1, 0, 1⟩] := by
  decide

/-- The scenario's cost, as (added fences, calls, `taken` answers), after one push past the
cut and after the drain's six. -/
def cost (design : Design) (pushes : List Event) : Nat × Nat × Nat :=
  let s := run design (lost ++ pushes)
  (s.fences, s.calls, s.takens)

/-- `taken` pays the rotation's fence and a third call, its second answered `taken`; `fresh` pays
the marker's fence in each of the two stretches and no third call. `sealed` names the retired
writer in the push it makes anyway, and in one call of its own where it has nothing to push. -/
theorem costs :
    cost .taken [.push] = (1, 2, 1) ∧ (run .taken (lost ++ [.push])).device.queue ≠ [] ∧
      cost .taken drain = (1, 3, 1) ∧
      cost .fresh [.push] = (2, 2, 0) ∧ (run .fresh (lost ++ [.push])).device.queue = [] ∧
      cost .fresh drain = (2, 2, 0) ∧ cost .sealed drain = (2, 2, 0) ∧
      (run .sealed (framed ++ drain)).calls = 1 := by
  decide

/-- A stretch with no cut pays the marker's one fence however many records it sends. -/
theorem stretch :
    (run .fresh [.write, .push, .write, .push, .write, .push, .edge]).fences = 1 ∧
      (run .taken [.write, .push, .write, .push, .write, .push, .edge]).fences = 0 := by
  decide

set_option maxRecDepth 100000 in
/-- A fresh writer at the open: no `taken` is answered and no row lands over another record. -/
theorem fresh_untaken :
    ∀ es ∈ histories device 5, (run .fresh es).takens = 0 ∧ (run .fresh es).clobbered = false := by
  decide +kernel

set_option maxRecDepth 100000 in
theorem fresh_once : ∀ es ∈ histories device 5, once (run .fresh es) = true := by
  decide +kernel

set_option maxRecDepth 100000 in
/-- No record is lost, the device ends on the log, and no wait is left. -/
theorem fresh_drains : ∀ es ∈ histories device 4, drained .fresh es = true := by
  decide +kernel

set_option maxRecDepth 100000 in
theorem named_clean :
    ∀ es ∈ histories device 5, (run .named es).clobbered = false ∧ once (run .named es) = true := by
  decide +kernel

set_option maxRecDepth 100000 in
theorem named_drains : ∀ es ∈ histories device 4, drained .named es = true := by
  decide +kernel

/-- The record that takes a counter after the cut is framed at a counter the member holds
another at (`sync/peers.Signed`), under either design that mints it there. -/
theorem taken_equivocates :
    equivocal (run .taken lost) = true ∧ equivocal (run .named lost) = true := by
  decide

set_option maxRecDepth 100000 in
theorem fresh_unequivocal : ∀ es ∈ histories session 5, equivocal (run .fresh es) = false := by
  decide +kernel

/-- Answered from its receipt with no index, the resent born record stands at its own dot
beside the adoption's row: shown twice, and never settled. -/
theorem unkept_twice :
    once (run .unkept bornCut) = false ∧ (run .unkept bornCut).device.pending ≠ [] ∧
      once (run .fresh bornCut) = true ∧ (run .fresh bornCut).device.pending = [] := by
  decide

set_option maxRecDepth 100000 in
/-- The answer to a resent record is the record's own: no `taken`, no row over another record,
nothing run or shown twice, the born record adopted once. -/
theorem born_kept :
    ∀ es ∈ born 5, (run .fresh es).takens = 0 ∧ (run .fresh es).clobbered = false ∧
      once (run .fresh es) = true := by
  decide +kernel

set_option maxRecDepth 100000 in
/-- A born history drains: nothing lost, the device ends on the log with nothing pending. -/
theorem born_drains : ∀ es ∈ born 4, drained .fresh es = true ∧ drained .sealed es = true := by
  decide +kernel

/-- With no word of where the retired writer ends, the frame the cut took back stays placed. -/
theorem fresh_stuck : released .fresh framed = false := by decide

set_option maxRecDepth 100000 in
/-- Sealed: every member ends on the log holding nothing placed, and nothing ran under a writer
after it was sealed, so a release is final. -/
theorem sealed_ends :
    ∀ es ∈ histories session 4, released .sealed es = true ∧ drained .sealed es = true := by
  decide +kernel

set_option maxRecDepth 100000 in
theorem sealed_final : ∀ es ∈ histories session 5, (run .sealed es).late = false := by
  decide +kernel

/-! ## Peers: a placed record is its writer and counter

One author device, its frames and one member (`docs/spec/sync/peers.yaml`, Stamp, Placed,
Signed, Released, Indexed; `docs/spec/sync/reclaim.yaml`, Peered). The author writes under the
`sealed` design: a marker the first send arms, a fresh writer at an open after a cut, its retired
writers named sealed by the next call. Every record is framed as it is written, the frame stamped
one past the author's Lamport clock, which a cut takes back with the store. A frame states its
writer and counter and its number in the store's frame numbering, the frames the store's earlier
writers took and then its counter; a fresh writer's first frame states the writer it succeeds.

Two ways a member keys an author's frames are weighed:

- `place`, as the product stood: by author and frame number, every writer of an author held under
  the author's one session place. A cut that took back a framed record numbers the fresh writer's
  first frame as the lost one, an equivocation (`place_equivocates`), and once the author has a
  fresh writer the place holds two writers' items unindexed, the oracle's class 257 ("one writer's
  places under two ties", `place_two_ties`), with no cut needed: a crash with the marker set does
  it.
- `writer`: by author, writer and counter, each writer of an author its own held index. No two
  frames meet at one key (`writer_unequivocal`), each index holds one writer by construction, and
  a member ends on the log with nothing placed and no writer held unindexed (`peers_end`): a writer
  leaves the member's held indexes once a read shows a row of it (the dictionary names it) or shows
  it sealed, and a placed record once a read shows a row at its counter or its writer sealed.

A frame's rank breaks a stamp tie by the writer before the counter: a cut takes the clock
back, so the lost frame and the fresh writer's first carry one stamp (`stamps_tie`), while under
one writer stamps follow counters, and no two frames share a rank (`ranks_distinct`,
`ranks_follow`). Writers are drawn in order here; the distinctness needs only a key one writer
has alone, which the product takes as the writer's tie, the same on every member. Every frame a fresh writer sends first names the writer it succeeds
(`succession_stated`).
-/

namespace Peers

inductive Keying
  | place
  | writer
deriving DecidableEq, Repr

structure Frame where
  record : Rec
  stamp : Nat
  number : Nat
  succeeds : Option Nat
deriving DecidableEq, Repr

/-- The key a member holds a frame at. -/
def Frame.key (k : Keying) (f : Frame) : Nat × Nat :=
  match k with
  | .place => (0, f.number)
  | .writer => (f.record.writer, f.record.counter)

/-- What one author's store keeps: a cut takes it back to its last fence. -/
structure Author where
  writer : Nat := 0
  next : Nat := 0
  /-- The frames the store's earlier writers took. -/
  base : Nat := 0
  clock : Nat := 0
  armed : Bool := false
  queue : List Rec := []
  retired : List Nat := []
  /-- The writer the current one succeeds, until its first frame states it. -/
  succeeds : Option Nat := none
deriving DecidableEq, Repr

structure Member where
  heard : Nat := 0
  placed : List Frame := []
  /-- The writers whose items the member holds under a held index of their own. -/
  held : List Nat := []
  /-- Two frames of two seeds met at one key. -/
  equivocated : Bool := false
  /-- Two writers' items stood under one held index. -/
  tied : Bool := false
deriving DecidableEq, Repr

structure S where
  author : Author := {}
  fenced : Author := {}
  ran : List Rec := []
  sealed : List Nat := []
  air : List Frame := []
  member : Member := {}
  seeds : Nat := 0
  writers : Nat := 1
deriving DecidableEq, Repr

def S.admitted (s : S) (w : Nat) : Nat := (s.ran.filter (·.writer == w)).length

def arm (s : S) : S :=
  if !s.author.armed then
    let a := { s.author with armed := true }
    { s with author := a, fenced := a }
  else s

/-- A write, framed at once: stamped one past the clock, numbered past the earlier writers'. -/
def write (s : S) : S :=
  let s := arm s
  let a := s.author
  let r : Rec := ⟨a.writer, a.next, s.seeds⟩
  let f : Frame := ⟨r, a.clock + 1, a.base + a.next + 1, a.succeeds⟩
  { s with author := { a with next := a.next + 1, clock := a.clock + 1, queue := a.queue ++ [r],
                              succeeds := none },
           air := s.air ++ [f], seeds := s.seeds + 1 }

/-- A call: it names each retired writer none of whose records is queued, then carries the
queue's front, which the deployment runs at its counter or answers from its receipt. -/
def push (s : S) : S :=
  let s := arm s
  let a := s.author
  let stated := a.retired.filter fun w => !a.queue.any (·.writer == w)
  let s := { s with sealed := s.sealed ++ stated,
                    author := { a with retired := a.retired.filter (!stated.contains ·) } }
  let a := s.author
  match a.queue with
  | [] => s
  | r :: rest =>
    if r.counter = s.admitted r.writer then
      { s with ran := s.ran ++ [r], author := { a with queue := rest } }
    else if s.ran.any (fun q => q.dot r.writer r.counter && q.seed == r.seed) then
      { s with author := { a with queue := rest } }
    else s

def cut (s : S) : S :=
  let a := s.fenced
  if a.armed then
    { s with author := { a with writer := s.writers, next := 0, base := a.base + a.next,
                                armed := false, retired := a.retired ++ [a.writer],
                                succeeds := some a.writer },
             writers := s.writers + 1 }
  else { s with author := a }

/-- The member hears every frame sent since, in order: one at a key it holds of the same record
places nothing, one of another record there is an equivocation, and a writer it holds no items of
takes a held index; under `place` every writer of the author shares the author's one. -/
def hear (k : Keying) (s : S) : S :=
  let m := (s.air.drop s.member.heard).foldl
    (fun (m : Member) f =>
      match m.placed.find? (·.key k == f.key k) with
      | some g => { m with equivocated := m.equivocated || g.record.seed != f.record.seed }
      | none =>
        let tied := k == .place && m.held.any (· != f.record.writer)
        { m with placed := m.placed ++ [f], tied := m.tied || tied,
                 held := if m.held.contains f.record.writer then m.held else m.held ++ [f.record.writer] })
    { s.member with heard := s.air.length }
  { s with member := m }

/-- A status read: a writer the dictionary named (a row of it ran) or the deployment sealed leaves
the held indexes, and a placed record leaves pending once a row stands at its counter or its
writer is sealed. -/
def settled (s : S) (m : Member) : Member :=
  let decided (w c : Nat) : Bool := s.ran.any (·.dot w c) || s.sealed.contains w
  { m with
      placed := m.placed.filter fun f => !decided f.record.writer f.record.counter,
      held := m.held.filter fun w => !(s.ran.any (·.writer == w)) && !s.sealed.contains w }

def read (s : S) : S := { s with member := settled s s.member }

def step (k : Keying) (s : S) : Event → S
  | .insert | .write => write s
  | .push => push s
  | .land => s
  | .fence => { s with fenced := s.author }
  | .edge =>
    let a := { s.author with armed := false }
    { s with author := a, fenced := a }
  | .cut => cut s
  | .hear => hear k s
  | .read => read s

def run (k : Keying) (es : List Event) : S := es.foldl (step k) {}

def equivocal (k : Keying) (s : S) : Bool :=
  s.air.any fun f => s.air.any fun g => f.key k == g.key k && f.record.seed != g.record.seed

/-- A frame's rank: its stamp, then its writer's order (writers are drawn in order), then its
counter. -/
def Frame.rank (f : Frame) : Nat × Nat × Nat := (f.stamp, f.record.writer, f.record.counter)

def ranksDistinct (s : S) : Bool :=
  s.air.all fun f => s.air.all fun g => f.record.seed == g.record.seed || f.rank != g.rank

/-- Under one writer, a later counter carries a later stamp. -/
def ranksFollow (s : S) : Bool :=
  s.air.all fun f => s.air.all fun g =>
    !(f.record.writer == g.record.writer && f.record.counter < g.record.counter) || f.stamp < g.stamp

def stated (s : S) : Bool :=
  s.air.all fun f => f.record.writer == 0 || f.record.counter != 0 || f.succeeds.isSome

def drain : List Event := [.push, .push, .push, .push, .push, .push, .hear, .read]

def ended (k : Keying) (es : List Event) : Bool :=
  let s := run k (es ++ drain)
  s.author.queue.isEmpty && s.member.placed.isEmpty && s.member.held.isEmpty &&
    !s.member.equivocated && !s.member.tied

def session : List Event := [.write, .push, .fence, .cut, .hear, .read]

/-- A framed record the cut took back and the fresh writer's first: one frame number, two seeds. -/
def lost : List Event := [.write, .cut, .write]

/-- The oracle's 257: a record framed and heard, the process killed with the marker set (a fence
of everything, then the cut), the fresh writer's record framed and heard. -/
def crashed : List Event := [.write, .hear, .fence, .cut, .write, .hear]

theorem place_equivocates :
    equivocal .place (run .place lost) = true ∧ equivocal .writer (run .writer lost) = false ∧
      (run .place (lost ++ [.hear])).member.equivocated = true := by
  decide

theorem place_two_ties :
    (run .place crashed).member.tied = true ∧ (run .writer crashed).member.tied = false ∧
      (run .writer crashed).member.held = [0, 1] := by
  decide

theorem stamps_tie :
    ((run .writer lost).air.map (·.stamp)) = [1, 1] ∧ ranksDistinct (run .writer lost) = true := by
  decide

set_option maxRecDepth 100000 in
theorem writer_unequivocal :
    ∀ es ∈ histories session 5, equivocal .writer (run .writer es) = false ∧
      (run .writer es).member.equivocated = false ∧ (run .writer es).member.tied = false := by
  decide +kernel

set_option maxRecDepth 100000 in
theorem ranks_distinct :
    ∀ es ∈ histories session 5, ranksDistinct (run .writer es) = true ∧
      ranksFollow (run .writer es) = true ∧ stated (run .writer es) = true := by
  decide +kernel

set_option maxRecDepth 100000 in
/-- Every member ends on the log: nothing queued, nothing placed, no writer held unindexed, no
equivocation and no index under two writers. -/
theorem peers_end : ∀ es ∈ histories session 4, ended .writer es = true := by
  decide +kernel

/-- A member's vector entry for the author: the last frame it placed, by writer (writers are
drawn in order, as draws are) and then counter. -/
def last (m : Member) : Option (Nat × Nat) :=
  m.placed.foldl (fun held f =>
    match held with
    | none => some (f.record.writer, f.record.counter)
    | some (w, c) =>
      if f.record.writer > w || (f.record.writer == w && f.record.counter > c) then
        some (f.record.writer, f.record.counter)
      else held) none

def Frame.past (f : Frame) : Option (Nat × Nat) → Bool
  | none => true
  | some (w, c) => f.record.writer > w || (f.record.writer == w && f.record.counter > c)

/-- `near` takes the author's frames `far` holds past its vector (sync/peers.yaml, Link). -/
def take (near far : Member) : Member :=
  { near with placed := near.placed ++ far.placed.filter (·.past (last near)) }

/-- A frame one member heard and a cut took back from its author, then the fresh writer's first
frame, which a second member heard alone before taking from the first. -/
def split : List Event := [.write, .hear, .cut, .write, .hear]

/-- The second member's vector is past the lost frame, so no take carries it: the two hold
different frames until the deployment decides the lost one, by the seal of its writer, and then
hold the same, nothing (sync/peers.yaml, Link; sync/reclaim.yaml, Peered). -/
theorem lost_decided_by_seal :
    let s := run .writer split
    let near := take { placed := s.air.drop 1 } s.member
    let e := run .writer (split ++ drain)
    near.placed ≠ s.member.placed ∧ (settled e near).placed = [] ∧ e.member.placed = [] := by
  decide +kernel

end Peers

namespace Spent

/-! ## A spent writer's index

A retired writer leaves a held field once the field holds none of its records
(`docs/spec/sync/reclaim.yaml`, Owners), and another member's frame can still name its items by
this member's place and its tie (`docs/spec/sync/peers.yaml`, Indexed). A member holds a writer
under that name only from a frame of this field that named it so, and a frame names so the
writers the field holds when it is built: the current one and each retired one. So the field
keeps the index of a writer that left only where a frame of it went out while it held that
writer (`framed_found`); keeping none misses a name (`none_misses`), and a field no frame went
out of keeps nothing however many writers it retires (`unframed_none`). -/

/-- Which writers that left the field keep their index. -/
inductive Keep
  /-- Every one the dictionary named, as the product stood. -/
  | all
  /-- Each one a frame of the field went out under or beside. -/
  | framed
  | none
  deriving DecidableEq, Repr

structure Field where
  current : Nat := 0
  next : Nat := 1
  retired : List Nat := []
  /-- The writers the field held when a frame of it was built. -/
  framed : List Nat := []
  /-- The writers that left, each keeping its index. -/
  spent : List Nat := []
  /-- The writers a member names by this member's place and their tie. -/
  named : List Nat := []
  deriving DecidableEq, Repr

inductive Ev
  /-- A frame of the field is built and goes out. -/
  | frame
  /-- An open with the marker set: the current writer retires and a fresh one writes. -/
  | fresh
  /-- Every retired writer's records settle, and each leaves the field. -/
  | settle
  deriving DecidableEq, Repr

def Field.holds (f : Field) : List Nat := f.current :: f.retired

def step (keep : Keep) (f : Field) : Ev → Field
  | .frame => { f with framed := f.framed ++ f.holds, named := f.named ++ f.holds }
  | .fresh =>
    { f with current := f.next, next := f.next + 1, retired := f.retired ++ [f.current] }
  | .settle =>
    let kept := match keep with
      | .all => f.retired
      | .framed => f.retired.filter f.framed.contains
      | .none => []
    { f with retired := [], spent := f.spent ++ kept }

/-- Every name a member holds finds the writer's index here: a writer the field holds, or one
that left and kept it. -/
def Field.found (f : Field) : Bool :=
  f.named.all fun w => f.holds.contains w || f.spent.contains w

/-- Every state along `es` finds every name. -/
def found (keep : Keep) (es : List Ev) : Bool :=
  (es.foldl (fun (f, ok) e => let g := step keep f e; (g, ok && g.found)) (({} : Field), true)).2

def run (keep : Keep) (es : List Ev) : Field := es.foldl (step keep) {}

def evs : List (List Ev) :=
  let rec go : Nat → List (List Ev)
    | 0 => [[]]
    | n + 1 => [] :: ((go n).flatMap fun es => [Ev.frame, .fresh, .settle].map (· :: es))
  go 6

theorem framed_found : ∀ es ∈ evs, found .framed es = true := by decide +kernel

theorem all_found : ∀ es ∈ evs, found .all es = true := by decide +kernel

theorem none_misses : found .none [.frame, .fresh, .settle] = false := by decide

/-- No frame went out: nothing is kept, however many writers retired. -/
theorem unframed_none :
    ∀ es ∈ evs, !es.contains .frame → (run .framed es).spent = [] := by decide +kernel

/-- Keeping only framed writers keeps no more than keeping every one. -/
theorem framed_fewer :
    ∀ es ∈ evs, (run .framed es).spent.length ≤ (run .all es).spent.length := by decide +kernel

end Spent

end Embedded.Cut
