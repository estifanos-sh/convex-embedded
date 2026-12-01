/-!
# A power cut: a fresh writer at the open, no record moved

One executable model of a power cut over a device, the deployment and a member of its session:
the device's queue and one held field (its own pending rows and the rows it landed), the
deployment's log of runs, the frames the device sent, and the member's placed records
(`docs/spec/sync/reclaim.yaml`, Taken, Wait, Rotate, Peered; `docs/spec/sync/peers.yaml`, Moved,
Signed, Released; `docs/spec/storage/durability.md`, Commit). A record is its writer, its counter
and its seed, drawn fresh at its mint. A fence keeps the device's state and a cut takes the device
back to it, while what it sent, pushes the deployment ran and frames a member holds, stays sent.

Four designs are weighed over the same histories:

- `taken`, as the product stands: a record whose counter the deployment holds under another seed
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
deriving DecidableEq, Repr

def Design.opens : Design → Bool
  | .fresh | .sealed => true
  | _ => false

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
  /-- Every run, in order: the field's log. -/
  log : List Rec := []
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

def System.admitted (s : System) (w : Nat) : Nat := (s.log.filter (·.writer == w)).length

inductive Event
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
        { s with log := s.log ++ [r], device := { d with queue := rest },
                 late := s.late || s.sealed.contains r.writer }
      else match s.log.find? (·.dot r.writer r.counter) with
        | none => s
        | some other =>
          if other.seed = r.seed then { s with device := { d with queue := rest } }
          else if design.opens then { s with takens := s.takens + 1 }
          else rotate design s

/-- A chunk answer at the log's head. Under `taken` and `named` it waits while it is admitted
past the device's answers and the field holds a record unanswered (`sync/reclaim.Wait`), and
lands as the device's own once the store rotated. Each row at a dot the field holds a pending
record at settles that record. -/
def land (design : Design) (s : System) : System :=
  let d := s.device
  let waits :=
    !design.opens && d.waiting.isNone &&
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

def step (design : Design) (s : System) : Event → System
  | .write =>
    let s := arm design s
    let d := s.device
    let r : Rec := ⟨d.writer, d.next, s.seeds⟩
    { s with device := { d with next := d.next + 1, queue := d.queue ++ [r],
                                pending := d.pending ++ [r] },
             air := s.air ++ [r], seeds := s.seeds + 1 }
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
                                  !s.log.any (·.dot p.writer p.counter) && !void p } }

def run (design : Design) (es : List Event) : System := es.foldl (step design) {}

/-! ## What a history must hold -/

def seeds (rs : List Rec) : List Nat := rs.map (·.seed)

/-- Nothing ran twice, and the device shows no record twice. -/
def once (s : System) : Bool :=
  (seeds s.log).Nodup && (seeds (s.device.field ++ s.device.pending)).Nodup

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

end Embedded.Cut
