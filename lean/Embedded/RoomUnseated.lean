/-!
# A room row on a device that cannot seat the room

A room's render lays its members' unconfirmed writes over a row's landed copy
(`docs/spec/sync/peers.yaml`, Overlaid), and the seated room takes them off again. A device whose
key slot read failed seats no room, so nothing takes them off. This model is one row of two plain
fields: `a`, which a co-member writes, and `b`, which this device writes.

Two rules:

- `today`: the overlay stays as the last seating left it, so after the device's own push settles the
  row still counts as overlaid and still shows the co-member's unconfirmed value (`today_stuck`).
- `lifts`: the failed read, and every later event that names a row (its landing, a refused push),
  renders the row as its landed copy under this device's queued write and takes the overlay off,
  but for a withheld row, which stays hidden, and a row only a co-member's insert brought, under
  this device's queued write, which the deployment's copy or the refusal then lifts. After it,
  whatever the deployment answers and however the push ends, a row the deployment holds shows that
  copy under the queued write alone (`lifts_shows`), and a withheld row stays hidden
  (`lifts_withheld`).

The next seating renders again from the room's stored state, which this leaves as it was, and is not
modelled. Nor are collaborative fields, field-log rows or a queued delete.
-/

namespace Embedded.RoomUnseated

inductive Rule
  | today
  | lifts
deriving DecidableEq, Repr

structure Row where
  a : Nat
  b : Nat
deriving DecidableEq, Repr

structure World where
  /-- The deployment's copy, none where it holds no row. -/
  landed : Option Row
  /-- What the device shows. -/
  shown : Option Row
  /-- The row carries a room's overlay. -/
  rowed : Bool
  /-- The room withholds the row. -/
  withheld : Bool
  /-- This device's queued write of `b`. -/
  pending : Option Nat
  /-- The key slot read failed. -/
  failed : Bool := false
deriving DecidableEq, Repr

def Row.under (row : Row) : Option Nat → Row
  | none => row
  | some b => { row with b }

def World.composed (w : World) : Option Row := w.landed.map (·.under w.pending)

/-- A row only a co-member's insert brought, under this device's queued write. -/
def World.headless (w : World) : Bool := w.landed.isNone && w.pending.isSome

def World.lift (w : World) : World :=
  if w.withheld || w.headless then w
  else { w with shown := w.composed, rowed := false }

inductive Op
  | fail
  /-- The deployment's answer lands a copy. -/
  | land (copy : Row)
  /-- The queued push settles applied. -/
  | applied
  /-- The queued push settles refused. -/
  | refused
deriving DecidableEq, Repr

/-- A row with no overlay is written as its copy under the queued write. -/
def World.draw (w : World) : World :=
  if w.rowed || w.withheld then w else { w with shown := w.composed }

/-- The row's event: a seated room renders it again, a failed one lifts it. -/
def World.named (rule : Rule) (w : World) : World :=
  match rule with
  | .today => w.draw
  | .lifts => if w.failed then w.lift else w.draw

def step (rule : Rule) (w : World) : Op → World
  | .fail =>
    match rule with
    | .today => { w with failed := true }
    | .lifts => { w.lift with failed := true }
  | .land copy => { w with landed := some copy }.named rule
  | .applied =>
    match w.pending with
    | none => w
    | some b =>
      let settled := { w with landed := w.landed.map (Row.under · (some b)), pending := none }
      -- A row the device holds no copy of waits for the deployment's.
      if settled.landed.isSome then settled.named rule else settled
  | .refused => { w with pending := none }.named rule

def run (rule : Rule) (w : World) : List Op → World
  | [] => w
  | op :: ops => run rule (step rule w op) ops

/-- A row under a co-member's write of `a` and this device's queued write of `b`, over a landed
copy. -/
def overlaid : World :=
  { landed := some ⟨0, 0⟩, shown := some ⟨7, 1⟩, rowed := true, withheld := false,
    pending := some 1 }

theorem today_stuck :
    let w := run .today overlaid [.fail, .applied]
    w.rowed = true ∧ w.pending = none ∧ w.shown ≠ w.landed := by decide

theorem lifts_applied : (run .lifts overlaid [.fail, .applied]).shown = some ⟨0, 1⟩ := by decide

theorem lifts_refused : (run .lifts overlaid [.fail, .refused]).shown = some ⟨0, 0⟩ := by decide

/-- A row only a co-member's insert brought, under this device's queued write. -/
def brought : World := { overlaid with landed := none }

theorem lifts_brought_refused :
    let w := run .lifts brought [.fail, .refused]
    w.rowed = false ∧ w.shown = none := by decide

theorem lifts_brought_applied :
    (run .lifts brought [.fail, .applied, .land ⟨7, 1⟩]).rowed = false := by decide

/-- After the failed read, a row the deployment holds and the room does not withhold has no overlay
and shows its copy under the queued write. -/
def Lifted (w : World) : Prop :=
  w.failed = true ∧ (w.withheld = false → w.landed.isSome → w.rowed = false ∧ w.shown = w.composed)

/-- A row the device holds before the read fails: the overlay is what makes it differ from its
composition. -/
def Sound (w : World) : Prop := w.rowed = false → w.withheld = false → w.shown = w.composed

theorem fail_lifts (w : World) (h : Sound w) : Lifted (step .lifts w .fail) := by
  rcases w with ⟨landed, shown, rowed, withheld, pending, failed⟩
  cases withheld <;> cases landed <;> cases pending <;> cases rowed <;>
    simp_all [step, World.lift, World.headless, World.composed, Lifted, Sound]

theorem step_lifted (w : World) (op : Op) (h : Lifted w) : Lifted (step .lifts w op) := by
  rcases w with ⟨landed, shown, rowed, withheld, pending, failed⟩
  obtain ⟨hf, hw⟩ := h
  cases op <;> cases withheld <;> cases landed <;> cases pending <;> cases rowed <;>
    simp_all [step, World.named, World.lift, World.headless, World.draw, World.composed, Lifted,
      Row.under]

theorem run_lifted (ops : List Op) (w : World) (h : Lifted w) : Lifted (run .lifts w ops) := by
  induction ops generalizing w with
  | nil => exact h
  | cons op ops ih => exact ih _ (step_lifted w op h)

theorem lifts_shows (w : World) (ops : List Op) (h : Sound w) :
    let after := run .lifts w (.fail :: ops)
    after.withheld = false → after.landed.isSome → after.rowed = false ∧ after.shown = after.composed :=
  (run_lifted ops _ (fail_lifts w h)).2

theorem step_withheld (rule : Rule) (w : World) (op : Op) (h : w.withheld = true)
    (hidden : w.shown = none) : (step rule w op).withheld = true ∧ (step rule w op).shown = none := by
  rcases w with ⟨landed, shown, rowed, withheld, pending, failed⟩
  cases rule <;> cases op <;> cases pending <;> cases landed <;> cases failed <;>
    simp_all [step, World.named, World.lift, World.draw]

theorem lifts_withheld (ops : List Op) (w : World) (h : w.withheld = true) (hidden : w.shown = none) :
    (run .lifts w ops).shown = none := by
  induction ops generalizing w with
  | nil => exact hidden
  | cons op ops ih =>
    have next := step_withheld .lifts w op h hidden
    exact ih _ next.1 next.2

end Embedded.RoomUnseated
