/-! One forwarded call and the frame of it a network delivers at any later time, any number of times
(`docs/spec/storage/outbox.md`, Twice, Forwarded; `docs/spec/sync/reclaim.yaml`, Fresh, Sealed;
`docs/spec/mutations/admission.yaml`, Retired).

The call waits behind the `p` records its writer minted before it, so the writer's next record is
counter `p`. The device holds every record from `p` on until the call is answered, sends a record
only once a finished sync holds its commit, and acknowledges an answer only once a finished sync
holds that (`docs/spec/storage/durability.md`, Sent). `acked` counts the answers acknowledged, so
counter `c` is acknowledged where `c < acked`. The model lets any call acknowledge, one made
after a cut too, where the product's fresh writer names only its own answers: deliberately more
orders than the product takes, all bounded by what a sync holds.

The design: a forward names the counter of the first record its writer minted after it, the
writer's next counter where it minted none yet, and nothing where the writer retired without one.
The deployment keeps the call's receipt until that counter is acknowledged or the writer ended,
sealed by its store or retired with its device, and from then on refuses the frame. A retirement
waits for no call, for its device is gone (`docs/spec/sync/retention.yaml`, Retired): a call of it
the deployment never ran is refused as its pushes are. -/
namespace Embedded.Overdue

/-- `design`, and what it is judged against: `spent` is the product before it, a receipt that goes
with the last counter before the call and no check; `level` checks that counter instead of the one
after the call; `bare` names nothing; `early` seals a writer whose call still waits; `loose`
acknowledges answers no sync holds; `spare` refuses no frame of a retired writer for its end. -/
inductive Rule where
  | design | spent | level | bare | early | loose | spare
deriving DecidableEq, Repr

inductive Call where
  | waits | answered | refused
deriving DecidableEq, Repr

inductive End where
  | none | sealed | retired
deriving DecidableEq, Repr

/-- What the device holds. A sync keeps a copy of it, and a power cut goes back to that copy. -/
structure Device where
  /-- The call's writer is the store's current one. -/
  current : Bool := true
  /-- The writer's next counter. -/
  next : Nat
  /-- The writer's answers heard, each counter below it. -/
  heard : Nat := 0
  call : Call := .waits
deriving DecidableEq, Repr

structure World where
  device : Device
  synced : Device
  /-- A frame of the call naming counter `p`, and one naming none, was sent. -/
  named : Bool := false
  bare : Bool := false
  admitted : Nat := 0
  acked : Nat := 0
  receipt : Bool := false
  ended : End := .none
  runs : Nat := 0
  /-- The application refused a run of the call. No receipt of it is modelled here: `Decided.lean`
  files one, which refuses more frames than this does. -/
  denied : Bool := false
  /-- The deployment refused as late a call it never ran and the application never refused, its
  device not removed. -/
  lost : Bool := false
deriving DecidableEq, Repr

/-- The call laid and synced behind `p` records. -/
def World.laid (p : Nat) : World := { device := { next := p }, synced := { next := p } }

inductive Op where
  /-- The writer mints a record. -/
  | mint
  /-- The device sends the call. -/
  | send
  /-- A frame of the call arrives, `true` one that names `p`; `deny` where the application
  refuses. -/
  | arrive (b : Bool)
  | deny (b : Bool)
  /-- The device hears of the call. -/
  | hear
  /-- The writer's next record goes and is admitted, or a call of no record goes. -/
  | push | ask
  /-- The device hears every record admitted. -/
  | settle
  | fence
  /-- A power cut: the store goes back to its last sync and opens under a fresh writer. -/
  | cut
  | seal
  /-- The writer's device is removed, whatever it still holds, and later its receipts go. -/
  | retire | release
deriving DecidableEq, Repr

/-- The deployment refuses a frame of the call as late. -/
def late (r : Rule) (p : Nat) (w : World) (b : Bool) : Bool :=
  match r with
  | .spent => false
  | .level => (b && decide (p ≤ w.acked)) || w.ended ≠ .none
  | .spare => (b && decide (p < w.acked)) || w.ended = .sealed
  | _ => (b && decide (p < w.acked)) || w.ended ≠ .none

/-- The deployment acknowledges what a call of the writer names, and lets the receipt go. -/
def World.acknowledge (r : Rule) (p : Nat) (w : World) : World :=
  let acked := max w.acked (if r = .loose then w.device.heard else w.synced.heard)
  let kept := if r = .spent ∨ r = .level then acked < p else acked ≤ p
  { w with acked, receipt := w.receipt && decide kept }

/-- The frame the device sends names `p`: its writer is current, or minted a record after the
call. -/
def names (r : Rule) (p : Nat) (d : Device) : Bool :=
  r ≠ .bare && (d.current || decide (p < d.next))

def sent (w : World) (b : Bool) : Bool := if b then w.named else w.bare

def step (r : Rule) (p : Nat) (w : World) : Op → Option World
  | .mint => if w.device.current then
      some { w with device := { w.device with next := w.device.next + 1 } } else none
  | .send => if w.device.call = .waits then
      some (if names r p w.device then { w with named := true } else { w with bare := true })
    else none
  | .arrive b => if sent w b then
      some (if w.receipt then w
        else if late r p w b then
          { w with lost := w.lost || (w.runs == 0 && !w.denied && w.ended != .retired) }
        else { w with runs := w.runs + 1, receipt := true })
    else none
  | .deny b => if sent w b ∧ w.receipt = false ∧ late r p w b = false then
      some { w with denied := true } else none
  | .hear => if w.device.call = .waits then
      if w.receipt then some { w with device := { w.device with call := .answered } }
      else if w.denied ∨ late r p w (names r p w.device) then
        some { w with device := { w.device with call := .refused } }
      else none
    else none
  | .push => if w.admitted < w.synced.next ∧ (w.admitted < p ∨ w.device.call ≠ .waits) ∧
      w.ended = .none then
      some { w.acknowledge r p with admitted := w.admitted + 1 } else none
  | .ask => some (w.acknowledge r p)
  | .settle => if w.admitted ≤ p ∨ w.device.call ≠ .waits then
      some { w with device := { w.device with heard := w.admitted } } else none
  | .fence => some { w with synced := w.device }
  | .cut => some { w with device := { w.synced with current := false } }
  | .seal => if w.ended = .none ∧ w.device.current = false ∧ w.synced = w.device ∧
      w.device.heard = w.device.next ∧ (r = .early ∨ w.device.call ≠ .waits) then
      some { w with ended := .sealed, acked := w.admitted, receipt := false } else none
  | .retire => some { w with ended := .retired, acked := w.admitted }
  | .release => if w.ended = .retired then some { w with receipt := false } else none

def trace (r : Rule) (p : Nat) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r p w o).bind (trace r p · os)

/-! ## What each other rule loses -/

/-- The product before it: the receipt goes with the counter before the call, and the frame runs. -/
example : ((trace .spent 1 (.laid 1) [.push, .settle, .send, .arrive true, .hear, .fence, .ask,
    .arrive true]).map (·.runs)) = some 2 := by decide

/-- The counter before the call is acknowledged while the call waits, so its first delivery is
refused. -/
example : ((trace .level 1 (.laid 1) [.push, .settle, .fence, .send, .ask, .arrive true]).map
    fun w => (w.runs, w.lost)) = some (0, true) := by decide

/-- A frame that names no counter runs again once the receipt went with the counter after it. -/
example : ((trace .bare 0 (.laid 0) [.send, .arrive false, .hear, .mint, .fence, .push, .settle,
    .fence, .ask, .arrive false]).map (·.runs)) = some 2 := by decide

/-- Today's early seal, under the check: the writer is sealed first and the call never runs. -/
example : ((trace .early 1 (.laid 1) [.push, .settle, .fence, .cut, .fence, .seal, .send,
    .arrive false]).map fun w => (w.runs, w.lost)) = some (0, true) := by decide

/-- An answer acknowledged before a sync holds it is taken back by a cut with the call's own, and
the call the store sends again is refused though it ran. -/
example : ((trace .loose 0 (.laid 0) [.mint, .fence, .send, .arrive true, .hear, .push, .settle,
    .ask, .cut, .send, .arrive true]).map
    fun w => (w.device.call, w.receipt, late .loose 0 w true)) = some (.waits, false, true) := by
  decide

/-- A frame that names no counter runs again once its device was removed and its receipt went. -/
example : ((trace .spare 0 (.laid 0) [.fence, .cut, .send, .arrive false, .retire, .release,
    .arrive false]).map (·.runs)) = some 2 := by decide

/-! ## The design -/

/-- A frame late past everything: first in flight, then once the counter after the call is
acknowledged, then once a cut's reopen sealed the writer. One run, no refusal of a call never
run. -/
example : ((trace .design 1 (.laid 1) [.send, .push, .settle, .fence, .ask, .arrive true,
    .arrive true, .hear, .mint, .fence, .push, .settle, .fence, .ask, .arrive true, .cut, .fence, .seal,
    .arrive true]).map fun w => (w.runs, w.receipt, w.ended, w.lost)) =
    some (1, false, .sealed, false) := by decide

/-- The call still waits as its store reopens under a fresh writer with nothing after it: it names
no counter, runs, and its receipt stays until the seal. -/
example : ((trace .design 1 (.laid 1) [.push, .settle, .fence, .cut, .send, .arrive false,
    .arrive false, .hear, .fence, .seal, .arrive false]).map
    fun w => (w.runs, w.receipt, w.ended, w.lost)) = some (1, false, .sealed, false) := by decide

inductive Reach (p : Nat) : World → Prop where
  | laid : Reach p (.laid p)
  | step {w v : World} (o : Op) : Reach p w → step .design p w o = some v → Reach p v

structure Inv (p : Nat) (w : World) : Prop where
  most : w.runs ≤ 1
  kept : w.receipt = true → w.runs = 1
  gone : w.runs = 1 → w.receipt = true ∨ p < w.acked ∨ w.ended ≠ .none
  lost : w.lost = false
  known : w.device.call ≠ .waits ∨ w.synced.call ≠ .waits →
    w.runs = 1 ∨ w.denied = true ∨ w.ended = .retired
  heard : p < w.device.heard → w.device.call ≠ .waits
  synced : p < w.synced.heard → w.synced.call ≠ .waits
  acked : w.ended = .none → w.acked ≤ w.synced.heard
  ahead : w.synced.heard ≤ w.device.heard
  told : w.device.heard ≤ w.admitted
  minted : w.admitted ≤ w.synced.next ∧ w.synced.next ≤ w.device.next
  order : w.synced.call ≠ .waits → w.device.call ≠ .waits
  over : w.ended = .sealed → w.device.current = false ∧ w.synced.current = false ∧
    w.device.call ≠ .waits ∧ w.synced.call ≠ .waits
  stays : w.synced.current = false → w.device.current = false
  bare : w.bare = true → w.ended ≠ .none ∨ w.device.current = false ∧ w.device.next ≤ p

set_option maxHeartbeats 0 in
theorem step_inv {p : Nat} {w v : World} (i : Inv p w) (o : Op)
    (h : step .design p w o = some v) : Inv p v := by
  obtain ⟨i1, i2, i3, i4, i5, i6, i7, i8, i9, i10, i11, i12, i13, i14, i15⟩ := i
  cases o <;> (try rename_i b; cases b) <;> cases e : w.ended <;>
    (try simp only [step, World.acknowledge, late, names, sent, e, reduceCtorEq, or_self, ite_false,
      false_or, Bool.false_eq_true, ite_true, ne_eq, not_true_eq_false, not_false_eq_true,
      decide_true, decide_false, Bool.or_true, Bool.or_false] at h) <;>
    (repeat' split at h) <;>
    (try simp only [Option.some.injEq, reduceCtorEq] at h) <;> (try subst h) <;>
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩ <;> grind

theorem reach_inv {p : Nat} {w : World} (h : Reach p w) : Inv p w := by
  induction h with
  | laid => constructor <;> simp [World.laid]
  | step o _ e i => exact step_inv i o e

/-- However late and however often a frame of the call arrives, whatever cuts, reopens and seals
come between, the call applies at most once. -/
theorem once {p : Nat} {w : World} (h : Reach p w) : w.runs ≤ 1 := (reach_inv h).most

/-- No delivery is refused as late unless the call ran, the application refused it or its device was
removed. -/
theorem first {p : Nat} {w : World} (h : Reach p w) : w.lost = false := (reach_inv h).lost

/-- While the device waits and is not removed, no frame it can send is late, so it never hears that
refusal. -/
theorem unrefused {p : Nat} {w : World} (h : Reach p w) (c : w.device.call = .waits)
    (m : w.ended ≠ .retired) (b : Bool) : late .design p w b = false := by
  have i := reach_inv h
  have s : w.ended = .none := by
    cases z : w.ended with
    | none => rfl
    | sealed => exact absurd c (i.over z).2.2.1
    | retired => exact absurd z m
  have a : w.acked ≤ p := by
    have := i.acked s
    have := i.synced
    have := i.order
    grind
  cases b <;> simp [late, s, a]

/-- A waiting call ends with what its run came to, once its frame and its answer arrive. -/
theorem ends {p : Nat} {w : World} (h : Reach p w) (c : w.device.call = .waits)
    (m : w.ended ≠ .retired) :
    ∃ v, trace .design p w [.send, .arrive (names .design p w.device), .hear] = some v ∧
      v.device.call = .answered ∧ v.runs = 1 := by
  have i := reach_inv h
  have l := unrefused h c m
  have z : w.receipt = false → w.runs = 0 := by
    intro r
    have := i.most
    have := i.gone
    have := l true
    simp [late] at this
    grind
  have k := i.kept
  have o : w.ended = .none := by have := l false; simpa [late] using this
  have a : ¬ p < w.acked := by have := l true; simp_all [late]
  cases n : names .design p w.device <;> cases r : w.receipt <;>
    simp [trace, step, sent, late, c, n, r, o, a] <;> grind

/-- A removed device's waiting call ends too: with its receipt's answer while that stands, else
refused, and it runs no more. -/
theorem removed {p : Nat} {w : World} (c : w.device.call = .waits) (m : w.ended = .retired) :
    ∃ v, trace .design p w [.send, .arrive (names .design p w.device), .hear] = some v ∧
      v.device.call ≠ .waits ∧ v.runs = w.runs := by
  cases n : names .design p w.device <;> cases r : w.receipt <;>
    simp [trace, step, sent, late, c, n, r, m] <;> grind

/-- Once the counter after the call is acknowledged, or the writer ended, no frame runs it, denied or
not. -/
theorem final {p : Nat} {w v : World} (b : Bool) (e : w.receipt = false)
    (l : late .design p w b = true) (s : step .design p w (.arrive b) = some v) :
    v.runs = w.runs := by
  simp only [step, e, l] at s
  split at s <;> simp_all
  subst s; rfl

/-! ## Limits -/

/-- A refusal files no receipt, so until the counter after the call is acknowledged a second frame
can run what the caller heard refused. -/
example : ((trace .design 0 (.laid 0) [.send, .deny true, .hear, .arrive true]).map
    fun w => (w.device.call, w.runs)) = some (.refused, 1) := by decide

/-- A removed device whose call ran and whose answer never came hears it refused, as its pushes
are. -/
example : ((trace .design 0 (.laid 0) [.send, .arrive true, .retire, .release, .hear]).map
    fun w => (w.device.call, w.runs)) = some (.refused, 1) := by decide

/-- What a live copy of the store pushes under the same writer: the deployment's side alone. -/
def other (p : Nat) (w : World) : World :=
  { w with admitted := p + 2, acked := p + 1, receipt := false }

/-- A copy's call the deployment refuses as late: whether the copy laid it after the two parted, so
it never ran, or before, so the other's frame ran it, the deployment and the copy hold the same. -/
def parted : World := other 0 { World.laid 0 with named := true }
def shared : World := other 0 { World.laid 0 with named := true, runs := 1 }

theorem ambiguous : late .design 0 parted true = true ∧ late .design 0 shared true = true ∧
    { shared with runs := 0 } = parted ∧ parted.runs ≠ shared.runs := by decide

end Embedded.Overdue
