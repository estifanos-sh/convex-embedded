/-!
# A living page's old calls, handed to the core by two workers

The model of `docs/spec/runtime/tabs.yaml, Suspended` where a page comes back from the
back-forward cache as a new client: for one call its old client staged, its new worker and its old
client's carrier may each hand the call to the core, in any order and more than once. Each has a
provider of its own with the page's token source, and their reads may name different people.

A hand says whom the call was made as, call by call: a call made under the source still set, before
that source named anyone, says nothing and its provider's next read binds it (`sourced`); one whose
source has named someone names them (`subject`); one whose source is replaced, or made once that
source's first read failed, says `unnamed`, and is refused. The core takes the first hand: the call is
bound by that hand's provider alone, once, and every later hand joins it.

`Rule` makes two of these choices: whether a hand speaks for its call or for its whole attachment, and
whose read binds. `good` is the design. `Embedded.Carried` models a page that is gone.

Assumed: a port's messages keep their order, so the core hears a replaced source behind each hand
posted under it. An answer is one step, and where the store stands is not modelled
(`Embedded.Made`): a bound call may run whenever it is bound.
-/

namespace Embedded.Returned

inductive Person where
  | ada | bob
deriving DecidableEq, Repr

inductive Port where
  | worker | carrier
deriving DecidableEq, Repr

inductive Hand where
  | sourced | subject (p : Person) | unnamed
deriving DecidableEq, Repr

inductive Bound where
  | unread (of : Port) | to (p : Person)
deriving DecidableEq, Repr

structure Rule where
  /-- A hand speaks for its own call, never for its attachment's source. -/
  each : Bool
  /-- Only the read of the provider that handed the call first binds it. -/
  first : Bool
deriving DecidableEq, Repr

def good : Rule := ⟨true, true⟩

/-- What one port holds: a hand on its way, and whether the core heard its source replaced. -/
structure Side where
  posted : Option Hand := none
  heard : Bool := false
deriving DecidableEq, Repr

structure World where
  /-- The call was made once its source's first read had failed. -/
  late : Bool
  /-- The application has set another source since. -/
  replaced : Bool := false
  /-- Whom the page heard the call's source name. -/
  named : Option Person := none
  worker : Side := {}
  carrier : Side := {}
  bound : Option Bound := none
  /-- The first person the call was bound to. -/
  owner : Option Person := none
  receipt : Bool := false
  runs : Nat := 0
  refusals : Nat := 0
  /-- It came to be bound by the source that replaced its own. -/
  stolen : Bool := false
  /-- It was bound to one person and then to another. -/
  moved : Bool := false
deriving DecidableEq, Repr

def World.side (w : World) : Port → Side
  | .worker => w.worker
  | .carrier => w.carrier

def World.put (w : World) (at_ : Port) (s : Side) : World :=
  match at_ with
  | .worker => { w with worker := s }
  | .carrier => { w with carrier := s }

inductive Op where
  | post (at_ : Port)
  | take (at_ : Port)
  | read (at_ : Port) (p : Person)
  | replace
  | hear (at_ : Port)
  /-- The port's worker dies, and what it had posted with it; another opens with the source as it is. -/
  | die (at_ : Port)
  | run
deriving DecidableEq, Repr

def says (r : Rule) (w : World) : Hand :=
  if r.each then
    if w.late then .unnamed
    else match w.named with
      | some p => .subject p
      | none => if w.replaced then .unnamed else .sourced
  else .sourced

def refuse (w : World) : World :=
  { w with bound := none, receipt := true, refusals := w.refusals + 1 }

def bind (p : Person) (w : World) : World :=
  { w with
    bound := some (.to p), owner := w.owner.or (some p),
    moved := w.moved || (w.owner.isSome && w.owner != some p) }

def taken (r : Rule) (at_ : Port) (h : Hand) (w : World) : World :=
  if w.receipt || w.bound.isSome then w
  else match h with
    | .sourced => if r.each && (w.side at_).heard then refuse w
                  else { w with bound := some (.unread at_) }
    | .subject p => bind p w
    | .unnamed => refuse w

/-- The call waits on a read of this port's provider. -/
def awaits (r : Rule) (at_ : Port) (w : World) : Bool :=
  if r.first then w.bound == some (.unread at_) else w.bound.isSome

def step (r : Rule) (w : World) : Op → Option World
  | .post at_ => some (w.put at_ { w.side at_ with posted := some (says r w) })
  | .take at_ =>
    match (w.side at_).posted with
    | none => none
    | some h => some (taken r at_ h (w.put at_ { w.side at_ with posted := none }))
  | .read at_ p =>
    let w := if awaits r at_ w then
        { bind p w with stolen := w.stolen || (w.side at_).heard } else w
    some (if w.replaced || (w.side at_).heard then w else { w with named := w.named.or (some p) })
  | .replace => some { w with replaced := true }
  | .hear at_ =>
    if w.replaced ∧ (w.side at_).posted ≠ some .sourced then
      let w := if r.each && w.bound == some (.unread at_) then refuse w else w
      some (w.put at_ { w.side at_ with heard := true })
    else none
  | .die at_ =>
    let w := if w.bound == some (.unread at_) then refuse w else w
    some (w.put at_ { posted := none, heard := w.replaced })
  | .run =>
    match w.bound with
    | some (.to _) => some { w with bound := none, receipt := true, runs := w.runs + 1 }
    | _ => none

def start (late : Bool) : World := { late }

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

inductive Reach (r : Rule) : World → Prop where
  | start (late : Bool) : Reach r (start late)
  | step {w v : World} (o : Op) : Reach r w → step r w o = some v → Reach r v

/-! ## The design -/

def Inv (w : World) : Prop :=
  w.stolen = false ∧ w.moved = false ∧ w.runs + w.refusals ≤ 1 ∧
  (w.receipt = true ↔ w.runs + w.refusals = 1) ∧
  (w.bound.isSome = true → w.receipt = false) ∧
  (∀ p, w.bound = some (.to p) → w.owner = some p) ∧
  (w.owner.isSome = true → w.receipt = true ∨ w.bound = w.owner.map .to) ∧
  (w.worker.heard = true → w.replaced = true ∧ w.worker.posted ≠ some .sourced ∧
    w.bound ≠ some (.unread .worker)) ∧
  (w.carrier.heard = true → w.replaced = true ∧ w.carrier.posted ≠ some .sourced ∧
    w.bound ≠ some (.unread .carrier)) ∧
  (w.late = true → w.owner = none ∧ w.bound = none ∧
    (w.worker.posted = none ∨ w.worker.posted = some .unnamed) ∧
    (w.carrier.posted = none ∨ w.carrier.posted = some .unnamed))

theorem step_inv {w v : World} (i : Inv w) (o : Op) (h : step good w o = some v) : Inv v := by
  have inv : ∀ u : World, some u = some v → Inv u → Inv v := by
    intro u e j
    injection e with e
    exact e ▸ j
  obtain ⟨late, replaced, named, ⟨wp, wh⟩, ⟨cp, ch⟩, bound, owner, receipt, runs, refusals, stolen,
    moved⟩ := w
  rcases o with at_ | at_ | ⟨at_, p⟩ | _ | at_ | at_ | _ <;> (try cases at_) <;>
    rcases bound with _ | ⟨⟨_ | _⟩ | _⟩ <;>
    simp [step, says, taken, awaits, bind, refuse, good, World.side, World.put] at h <;>
    (repeat' split at h) <;> (try contradiction) <;>
    (first | (refine inv _ h ?_) | (refine inv _ (congrArg some h) ?_) | (refine inv _ (congrArg some h.2) ?_)) <;>
    cases owner <;> simp [Inv] at i ⊢ <;> grind

theorem reach_inv {w : World} (h : Reach good w) : Inv w := by
  induction h with
  | start l => cases l <;> simp [Inv, start]
  | step o _ e ih => exact step_inv ih o e

/-- The source that replaced its own never binds it. -/
theorem own {w : World} (h : Reach good w) : w.stolen = false := (reach_inv h).1

/-- Whatever its two providers' reads name, it is bound to one person. -/
theorem one {w : World} (h : Reach good w) : w.moved = false := (reach_inv h).2.1

/-- However often and by whichever worker it is handed, it runs once or is refused once. -/
theorem once {w : World} (h : Reach good w) : w.runs + w.refusals ≤ 1 := (reach_inv h).2.2.1

/-- Made once its source's first read had failed, no later read names it. -/
theorem late {w : World} (h : Reach good w) (l : w.late = true) : w.owner = none :=
  ((reach_inv h).2.2.2.2.2.2.2.2.2 l).1

/-! ## Traces -/

/-- Handed by the carrier, then by the page's worker, whose read names Bob first: it waits for the
carrier's read and runs once, as Ada. -/
example : (trace good (start false) [.post .carrier, .take .carrier, .post .worker, .take .worker,
      .read .worker .bob, .read .carrier .ada, .run]).map
    (fun w => (w.owner, w.runs, w.refusals)) = some (some .ada, 1, 0) := by decide

/-- The application sets another source before the lock is granted: refused, and never the next
person's. -/
example : (trace good (start false) [.replace, .hear .worker, .post .carrier, .take .carrier,
      .hear .carrier, .read .carrier .bob]).map
    (fun w => (w.owner, w.runs, w.refusals)) = some (none, 0, 1) := by decide

/-- Its source had named Ada before it was replaced: it runs as hers. -/
example : (trace good (start false) [.read .worker .ada, .replace, .post .carrier, .hear .carrier,
      .take .carrier, .read .carrier .bob, .run]).map
    (fun w => (w.owner, w.runs)) = some (some .ada, 1) := by decide

/-- Judged by its attachment's source, Ada's call runs as the Bob who signed in since. -/
example : (trace { good with each := false } (start false) [.replace, .hear .carrier,
      .post .carrier, .take .carrier, .read .carrier .bob, .run]).map
    (fun w => (w.stolen, w.runs)) = some (true, 1) := by decide

/-- Bound by whichever read ends, it moves from one person to another. -/
example : (trace { good with first := false } (start false) [.post .carrier, .take .carrier,
      .post .worker, .take .worker, .read .worker .bob, .read .carrier .ada]).map
    World.moved = some true := by decide

end Embedded.Returned
