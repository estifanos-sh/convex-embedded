/-!
# A carried call waits until every watch answers again

The model of `docs/spec/fields/sealed.yaml, Unkeyed` for a call a reset's emptying reopen carries
(sync/reset.md, Carried). Today the reopen dispatches it before any watch answers again, so a
sealed call reads an empty membership and its throw is final for a member (`today_denies`).

The rule (`step`): the reopen's wait holds the ids of the watches it carried, its unanswered set;
a watch leaves it once it has answered on a connection since the reopen, a whole answer stored or
a refusal, or once the app drops it, and the carried calls are dispatched in the turn it empties
with the identity confirmed. Whether a watch has answered is its own last answer in the kernel
(queries/watches.yaml, Reconnected): an emptying reopen carries no last answer (runtime/kernel.yaml,
Reopened), so each carried watch starts unanswered. A watch the app opens after the reopen is not
waited on (`opened_ignored`), so a list that keeps opening watches, each before the last answers,
never holds the calls back; waiting on every held watch would hold them forever (`scrolls`). The sync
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
held. Watch 0 is another live watch; the app opens watches 2, 3 and on, which a later reset
carries. The free alphabet has 9 events, so each world checks
1 + 9 + 81 + 729 = 820 histories (`counted`); an isolated restart is checked by `alone_holds`.

- `settles`: after any history, online, a connect, its confirmation and a whole answer of each
  watch the reopen carried dispatch the call, a second reset included; one that would have committed just before the
  reset commits after it, except a sealed call whose membership no live watch brings back (a closed
  page, or a membership watch dropped before it answered, or refused), a call judged at a
  replication end, or a memory call refused offline as today; and each denial is stored in its case.
- `ordered`: a replication end dispatches every carried call in its own turn; otherwise a call runs
  only in a turn where the reopen's wait has emptied and the identity is confirmed, after that
  turn's rows landed.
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

/-- The device: its session, the watches it holds, those answered since the reopen (each watch's
last answer), the wait's unanswered watches, the id the next watch the app opens takes, the pages
holding rows now, whether replication ended, the carried calls, what denials wrote, reachability,
the marks, and the tests made. -/
structure State where
  session : Option Session
  live : List Nat
  answered : List Nat
  wait : List Nat
  next : Nat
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

/-- The first watch the app opens after the reopen. -/
def later : Nat := 2

/-- The device just after the reopen. -/
def State.open (W : World) : State :=
  let live := if W.stood == .live then [0, members] else [0]
  ⟨none, live, [], live, later, [], false, List.replicate W.calls .carried, [], true,
   [Mark.reopened], 0⟩

/-- The call's outcome had it run just before the reset. -/
def before (W : World) : Phase :=
  if W.member && (W.stood != .never || !W.sealed) then .committed
  else .denied (if W.caller then .caller else .revision)

/-- Whether the reopen's watches have all answered, been refused or been dropped, and the identity
is confirmed. -/
def State.synced (s : State) : Bool :=
  s.reachable && s.session.any (·.confirmed) && s.wait.isEmpty

/-- Whether every held watch has answered since the reopen and the identity is confirmed, the rule
of 44a32dd5. -/
def State.every (s : State) : Bool :=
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
def settle (denial : World → Phase × List Written) (ready : State → Bool) (W : World) (s : State) :
    State :=
  let s := { s with tests := s.tests + 1 }
  if !s.calls.contains .carried then s
  else if s.ended || ready s then dispatch denial W s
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
      { s with answered := s.answered ++ [w], wait := s.wait.erase w,
               holding := if s.holding.contains w then s.holding else s.holding ++ [w],
               marks := s.marks ++ [Mark.landed] }
    else s
  | .fail w =>
    if s.hears w then
      { s with answered := s.answered ++ [w], wait := s.wait.erase w, holding := s.holding.erase w }
    else s
  | .drop w => { s with live := s.live.erase w, wait := s.wait.erase w }
  | .opened => { s with live := s.live ++ [s.next], next := s.next + 1 }
  | .reset =>
    { s with session := none, answered := [], holding := [], marks := s.marks ++ [Mark.reopened],
             wait := if s.calls.contains .carried then s.live else [] }
  | .terminal => { s with ended := true, session := none }
  | .offline =>
    { s with reachable := false, session := none,
             calls := s.calls.map fun p =>
               if p == .carried && W.sealed && !W.laid then .unheld else p }
  | .online => { s with reachable := true }

/-- The rule's turn. -/
def step (W : World) (s : State) (e : Event) : State := settle deny State.synced W (event W s e)

/-- A turn of 44a32dd5's rule, waiting on every held watch. -/
def every (W : World) (s : State) (e : Event) : State := settle deny State.every W (event W s e)

/-- A turn keeping a revision for every denial. -/
def kept (W : World) (s : State) (e : Event) : State := settle keep State.synced W (event W s e)

/-- A watch counted answered at its first chunk. -/
def chunked (W : World) (s : State) : Event → State
  | .chunk w =>
    settle deny State.synced W
      (if s.hears w then { s with answered := s.answered ++ [w], wait := s.wait.erase w } else s)
  | e => step W s e

/-- Dispatch before the turn's rows land. -/
def early (W : World) (s : State) : Event → State
  | .answer w =>
    if s.hears w then
      let s := settle deny State.synced W { s with answered := s.answered ++ [w], wait := s.wait.erase w }
      { s with holding := s.holding ++ [w], marks := s.marks ++ [Mark.landed] }
    else settle deny State.synced W s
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
  else settle deny State.synced W s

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

/-- Back online: a connect, its confirmation, and a whole answer of each watch the last reopen can
have carried, a watch the app opened before a second reset among them (watches 2 to 4; an answer
to a watch not held changes nothing). -/
def drain : List Event :=
  [.online, .connect, .confirm, .answer 0, .answer members, .answer later, .answer (later + 1),
   .answer (later + 2)]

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
/-- After any history, online, a connect, its confirmation and a whole answer of each watch the
reopen carried dispatch the call, a second reset included. One that would have committed just
before the reset commits, except a sealed call whose membership no live watch brings back, a call judged at a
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
runs only once the reopen's wait has emptied and the identity is confirmed, after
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
in a turn where the reopen's wait has emptied and the identity is confirmed, after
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

/-- A watch the app opens after the reopen is not waited on. -/
theorem opened_ignored :
    (after (step member) (State.open member)
      [.opened, .connect, .confirm, .answer 0, .answer members]).calls == [.committed] := by
  decide +kernel

/-- A scrolling list: after the reopen's watches answer, the app opens a watch before the one it
opened last answers, `k` times. -/
def scroll (k : Nat) : List Event :=
  [.connect, .confirm, .opened, .answer 0, .answer members] ++
    (List.range k).flatMap fun i => [.opened, .answer (later + i)]

/-- The calls dispatch once the reopen's watches have answered, however many the app opens after;
waiting on every held watch, as 44a32dd5 did, never dispatches them. -/
theorem scrolls :
    (List.range 8).all fun k =>
      (after (step member) (State.open member) (scroll k)).calls == [.committed] &&
      (List.range ((scroll k).length + 1)).all fun n =>
        (after (every member) (State.open member) ((scroll k).take n)).calls == [.carried] := by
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
