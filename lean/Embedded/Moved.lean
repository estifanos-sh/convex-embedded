/-!
# A placed record its author moved to a fresh writer

The executable model of `docs/spec/sync/peers.yaml, Moved` over one member and one
record of another member's: a count's +1, framed while its author pushed under its retired writer
as push 5, then moved by its author's rotation (`docs/spec/sync/reclaim.yaml, Rotate`) to its fresh
writer as push 0, which is where the deployment folds it. The member sees three events, in any
order:

- `place`: the frame arrives, naming the retired writer and push 5;
- `move`: the author's move arrives, naming that push the fresh writer's push 0 (kept, where the
  frame has not arrived, until it is placed);
- `land`: chunks carrying the +1 land, with the fresh writer's status showing push 0 folded.

A pending record is released at the transition whose status of the writer it is pending under
shows it folded, and the view is the landed count plus each record still pending. Under the old
rule, which kept a placed record under the writer its frame named, the record is never released:
every order ends showing 2 for one +1 (`old_stuck`, `old_doubles`). Under the move, every order
ends showing 1 (`moved_ends`), and every order in which the move reaches the member before the
landing never shows 2 (`moved_once`). The order in which the chunks land before the move shows 2
until the move arrives (`moved_late`): the link and the deployment are two channels, and only the
author's word names the fresh push, so that order is bounded by the move's arrival, not by the
session's close.
-/

namespace Embedded.Moved

inductive Writer
  | retired
  | fresh
deriving DecidableEq, Repr

/-- The push the frame names, and the push the author's rotation moved it to. -/
def framed : Writer × Nat := (.retired, 5)
def pushed : Writer × Nat := (.fresh, 0)

inductive Event
  | place
  | move
  | land
deriving DecidableEq, Repr

/-- The rule a member places by: `old` keeps the frame's writer; `moved` re-keys on the move. -/
inductive Rule
  | old
  | moved
deriving DecidableEq, Repr

structure Member where
  pending : Option (Writer × Nat) := none
  placed : Bool := false
  heard : Bool := false
  landed : Bool := false
deriving DecidableEq, Repr

def view (m : Member) : Nat :=
  (if m.landed then 1 else 0) + (if m.pending.isSome then 1 else 0)

/-- The status the landing carries is the fresh writer's: it releases a record pending there. -/
def release (m : Member) : Member :=
  if m.landed && m.pending == some pushed then { m with pending := none } else m

def rekey (k : Writer × Nat) : Writer × Nat := if k = framed then pushed else k

def step (rule : Rule) (m : Member) : Event → Member
  | .place =>
    if m.placed then m
    else
      let key := if rule = .moved && m.heard then pushed else framed
      release { m with pending := some key, placed := true }
  | .move =>
    match rule with
    | .old => m
    | .moved => release { m with heard := true, pending := m.pending.map rekey }
  | .land => release { m with landed := true }

/-- The views a member shows after each event of `trace`. -/
def shown (rule : Rule) (trace : List Event) : List Nat :=
  (trace.foldl (fun (acc : Member × List Nat) e =>
    let m := step rule acc.1 e
    (m, acc.2 ++ [view m])) ({}, [])).2

def final (rule : Rule) (trace : List Event) : Nat :=
  view (trace.foldl (step rule) {})

/-- Every order of the three events. -/
def orders : List (List Event) :=
  [[.place, .move, .land], [.place, .land, .move], [.move, .place, .land],
   [.move, .land, .place], [.land, .place, .move], [.land, .move, .place]]

/-- Whether the move reaches the member before the landing in `trace`. -/
def early : List Event → Bool
  | [] => false
  | .move :: _ => true
  | .land :: _ => false
  | .place :: rest => early rest

theorem old_stuck : orders.all (fun t => final .old t == 2) = true := by decide

theorem old_doubles : shown .old [.place, .move, .land] = [1, 1, 2] := by decide

theorem moved_ends : orders.all (fun t => final .moved t == 1) = true := by decide

theorem moved_once :
    orders.all (fun t => !early t || !(shown .moved t).contains 2) = true := by decide

theorem moved_late : shown .moved [.place, .land, .move] = [1, 2, 1] := by decide

end Embedded.Moved
