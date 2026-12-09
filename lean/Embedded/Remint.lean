/-!
# A write whose counter a copy took is re-minted, never refused

The executable model of `docs/spec/sync/reclaim.yaml, Taken` over one device and the deployment.
A record is its seed, drawn fresh at its mint from the device's entropy
(`docs/spec/mutations/admission.yaml, Asked`). The device holds its writer, the counter of its queue's first record
(`base`) and the queue, each record at `base` plus its place; a fence keeps that state (`fenced`),
and a `cut` takes the device back to it, losing every record written and every answer settled
since, while what it sent stays sent. A `cut` is a copy of the store taken at a fence and opened
in its place (`docs/spec/sync/reclaim.yaml, Copies`): a store closed clean holds no marker, so
its open takes no fresh writer. A power cut never reaches `taken`, for a store that may have sent
records a cut took back writes under a fresh writer from its open
(`docs/spec/sync/reclaim.yaml, Fresh`; `lean/Embedded/Cut.lean`, `fresh_untaken`); its queued records keep the writer and counter
they were minted with, so one after an unfenced rotation is a `cut` here too. The deployment admits
a writer's records in counter order (`adm`: a writer's seeds by counter,
`mutations/admission.yaml, Counter`) and runs each it admits once, in `log`.

A push sends the queue's first record. At the writer's next counter it runs; below it, the
receipt there answers it: of its seed, from the receipt (`Resend`); of another seed, `taken`: the
counter holds another record, which the device adopts as any admitted write it learns of, and the
device rotates to a fresh writer, moving its whole queue there from counter 0. The rotation is
fenced (`remint`), so no later cut takes it back.

The scenario (`lost`): the device writes `W`, pushes it, the deployment runs it, and the copy
taken before `W` opens in the store's place; the device writes `W′`, which takes `W`'s counter.
Then `W′` is answered `taken`, re-minted, and runs, after `W` (`lost_runs_once`, `lost_order`).
Whatever follows, of pushes, fences and cuts, nothing runs twice and `W` runs first
(`lost_then_once`), whatever is written after (`lost_then_written`), and two pushes run every
record still queued (`lost_then_drained`). A rotation a cut can take back (`unfenced`) runs `W′`
twice (`unfenced_runs_twice`): its fresh writer is drawn from entropy, so the device that forgot
it rotates again, to another. And a `taken` record never ran anywhere while each queued record
that ran ran at its own place (`taken_unrun`), so moving it runs it once.
-/

namespace Embedded.Remint

structure Device where
  writer : Nat
  base : Nat
  queue : List Nat
deriving DecidableEq, Repr

structure System where
  /-- Each writer's admitted seeds, by counter. -/
  adm : List (Nat × List Nat)
  /-- Every run, in order. -/
  log : List Nat
  device : Device
  fenced : Device
  /-- The next seed and the next fresh writer the device's entropy draws. -/
  seeds : Nat
  writers : Nat
deriving DecidableEq, Repr

def System.admitted (s : System) (w : Nat) : List Nat :=
  ((s.adm.find? (·.1 == w)).map (·.2)).getD []

def System.admit (s : System) (w seed : Nat) : List (Nat × List Nat) :=
  (w, s.admitted w ++ [seed]) :: s.adm.filter (·.1 != w)

inductive Event where
  | write
  | push
  | fence
  | cut
deriving DecidableEq, Repr

/-- `fenced`: whether the rotation a `taken` answer makes is fenced. -/
def step (fenced : Bool) (s : System) : Event → System
  | .write =>
    { s with device := { s.device with queue := s.device.queue ++ [s.seeds] },
             seeds := s.seeds + 1 }
  | .push =>
    match s.device.queue with
    | [] => s
    | seed :: rest =>
      let d := s.device
      let held := s.admitted d.writer
      let popped := { d with base := d.base + 1, queue := rest }
      if d.base = held.length then
        { s with adm := s.admit d.writer seed, log := s.log ++ [seed], device := popped }
      else match held[d.base]? with
        | none => s
        | some other =>
          if other = seed then { s with device := popped }
          else
            let moved : Device := { writer := s.writers, base := 0, queue := d.queue }
            { s with device := moved, writers := s.writers + 1,
                     fenced := if fenced then moved else s.fenced }
  | .fence => { s with fenced := s.device }
  | .cut => { s with device := s.fenced }

def run (fenced : Bool) (s : System) (es : List Event) : System := es.foldl (step fenced) s

def start : System :=
  { adm := [], log := [], device := ⟨0, 0, []⟩, fenced := ⟨0, 0, []⟩, seeds := 0,
    writers := 1 }

/-- `W` (seed 0) written, pushed and run, then taken back by a copy opened in the store's place;
`W′` (seed 1) written. -/
def lost : List Event := [.write, .push, .cut, .write]

def W : Nat := 0
def W' : Nat := 1

/-! ## Laws -/

theorem lost_takes_counter :
    (run true start lost).device = ⟨0, 0, [W']⟩ ∧ (run true start lost).admitted 0 = [W] := by
  decide

theorem lost_runs_once : (run true start (lost ++ [.push, .push])).log = [W, W'] := by decide

/-- `W` runs before `W′`, and `W′` under the fresh writer. -/
theorem lost_order :
    (run true start (lost ++ [.push, .push])).admitted 0 = [W] ∧
      (run true start (lost ++ [.push, .push])).admitted 1 = [W'] := by
  decide

/-- Every continuation of up to six pushes, fences and cuts. -/
def continuations : Nat → List (List Event)
  | 0 => [[]]
  | n + 1 => [] :: ((continuations n).flatMap fun es => [.push :: es, .fence :: es, .cut :: es])

set_option maxRecDepth 100000 in
theorem lost_then_once :
    ∀ es ∈ continuations 6, (run true start (lost ++ es)).log.Nodup ∧
      (run true start (lost ++ es)).log.take 1 = [W] := by
  decide +kernel

/-- Every history of up to five events of any kind. -/
def histories : Nat → List (List Event)
  | 0 => [[]]
  | n + 1 => [] :: ((histories n).flatMap fun es => [.write :: es, .push :: es, .fence :: es, .cut :: es])

set_option maxRecDepth 100000 in
/-- Whatever is written, pushed, fenced or cut after `W′`, nothing runs twice. -/
theorem lost_then_written :
    ∀ es ∈ histories 5, (run true start (lost ++ es)).log.Nodup := by
  decide +kernel

set_option maxRecDepth 100000 in
/-- Two pushes after any continuation leave nothing queued, and nothing ran twice: `W′` ran,
unless a cut took it back before a fence kept it. -/
theorem lost_then_drained :
    ∀ es ∈ continuations 6, (run true start (lost ++ es ++ [.push, .push])).device.queue = [] ∧
      (run true start (lost ++ es ++ [.push, .push])).log.Nodup := by
  decide +kernel

/-- `W′` re-minted and run, a cut taking the unfenced rotation back: re-minted again, it runs
twice. -/
def unfenced : List Event := lost ++ [.fence, .push, .push, .cut, .push, .push]

theorem unfenced_runs_twice : (run false start unfenced).log = [W, W', W'] := by decide

theorem fenced_runs_once : (run true start unfenced).log = [W, W'] := by decide

/-- Each queued record that ran ran at its own place. -/
def placed (s : System) : Prop :=
  ∀ i seed, s.device.queue[i]? = some seed → seed ∈ s.log →
    (s.admitted s.device.writer)[s.device.base + i]? = some seed

/-- A record answered `taken` never ran: moving it to a fresh writer runs it once. -/
theorem taken_unrun (s : System) (seed : Nat) (rest : List Nat) (other : Nat)
    (hq : s.device.queue = seed :: rest) (hp : placed s)
    (hr : (s.admitted s.device.writer)[s.device.base]? = some other) (hne : other ≠ seed) :
    seed ∉ s.log := by
  intro hin
  have := hp 0 seed (by simp [hq]) hin
  simp only [Nat.add_zero] at this
  rw [hr] at this
  exact hne (Option.some.inj this)

end Embedded.Remint
