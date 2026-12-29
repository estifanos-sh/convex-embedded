/-! docs/spec/runtime/kernel.yaml, Mapped; docs/spec/sync/pages.yaml, Order;
docs/spec/storage/ids.md, Behind; docs/spec/fields/log.yaml, Unshown;
docs/spec/mutations/online.yaml, Roused; docs/spec/sync/peers.yaml, Waited -/
set_option maxRecDepth 100000
namespace Unsettled

inductive Read where
  | closed
  | unsettled (push : Nat)
  | asked (early : Bool)
  | answered (early : Bool)
  deriving DecidableEq, Repr

/-- `main`: 9712d6da62. `parked`: this design. `deaf`: without the rouse. `counted`: a `shown`
wait counts a parked read. -/
inductive Design where
  | main | parked | deaf | counted
  deriving DecidableEq, Repr

/-- `keys`: docs/spec/fields/log.yaml, Unshown. `shown`: docs/spec/sync/peers.yaml, Waited. -/
inductive Need where
  | keys (q : Bool)
  | shown (q : Bool)
  deriving DecidableEq, Repr

structure World where
  settled : Nat
  needs : Option Need
  first : Read
  second : Read
  deriving DecidableEq, Repr

def World.read (w : World) (q : Bool) : Read := if q then w.second else w.first

def World.put (w : World) (q : Bool) (r : Read) : World :=
  if q then { w with second := r } else { w with first := r }

inductive Event where
  | watch (q : Bool) (names : Option Nat)
  | settle
  | need (n : Need)
  | rouse
  | answer (q : Bool)
  deriving DecidableEq, Repr

def promote (front : Nat) : Read → Read
  | .unsettled p => if p = front then .asked false else .unsettled p
  | r => r

def ready (d : Design) (w : World) : Bool :=
  match w.needs with
  | none => true
  | some (.keys q) => w.read q == .answered false || w.read q == .answered true
  | some (.shown q) =>
    match w.read q with
    | .asked _ => false
    | .unsettled _ => d != .counted
    | .closed | .answered _ => true

def step (d : Design) (w : World) : Event → World
  | .watch q names =>
    match w.read q, names with
    | .closed, some p =>
      if w.settled ≤ p then
        (match d with
          | .main => w.put q (.asked true)
          | .parked | .deaf | .counted => w.put q (.unsettled p))
      else w.put q (.asked false)
    | .closed, none => w.put q (.asked false)
    | _, _ => w
  | .settle =>
    if decide (w.settled < 2) && ready d w then
      { settled := w.settled + 1, needs := none,
        first := promote w.settled w.first, second := promote w.settled w.second }
    else w
  | .need n => if decide (w.settled < 2) && w.needs.isNone then { w with needs := some n } else w
  | .rouse =>
    match w.needs with
    | none | some (.shown _) => w
    | some (.keys q) =>
      match w.read q, d with
      | .closed, _ => w.put q (.asked false)
      | .unsettled _, .parked | .unsettled _, .counted => w.put q (.asked true)
      | _, _ => w
  | .answer q =>
    match w.read q with
    | .asked early => w.put q (.answered early)
    | _ => w

def reads : List Read :=
  [.closed, .unsettled 0, .unsettled 1, .asked false, .asked true, .answered false, .answered true]

def needs : List (Option Need) :=
  [none, some (.keys false), some (.keys true), some (.shown false), some (.shown true)]

def worlds : List World :=
  [0, 1, 2].flatMap fun s => needs.flatMap fun n =>
    reads.flatMap fun a => reads.map fun b => ⟨s, n, a, b⟩

def moves : List Event := [.settle, .rouse, .answer false, .answer true]

def events : List Event :=
  moves ++ [.need (.keys false), .need (.keys true), .need (.shown false), .need (.shown true)] ++
    ([false, true].flatMap fun q => [none, some 0, some 1].map fun n => Event.watch q n)

def rank : Read → Nat
  | .answered _ => 0
  | .asked _ => 1
  | .closed | .unsettled _ => 2

def left (w : World) : Nat :=
  3 * (2 - w.settled) + (match w.needs with
    | none => 0
    | some (.keys q) | some (.shown q) => rank (w.read q))

example : worlds.length = 735 := by decide

/-- docs/spec/storage/ids.md, Behind -/
example : (step .main (step .main ⟨0, none, .closed, .closed⟩ (.watch false (some 0)))
    (.answer false)).first = .answered true := by decide

example : (step .parked ⟨0, none, .closed, .closed⟩ (.watch false (some 0))).first = .unsettled 0
    ∧ (step .parked ⟨0, none, .unsettled 0, .closed⟩ (.answer false)).first = .unsettled 0
    ∧ (step .parked ⟨0, none, .unsettled 0, .closed⟩ .settle).first = .asked false := by decide

theorem deaf_deadlocks :
    (∀ e ∈ moves, step .deaf ⟨0, some (.keys false), .unsettled 0, .closed⟩ e
      = ⟨0, some (.keys false), .unsettled 0, .closed⟩) ∧
    (∀ e ∈ moves, step .deaf ⟨0, some (.keys false), .unsettled 1, .closed⟩ e
      = ⟨0, some (.keys false), .unsettled 1, .closed⟩) := by decide

theorem counted_deadlocks :
    (∀ e ∈ moves, step .counted ⟨0, some (.shown false), .unsettled 0, .closed⟩ e
      = ⟨0, some (.shown false), .unsettled 0, .closed⟩) ∧
    (∀ e ∈ moves, step .counted ⟨0, some (.shown false), .unsettled 1, .closed⟩ e
      = ⟨0, some (.shown false), .unsettled 1, .closed⟩) := by decide

theorem progress : ∀ w ∈ worlds, w.settled < 2 →
    ∃ e ∈ moves, left (step .parked w e) < left w := by decide

def sound (w : World) : Bool :=
  [w.first, w.second].all fun r =>
    match r with
    | .unsettled p => w.settled ≤ p && p < 2
    | _ => true

theorem sound_kept : ∀ w ∈ worlds, sound w = true →
    ∀ e ∈ events, sound (step .parked w e) = true := by decide

theorem none_left : ∀ w ∈ worlds, sound w = true → w.settled = 2 →
    ∀ q ∈ [false, true], w.read q ≠ .unsettled 0 ∧ w.read q ≠ .unsettled 1 := by decide

theorem settlement_asks : ∀ w ∈ worlds, ∀ q ∈ [false, true],
    w.read q = .unsettled w.settled → (step .parked w .settle).settled = w.settled + 1 →
      (step .parked w .settle).read q = .asked false := by decide

def early : Read → Bool
  | .asked true | .answered true => true
  | _ => false

theorem early_only_roused : ∀ w ∈ worlds, ∀ e ∈ events, e ≠ .rouse →
    ∀ q ∈ [false, true], early ((step .parked w e).read q) = true → early (w.read q) = true := by
  decide

end Unsettled
