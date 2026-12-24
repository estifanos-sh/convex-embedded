import Embedded.Closed

/-!
# A subscription's lifetime has one owner: the client

The model of `docs/spec/runtime/swift.yaml, Published, Closed` and `docs/spec/runtime/kotlin.yaml,
Subscribed, Closed` for two subscriptions of one client. Each subscription is made, admitted, its
watch fails to open (the failure queued as a block on the main queue), the block runs, and the
application may cancel it; the client may close at any point between.

`Old` is the rule of `rift/demo-native-6`: a subscription joins a fence, sets its own slot after
joining, and registers with the optimistic overlay by a block it posts to the main queue, which
runs blocks in the order they were posted; close runs on the main queue, detaches every member
under the fence's lock and stops each in a later step, unregistering it at once, while a cancel
from the application's thread posts its unregistration.

`New` gives the lifetime to the client: it is open with the ids it admitted, which are also the
ids the overlay holds, or closed with the ids it is refusing `EMBEDDED_CLOSED`; admission, cancel,
close and the mark of a delivery are each one transition of that state, and a delivery marks only
an id the state holds, dropping it. The application's sink is called after the mark, outside the
lock, in the same main-queue block: a cancel or close made on the main queue cannot come between
the two, while one made on another thread can, and the call it overtook still runs, as Combine's
`cancel()` and a `Flow`'s cooperative cancellation allow (`raced`).

A ghost records what the application saw: `handed` once a failure reached it, `cancelled`,
`before` for a subscription made while the client was open. A call is `illegal` once its
subscription was cancelled, or once the client closed if it was made before, unless that cancel
or close came from another thread between its mark and its call. A subscription `leaks` once it
is over (cancelled, handed, or made before a close that happened) while the fence or the overlay
still holds it, with nothing posted for it still to run.

`old_*` reaches E4's four round-4 faults; `new_safe` checks every state `New` reaches over every
interleaving of the two subscriptions' steps, cancels and closes from either thread, and finds no
illegal call and no leak; `new_*` drives the earlier traces and a page whose first open and retry
fail, each failure handed with a transition of its own.
-/

namespace Embedded.Lifetime

/-- What the application saw of one subscription. -/
structure Seen where
  before : Bool := false
  cancelled : Bool := false
  raced : Bool := false
  handed : Bool := false
  valued : Bool := false
  illegal : Bool := false
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

def Seen.late (s : Seen) (closed : Bool) : Bool :=
  s.illegal || (!s.raced && (s.cancelled || (closed && s.before)))

def Seen.hand (s : Seen) (closed : Bool) : Seen :=
  { s with handed := true, illegal := s.late closed }

def Seen.give (s : Seen) (closed : Bool) : Seen :=
  { s with valued := true, illegal := s.late closed }

/-- What one subscription, or the client, does. `Main` steps run on the main queue. -/
inductive Event where
  | admit (i : Fin 2)
  | init (i : Fin 2)
  | register (i : Fin 2)
  | fail (i : Fin 2)
  | deliver (i : Fin 2)
  | call (i : Fin 2)
  | update (i : Fin 2)
  | take (i : Fin 2)
  | emit (i : Fin 2)
  | cancel (i : Fin 2)
  | cancelMain (i : Fin 2)
  | runMain
  | close
  | closeMain
  | stopOne (i : Fin 2)
  deriving DecidableEq, Repr

def Fin2.set {α} (p : α × α) (i : Fin 2) (a : α) : α × α :=
  if i = 0 then (a, p.2) else (p.1, a)

def Fin2.get {α} (p : α × α) (i : Fin 2) : α :=
  if i = 0 then p.1 else p.2

namespace Old

inductive Phase where
  | unmade | joined | slotted | asked | queued | done
  deriving DecidableEq, Repr

inductive Slot where
  | unset | live | stopped
  deriving DecidableEq, Repr

structure Sub where
  phase : Phase := .unmade
  slot : Slot := .unset
  member : Bool := false
  registered : Bool := false
  detached : Bool := false
  seen : Seen := {}
  deriving DecidableEq, Repr

/-- `posted`: the main queue's blocks in order, each registering (`true`) or unregistering a
subscription with the overlay. -/
structure State where
  fence : Bool := true
  closed : Bool := false
  subs : Sub × Sub := ({}, {})
  posted : List (Fin 2 × Bool) := []
  deriving DecidableEq, Repr

def State.sub (s : State) (i : Fin 2) : Sub := Fin2.get s.subs i

def State.put (s : State) (i : Fin 2) (u : Sub) : State := { s with subs := Fin2.set s.subs i u }

/-- One step of the old rule, `none` where it does not apply. -/
def step (s : State) : Event → Option State
  | .admit i =>
    let u := s.sub i
    if u.phase = .unmade then
      some (s.put i { u with phase := .joined, member := s.fence, seen := { u.seen with before := s.fence } })
    else none
  | .init i =>
    let u := s.sub i
    if u.phase = .joined then some (s.put i { u with phase := .slotted, slot := .live }) else none
  | .register i =>
    let u := s.sub i
    if u.phase = .slotted then
      some { s.put i { u with phase := .asked } with posted := s.posted ++ [(i, true)] }
    else none
  | .runMain =>
    match s.posted with
    | [] => none
    | (i, reg) :: rest =>
      let u := s.sub i
      some { s.put i { u with registered := reg } with posted := rest }
  | .fail i =>
    let u := s.sub i
    if u.phase = .asked then some (s.put i { u with phase := .queued }) else none
  | .deliver i =>
    let u := s.sub i
    if u.phase = .queued then
      if u.slot = .live then
        let seen := u.seen.hand s.closed
        some (s.put i { u with phase := .done, slot := .stopped, member := false, registered := false, seen })
      else some (s.put i { u with phase := .done })
    else none
  | .cancel i =>
    let u := s.sub i
    if u.phase = .unmade || u.seen.cancelled then none
    else if u.phase = .slotted then
      some (s.put i { u with phase := .done, seen := { u.seen with cancelled := true } })
    else
      let phase := if u.phase = .queued then Phase.queued else Phase.done
      let seen := { u.seen with cancelled := true }
      some { s.put i { u with slot := .stopped, member := false, phase, seen } with
        posted := s.posted ++ [(i, false)] }
  | .close =>
    if s.closed then none
    else
      let detach := fun (u : Sub) => { u with member := false, detached := u.member }
      some { s with fence := false, closed := true, subs := (detach s.subs.1, detach s.subs.2) }
  | .stopOne i =>
    let u := s.sub i
    if u.detached then some (s.put i { u with detached := false, slot := .stopped, registered := false })
    else none
  | _ => none

def run (s : State) : List Event → Option State
  | [] => some s
  | e :: es => (step s e).bind (run · es)

def leaks (s : State) (i : Fin 2) : Bool :=
  let u := s.sub i
  let over := u.seen.cancelled || u.seen.handed || u.phase = .done || (s.closed && u.seen.before)
  over && !(s.posted.any (·.1 = i)) && !u.detached && (u.member || u.registered)

def illegal (s : State) : Bool := s.subs.1.seen.illegal || s.subs.2.seen.illegal

/-- E4 round 4, Kotlin `Subscription.kt:68-94`: the subscription joins the fence before its slot
is set, close stops it, setting the slot revives it, and its failure is handed after close. -/
theorem old_revived :
    ((run {} [.admit 0, .close, .stopOne 0, .init 0, .register 0, .fail 0, .deliver 0]).map
      illegal) = some true := by decide

/-- E4 round 4, Kotlin `:40`: a cancel before the try bypasses the finally, and the fence keeps
the subscription. -/
theorem old_retained :
    ((run {} [.admit 0, .init 0, .cancel 0]).map (leaks · 0)) = some true := by decide

/-- E4 round 4, Swift `ConvexMobile.swift:500-510`: close stops the subscription after it joined
and before it posted its registration; the stop unregisters at once, then the registration lands,
and the overlay keeps a stopped subscription. -/
theorem old_overtaken :
    ((run {} [.admit 0, .init 0, .close, .stopOne 0, .register 0, .runMain]).map (leaks · 0)) =
      some true := by decide

/-- E4 round 4, both `Fence.close` loops: close detaches both, stops the first, and the second's
queued failure is handed after close. -/
theorem old_unfenced :
    ((run {} [.admit 0, .init 0, .register 0, .runMain, .fail 0,
      .admit 1, .init 1, .register 1, .runMain, .fail 1,
      .close, .stopOne 0, .deliver 1]).map illegal) = some true := by decide

end Old

namespace New

inductive Phase where
  | unmade | asked | queued | marked | done
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

/-- The client's one state: the ids it holds. Open, they are the admitted subscriptions, each
registered with the overlay; closed, they are the subscriptions it is refusing. -/
structure Client where
  closed : Bool := false
  held : Bool × Bool := (false, false)
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

/-- `busy`: whether a main-queue block is between a delivery's mark and its call. -/
structure State where
  client : Client := {}
  phases : Phase × Phase := (.unmade, .unmade)
  seen : Seen × Seen := ({}, {})
  busy : Bool := false
  /-- How many transitions the client published: a block that called a sink publishes one. -/
  transitions : Nat := 0
  /-- The latest value each subscription holds for its collector, not yet taken. -/
  buffers : Bool × Bool := (false, false)
  /-- Whether each collector took a value under the lock and has not yet emitted it. -/
  takes : Bool × Bool := (false, false)
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

def State.phase (s : State) (i : Fin 2) : Phase := Fin2.get s.phases i
def State.saw (s : State) (i : Fin 2) : Seen := Fin2.get s.seen i
def State.holds (s : State) (i : Fin 2) : Bool := Fin2.get s.client.held i
def State.buffered (s : State) (i : Fin 2) : Bool := Fin2.get s.buffers i
def State.drawn (s : State) (i : Fin 2) : Bool := Fin2.get s.takes i

def State.with (s : State) (i : Fin 2) (p : Phase) (v : Seen) (h : Bool) : State :=
  let client := { s.client with held := Fin2.set s.client.held i h }
  { s with client, phases := Fin2.set s.phases i p, seen := Fin2.set s.seen i v }

/-- A cancel or close that lands while `i`'s call or emit is pending races it. -/
def State.race (s : State) (i : Fin 2) : Seen :=
  if s.phase i = .marked || s.drawn i then { s.saw i with raced := true } else s.saw i

/-- `fence`: cancel and close discard the values buffered for the collectors they end. -/
def State.cancelled (fence : Bool) (s : State) (i : Fin 2) : Option State :=
  if s.phase i = .unmade || (s.saw i).cancelled then none
  else
    let t := s.with i (s.phase i) { s.race i with cancelled := true } false
    some { t with buffers := if fence then Fin2.set s.buffers i false else s.buffers }

def State.closed (fence : Bool) (s : State) : Option State :=
  if s.client.closed then none
  else
    let client := { closed := true, held := (false, false) }
    some { s with client, seen := (s.race 0, s.race 1),
                  buffers := if fence then (false, false) else s.buffers }

/-- One transition. An admission against a closed client holds the id as refused and queues its
`EMBEDDED_CLOSED`; the open's failure queues a block; the block marks only an id the state holds,
in the transition that drops it, then calls the sink; cancel drops the id; close swaps the open
state for a closed one holding nothing. Main-queue steps wait while a block runs. An update, a main-queue block, buffers
the latest value only for an id the open state holds; the collector takes it under the lock only
while the state holds its id, then emits it outside the lock; the failure's call hands a value
still buffered before the failure, in its one transition. -/
def step (fence : Bool) (s : State) : Event → Option State
  | .admit i =>
    if s.phase i = .unmade then
      let v := { s.saw i with before := !s.client.closed }
      some (s.with i (if s.client.closed then .queued else .asked) v true)
    else none
  | .fail i => if s.phase i = .asked then some (s.with i .queued (s.saw i) (s.holds i)) else none
  | .deliver i =>
    if s.phase i = .queued && !s.busy then
      if s.holds i then some { s.with i .marked (s.saw i) false with busy := true }
      else some (s.with i .done (s.saw i) false)
    else none
  | .call i =>
    if s.phase i = .marked then
      let t := s.with i .done ((s.saw i).hand s.client.closed) false
      some { t with busy := false, transitions := s.transitions + 1, buffers := Fin2.set s.buffers i false }
    else none
  | .update i =>
    if !s.busy && !s.client.closed && s.holds i && (s.phase i = .asked || s.phase i = .queued) then
      some { s with buffers := Fin2.set s.buffers i true }
    else none
  | .take i =>
    if s.buffered i && !s.drawn i && (!fence || s.holds i) then
      some { s with buffers := Fin2.set s.buffers i false, takes := Fin2.set s.takes i true }
    else none
  | .emit i =>
    if s.drawn i then
      some { s with seen := Fin2.set s.seen i ((s.saw i).give s.client.closed),
                    takes := Fin2.set s.takes i false }
    else none
  | .cancel i => s.cancelled fence i
  | .cancelMain i => if s.busy then none else s.cancelled fence i
  | .close => s.closed fence
  | .closeMain => if s.busy then none else s.closed fence
  | _ => none

def runWith (fence : Bool) (s : State) : List Event → Option State
  | [] => some s
  | e :: es => (step fence s e).bind (runWith fence · es)

def run : State → List Event → Option State := runWith true

def events : List Event :=
  [.admit 0, .admit 1, .fail 0, .fail 1, .deliver 0, .deliver 1, .call 0, .call 1,
   .cancel 0, .cancel 1, .cancelMain 0, .cancelMain 1, .close, .closeMain]

/-- One subscription's whole life with its collector's buffer, beside cancel and close from
either thread. -/
def buffered : List Event :=
  [.admit 0, .fail 0, .deliver 0, .call 0, .cancel 0, .cancelMain 0, .close, .closeMain,
   .update 0, .take 0, .emit 0]

/-- Over, yet the client still holds the id (and so the overlay its sink), or a value buffered
for it outside the failure's own transition. -/
def leaks (s : State) (i : Fin 2) : Bool :=
  let v := s.saw i
  (v.cancelled || v.handed || (s.client.closed && v.before)) &&
    (s.holds i || (s.buffered i && s.phase i ≠ .marked))

def bad (s : State) : Bool :=
  (s.saw 0).illegal || (s.saw 1).illegal || leaks s 0 || leaks s 1

theorem run_eq (s : State) (es : List Event) : run s es = es.foldlM (step true) s := by
  unfold run
  induction es generalizing s with
  | nil => rfl
  | cons e es ih => simp only [runWith, List.foldlM_cons]; cases step true s e <;> simp [ih]

/-- Spreads the states the search files; equal states have equal keys. -/
def State.mix (s : State) : Nat :=
  let phase : Phase → Nat := fun
    | .unmade => 0 | .asked => 1 | .queued => 2 | .marked => 3 | .done => 4
  let seen (v : Seen) : Nat :=
    [v.before, v.cancelled, v.raced, v.handed, v.valued, v.illegal].foldl
      (fun h b => h * 2 + if b then 1 else 0) 0
  [s.client.closed, s.client.held.1, s.client.held.2, s.busy, s.buffers.1, s.buffers.2, s.takes.1,
      s.takes.2].foldl (fun h b => h * 2 + if b then 1 else 0)
    (phase s.phases.1 + 5 * (phase s.phases.2 + 5 * (seen s.seen.1 + 64 * (seen s.seen.2 +
      64 * s.transitions))))

/-- Only another thread races a call: a cancel or close on the main queue never lands between a
delivery's mark and its call. -/
def mainNeverRaces (s : State) : Bool :=
  !s.busy || [Event.cancelMain 0, .cancelMain 1, .closeMain, .deliver 0, .deliver 1].all (step true s · = none)

/-- Closed ends empty: once nothing is queued or being called, a closed client holds no id, so it
keeps nothing of a subscription that is gone. -/
def drains (s : State) : Bool :=
  !s.client.closed || [0, 1].any (fun (i : Fin 2) => s.phase i = .queued || s.phase i = .marked) ||
    (s.client.held = (false, false) && s.buffers = (false, false))

/-- Wherever a subscription the client holds has its failure queued, its block marks it and calls
the sink with one transition, so a list that reads its pages at transitions leaves loading. -/
def transitions (s : State) : Bool :=
  [0, 1].all fun (i : Fin 2) => !(s.phase i = .queued && s.holds i && !s.busy) ||
    (((step true s (.deliver i)).bind (step true · (.call i))).map fun t =>
      (t.saw i).handed && t.transitions = s.transitions + 1) = some true

/-- What every reachable state holds to. -/
def holds (s : State) : Bool := !bad s && mainNeverRaces s && drains s && transitions s

closed_states interleaved : State by State.mix, step true, events, holds from {}

/-- Every interleaving: no state it reaches calls a sink after a cancel or a close that did not
race it from another thread or keeps a finished subscription, none lets a main-queue step into a
block between its mark and its call, a closed and idle client holds no id, and a held
subscription's queued failure is handed with one transition. -/
theorem new_safe (es : List Event) (within : ∀ e ∈ es, e ∈ events) (s : State)
    (ran : run {} es = some s) : holds s = true :=
  Embedded.Closed.every_run State.mix (step true) events interleaved {} (by decide +kernel)
    interleaved.closed es within s (run_eq .. ▸ ran)

/-- A page's first open fails, then its retry (a new subscription) fails: each failure is handed
in a transition of its own. -/
theorem new_page_fails :
    ((run {} [.admit 0, .fail 0, .deliver 0, .call 0, .admit 1, .fail 1, .deliver 1, .call 1]).map
      fun s => (s.saw 0).handed && (s.saw 1).handed && s.transitions = 2) = some true := by decide

/-- A failure queued, then the subscription cancelled: nothing is handed. -/
theorem new_cancel_after_enqueue :
    ((run {} [.admit 0, .fail 0, .cancel 0, .deliver 0]).map fun s => (s.saw 0).handed) =
      some false := by decide

/-- A failure queued, then close: nothing is handed. -/
theorem new_close_after_enqueue :
    ((run {} [.admit 0, .fail 0, .close, .deliver 0]).map fun s => (s.saw 0).handed) =
      some false := by decide

/-- Close while the watch opens, its failure queued after: nothing is handed. -/
theorem new_close_while_opening :
    ((run {} [.admit 0, .close, .fail 0, .deliver 0]).map fun s => (s.saw 0).handed) =
      some false := by decide

/-- A subscription made after close hears its refusal, and its id leaves the closed state. -/
theorem new_subscribe_after_close :
    ((run {} [.close, .admit 0, .deliver 0, .call 0]).map fun s =>
      (s.saw 0).handed && !(s.saw 0).illegal && !s.holds 0) = some true := by decide

/-- A refused subscription cancelled before its refusal runs leaves the closed state too. -/
theorem new_refused_cancelled :
    ((run {} [.close, .admit 0, .cancel 0, .deliver 0]).map fun s =>
      !(s.saw 0).handed && !s.holds 0) = some true := by decide

/-- E4's close case with two subscribers: nothing is handed once close swapped the state. -/
theorem new_unfenced :
    ((run {} [.admit 0, .fail 0, .admit 1, .fail 1, .close, .deliver 0, .deliver 1]).map
      fun s => (s.saw 0).handed || (s.saw 1).handed) = some false := by decide

/-- E4's overtaken registration: close lands right after admission, which registered with the
overlay in the same transition, so close drops the registration and nothing lands after it. -/
theorem new_overtaken :
    ((run {} [.admit 0, .closeMain, .fail 0, .deliver 0]).map fun s =>
      !s.holds 0 && !(s.saw 0).handed) = some true := by decide

/-- A cancel from another thread between a mark and its call: the call already under way still
runs, as the platforms allow, and is the only one. -/
theorem new_raced :
    ((run {} [.admit 0, .fail 0, .deliver 0, .cancel 0, .call 0]).map fun s =>
      (s.saw 0).handed && (s.saw 0).raced && !(s.saw 0).illegal) = some true := by decide

closed_states collected : State by State.mix, step true, buffered, holds from {}

/-- Every interleaving of one subscription's updates, takes and emits with its failure, cancels
and closes: no value or failure reaches the application after a cancel or close that did not
race it from another thread, and no closed, idle client keeps a buffered value. -/
theorem new_buffered_safe (es : List Event) (within : ∀ e ∈ es, e ∈ buffered) (s : State)
    (ran : run {} es = some s) : holds s = true :=
  Embedded.Closed.every_run State.mix (step true) buffered collected {} (by decide +kernel)
    collected.closed es within s (run_eq .. ▸ ran)

#guard (Embedded.Closed.reached State.mix (step true) events {}).size = 517
#guard (Embedded.Closed.reached State.mix (step true) buffered {}).size = 113

/-- 859ee39f's Kotlin collector: close leaves a buffered value in place and the collector takes
it without asking the state, so it emits after close. -/
theorem stale_buffered :
    ((runWith false {} [.admit 0, .update 0, .close, .take 0, .emit 0]).map fun s =>
      (s.saw 0).illegal) = some true := by decide

/-- Close discards the buffered value, and the collector takes nothing after it. -/
theorem new_buffered_close :
    ((run {} [.admit 0, .update 0, .close]).map fun s => !s.buffered 0) = some true ∧
    run {} [.admit 0, .update 0, .close, .take 0] = none := by decide

/-- Cancel discards the buffered value too. -/
theorem new_buffered_cancel :
    run {} [.admit 0, .update 0, .cancel 0, .take 0] = none := by decide

/-- A value taken, then a cancel from another thread before its emit: the emit under way runs. -/
theorem new_take_raced :
    ((run {} [.admit 0, .update 0, .take 0, .cancel 0, .emit 0]).map fun s =>
      (s.saw 0).valued && !(s.saw 0).illegal) = some true := by decide

/-- A failure that finds a value buffered hands it before the failure, in its one transition. -/
theorem new_kept :
    ((run {} [.admit 0, .update 0, .fail 0, .deliver 0, .call 0]).map fun s =>
      (s.saw 0).handed && !s.buffered 0 && s.transitions = 1) = some true := by decide

end New

end Embedded.Lifetime
