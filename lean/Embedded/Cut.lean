/-!
# A power cut: a fresh writer at the open, no record moved

One executable model of a power cut over a device, the deployment and a member of its session:
the device's queue and one held field (its own pending rows and the rows it landed), the
deployment's log of runs, the frames the device sent, and the member's placed records
(`docs/spec/sync/reclaim.yaml`, Taken, Wait, Rotate, Resent, Sealed; `docs/spec/sync/peers.yaml`,
Moved, Signed, Status, Markers, Retired; `docs/spec/storage/durability.md`, Commit;
`docs/spec/fields/log.yaml`,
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
Signed, Status, Markers, Retired, Indexed; `docs/spec/sync/reclaim.yaml`,
Sealed). The author writes under the
`sealed` design: a marker the first send arms, a fresh writer at an open after a cut, its retired
writers named sealed by the next call. Every record is framed as it is written, the frame stamped
one past the author's Lamport clock, which a cut takes back with the store. A frame states its
writer and counter and its number in the store's frame numbering, the frames the store's earlier
writers took and then its counter; a fresh writer's first frame states the writer it succeeds.

Two ways a member keys an author's frames are weighed:

- `place`, as the product stood: by author and frame number, every writer of an author held under
  the author's one session place. A cut that took back a framed record numbers the fresh writer's
  first frame as the lost one, an equivocation, and once the author has a fresh writer the place holds two writers' items unindexed, the oracle's class 257 ("one writer's
  places under two ties", `place_two_ties`), with no cut needed: a crash with the marker set does
  it.
- `writer`: by author, writer and counter, each writer of an author its own held index. No two
  frames meet at one key (`writer_unequivocal`), and each index holds one writer by construction:
  a writer leaves the member's held indexes once a read shows a row of it (the dictionary names
  it) or shows it sealed, and a placed record once a read shows a row at its counter or its writer
  sealed.
-/

namespace Peers

inductive Keyed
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
def Frame.key (k : Keyed) (f : Frame) : Nat × Nat :=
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
def hear (k : Keyed) (s : S) : S :=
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

def step (k : Keyed) (s : S) : Event → S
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

def run (k : Keyed) (es : List Event) : S := es.foldl (step k) {}

def equivocal (k : Keyed) (s : S) : Bool :=
  s.air.any fun f => s.air.any fun g => f.key k == g.key k && f.record.seed != g.record.seed

def session : List Event := [.write, .push, .fence, .cut, .hear, .read]

/-- The oracle's 257: a record framed and heard, the process killed with the marker set (a fence
of everything, then the cut), the fresh writer's record framed and heard. -/
def crashed : List Event := [.write, .hear, .fence, .cut, .write, .hear]

theorem place_two_ties :
    (run .place crashed).member.tied = true ∧ (run .writer crashed).member.tied = false ∧
      (run .writer crashed).member.held = [0, 1] := by
  decide

set_option maxRecDepth 100000 in
theorem writer_unequivocal :
    ∀ es ∈ histories session 5, equivocal .writer (run .writer es) = false ∧
      (run .writer es).member.equivocated = false ∧ (run .writer es).member.tied = false := by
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
hold the same, nothing (sync/peers.yaml, Link; sync/reclaim.yaml, Sealed). -/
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

/-! ## Sent: nothing goes to the deployment before a finished sync holds it

A call's run can be lost with its commit while something outside that commit still holds the call: a
waiting call the outbox laid before it ran (`docs/spec/storage/outbox.md`, Parked), or a page's
stage, which hands it to its next worker (`docs/spec/runtime/tabs.yaml`, Stranded). It then runs
again, as another record. The log here is the store's commits that run a call or lay one to be
forwarded, in order; a sync holds a prefix of it, and a cut keeps at least that prefix. A failed
sync ends the instance and its reopen reads what the disk kept, so it is a cut
(`docs/spec/storage/end.md`, Sync). A sync that never finishes is one not taken.

`now` sends a record whatever holds it, as the product stood: only a stretch's first send followed a
fence. `held` is the rule (`docs/spec/storage/durability.md`, Marker): a record goes once a finished
sync holds its commit. One record is in flight to the deployment at a time; any may be handed to a
linked device, which carries it there (`docs/spec/sync/peers.yaml`, Carried), and any copy of one
sent, by either way, may arrive late.
-/

namespace Sent

inductive Rule
  | now
  | held
deriving DecidableEq, Repr

/-- A run of `call`, minted in the store's life `life`. -/
structure Dot where
  call : Nat
  life : Nat
deriving DecidableEq, Repr

structure World where
  log : List Dot := []
  /-- How many of the log the last finished sync holds, and how many answers. -/
  synced : Nat := 0
  named : Nat := 0
  /-- What the sync under way holds once it finishes: the log's length and the answers. -/
  out : Option (Nat × Nat) := none
  /-- How many of the log were answered: the next to go stands at this place. -/
  answered : Nat := 0
  flight : Bool := false
  sent : List Dot := []
  /-- What the deployment ran. -/
  ran : List Dot := []
  life : Nat := 0
  syncs : Nat := 0
deriving DecidableEq, Repr

inductive Op
  /-- The call is made, or handed over again. -/
  | call (c : Nat)
  | sync
  | finish
  /-- A power cut, or a failed sync: the disk kept `kept` of the log, at least what was synced. -/
  | cut (kept : Nat)
  | send
  /-- The record at `place` is handed to a linked device. -/
  | hand (place : Nat)
  /-- A copy of a sent record reaches the deployment, which answers a second from its receipt. -/
  | arrive (d : Dot)
  | answer
deriving DecidableEq, Repr

def begin (w : World) : World :=
  { w with out := some (w.log.length, w.answered), syncs := w.syncs + 1 }

def step (r : Rule) (w : World) : Op → Option World
  | .call c =>
    if c ∈ w.log.map (·.call) then none
    else some { w with log := w.log ++ [⟨c, w.life⟩] }
  | .sync => if w.out = none then some (begin w) else none
  | .finish => match w.out with
    | none => none
    | some (held, answers) => some { w with synced := held, named := answers, out := none }
  | .cut kept =>
    if w.synced ≤ kept then
      some { w with log := w.log.take kept, answered := w.named, out := none, flight := false,
                    life := w.life + 1 }
    else none
  | .send => match w.log[w.answered]? with
    | none => none
    | some d =>
      if w.flight = false ∧ (r = .now ∨ w.answered < w.synced) then
        some { w with flight := true, sent := w.sent ++ [d] }
      else none
  | .hand place => match w.log[place]? with
    | none => none
    | some d => if r = .now ∨ place < w.synced then some { w with sent := w.sent ++ [d] } else none
  | .arrive d =>
    if d ∈ w.sent then some (if d ∈ w.ran then w else { w with ran := w.ran ++ [d] }) else none
  | .answer => match w.log[w.answered]? with
    | none => none
    | some d =>
      if d ∈ w.ran then
        some { w with answered := w.answered + 1, flight := false }
      else none

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

inductive Reach (r : Rule) : World → Prop where
  | made : Reach r {}
  | step {w v : World} (o : Op) : Reach r w → step r w o = some v → Reach r v

/-- The bench's `undone` row: the run is sent, lands and is taken back, and the call runs again. -/
example : ((trace .now {}
    [.call 0, .send, .arrive ⟨0, 0⟩, .cut 0, .call 0, .send, .arrive ⟨0, 1⟩]).map
    fun w => w.ran.map (·.call)) = some [0, 0] := by decide

/-- The same of a run a linked device was handed. -/
example : ((trace .now {}
    [.call 0, .hand 0, .arrive ⟨0, 0⟩, .cut 0, .call 0, .send, .arrive ⟨0, 1⟩]).map
    fun w => w.ran.map (·.call)) = some [0, 0] := by decide

structure Inv (w : World) : Prop where
  calls : (w.log.map (·.call)).Nodup
  synced : w.synced ≤ w.log.length
  out : ∀ o, w.out = some o → w.synced ≤ o.1 ∧ o.1 ≤ w.log.length
  sent : ∀ d ∈ w.sent, d ∈ w.log.take w.synced
  ran : ∀ d ∈ w.ran, d ∈ w.sent
  once : w.ran.Nodup

theorem taken {l : List Dot} {n m : Nat} {d : Dot} (h : n ≤ m) (i : d ∈ l.take n) :
    d ∈ l.take m := (List.take_subset_take_left l h) i

theorem step_inv {w v : World} (i : Inv w) (o : Op) (h : step .held w o = some v) : Inv v := by
  obtain ⟨c, s, u, e, r, n⟩ := i
  cases o with
  | call k =>
    simp only [step] at h
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    rename_i fresh
    refine ⟨?_, ?_, ?_, ?_, r, n⟩
    · simp only [List.map_append, List.map_cons, List.map_nil]
      exact List.nodup_append.mpr ⟨c, by simp, by
        intro a ha b hb; simp at hb; subst hb; intro q; exact fresh (q ▸ ha)⟩
    · simp; omega
    · intro o q; have := u o q; simp; omega
    · intro d q
      have := e d q
      rw [List.take_append_of_le_length s]; exact this
  | sync =>
    simp only [step, begin] at h
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    exact ⟨c, s, by intro o q; simp at q; subst q; exact ⟨s, Nat.le_refl _⟩, e, r, n⟩
  | finish =>
    simp only [step] at h
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    rename_i held answers q
    have b := u _ q
    exact ⟨c, b.2, by simp, fun d q => taken b.1 (e d q), r, n⟩
  | cut kept =>
    simp only [step] at h
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    rename_i q
    refine ⟨?_, ?_, by simp, ?_, r, n⟩
    · rw [List.map_take]; exact c.sublist (List.take_sublist _ _)
    · simp; omega
    · intro d k; have := e d k; rw [List.take_take, Nat.min_eq_left q]; exact this
  | send =>
    simp only [step] at h
    split at h <;> try simp only [reduceCtorEq] at h
    rename_i d q
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    rename_i g
    have lt : w.answered < w.synced := by simpa using g.2
    refine ⟨c, s, u, ?_, fun d q => List.mem_append_left _ (r d q), n⟩
    intro x k
    rcases List.mem_append.mp k with k | k
    · exact e x k
    · simp at k; subst k
      apply List.mem_of_getElem? (i := w.answered)
      rw [List.getElem?_take_of_lt lt]; exact q
  | hand place =>
    simp only [step] at h
    split at h <;> try simp only [reduceCtorEq] at h
    rename_i d q
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    rename_i g
    have lt : place < w.synced := by simpa using g
    refine ⟨c, s, u, ?_, fun d q => List.mem_append_left _ (r d q), n⟩
    intro x k
    rcases List.mem_append.mp k with k | k
    · exact e x k
    · simp at k; subst k
      apply List.mem_of_getElem? (i := place)
      rw [List.getElem?_take_of_lt lt]; exact q
  | arrive d =>
    simp only [step] at h
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    rename_i q
    split
    · exact ⟨c, s, u, e, r, n⟩
    · rename_i k
      refine ⟨c, s, u, e, ?_, ?_⟩
      · intro x j; rcases List.mem_append.mp j with j | j
        · exact r x j
        · simp at j; subst j; exact q
      · exact List.nodup_append.mpr ⟨n, by simp, by
          intro a ha b hb; simp at hb; subst hb; intro z; exact k (z ▸ ha)⟩
  | answer =>
    simp only [step] at h
    split at h <;> try simp only [reduceCtorEq] at h
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h
    subst h
    exact ⟨c, s, u, e, r, n⟩

theorem reach_inv {w : World} (h : Reach .held w) : Inv w := by
  induction h with
  | made => constructor <;> simp
  | step o _ e i => exact step_inv i o e

/-- No call runs twice, whatever is cut, fails to sync, is handed over again or arrives late. -/
theorem once {w : World} (h : Reach .held w) : (w.ran.map (·.call)).Nodup := by
  have i := reach_inv h
  have held : ∀ d ∈ w.ran, d ∈ w.log := fun d q => List.mem_of_mem_take (i.sent d (i.ran d q))
  have same : ∀ a ∈ w.log, ∀ b ∈ w.log, a.call = b.call → a = b := by
    have c := i.calls
    generalize w.log = l at c ⊢
    induction l with
    | nil => simp
    | cons x l rec =>
      simp only [List.map_cons, List.nodup_cons, List.mem_map, not_exists, not_and] at c
      intro a ha b hb q
      rcases List.mem_cons.mp ha with e | ma <;> rcases List.mem_cons.mp hb with f | mb
      · rw [e, f]
      · exact absurd (e ▸ q.symm) (c.1 b mb)
      · exact absurd (f ▸ q) (c.1 a ma)
      · exact rec c.2 a ma b mb q
  have o := i.once
  generalize w.ran = l at o held ⊢
  induction l with
  | nil => simp
  | cons x l rec =>
    simp only [List.map_cons, List.nodup_cons, List.mem_map, not_exists, not_and] at o ⊢
    refine ⟨fun y hy q => o.1 ?_, rec o.2 fun d hd => held d (List.mem_cons_of_mem _ hd)⟩
    have := same y (held y (List.mem_cons_of_mem _ hy)) x (held x List.mem_cons_self) q
    exact this ▸ hy

/-- What a sync has not finished holding stays unsent, for as long as it takes. -/
theorem unsent {w : World} (h : w.synced ≤ w.answered) : step .held w .send = none := by
  simp only [step]; split <;> simp; omega

/-- Nor is it handed to a linked device. -/
theorem unhanded {w : World} {place : Nat} (h : w.synced ≤ place) :
    step .held w (.hand place) = none := by
  simp only [step]; split <;> simp; omega

/-- A call is taken, and so answered and shown, whatever its sync does. -/
theorem taken_placeonce {w : World} {c : Nat} (h : c ∉ w.log.map (·.call)) :
    (step .held w (.call c)).isSome := by simp [step, h]

/-! ### When a sync is asked

The next record to go, behind the one in flight, asks a sync in the turn it becomes that, where none
holds it or will; a send that leaves an answer unnamed and a record behind it asks one, which names
the answer (`docs/spec/sync/push.yaml`, Durable). With no record behind, the next commit's names it.
`old` asks one at each send that finds an answer unnamed, and the stretch's first before it goes. -/

def next (w : World) : Nat := w.answered + if w.flight then 1 else 0

def ask (w : World) : World :=
  if w.out = none ∧ next w < w.log.length ∧ w.synced ≤ next w then begin w else w

def names (w : World) : World :=
  if w.out = none ∧ w.named < w.answered ∧ w.answered + 1 < w.log.length then begin w else w

/-- What the host drives: a call, a finished sync, and the deployment's answer to what is in
flight. -/
inductive Move
  | call
  | finish
  | answer
deriving DecidableEq, Repr

/-- The turn's end: what can go goes, then what is owed is asked. -/
def turn (w : World) : World :=
  ask (match step .held w .send with | some v => names v | none => w)

def move (w : World) : Move → World
  | .call => turn { w with log := w.log ++ [⟨w.log.length, 0⟩] }
  | .finish => turn ((step .held w .finish).getD w)
  | .answer =>
    let v := match w.log[w.answered]? with
      | some d => (step .held w (.arrive d)).getD w
      | none => w
    turn ((step .held v .answer).getD w)

def drive (ms : List Move) : World := ms.foldl move {}

def apart (n : Nat) : List Move := (List.replicate n [Move.call, .finish, .answer]).flatten
def together (n : Nat) : List Move :=
  List.replicate n .call ++ (List.replicate n [Move.finish, .answer, .finish]).flatten
/-- Each write made while the one before it is in flight. -/
def typed (n : Nat) : List Move :=
  [.call, .finish] ++ (List.replicate (n - 1) [Move.call, .finish, .answer]).flatten ++ [.answer]

def counts (ms : Nat → List Move) (n : Nat) : Nat × Nat :=
  let w := drive (ms n)
  (w.answered, w.syncs)

set_option maxRecDepth 100000 in
/-- One write costs one sync; writes made together, one push each, cost no more than one a push. -/
theorem syncs :
    counts apart 1 = (1, 1) ∧ counts apart 10 = (10, 10) ∧ counts apart 100 = (100, 100) ∧
      (counts typed 10).1 = 10 ∧ (counts typed 10).2 ≤ 10 ∧ (counts typed 100).2 ≤ 100 ∧
      (counts together 10).1 = 10 ∧ (counts together 10).2 ≤ 10 ∧
      (counts together 100).1 = 100 ∧ (counts together 100).2 ≤ 100 := by
  decide +kernel

def moves : Nat → List (List Move)
  | 0 => [[]]
  | n + 1 => [] :: ((moves n).flatMap fun ms => [.call, .finish, .answer].map (· :: ms))

set_option maxRecDepth 100000 in
/-- However calls, syncs and answers interleave, no history asks more syncs than it made calls. -/
theorem bounded : ∀ ms ∈ moves 8, (drive ms).syncs ≤ (drive ms).log.length := by
  decide +kernel

end Sent

end Embedded.Cut
