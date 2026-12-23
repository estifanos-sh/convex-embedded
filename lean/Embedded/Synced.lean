/-!
# A carried call waits for its session to sync past its connect

The model of `docs/spec/fields/sealed.yaml, Unkeyed` for a call a reset's emptying reopen carries
(sync/reset.md, Carried). Today the reopen dispatches it before any watch answers again, so a
sealed call reads an empty membership and its throw is final for a member (`today_denies`).

The rule (`step`): a carried call is dispatched once the first session after its reopen has synced
past its connect: the sync client's `older_queries`, the session's query set at connect, drained by
each query's update, failure, removal or drop, is empty, and the identity the session runs as is
confirmed. That is Convex's own "synced past last reconnect", one session's state, so nothing
records which watches the reopen carried. Replayed mutations are left out: a push the call's own
device laid behind it (fields/disclosure.yaml, Behind) is sent only once the call settles, so
waiting on it would make the call wait on itself (`mutations_self`). Dispatch then decides the
call as it does today: a run that holds the membership commits; one that throws is the
deployment's when the call is plain (mutations/online.yaml, Deployment) and final when it is
sealed, since a sealed call is never handed to the deployment. A final denial of a carried call
keeps a `rejected` revision of the call (mutations/revisions.yaml, Called), so its maker finds the
`NOT_FOUND` there.

The world: the call is sealed or plain, laid or held in memory, by a member or not, and the
membership row was, before the reset, under a live watch (watch 1), held only by a page the app
had closed (watches.yaml, Shown: an unsubscribed query keeps its rows), or never held. Watch 0 is
another live watch; watch 2 is one the app opens later. Histories are free sequences of events.

- `kept_unless`: a carried call that would have committed just before the reset commits after it,
  except a sealed call whose membership no live watch brings back: a page the app had closed, or
  a membership watch dropped or failed before it answered.
- `denied_kept`: every final denial keeps a `rejected` revision of the call.
- `ordered`: a call runs only in a turn whose session has synced, after that turn's rows landed.
- `early_denies`: dispatching before the turn's rows land denies a member.
- `ends`: once online, a connect, its confirmation and an answer of each live watch dispatch the
  call after any history, a second reset and a watch the app added or dropped included.
- `opened_delays_none`: a watch the app opens after the connect delays nothing.
- `mutations_self`: waiting on replayed mutations as well never dispatches the call.
- `cost`: each turn makes exactly one emptiness test, the same with one carried call or three.
-/

namespace Embedded.Synced

/-- Where the membership row stood before the reset. -/
inductive Where where
  | live
  | closed
  | never
deriving DecidableEq, Repr

/-- A world: whether the call is sealed, laid, by a member, where its membership stood, and how
many calls the reopen carried. -/
structure World where
  sealed : Bool
  laid : Bool
  member : Bool
  stood : Where
  calls : Nat := 1
deriving DecidableEq, Repr

/-- Where a carried call stands. -/
inductive Phase where
  | carried
  | committed
  | denied (kept : Bool)
  | unheld
deriving DecidableEq, Repr

/-- The session after the reopen: the queries of its connect not yet answered, and whether its
identity is confirmed. -/
structure Session where
  older : List Nat
  confirmed : Bool
deriving DecidableEq, Repr

/-- What a turn records, in order. -/
inductive Mark where
  | reopened
  | landed
  | ran
deriving DecidableEq, Repr

/-- One event. -/
inductive Event where
  | connect
  | confirm
  | answer (w : Nat)
  | fail (w : Nat)
  | drop (w : Nat)
  | opened
  | reset
  | offline
  | online
deriving DecidableEq, Repr

/-- The device: its session, live watches, the watches answered since the reopen, whether the
membership watch failed since then before answering, the carried calls, reachability, the marks,
the emptiness tests made, and whether a run was forwarded. -/
structure State where
  session : Option Session
  live : List Nat
  answered : List Nat
  failed : Bool
  calls : List Phase
  reachable : Bool
  marks : List Mark
  tests : Nat
deriving DecidableEq, Repr

/-- The membership watch. -/
def members : Nat := 1

/-- The device just after the reopen. -/
def State.open (W : World) : State :=
  ⟨none, if W.stood == .live then [0, members] else [0], [], false,
   List.replicate W.calls .carried, true, [.reopened], 0⟩

/-- The call's outcome had it run just before the reset. -/
def before (W : World) : Phase :=
  if W.member && W.stood != .never then .committed
  else if !W.sealed && W.member then .committed
  else .denied true

/-- Whether the session has synced past its connect. -/
def Session.synced (x : Session) : Bool := x.older.isEmpty && x.confirmed

/-- A carried call's run: committing where the membership row landed; a plain throw the
deployment's, which commits a member's; a sealed throw final. -/
def run (W : World) (s : State) : Phase :=
  if W.member && s.answered.contains members then .committed
  else if !W.sealed && W.member then .committed
  else .denied true

/-- The turn's one emptiness test, and the dispatch where it passes. -/
def settle (W : World) (s : State) : State :=
  let s := { s with tests := s.tests + 1 }
  match s.session with
  | some x =>
    if x.synced && s.calls.contains .carried then
      { s with calls := s.calls.map (fun p => if p == .carried then run W s else p),
               marks := s.marks ++ [Mark.ran] }
    else s
  | none => s

/-- Watch `w` leaves the session's connect set. -/
def State.drain (s : State) (w : Nat) : State :=
  { s with session := s.session.map fun x => { x with older := x.older.erase w } }

/-- An answer of watch `w`: its rows land, then it leaves the connect set. -/
def answer (s : State) (w : Nat) : State :=
  let s := { s with answered := if s.answered.contains w then s.answered else s.answered ++ [w],
                    marks := s.marks ++ [Mark.landed] }
  s.drain w

/-- The event, before the turn's settling. -/
def event (W : World) (s : State) : Event → State
  | .connect =>
    if s.reachable && s.session.isNone then { s with session := some ⟨s.live, false⟩ } else s
  | .confirm => { s with session := s.session.map fun x => { x with confirmed := true } }
  | .answer w => if s.session.isSome && s.live.contains w then answer s w else s
  | .fail w =>
    if s.session.isSome && s.live.contains w then
      { s.drain w with failed := s.failed || (w == members && !s.answered.contains w) }
    else s
  | .drop w =>
    if s.live.contains w then
      { s.drain w with live := s.live.erase w,
                       failed := s.failed || (w == members && !s.answered.contains w) }
    else s
  | .opened => if s.live.contains 2 then s else { s with live := s.live ++ [2] }
  | .reset =>
    { s with session := none, answered := [], failed := false, marks := s.marks ++ [Mark.reopened] }
  | .offline =>
    { s with reachable := false, session := none,
             calls := s.calls.map fun p =>
               if p == .carried && W.sealed && !W.laid then .unheld else p }
  | .online => { s with reachable := true }

/-- The rule's turn. -/
def step (W : World) (s : State) (e : Event) : State := settle W (event W s e)

/-- Dispatch before the turn's rows land: an answer's connect set drains and the turn settles
before its rows land. -/
def early (W : World) (s : State) : Event → State
  | .answer w =>
    if s.session.isSome && s.live.contains w then
      let s := settle W (s.drain w)
      { s with answered := s.answered ++ [w], marks := s.marks ++ [Mark.landed] }
    else settle W s
  | e => step W s e

/-- Today: the reopen dispatches its carried calls at once. -/
def today (W : World) (s : State) (e : Event) : State :=
  let s := event W s e
  if e == .reset then { s with calls := s.calls.map fun p => if p == .carried then run W s else p }
  else s

/-- Waiting on replayed mutations as well: a push laid behind the carried call is sent only once it
settles, so the session never syncs while the call waits. -/
def mutations (W : World) (s : State) (e : Event) : State :=
  let s := event W s e
  let pending := s.calls.contains .carried
  match s.session with
  | some x => if x.synced && !pending then settle W s else { s with tests := s.tests + 1 }
  | none => { s with tests := s.tests + 1 }

/-- Every step of a history from `s`. -/
def steps (next : State → Event → State) (s : State) : List Event → List (State × Event × State)
  | [] => []
  | e :: es => let s' := next s e; (s, e, s') :: steps next s' es

/-- The device after a history. -/
def after (next : State → Event → State) (s : State) (h : List Event) : State := h.foldl next s

/-- Every history of up to `n` events from `es`. -/
def histories (es : List Event) : Nat → List (List Event)
  | 0 => [[]]
  | n + 1 => [] :: es.flatMap fun e => (histories es n).map (e :: ·)

/-- The events the model checks. -/
def events : List Event :=
  [.connect, .confirm, .answer members, .fail members, .drop members, .opened, .reset, .offline]

/-- Every world of one carried call. -/
def worlds : List World :=
  [true, false].flatMap fun sealed => [true, false].flatMap fun laid =>
    [true, false].flatMap fun member => [Where.live, .closed, .never].map fun stood =>
      ⟨sealed, laid, member, stood, 1⟩

/-- Back online: a connect, its confirmation, and an answer of each watch. -/
def drain : List Event := [.online, .connect, .confirm, .answer 0, .answer members, .answer 2]

/-- A carried call's phase after a history and the drain. -/
def settled (W : World) (h : List Event) : State := after (step W) (State.open W) (h ++ drain)

/-- A sealed call by a member whose live watch held the membership. -/
def member : World := ⟨true, true, true, .live, 1⟩

/-- Today a member's sealed carried call is denied. -/
theorem today_denies :
    (after (today member) (State.open member) [.reset]).calls == [.denied true] := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- A carried call that would have committed just before the reset commits after it, unless it is
sealed and no live watch brings its membership back: a page the app had closed, or a membership
watch dropped or failed before it answered. A memory call refused offline is today's `UNHELD`. -/
theorem kept_unless :
    worlds.all fun W => (histories events 3).all fun h =>
      let s := settled W h
      before W != .committed || s.calls == [.committed] || s.calls == [.unheld] ||
        (W.sealed && (W.stood == .closed || !s.live.contains members || s.failed)) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- Every final denial keeps a `rejected` revision of the call. -/
theorem denied_kept :
    worlds.all fun W => (histories events 3).all fun h =>
      (settled W h).calls.all fun p => p != .denied false := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- A call runs only in a turn whose session has synced, and after that turn's rows landed. -/
theorem ordered :
    worlds.all fun W => (histories events 3).all fun h =>
      (steps (step W) (State.open W) (h ++ drain)).all fun (s, e, s') =>
        !(s'.marks.length > s.marks.length && s'.marks.getLast? == some .ran) ||
          (s'.session.any Session.synced &&
            match e with
            | .answer _ => s'.marks.dropLast.getLast? == some .landed
            | _ => true) := by
  decide +kernel

/-- Dispatching before the turn's rows land denies a member. -/
theorem early_denies :
    (after (early member) (State.open member)
      [.connect, .confirm, .answer 0, .answer members]).calls == [.denied true] := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- Once online, a connect, its confirmation and an answer of each live watch dispatch the call
after any history, a second reset and a watch added or dropped included. -/
theorem ends :
    worlds.all fun W => (histories events 3).all fun h =>
      !(settled W h).calls.contains .carried := by
  decide +kernel

/-- A watch the app opens after the connect delays nothing. -/
theorem opened_delays_none :
    (after (step member) (State.open member)
      [.connect, .opened, .confirm, .answer 0, .answer members]).calls == [.committed] := by
  decide +kernel

/-- Waiting on replayed mutations as well never dispatches the call. -/
theorem mutations_self :
    worlds.all fun W => (after (mutations W) (State.open W) drain).calls.contains .carried := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- Each turn makes exactly one emptiness test, the same with one carried call or three. -/
theorem cost :
    worlds.all fun W => (histories events 3).all fun h =>
      (after (step W) (State.open W) h).tests == h.length &&
        (after (step { W with calls := 3 }) (State.open { W with calls := 3 }) h).tests ==
          h.length := by
  decide +kernel

end Embedded.Synced
