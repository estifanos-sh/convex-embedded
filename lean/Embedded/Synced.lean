/-!
# A carried call waits until every watch answers again

The model of `docs/spec/fields/sealed.yaml, Unkeyed` for a call a reset's emptying reopen carries
(sync/reset.md, Carried). Today the reopen dispatches it before any watch answers again, so a
sealed call reads an empty membership and its throw is final for a member (`today_denies`).

The rule (`step`): a carried call is dispatched once every watch the device holds has answered on
a connection since the reopen, a whole answer stored or a refusal, and its identity is confirmed.
The fact is each watch's own last answer in the kernel (queries/watches.yaml, Reconnected): an
emptying reopen carries no last answer (runtime/kernel.yaml, Reopened), so each watch the reopen
carried starts unanswered, and a watch the app drops leaves the set. Nothing records which watches
the reopen carried: a watch the app opens after it is waited on too (`opened_waits`). The sync
client stays out: a chunk publishes nothing until the answer is whole (sync/pages.yaml, Chunked;
`chunks_hold`), and an isolated restart of one push (`Hold::Alone`) carries no query set, so no
watch answers on it until the session rejoins. Replayed mutations are left out: a push laid behind
the call (fields/disclosure.yaml, Behind) is sent only once the call settles (`mutations_self`). A
replication end dispatches the call at once as dispatch judges it today (runtime/kernel.yaml,
Loaded; `ordered`), and offline a laid call stays laid while one held in memory is refused
`EMBEDDED_UNHELD` as Unkeyed refuses it today.

Dispatch then decides the call as it does today, over the rows the store holds at that moment: a
membership row stays while a held page lists it, a page the app unsubscribed keeping its rows and
a refused page holding none (sync/pages.yaml, Release). A run that holds it commits; a throw is the
deployment's for a plain call while one can answer (mutations/online.yaml, Deployment), and final
for a sealed call, which is never handed to the deployment, or once replication ended. A final
denial is stored as mutations/revisions.yaml, Called stores it today, in one of three cases: a
waiting caller gets the refusal; a laid call with no caller left gets a `rejected` revision keyed
by its laid arguments; a sealed call held in memory is never written (all three `settles`), which
keeping a revision for every denial would break
(`kept_plaintext`). A sealed call whose membership no live watch covers, a page the app had closed
before the reset, is refused after it (`closed_refused`): a policy exception, the refusal claiming
no absence of the row.

The world: the call is sealed or plain, laid or held in memory, its caller waiting or gone (a laid
call relaunched), by a member or not, and the membership row was, before the reset, under a live
watch (watch 1), held only by a page the app had closed (queries/watches.yaml, Shown), or never
held. Watch 0 is another live watch; watch 2 is one the app opens after the reopen. The free
alphabet has 9 events, so each world checks 1 + 9 + 81 + 729 = 820 histories (`counted`); an
isolated restart is checked by `alone_holds`, and watch 2's answer by the drain.

- `settles`: after any history, online, a connect, its confirmation and a whole answer of each
  watch dispatch the call, a second reset included; one that would have committed just before the
  reset commits after it, except a sealed call whose membership no live watch brings back (a closed
  page, or a membership watch dropped before it answered, or refused), a call judged at a
  replication end, or a memory call refused offline as today; and each denial is stored in its case.
- `ordered`: a replication end dispatches every carried call in its own turn; otherwise a call runs
  only in a turn where every held watch has answered since the reopen and the identity is
  confirmed, after that turn's rows landed.
- `cost`: each turn makes exactly one test, the same with one carried call or three.
-/

namespace Embedded.Synced

set_option Elab.async false

/-- Where the membership row stood before the reset. -/
inductive Where where
  | live
  | closed
  | never
deriving DecidableEq, Repr

/-- A world: whether the call is sealed, laid, its caller waiting, by a member, where its
membership stood, and how many calls the reopen carried. -/
structure World where
  sealed : Bool
  laid : Bool
  caller : Bool
  member : Bool
  stood : Where
  calls : Nat := 1
deriving DecidableEq, Repr

/-- Who hears a final denial. -/
inductive Told where
  | caller
  | revision
deriving DecidableEq, Repr

/-- What a denial writes to the store: a laid call's `rejected` revision, keyed by its laid
arguments, or a sealed call's plaintext. -/
inductive Written where
  | revision
  | plaintext
deriving DecidableEq, Repr

/-- Where a carried call stands. -/
inductive Phase where
  | carried
  | committed
  | denied (told : Told)
  | unheld
deriving DecidableEq, Repr

/-- The session after the reopen: whether it carries a query set (an isolated restart carries
none), and whether its identity is confirmed. -/
structure Session where
  queried : Bool
  confirmed : Bool
deriving DecidableEq, Repr

/-- What a turn records, in order. -/
inductive Mark where
  | reopened
  | landed
  | ran
deriving DecidableEq, Repr

/-- One event: a connect, an isolated restart of one push, the identity confirmed, a read's first
chunk of two, its whole answer, its refusal, the app dropping it, the app opening watch 2, a reset,
a replication end, and reachability. -/
inductive Event where
  | connect
  | alone
  | confirm
  | chunk (w : Nat)
  | answer (w : Nat)
  | fail (w : Nat)
  | drop (w : Nat)
  | opened
  | reset
  | terminal
  | offline
  | online
deriving DecidableEq, Repr

/-- The device: its session, the watches it holds, those answered since the reopen, the pages
holding rows now, whether replication ended, the carried calls, what denials wrote, reachability,
the marks, and the tests made. -/
structure State where
  session : Option Session
  live : List Nat
  answered : List Nat
  holding : List Nat
  ended : Bool
  calls : List Phase
  written : List Written
  reachable : Bool
  marks : List Mark
  tests : Nat
deriving DecidableEq, Repr

/-- The membership watch. -/
def members : Nat := 1

/-- The watch the app opens after the reopen. -/
def later : Nat := 2

/-- The device just after the reopen. -/
def State.open (W : World) : State :=
  ⟨none, if W.stood == .live then [0, members] else [0], [], [], false,
   List.replicate W.calls .carried, [], true, [Mark.reopened], 0⟩

/-- The call's outcome had it run just before the reset. -/
def before (W : World) : Phase :=
  if W.member && (W.stood != .never || !W.sealed) then .committed
  else .denied (if W.caller then .caller else .revision)

/-- Whether every held watch has answered since the reopen and the identity is confirmed. -/
def State.synced (s : State) : Bool :=
  s.reachable && s.session.any (·.confirmed) && s.live.all s.answered.contains

/-- A final denial as revisions.yaml, Called stores it: the waiting caller hears it, else a laid
call keeps a `rejected` revision. -/
def deny (W : World) : Phase × List Written :=
  if W.caller then (.denied .caller, []) else (.denied .revision, [.revision])

/-- Keeping a revision for every denial, a memory sealed call's arguments written as they are. -/
def keep (W : World) : Phase × List Written :=
  (.denied (if W.caller then .caller else .revision),
   [if W.laid || !W.sealed then .revision else .plaintext])

/-- A carried call's run over the rows held now. -/
def run (denial : World → Phase × List Written) (W : World) (s : State) :
    Phase × List Written :=
  if W.member && s.holding.contains members then (.committed, [])
  else if !W.sealed && W.member && !s.ended then (.committed, [])
  else denial W

/-- Every carried call runs. -/
def dispatch (denial : World → Phase × List Written) (W : World) (s : State) : State :=
  let ran := s.calls.map fun p => if p == .carried then run denial W s else (p, [])
  { s with calls := ran.map (·.1), written := s.written ++ ran.flatMap (·.2),
           marks := s.marks ++ [Mark.ran] }

/-- The turn's one test, and the dispatch where it passes. -/
def settle (denial : World → Phase × List Written) (W : World) (s : State) : State :=
  let s := { s with tests := s.tests + 1 }
  if !s.calls.contains .carried then s
  else if s.ended || s.synced then dispatch denial W s
  else s

/-- Whether watch `w` answers now: it is held, and a session carrying the query set is up. -/
def State.hears (s : State) (w : Nat) : Bool :=
  s.live.contains w && s.session.any (·.queried)

/-- The event, before the turn's settling. -/
def event (W : World) (s : State) : Event → State
  | .connect => if s.reachable && !s.ended then { s with session := some ⟨true, false⟩ } else s
  | .alone => if s.reachable && !s.ended then { s with session := some ⟨false, false⟩ } else s
  | .confirm => { s with session := s.session.map fun x => { x with confirmed := true } }
  | .chunk _ => s
  | .answer w =>
    if s.hears w then
      { s with answered := s.answered ++ [w],
               holding := if s.holding.contains w then s.holding else s.holding ++ [w],
               marks := s.marks ++ [Mark.landed] }
    else s
  | .fail w =>
    if s.hears w then { s with answered := s.answered ++ [w], holding := s.holding.erase w }
    else s
  | .drop w => { s with live := s.live.erase w }
  | .opened => if s.live.contains later then s else { s with live := s.live ++ [later] }
  | .reset =>
    { s with session := none, answered := [], holding := [], marks := s.marks ++ [Mark.reopened] }
  | .terminal => { s with ended := true, session := none }
  | .offline =>
    { s with reachable := false, session := none,
             calls := s.calls.map fun p =>
               if p == .carried && W.sealed && !W.laid then .unheld else p }
  | .online => { s with reachable := true }

/-- The rule's turn. -/
def step (W : World) (s : State) (e : Event) : State := settle deny W (event W s e)

/-- A turn keeping a revision for every denial. -/
def kept (W : World) (s : State) (e : Event) : State := settle keep W (event W s e)

/-- A watch counted answered at its first chunk. -/
def chunked (W : World) (s : State) : Event → State
  | .chunk w => settle deny W (if s.hears w then { s with answered := s.answered ++ [w] } else s)
  | e => step W s e

/-- Dispatch before the turn's rows land. -/
def early (W : World) (s : State) : Event → State
  | .answer w =>
    if s.hears w then
      let s := settle deny W { s with answered := s.answered ++ [w] }
      { s with holding := s.holding ++ [w], marks := s.marks ++ [Mark.landed] }
    else settle deny W s
  | e => step W s e

/-- Today: the reopen dispatches its carried calls at once. -/
def today (W : World) (s : State) (e : Event) : State :=
  let s := event W s e
  if e == .reset then dispatch deny W s else s

/-- Waiting on replayed mutations as well: a push laid behind the carried call is sent only once it
settles, so the wait never ends while the call waits. -/
def mutations (W : World) (s : State) (e : Event) : State :=
  let s := event W s e
  if s.calls.contains .carried && !s.ended then { s with tests := s.tests + 1 }
  else settle deny W s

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

/-- The events the model checks freely. -/
def events : List Event :=
  [.connect, .confirm, .answer members, .fail members, .drop members, .opened, .reset, .terminal,
   .offline]

/-- Every world of one carried call; a memory call always has its caller. -/
def worlds : List World :=
  [true, false].flatMap fun sealed => [true, false].flatMap fun laid =>
    (if laid then [true, false] else [true]).flatMap fun caller =>
      [true, false].flatMap fun member => [Where.live, .closed, .never].map fun stood =>
        ⟨sealed, laid, caller, member, stood, 1⟩

/-- Back online: a connect, its confirmation, and a whole answer of each watch. -/
def drain : List Event :=
  [.online, .connect, .confirm, .answer 0, .answer members, .answer later]

/-- A carried call's device after a history and the drain. -/
def settled (W : World) (h : List Event) : State := after (step W) (State.open W) (h ++ drain)

/-- Whether, after the history, no live watch brings the membership back: the app dropped its watch
before it answered on a connection since the last reopen, or it was refused. -/
def lost (W : World) (h : List Event) : Bool :=
  let s := after (step W) (State.open W) h
  (!s.live.contains members && !s.holding.contains members) || h.contains (.fail members)

/-- A sealed call by a member whose live watch held the membership. -/
def member : World := ⟨true, true, true, true, .live, 1⟩

/-- Each world checks 820 histories. -/
theorem counted : (histories events 3).length == 820 := by decide +kernel

/-- Today a member's sealed carried call is denied. -/
theorem today_denies :
    (after (today member) (State.open member) [.reset]).calls == [.denied .caller] := by
  decide +kernel

/-- What `settles` checks of one world and history. -/
def upheld (W : World) (h : List Event) : Bool :=
  let s := settled W h
  let denied := s.calls.any fun p => p != .committed && p != .unheld
  !s.calls.contains .carried &&
  (before W != .committed || s.calls == [.committed] || s.calls == [.unheld] ||
    h.contains .terminal || (W.sealed && (W.stood == .closed || lost W h))) &&
  (!W.caller || (s.calls.all (· != .denied .revision) && s.written.isEmpty)) &&
  (W.caller || s.written == if denied then [Written.revision] else []) &&
  (W.laid || s.written.isEmpty)

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- After any history, online, a connect, its confirmation and a whole answer of each watch
dispatch the call, a second reset included. One that would have committed just before the
reset commits, except a sealed call whose membership no live watch brings back, a call judged at a
replication end, or a memory call refused offline as today. A waiting caller hears
every final denial and nothing is written for it; a laid call with no caller left keeps a
`rejected` revision; a call held in memory is never written. -/
theorem settles :
    (worlds.filter fun W => W.sealed && W.stood == .live).all fun W =>
      (histories events 3).all (upheld W) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- `settles` for sealed calls whose membership no live watch held before the reset. -/
theorem settles_unwatched :
    (worlds.filter fun W => W.sealed && W.stood != .live).all fun W =>
      (histories events 3).all (upheld W) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- `settles` for plain calls. -/
theorem settles_plain :
    (worlds.filter (!·.sealed)).all fun W => (histories events 3).all (upheld W) := by
  decide +kernel

/-- A sealed call whose membership only a page closed before the reset held is refused after it. -/
theorem closed_refused :
    (settled { member with stood := .closed } []).calls == [.denied .caller] := by
  decide +kernel

/-- Keeping a revision for every denial writes a memory sealed call's plaintext. -/
theorem kept_plaintext :
    let W : World := ⟨true, false, true, false, .live, 1⟩
    (after (kept W) (State.open W) drain).written == [Written.plaintext] := by
  decide +kernel

/-- Whether one turn keeps the order: a replication end leaves no call carried, and otherwise a call
runs only once every held watch has answered since the reopen and the identity is confirmed, after
the turn's rows landed. -/
def State.keeps (s : State) (e : Event) (s' : State) : Bool :=
  (e != .terminal || !s'.calls.contains .carried) &&
  (!(s'.marks.length > s.marks.length && s'.marks.getLast? == some .ran) || s'.ended ||
    (s'.synced &&
      match e with
      | .answer _ => s'.marks.dropLast.getLast? == some .landed
      | _ => true))

/-- Whether every turn of a history from `s` keeps the order. -/
def kept_order (W : World) (s : State) : List Event → Bool
  | [] => true
  | e :: es => let s' := step W s e; s.keeps e s' && kept_order W s' es

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- A replication end dispatches every carried call in its own turn, and otherwise a call runs only
in a turn where every held watch has answered since the reopen and the identity is confirmed, after
that turn's rows landed: sealed calls. -/
theorem ordered :
    (worlds.filter (·.sealed)).all fun W => (histories events 3).all fun h =>
      kept_order W (State.open W) (h ++ drain) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- `ordered` for plain calls. -/
theorem ordered_plain :
    (worlds.filter (!·.sealed)).all fun W => (histories events 3).all fun h =>
      kept_order W (State.open W) (h ++ drain) := by
  decide +kernel

/-- Counting a watch answered at its first chunk denies a member. -/
theorem chunks_hold :
    (after (chunked member) (State.open member)
      [.connect, .confirm, .answer 0, .chunk members]).calls == [.denied .caller] &&
    (after (step member) (State.open member)
      [.connect, .confirm, .answer 0, .chunk members, .answer members]).calls == [.committed] := by
  decide +kernel

/-- No watch answers on an isolated restart, so the call waits for the session to rejoin. -/
theorem alone_holds :
    (after (step member) (State.open member)
      [.alone, .confirm, .answer 0, .answer members]).calls == [.carried] &&
    (after (step member) (State.open member)
      [.alone, .confirm, .connect, .confirm, .answer 0, .answer members]).calls ==
      [.committed] := by
  decide +kernel

/-- A watch the app opens after the reopen is waited on too. -/
theorem opened_waits :
    (after (step member) (State.open member)
      [.opened, .connect, .confirm, .answer 0, .answer members]).calls == [.carried] &&
    (after (step member) (State.open member)
      [.opened, .connect, .confirm, .answer 0, .answer members, .answer later]).calls ==
      [.committed] := by
  decide +kernel

/-- Dispatching before the turn's rows land denies a member. -/
theorem early_denies :
    (after (early member) (State.open member)
      [.connect, .confirm, .answer 0, .answer members]).calls == [.denied .caller] := by
  decide +kernel

/-- Waiting on replayed mutations as well never dispatches the call. -/
theorem mutations_self :
    worlds.all fun W => (after (mutations W) (State.open W) drain).calls.contains .carried := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- Each turn makes exactly one test, the same with one carried call or three. -/
theorem cost :
    worlds.all fun W => (histories events 3).all fun h =>
      (after (step W) (State.open W) h).tests == h.length &&
        (after (step { W with calls := 3 }) (State.open { W with calls := 3 }) h).tests ==
          h.length := by
  decide +kernel

end Embedded.Synced
