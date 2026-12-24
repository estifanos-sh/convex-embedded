/-!
# A carried call waits for the watches its reopen carried

The model of `docs/spec/fields/sealed.yaml, Unkeyed` for a call a reset's emptying reopen carries
(sync/reset.md, Carried), in a core that stays open. Today the reopen dispatches it before any
watch answers again, so a sealed call reads an empty membership and its throw is final for a member
(`today_denies`).

The premise, from the one-account core of the session-per-identity design (not yet approved): every
token provider a core serves is admitted as that core's one account, and its store only ever stands
in that account (runtime/kernel.yaml, Admitted, Gated). One account may have several providers in
its core. A provider whose source comes to name another account leaves at that `set`, which this
core sees as the provider's retire: its watches close, and its laid calls move to another live
provider naming the account. A provider whose token is unread is in no core. An account with no
admitted provider has no core: its laid calls wait in its store under Gated and no watch answers as
it. That close is left out: an open puts a laid call back and serves it in the reconcile's own
landing turn, before the host has opened any watch (crates/kernel/src/carry.rs, reload), so a wait
filled at the open would be empty; the close is listed red. Whether the denied call's caller still
waits is an input at the denial, so the model proves nothing of the delivery of an answer after a
retire moves the call to another provider.

The rule (`step`): the reopen fills the wait with the account's watches formed at the reopen,
whichever provider opened them (runtime/dispatch.yaml, Formed), and the carried calls are handed to
ordinary dispatch in the turn the set empties with the identity confirmed. Whether a watch has
answered is its own last answer in the kernel (queries/watches.yaml, Reconnected): an emptying
reopen carries no last answer (runtime/kernel.yaml, Reopened), so each carried watch starts
unanswered. Every way a watch stops being able to answer takes it out of the set or ends with an
event that answers it:

- an answer, whole (sync/pages.yaml, Chunked; `chunks_hold`), or a refusal: out;
- the app dropping it: out;
- unformed, at the reopen (`blocked_ignored`) or after it while the calls wait (`unformed_leaves`,
  `formed_free`), since a watch unformed until the next write may wait on a write queued behind
  the calls: out;
- its provider retiring, another provider of the account still in the core: out, its watches
  closed (`retired`); a watch another provider of the account opened stays and answers
  (`shared_waits`);
- the session lost (offline, a close, an isolated restart that carries no query set, `alone_holds`)
  or held by a protocol mismatch (sync/replication.yaml, Mismatch): stays, the next session's
  answer ending it;
- a replication end: the wait ends whole, its calls handed to ordinary dispatch
  (runtime/kernel.yaml, Loaded; `ordered`);
- a second reset or a clear that leaves a provider (sync/auth/partitions.yaml, Clear): a new wait,
  filled the same way (`reset_carries`).

The wait ends only by handing its calls to ordinary dispatch, which runs them as it runs a call
made now; it forces no verdict of its own (`ordered`). A watch the app opens after the reopen is
not waited on (`opened_ignored`), so a list that keeps opening watches, each before the last
answers, never holds the calls back; waiting on every held watch would hold them forever
(`scrolls`). Replayed mutations are left out: a push laid behind the call (fields/disclosure.yaml,
Behind) is sent only once the call settles (`mutations_self`). Offline a laid call stays laid while
one held in memory is refused `EMBEDDED_UNHELD` as Unkeyed refuses it today.

Dispatch then decides the call as it does today, over the rows the store holds at that moment: a
membership row stays while a held page lists it, a page the app unsubscribed keeping its rows and
a refused page holding none (sync/pages.yaml, Release). A run that holds it commits; a throw is the
deployment's for a plain call while one can answer (mutations/online.yaml, Deployment), and final
for a call sealed to a keyed audience, which is never handed to the deployment, or once replication
ended. A final denial is stored as mutations/revisions.yaml, Called stores it today, in one of three cases: a
waiting caller gets the refusal; a laid call with no caller left gets a `rejected` revision keyed
by its laid arguments; a sealed call held in memory is never written (all three `settles`), which
keeping a revision for every denial would break (`kept_plaintext`). Two policy exceptions refuse a
member's sealed call after a reset, the refusal claiming no absence of the row: a membership only
a page the app had closed held (`closed_refused`), and one only a watch unformed at the reopen held
(`unformed_refused`). The exception is judged from the watch's outcome since the latest reopen
(`lost`, `refusal_reset`).

The world: the call is sealed or plain, laid or held in memory, its caller waiting or gone (a laid
call relaunched), by a member or not, and the membership row was, before the reset, under a live
watch (watch 1), held only by a page the app had closed (queries/watches.yaml, Shown), or never
held. Watch 0 is another live watch; the app opens watches 2, 3 and on, which a later reset
carries; watch 5 is unformed at the reopen, in the theorems that name it. The first provider laid
the calls; a second provider of the account opened the watches a theorem names as its own. The free
alphabet has 9 events, so each world checks 1 + 9 + 81 + 729 = 820 histories (`counted`).

- `settles`: after any history, online, a connect, its confirmation and a whole answer of each
  watch the reopen carried dispatch the call, a second reset included; one that would have
  committed just before the reset commits after it, except a sealed call whose membership no watch
  brings back (a closed page, or a membership watch whose outcome is no answer), a call judged at a
  replication end, or a memory call refused offline as today; and each denial is stored in its case.
- `ordered`: a replication end hands every carried call to ordinary dispatch in its own turn; a
  turn leaves the calls as its event left them or as ordinary dispatch decides them; otherwise a
  call runs only in a turn where the reopen's wait has emptied and the identity is confirmed, after
  that turn's rows landed.
- `cost`: each turn makes exactly one test, the same with one carried call or three.
-/

namespace Embedded.Synced

set_option Elab.async false


/-- Where the membership row stood before the reset. -/
inductive Where where
  | live
  | closed
  | never
  /-- Held by a watch the reopen carried but whose subscription was not formed then. -/
  | unformed
deriving DecidableEq, Repr

/-- How a watch leaves the wait: its answer, its refusal, or the app dropping it or it becoming
unformed. -/
inductive Outcome where
  | answered
  | refused
  | left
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
  | unform (w : Nat)
  | retire
  | reset
  | terminal
  | offline
  | online
deriving DecidableEq, Repr

/-- The device: its session, the watches it holds, those the second provider opened, those formed,
those answered since the reopen (each watch's last answer), the wait's unanswered watches, the
watches that left it other than by answering, the id the next watch the app opens takes, the pages
holding rows now, whether replication ended, the carried calls, what denials wrote, reachability,
the marks, and the tests made. -/
structure State where
  session : Option Session
  live : List Nat
  second : List Nat
  formed : List Nat
  answered : List Nat
  wait : List Nat
  gone : List Nat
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

/-- A watch formed before the reopen whose next forming waits on a write behind the carried call. -/
def blocked : Nat := 5

/-- The wait an emptying reopen fills: the account's watches formed now, whichever provider opened
them. -/
def fill (live formed : List Nat) : List Nat := live.filter formed.contains

/-- The device just after the reopen, holding `extra` watches beside its own, the second provider
having opened `second` of them; the first provider laid the calls. -/
def State.with (W : World) (extra second : List Nat) : State :=
  let live := (if W.stood == .live || W.stood == .unformed then [0, members] else [0]) ++ extra
  let formed := live.filter fun w => w != blocked && (w != members || W.stood != .unformed)
  ⟨none, live, second, formed, [], fill live formed, [], later, [], false,
   List.replicate W.calls .carried, [], true, [Mark.reopened], 0⟩

/-- The device just after the reopen. -/
def State.open (W : World) : State := State.with W [] []

/-- The call's outcome had it run just before the reset. -/
def before (W : World) : Phase :=
  if W.member && (W.stood == .live || W.stood == .closed || !W.sealed) then .committed
  else .denied (if W.caller then .caller else .revision)

/-- Whether the reopen's wait has emptied, the account admitted and its identity confirmed. -/
def State.synced (s : State) : Bool :=
  s.reachable && s.session.any (·.confirmed) && s.wait.isEmpty

/-- Watch `w` leaves the wait. `gone` holds each watch whose outcome while a call waits is no
answer: refused, or dropped or unformed before it answered; an answer takes it out again. -/
def State.leave (s : State) (w : Nat) (outcome : Outcome) : State :=
  let missed := match outcome with
    | .answered => false
    | .refused => true
    | .left => s.wait.contains w
  { s with wait := s.wait.erase w,
           gone := if !s.calls.contains .carried then s.gone
             else if missed then (if s.gone.contains w then s.gone else s.gone ++ [w])
             else if outcome == .answered then s.gone.erase w else s.gone }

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

/-- Ordinary dispatch: every carried call runs as a call made now runs, over the rows the store
holds; the core's account is admitted while the core runs (the premise). -/
def dispatch (denial : World → Phase × List Written) (W : World) (s : State) : State :=
  let ran := s.calls.map fun p => if p == .carried then run denial W s else (p, [])
  { s with calls := ran.map (·.1), written := s.written ++ ran.flatMap (·.2),
           marks := s.marks ++ [Mark.ran] }

/-- The turn's one test: the wait ends, by emptying or by a replication end, and hands its calls to
ordinary dispatch; it forces no verdict of its own. -/
def settle (denial : World → Phase × List Written) (ready : State → Bool) (W : World) (s : State) :
    State :=
  let s := { s with tests := s.tests + 1 }
  if s.calls.contains .carried && (s.ended || ready s) then dispatch denial W s else s

/-- Whether watch `w` answers now: it is held and formed, and the session carries the query set. -/
def State.hears (s : State) (w : Nat) : Bool :=
  s.live.contains w && s.formed.contains w && s.session.any (·.queried)

/-- The first provider retires: its watches close, and its calls move to the second provider, which
names the same account (runtime/kernel.yaml, Gated). -/
def State.retire (s : State) : State :=
  let t := (s.live.filter (!s.second.contains ·)).foldl (fun t w => t.leave w .left) s
  { t with live := s.live.filter s.second.contains }

/-- The event, before the turn's settling. -/
def event (W : World) (s : State) : Event → State
  | .connect => if s.reachable && !s.ended then { s with session := some ⟨true, false⟩ } else s
  | .alone => if s.reachable && !s.ended then { s with session := some ⟨false, false⟩ } else s
  | .confirm => { s with session := s.session.map fun x => { x with confirmed := true } }
  | .chunk _ => s
  | .answer w =>
    if s.hears w then
      let t := s.leave w .answered
      { t with answered := s.answered ++ [w],
               holding := if s.holding.contains w then s.holding else s.holding ++ [w],
               marks := s.marks ++ [Mark.landed] }
    else s
  | .fail w =>
    if s.hears w then
      let t := s.leave w .refused
      { t with answered := s.answered ++ [w], holding := s.holding.erase w }
    else s
  | .drop w => { (s.leave w .left) with live := s.live.erase w }
  | .opened =>
    { s with live := s.live ++ [s.next], formed := s.formed ++ [s.next], next := s.next + 1 }
  | .unform w => { (s.leave w .left) with formed := s.formed.erase w }
  | .retire => s.retire
  | .reset =>
    { s with session := none, answered := [], holding := [], gone := [],
             marks := s.marks ++ [Mark.reopened],
             wait := if s.calls.contains .carried then fill s.live s.formed else [] }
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
      (if s.hears w then { (s.leave w .answered) with answered := s.answered ++ [w] } else s)
  | e => step W s e

/-- Dispatch before the turn's rows land. -/
def early (W : World) (s : State) : Event → State
  | .answer w =>
    if s.hears w then
      let s := settle deny State.synced W
        { (s.leave w .answered) with answered := s.answered ++ [w] }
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
  [.connect, .confirm, .answer members, .fail members, .drop members, .retire, .reset, .terminal,
   .offline]

/-- The free events with a watch becoming unformed in place of the account leaving. -/
def unformable : List Event :=
  [.connect, .confirm, .answer members, .fail members, .drop members, .unform members, .reset,
   .terminal, .offline]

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
  [.online, .connect, .confirm, .answer 0, .answer members, .answer later,
   .answer (later + 1), .answer (later + 2)]

/-- A carried call's device after a history and the drain. -/
def settled (W : World) (h : List Event) : State := after (step W) (State.open W) (h ++ drain)

/-- The device just after the history's latest reopen. -/
def reopened (W : World) (h : List Event) : State :=
  after (step W) (State.open W)
    (h.take (if h.contains .reset then h.length - h.reverse.idxOf .reset else 0))

/-- Whether no watch brings the membership back since the latest reopen: that reopen did not carry
its watch, or the watch's outcome at dispatch is no answer (refused, or dropped or unformed before
it answered). -/
def lost (W : World) (h : List Event) : Bool :=
  (settled W h).gone.contains members || !(reopened W h).wait.contains members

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
theorem settles_0 :
    (histories events 3).all (upheld ⟨true, true, true, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_1 :
    (histories events 3).all (upheld ⟨true, true, true, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_2 :
    (histories events 3).all (upheld ⟨true, true, false, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_3 :
    (histories events 3).all (upheld ⟨true, true, false, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_4 :
    (histories events 3).all (upheld ⟨true, false, true, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_5 :
    (histories events 3).all (upheld ⟨true, false, true, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- After any history, online, a connect, its confirmation and a whole answer of each watch the
reopen carried dispatch the call, a second reset included. One that would have committed just before
the reset commits, except a sealed call whose membership no live watch brings back, a call judged at
a replication end, or a memory call refused offline as today. A waiting caller hears every final
denial and nothing is written for it; a laid call with no caller left keeps a `rejected` revision; a
call held in memory is never written. -/
theorem settles :
    (worlds.filter fun W => W.sealed && W.stood == .live).all fun W =>
      (histories events 3).all (upheld W) := by
  rw [show worlds.filter fun W => W.sealed && W.stood == .live =
        [⟨true, true, true, true, .live, 1⟩,
         ⟨true, true, true, false, .live, 1⟩,
         ⟨true, true, false, true, .live, 1⟩,
         ⟨true, true, false, false, .live, 1⟩,
         ⟨true, false, true, true, .live, 1⟩,
         ⟨true, false, true, false, .live, 1⟩] by
    decide +kernel]
  simp only [List.all_cons, List.all_nil, settles_0, settles_1, settles_2, settles_3, settles_4,
    settles_5, Bool.and_self]

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_0 :
    (histories events 3).all (upheld ⟨true, true, true, true, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_1 :
    (histories events 3).all (upheld ⟨true, true, true, true, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_2 :
    (histories events 3).all (upheld ⟨true, true, true, false, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_3 :
    (histories events 3).all (upheld ⟨true, true, true, false, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_4 :
    (histories events 3).all (upheld ⟨true, true, false, true, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_5 :
    (histories events 3).all (upheld ⟨true, true, false, true, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_6 :
    (histories events 3).all (upheld ⟨true, true, false, false, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_7 :
    (histories events 3).all (upheld ⟨true, true, false, false, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_8 :
    (histories events 3).all (upheld ⟨true, false, true, true, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_9 :
    (histories events 3).all (upheld ⟨true, false, true, true, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_10 :
    (histories events 3).all (upheld ⟨true, false, true, false, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_unwatched_11 :
    (histories events 3).all (upheld ⟨true, false, true, false, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- `settles` for sealed calls whose membership no live watch held before the reset. -/
theorem settles_unwatched :
    (worlds.filter fun W => W.sealed && W.stood != .live).all fun W =>
      (histories events 3).all (upheld W) := by
  rw [show worlds.filter fun W => W.sealed && W.stood != .live =
        [⟨true, true, true, true, .closed, 1⟩,
         ⟨true, true, true, true, .never, 1⟩,
         ⟨true, true, true, false, .closed, 1⟩,
         ⟨true, true, true, false, .never, 1⟩,
         ⟨true, true, false, true, .closed, 1⟩,
         ⟨true, true, false, true, .never, 1⟩,
         ⟨true, true, false, false, .closed, 1⟩,
         ⟨true, true, false, false, .never, 1⟩,
         ⟨true, false, true, true, .closed, 1⟩,
         ⟨true, false, true, true, .never, 1⟩,
         ⟨true, false, true, false, .closed, 1⟩,
         ⟨true, false, true, false, .never, 1⟩] by
    decide +kernel]
  simp only [List.all_cons, List.all_nil, settles_unwatched_0, settles_unwatched_1,
    settles_unwatched_2, settles_unwatched_3, settles_unwatched_4, settles_unwatched_5,
    settles_unwatched_6, settles_unwatched_7, settles_unwatched_8, settles_unwatched_9,
    settles_unwatched_10, settles_unwatched_11, Bool.and_self]

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_0 :
    (histories events 3).all (upheld ⟨false, true, true, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_1 :
    (histories events 3).all (upheld ⟨false, true, true, true, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_2 :
    (histories events 3).all (upheld ⟨false, true, true, true, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_3 :
    (histories events 3).all (upheld ⟨false, true, true, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_4 :
    (histories events 3).all (upheld ⟨false, true, true, false, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_5 :
    (histories events 3).all (upheld ⟨false, true, true, false, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_6 :
    (histories events 3).all (upheld ⟨false, true, false, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_7 :
    (histories events 3).all (upheld ⟨false, true, false, true, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_8 :
    (histories events 3).all (upheld ⟨false, true, false, true, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_9 :
    (histories events 3).all (upheld ⟨false, true, false, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_10 :
    (histories events 3).all (upheld ⟨false, true, false, false, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_11 :
    (histories events 3).all (upheld ⟨false, true, false, false, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_12 :
    (histories events 3).all (upheld ⟨false, false, true, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_13 :
    (histories events 3).all (upheld ⟨false, false, true, true, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_14 :
    (histories events 3).all (upheld ⟨false, false, true, true, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_15 :
    (histories events 3).all (upheld ⟨false, false, true, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_16 :
    (histories events 3).all (upheld ⟨false, false, true, false, .closed, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem settles_plain_17 :
    (histories events 3).all (upheld ⟨false, false, true, false, .never, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- `settles` for plain calls. -/
theorem settles_plain :
    (worlds.filter (!·.sealed)).all fun W => (histories events 3).all (upheld W) := by
  rw [show worlds.filter (!·.sealed) =
        [⟨false, true, true, true, .live, 1⟩,
         ⟨false, true, true, true, .closed, 1⟩,
         ⟨false, true, true, true, .never, 1⟩,
         ⟨false, true, true, false, .live, 1⟩,
         ⟨false, true, true, false, .closed, 1⟩,
         ⟨false, true, true, false, .never, 1⟩,
         ⟨false, true, false, true, .live, 1⟩,
         ⟨false, true, false, true, .closed, 1⟩,
         ⟨false, true, false, true, .never, 1⟩,
         ⟨false, true, false, false, .live, 1⟩,
         ⟨false, true, false, false, .closed, 1⟩,
         ⟨false, true, false, false, .never, 1⟩,
         ⟨false, false, true, true, .live, 1⟩,
         ⟨false, false, true, true, .closed, 1⟩,
         ⟨false, false, true, true, .never, 1⟩,
         ⟨false, false, true, false, .live, 1⟩,
         ⟨false, false, true, false, .closed, 1⟩,
         ⟨false, false, true, false, .never, 1⟩] by
    decide +kernel]
  simp only [List.all_cons, List.all_nil, settles_plain_0, settles_plain_1, settles_plain_2,
    settles_plain_3, settles_plain_4, settles_plain_5, settles_plain_6, settles_plain_7,
    settles_plain_8, settles_plain_9, settles_plain_10, settles_plain_11, settles_plain_12,
    settles_plain_13, settles_plain_14, settles_plain_15, settles_plain_16, settles_plain_17,
    Bool.and_self]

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
def State.keeps (W : World) (s : State) (e : Event) (s' : State) : Bool :=
  (e != .terminal || !s'.calls.contains .carried) &&
  (s'.calls == (event W s e).calls || s'.calls == (dispatch deny W (event W s e)).calls) &&
  (!(s'.marks.length > s.marks.length && s'.marks.getLast? == some .ran) || s'.ended ||
    (s'.synced &&
      match e with
      | .answer _ => s'.marks.dropLast.getLast? == some .landed
      | _ => true))

/-- Whether every turn of a history from `s` keeps the order. -/
def kept_order (W : World) (s : State) : List Event → Bool
  | [] => true
  | e :: es => let s' := step W s e; s.keeps W e s' && kept_order W s' es

/-- While a call is carried, the device is neither ended nor synced: every turn that makes it so
dispatches. -/
def State.held (s : State) : Bool := !s.calls.contains .carried || !(s.ended || s.synced)

theorem leave_kept (s : State) (w : Nat) (o : Outcome) :
    (s.leave w o).ended = s.ended ∧ (s.leave w o).marks = s.marks ∧
      (s.leave w o).calls = s.calls := by
  simp [State.leave]

theorem retire_kept (s : State) :
    s.retire.ended = s.ended ∧ s.retire.marks = s.marks ∧ s.retire.calls = s.calls := by
  suffices ∀ (l : List Nat) (t : State),
      (l.foldl (fun t w => t.leave w .left) t).ended = t.ended ∧
      (l.foldl (fun t w => t.leave w .left) t).marks = t.marks ∧
      (l.foldl (fun t w => t.leave w .left) t).calls = t.calls by
    simp [State.retire, this]
  intro l
  induction l with
  | nil => simp
  | cons w l ih => intro t; simp [ih, leave_kept]

theorem event_ended (W : World) (s : State) (e : Event) :
    (event W s e).ended = (s.ended || e == .terminal) := by
  cases e <;> simp only [event] <;> (try split) <;> simp [leave_kept, retire_kept]

theorem event_marks (W : World) (s : State) (e : Event) :
    (event W s e).marks = s.marks ∨ (event W s e).marks = s.marks ++ [Mark.reopened] ∨
      (event W s e).marks = s.marks ++ [Mark.landed] := by
  cases e <;> simp only [event] <;> (try split) <;> simp [leave_kept, retire_kept]

theorem event_unheard (W : World) (s : State) (w : Nat) (h : s.hears w = false) :
    event W s (.answer w) = s := by
  simp [event, h]

theorem event_heard (W : World) (s : State) (w : Nat) (h : s.hears w = true) :
    (event W s (.answer w)).marks = s.marks ++ [Mark.landed] := by
  simp [event, h, leave_kept]

theorem run_uncarried (W : World) (s : State) : (run deny W s).1 ≠ .carried := by
  simp only [run, deny]
  split
  · simp
  · split
    · simp
    · split <;> simp

theorem dispatch_runs (W : World) (s : State) :
    (dispatch deny W s).calls.contains .carried = false := by
  simp only [dispatch, List.map_map]
  rw [Bool.eq_false_iff]
  intro h
  simp only [List.contains_iff_mem, List.mem_map, Function.comp_apply] at h
  obtain ⟨p, _, hp⟩ := h
  by_cases hc : p = .carried
  · subst hc; exact run_uncarried W s (by simpa using hp)
  · simp [hc] at hp

theorem dispatch_fields (W : World) (u : State) :
    (dispatch deny W { u with tests := u.tests + 1 }).calls = (dispatch deny W u).calls ∧
    (dispatch deny W { u with tests := u.tests + 1 }).marks = u.marks ++ [Mark.ran] ∧
    (dispatch deny W { u with tests := u.tests + 1 }).ended = u.ended ∧
    (dispatch deny W { u with tests := u.tests + 1 }).synced = u.synced := by
  simp [dispatch, run, State.synced]

theorem step_held (W : World) (s : State) (e : Event) : (step W s e).held := by
  simp only [step, settle]
  generalize event W s e = u
  by_cases hc : (u.calls.contains .carried &&
      (u.ended || State.synced { u with tests := u.tests + 1 })) = true
  · simp only [hc, ↓reduceIte, State.held, dispatch_runs, Bool.not_false, Bool.true_or]
  · simp only [hc, Bool.false_eq_true, ↓reduceIte]
    have us : State.synced { u with tests := u.tests + 1 } = u.synced := by simp [State.synced]
    rw [us] at hc
    dsimp only [State.held]
    rw [us]
    revert hc
    cases u.calls.contains .carried <;> cases u.ended <;> cases u.synced <;> simp

theorem step_keeps (W : World) (s : State) (e : Event) (inv : s.held) :
    s.keeps W e (step W s e) := by
  have hend := event_ended W s e
  have hm := event_marks W s e
  have hans : ∀ w, e = .answer w →
      event W s e = s ∨ (event W s e).marks = s.marks ++ [Mark.landed] := by
    intro w hw; subst hw
    cases hw' : s.hears w
    · exact Or.inl (event_unheard W s w hw')
    · exact Or.inr (event_heard W s w hw')
  simp only [step, settle, State.keeps]
  obtain ⟨dc, dm, de, ds⟩ := dispatch_fields W (event W s e)
  have us : State.synced { (event W s e) with tests := (event W s e).tests + 1 } =
      (event W s e).synced := by
    simp [State.synced]
  by_cases hc : ((event W s e).calls.contains .carried &&
      ((event W s e).ended ||
        State.synced { (event W s e) with tests := (event W s e).tests + 1 })) = true
  · simp only [hc, ↓reduceIte, dispatch_runs, dc, dm, de, ds, beq_self_eq_true, Bool.or_true,
      Bool.true_and, Bool.not_false]
    rw [us] at hc
    simp only [Bool.and_eq_true, Bool.or_eq_true] at hc
    obtain ⟨hcar, hc⟩ := hc
    cases hu : (event W s e).ended
    · rw [hu] at hc
      simp only [Bool.false_eq_true, false_or] at hc
      cases e with
      | answer w =>
        rcases hans w rfl with h | h
        · rw [h] at hcar hu hc
          simp [State.held, hu, hc] at inv
          exact absurd (by simpa using hcar) inv
        · simp [hc, h]
      | _ => simp [hc]
    · simp
  · simp only [hc, Bool.false_eq_true, ↓reduceIte, beq_self_eq_true, Bool.true_or]
    rw [us]
    have hl : ¬ (((event W s e).marks.length > s.marks.length) ∧
        (event W s e).marks.getLast? = some Mark.ran) := by
      rcases hm with h | h | h <;> rw [h] <;> simp
    have hmk : ((event W s e).marks.length ≤ s.marks.length ∨
        ¬(event W s e).marks.getLast? = some Mark.ran) := by
      rcases Nat.lt_or_ge s.marks.length (event W s e).marks.length with hlt | hge
      · exact Or.inr (fun hr => hl ⟨hlt, hr⟩)
      · exact Or.inl hge
    by_cases he : e = .terminal
    · subst he
      simp only [beq_self_eq_true, Bool.or_true] at hend
      rw [hend, us] at hc
      have hn : (event W s .terminal).calls.contains .carried = false := by simpa using hc
      have hn' : ¬Phase.carried ∈ (event W s .terminal).calls := by simpa using hn
      simp [hn', hmk]
    · simp [he, hmk]

theorem order_kept (W : World) (h : List Event) (s : State) (inv : s.held) :
    kept_order W s h := by
  induction h generalizing s with
  | nil => simp [kept_order]
  | cons e h ih => simp [kept_order, step_keeps W s e inv, ih _ (step_held W s e)]

theorem open_held (W : World) : (State.open W).held := by
  simp [State.held, State.open, State.with, State.synced]

/-- A replication end dispatches every carried call in its own turn, and otherwise a call runs only
in a turn where the reopen's wait has emptied and the identity is confirmed, after
that turn's rows landed: sealed calls. -/
theorem ordered :
    (worlds.filter (·.sealed)).all fun W => (histories events 3).all fun h =>
      kept_order W (State.open W) (h ++ drain) := by
  simp [order_kept, open_held]

/-- `ordered` for plain calls. -/
theorem ordered_plain :
    (worlds.filter (!·.sealed)).all fun W => (histories events 3).all fun h =>
      kept_order W (State.open W) (h ++ drain) := by
  simp [order_kept, open_held]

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

/-- A watch the app opened before a second reset is carried by it. -/
theorem reset_carries :
    (after (step member) (State.open member)
      [.opened, .reset, .connect, .confirm, .answer 0, .answer members]).calls == [.carried] &&
    (after (step member) (State.open member)
      [.opened, .reset, .connect, .confirm, .answer 0, .answer members, .answer later]).calls ==
      [.committed] := by
  decide +kernel

/-- A refusal before a later reset, or one no session heard, excuses no denial: both commit. -/
theorem refusal_reset :
    (settled member [.connect, .fail members, .reset]).calls == [.committed] &&
    !lost member [.connect, .fail members, .reset] &&
    (settled member [.fail members]).calls == [.committed] && !lost member [.fail members] := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem formed_free_0 :
    (histories unformable 3).all (upheld ⟨true, true, true, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem formed_free_1 :
    (histories unformable 3).all (upheld ⟨true, true, true, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem formed_free_2 :
    (histories unformable 3).all (upheld ⟨true, true, false, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem formed_free_3 :
    (histories unformable 3).all (upheld ⟨true, true, false, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem formed_free_4 :
    (histories unformable 3).all (upheld ⟨true, false, true, true, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
theorem formed_free_5 :
    (histories unformable 3).all (upheld ⟨true, false, true, false, .live, 1⟩) := by
  decide +kernel

set_option maxRecDepth 100000 in
set_option maxHeartbeats 0 in
/-- `settles` with a watch becoming unformed among the free events. -/
theorem formed_free :
    (worlds.filter fun W => W.sealed && W.stood == .live).all fun W =>
      (histories unformable 3).all (upheld W) := by
  rw [show worlds.filter fun W => W.sealed && W.stood == .live =
        [⟨true, true, true, true, .live, 1⟩,
         ⟨true, true, true, false, .live, 1⟩,
         ⟨true, true, false, true, .live, 1⟩,
         ⟨true, true, false, false, .live, 1⟩,
         ⟨true, false, true, true, .live, 1⟩,
         ⟨true, false, true, false, .live, 1⟩] by
    decide +kernel]
  simp only [List.all_cons, List.all_nil, formed_free_0, formed_free_1, formed_free_2,
    formed_free_3, formed_free_4, formed_free_5, Bool.and_self]

/-- The second provider of the account opened the only membership watch: the wait takes it, and the
call waits for its answer. -/
theorem shared_waits :
    (after (step member) (State.with member [] [members])
      [.connect, .confirm, .answer 0]).calls == [.carried] &&
    (after (step member) (State.with member [] [members])
      [.connect, .confirm, .answer 0, .answer members]).calls == [.committed] := by
  decide +kernel

/-- The first provider retiring closes its watches, which leave the wait, so the call never waits on
them: it commits on the second provider's membership watch, and is decided, not left waiting, when
the retired provider held the membership watch. -/
theorem retired :
    (after (step member) (State.with member [] [members])
      [.connect, .confirm, .answer members, .retire]).calls == [.committed] &&
    !(after (step member) (State.open member)
      [.connect, .confirm, .answer 0, .retire]).calls.contains .carried := by
  decide +kernel

/-- A watch unformed at the reopen is not waited on, beside a live membership watch. -/
theorem blocked_ignored :
    (after (step member) (State.with member [blocked] [])
      [.connect, .confirm, .answer 0, .answer members, .answer blocked]).calls == [.committed] &&
    (after (step member) (State.with member [blocked] [])
      [.connect, .confirm, .answer 0, .answer members]).calls == [.committed] := by
  decide +kernel

/-- A watch formed at the reopen that becomes unformed while the call waits leaves the wait. -/
theorem unformed_leaves :
    (after (step member) (State.open member)
      [.connect, .confirm, .answer members, .unform 0]).calls == [.committed] := by
  decide +kernel

/-- A membership held only by a watch unformed at the reopen is refused, kept as Called keeps a
denial. -/
theorem unformed_refused :
    (settled { member with stood := .unformed } []).calls == [.denied .caller] &&
    (settled { member with stood := .unformed, caller := false } []).written ==
      [Written.revision] := by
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

theorem leave_tests (s : State) (w : Nat) (o : Outcome) : (s.leave w o).tests = s.tests := by
  simp [State.leave]

theorem retire_tests (s : State) : s.retire.tests = s.tests := by
  suffices ∀ (l : List Nat) (t : State),
      (l.foldl (fun t w => t.leave w .left) t).tests = t.tests by
    simp [State.retire, this]
  intro l
  induction l with
  | nil => simp
  | cons w l ih => intro t; simp [ih, leave_tests]

theorem event_tests (W : World) (s : State) (e : Event) : (event W s e).tests = s.tests := by
  cases e <;> simp only [event] <;> (try split) <;> simp [leave_tests, retire_tests]

theorem step_tests (W : World) (s : State) (e : Event) : (step W s e).tests = s.tests + 1 := by
  simp only [step, settle]
  split <;> simp [dispatch, event_tests]

theorem after_tests (W : World) (h : List Event) (s : State) :
    (after (step W) s h).tests = s.tests + h.length := by
  induction h generalizing s with
  | nil => simp [after]
  | cons e h ih =>
    simp only [after, List.foldl_cons] at ih ⊢
    rw [ih, step_tests]; simp; omega

/-- Each turn makes exactly one test, the same with one carried call or three. -/
theorem cost :
    worlds.all fun W => (histories events 3).all fun h =>
      (after (step W) (State.open W) h).tests == h.length &&
        (after (step { W with calls := 3 }) (State.open { W with calls := 3 }) h).tests ==
          h.length := by
  simp [after_tests, State.open, State.with]

end Embedded.Synced
