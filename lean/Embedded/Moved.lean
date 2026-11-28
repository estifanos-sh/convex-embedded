/-!
# A placed record its author moved to a fresh writer

The executable model of `docs/spec/sync/peers.yaml, Moved` over one member and one
record of another member's: a count's +1, framed while its author pushed under its retired writer
as push 5, then moved by its author's rotation (`docs/spec/sync/reclaim.yaml, Rotate`) to its fresh
writer as push 0, which is where the deployment folds it. The member sees three events, in any
order:

- `place`: the frame arrives, naming the retired writer and push 5;
- `move`: the author's word of the move arrives over a link, naming that push the fresh writer's
  push 0 (kept, where the frame has not arrived, until it is placed);
- `land`: chunks carrying the +1 land, with the fresh writer's status showing push 0 folded.

A pending record is released at the transition whose status of the writer it is pending under
shows it folded, and the view is the landed count plus each record still pending. Under the old
rule, which kept a placed record under the writer its frame named, the record is never released:
every order ends showing 2 for one +1 (`old_stuck`, `old_doubles`). A link's move (`moved`) ends
every order at 1 (`moved_ends`) and shows no 2 where the move precedes the landing
(`moved_once`), but where the chunks land first it shows 2 until the move arrives (`moved_late`):
the link and the deployment are two channels no event orders.

The rule the member keeps (`succeeded`) reads the move from the deployment alone: the status
answer of the retired writer names the writer that succeeded it, the retired writer's push that
writer's push 0 took over (`from`), and that writer's own status, so the member re-keys a pending
record at or past `from` in the answer that names the successor. The landing's transition carries
that answer, for the member reads the retired writer's status while a record is pending under it,
so no order shows 2 and every order ends at 1 (`succeeded_once`, `succeeded_ends`,
`succeeded_late`), and the link's move changes no view (`succeeded_unlinked`). With the fresh
writer's admission (`admit`: its push logged, not yet folded, the successor named) as a fourth
event before the landing, none of the twelve orders shows 2 and each ends at 1
(`admitted_once`, `admitted_ends`).
-/

namespace Embedded.Moved

inductive Writer
  | retired
  | fresh
deriving DecidableEq, Repr

/-- The push the frame names, and the push the author's rotation moved it to. -/
def framed : Writer × Nat := (.retired, 5)
def pushed : Writer × Nat := (.fresh, 0)

/-- The retired writer's first push its successor took over: the successor's push 0. -/
def taken : Nat := 5

inductive Event
  | place
  | move
  | admit
  | land
deriving DecidableEq, Repr

/-- The rule a member places by: `old` keeps the frame's writer; `moved` re-keys on the link's
move; `succeeded` re-keys on the deployment's answer naming the successor. -/
inductive Rule
  | old
  | moved
  | succeeded
deriving DecidableEq, Repr

structure Member where
  pending : Option (Writer × Nat) := none
  placed : Bool := false
  heard : Bool := false
  named : Bool := false
  landed : Bool := false
deriving DecidableEq, Repr

def view (m : Member) : Nat :=
  (if m.landed then 1 else 0) + (if m.pending.isSome then 1 else 0)

/-- The status the landing carries is the fresh writer's: it releases a record pending there. -/
def release (m : Member) : Member :=
  if m.landed && m.pending == some pushed then { m with pending := none } else m

def rekey (k : Writer × Nat) : Writer × Nat := if k = framed then pushed else k

/-- A push of the retired writer at or past `taken` is its successor's, `taken` below it. -/
def succeed (k : Writer × Nat) : Writer × Nat :=
  if k.1 = .retired && taken ≤ k.2 then (.fresh, k.2 - taken) else k

/-- The retired writer's answer names its successor once the fresh writer is admitted. -/
def name (rule : Rule) (m : Member) : Member :=
  if rule = .succeeded then { m with named := true, pending := m.pending.map succeed } else m

def step (rule : Rule) (m : Member) : Event → Member
  | .place =>
    if m.placed then m
    else
      let key :=
        if rule = .moved && m.heard then pushed
        else if rule = .succeeded && m.named then succeed framed
        else framed
      release { m with pending := some key, placed := true }
  | .move =>
    match rule with
    | .moved => release { m with heard := true, pending := m.pending.map rekey }
    | _ => m
  | .admit => release (name rule m)
  | .land => release (name rule { m with landed := true })

/-- The views a member shows after each event of `trace`. -/
def shown (rule : Rule) (trace : List Event) : List Nat :=
  (trace.foldl (fun (acc : Member × List Nat) e =>
    let m := step rule acc.1 e
    (m, acc.2 ++ [view m])) ({}, [])).2

def final (rule : Rule) (trace : List Event) : Nat :=
  view (trace.foldl (step rule) {})

/-- Whether no `move` in `trace` changes the member's view. -/
def steady (rule : Rule) (trace : List Event) : Bool :=
  (trace.foldl (fun (acc : Member × Bool) e =>
    let m := step rule acc.1 e
    (m, acc.2 && (e != .move || view m == view acc.1))) ({}, true)).2

/-- Every order of the three events. -/
def orders : List (List Event) :=
  [[.place, .move, .land], [.place, .land, .move], [.move, .place, .land],
   [.move, .land, .place], [.land, .place, .move], [.land, .move, .place]]

/-- Every order of the four events in which the fresh writer's admission precedes its landing. -/
def admitted : List (List Event) :=
  [[.place, .move, .admit, .land], [.place, .admit, .move, .land], [.place, .admit, .land, .move],
   [.move, .place, .admit, .land], [.move, .admit, .place, .land], [.move, .admit, .land, .place],
   [.admit, .place, .move, .land], [.admit, .move, .place, .land], [.admit, .move, .land, .place],
   [.admit, .place, .land, .move], [.admit, .land, .place, .move], [.admit, .land, .move, .place]]

/-- Whether the move reaches the member before the landing in `trace`. -/
def early : List Event → Bool
  | [] => false
  | .move :: _ => true
  | .land :: _ => false
  | _ :: rest => early rest

theorem old_stuck : orders.all (fun t => final .old t == 2) = true := by decide

theorem old_doubles : shown .old [.place, .move, .land] = [1, 1, 2] := by decide

theorem moved_ends : orders.all (fun t => final .moved t == 1) = true := by decide

theorem moved_once :
    orders.all (fun t => !early t || !(shown .moved t).contains 2) = true := by decide

theorem moved_late : shown .moved [.place, .land, .move] = [1, 2, 1] := by decide

theorem succeeded_once : orders.all (fun t => !(shown .succeeded t).contains 2) = true := by
  decide

theorem succeeded_ends : orders.all (fun t => final .succeeded t == 1) = true := by decide

theorem succeeded_late : shown .succeeded [.place, .land, .move] = [1, 1, 1] := by decide

theorem succeeded_unlinked :
    (orders.all (steady .succeeded) && admitted.all (steady .succeeded)) = true := by decide

theorem admitted_once : admitted.all (fun t => !(shown .succeeded t).contains 2) = true := by
  decide

theorem admitted_ends : admitted.all (fun t => final .succeeded t == 1) = true := by decide

end Embedded.Moved
