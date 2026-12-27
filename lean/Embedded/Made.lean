import Embedded.Closed

/-!
# A call is the read it was made under

The model of Guessed call binding's one rule for one page, one core, the link and one call of one
source: every token answer the core hears for the source, its own ask's or the link's, a forced
empty one included and an unforced empty one aside, is a read, and names the source as it arrives
(crates/kernel/src/identity.rs, `token`; crates/kernel/src/watch.rs, `token`). A call is the
source's last read when the core takes it: bound to the person that read named, it runs only once
the deployment accepts a session as that person or the store holds that person's identity, which
is admitted offline (docs/spec/runtime/kernel.yaml, Admitted), and the link's give-up of the source
after refusing that person's token ends it `signedOut` (docs/spec/runtime/kernel.yaml, Gated;
docs/spec/sync/auth/switch.yaml, Refused). A refusal is confirmed by asking again forced while
attempts last, as Convex's `tryToReauthenticate` does. Before any read it waits, and the next read
binds it; once the core's own read failed with none of its own in flight it takes the person the
store stands for as a guess, which the next read binds or refuses (Binding.lean, `guess_safe`).

The page answers the core's asks and the link's (`ask`, `dial`) in any order, each with a token
naming a person or no one, or a failure, and knows which are forced (`fetchToken`'s
`forceRefreshToken`); an unforced empty answer, which both ask again forced
(packages/embedded/src/worker/port.ts, `answerAuth`; crates/remote/src/driver/link.rs,
`Session::token`), is no read to it either. Its answers and its posted calls cross one ordered port
to the core (`toCore`), so the page's last read when it makes a call is the core's when it takes
it. The page stamps the call's stage frame from that read, the bearer of its token, and holds a
call made before any read until the next one; a failure with none yet stamps it with the store's
identity key, which only a carrier reads.

`Rule` holds the design's choices, each `true`; a `false` is main's rule it replaces:

- `linkReads`: a link's token answer is a read. Main's core names only its own reads, and the
  admitted gate serves a still-unread call as whoever the deployment then accepts, so a call made
  under Ada's link read runs as Bob once his later session is accepted (`old_linkReads`, the
  carried row's `rebound`).
- `noRead`: an unforced empty answer is no read to the page. Main's page stamps it signed out
  while the core asks again forced and binds the call to Ada (`old_forced`, rift/forced-stamp).
- `reasked`: the link asks again forced after an unforced empty answer (rift/link-reask). Main's
  link connects on it, a read naming no one the page never saw (`old_reasked`, E1 round 3).
- `retried`: a refusal is the link's give-up, never one refused read: the link asks again forced
  while its confirmation attempts last, and gives up past them or when the forced read after a
  refusal names no one (crates/remote/src/driver/identity.rs, `rejected`; link.rs, `token`); only the give-up
  ends the refused person's calls (`new_skewed`, `new_signedout`). Its replacement ends the call at
  the first refusal, so a save made under an expired cached token is a `rejected`
  revision though a fresh token is accepted as the same person (`old_retried`, E7 round 1 of this
  design); `agrees` holds either way, and the trace shows the fault.
- `heard`: the give-up of any person moves the store to signed out, as the socket reopens under no
  token, and the page, told of it, clears its source as Convex's `tryToReauthenticate` does
  (`clearAuth`; packages/embedded/src/client/client.ts, `install`). A call the core takes before
  that clear was made while the page still stood as the person given up and is refused; one it takes
  after belongs to no one and runs signed out (`new_out`). Its replacement makes every call after
  the give-up no one's, so Ada's save crossing the give-up runs signed out (`old_heard`).
- `nobody`: a call made after a read naming no one belongs to no one, waits for the store to move to
  signed out and runs there. Its replacement refuses it until the store has moved, so one call is
  refused just before the move and runs just after it (`old_nobody`).
- `unpromoted`: a guess is laid naming no account, so a relaunch before any read ends the call as
  it ends an unread one (crates/kernel/src/calls.rs, `Account::record`). Its replacement lays the
  guess as a binding, which a relaunch then keeps though no read named the person
  (`old_promoted`, E8 on the code).

`agrees` holds where a read named the person the core bound a call to, the read the page made it
under where there was one, and the core ran it only as a person accepted, by the deployment or by
the store's hold. The kernel checks it over two searches of reads, each the core's or the link's,
answered, failed, refused and admitted in any order, each search ending a run once the call is
refused or run: `new_safe`, two reads with each refusal giving the source up at once, `move`, `run`,
`relaunch` and `leave` aside (3,946 states), and `new_confirmed_safe`, one read with both
confirmation attempts from a store holding Ada, every event included (1,272 states). Two reads with
confirmations are an `#eval` of the search (22,096 states, and 65,420 from a held store with every
event), all agreeing. Without `linkReads`, `noRead` or `reasked` that search finds 3,624, 3,720 and
480 states that do not agree, without `heard` the first finds 284, and without `unpromoted`, over
every event, 315.
Every counterexample to the settled stamp design replays as a
case: a call waiting across an account switch (`new_switched`, E1 round 2), a late admission of
an older read (`new_late`, E7 round 2), an unforced empty answer (`new_forced`, finding 3), a
token refused past the confirmation attempts (`new_refused`, E7 round 3), an expired token
refused once and its fresh one accepted (`new_retried`), a held store's offline save (`new_held`),
a fresh token refused once more
and the next accepted (`new_skewed`), a forced read naming no one after a refusal (`new_signedout`),
the link's
unforced empty answer (`new_reasked`), a guess across a relaunch (`new_relaunched`), another person's
give-up (`new_left`), a read naming a person before the store has moved to signed out
(`new_crossed`), two reads in flight (`new_two`, E7 round 1), and a format-1
store stamp across a store move (`new_moved`).

A read naming no one is that account's signout on its provider: it ends the calls waiting there as
a person, unread or guessed (docs/spec/runtime/kernel.yaml, Gated), and never makes one no one's.

Outside the model: a carried frame stamped with the store's identity key, which a carrier runs as
the store's person whoever's source made it (`outlived`, the stage's next format), and more than
one source generation (Binding.lean).
-/

namespace Embedded.Made

inductive Person where
  | ada | bob
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

/-- A token's person, `none` for a token naming no one. -/
abbrev Who := Option Person

/-- Who asked for a token, and whether forced. -/
inductive Ask where
  | own (forced : Bool)
  | link (forced : Bool)
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

def Ask.forced : Ask → Bool
  | .own f | .link f => f

def Ask.isOwn : Ask → Bool
  | .own _ => true
  | .link _ => false

def Ask.again : Ask → Ask
  | .own _ => .own true
  | .link _ => .link true

/-- The page's last read: none yet, a token's person, or a failure with none before it. -/
inductive Last where
  | unread
  | token (w : Who)
  | failed
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

/-- What a posted call's frame is stamped with: the bearer of its read, or the store's key. -/
inductive Stamp where
  | bearer (w : Who)
  | store
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

inductive Phase where
  | idle | held | posted | unread | guessed (p : Person) | bound (w : Who) | refused | ran (w : Who)
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

inductive Msg where
  | ans (t : Who) (a : Ask)
  | post (s : Stamp)
  /-- The page, told of the give-up, cleared its source. -/
  | clear
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

structure Rule where
  linkReads : Bool := true
  noRead : Bool := true
  reasked : Bool := true
  retried : Bool := true
  heard : Bool := true
  nobody : Bool := true
  unpromoted : Bool := true
  /-- How many refusals the link confirms by asking again forced before it gives the provider up
  (`AUTH_CONFIRMATION_ATTEMPTS`, Convex's `MAX_TOKEN_CONFIRMATION_ATTEMPTS`). -/
  attempts : Nat := 2
  /-- How many token reads the core asks and the link dials for together, forced ones aside. -/
  budget : Nat := 2

structure State where
  /-- The asks the page has not answered. -/
  asks : List Ask := []
  ops : Nat := 0
  last : Last := .unread
  toCore : List Msg := []
  /-- The person the source's last read named; `none` before any. -/
  named : Option Who := none
  /-- The link gave up the person the last read named, and no read or clear followed. -/
  given : Bool := false
  /-- The give-up's report the page has not heard. -/
  report : Bool := false
  /-- The page heard one and cleared its source, which answers no ask after. -/
  cleared : Bool := false
  /-- The core's own last read failed. -/
  failed : Bool := false
  /-- The link's reads the core heard whose session the deployment has not yet answered, each
  with whether it was forced. -/
  pending : List (Who × Bool) := []
  /-- The deployment's refusals since it last accepted a session (crates/remote/src/driver/identity.rs,
  `rejected`). -/
  rejections : Nat := 0
  /-- The person whose token the deployment last refused, while the link asks again forced. -/
  refusing : Option Who := none
  /-- The person the deployment last accepted a session as. -/
  admitted : Option Who := none
  stand : Person := .ada
  /-- The store holds its person's identity, which is admitted offline by the token's `iss` and
  `sub` (docs/spec/runtime/kernel.yaml, Admitted). -/
  held : Bool := false
  moved : Bool := false
  phase : Phase := .idle
  /-- The page's last read when the call was made, a ghost. -/
  owner : Option Who := none
  /-- The read that bound the call, a ghost; `none` while none has. -/
  bond : Option Who := none
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

inductive Event where
  | ask
  | dial
  | answer (i : Nat) (t : Who)
  | fail (i : Nat)
  | make
  | core
  | admit (i : Nat) (accepted : Bool)
  | move
  | run
  | relaunch
  /-- The page hears the give-up. -/
  | hear
  /-- The store, its source naming no one, moves to signed out once nothing exclusive holds it. -/
  | leave
  deriving DecidableEq, BEq, ReflBEq, LawfulBEq, Repr, Lean.ToExpr

def events : List Event :=
  [.ask, .dial] ++ ([0, 1].flatMap fun i => [none, some .ada, some .bob].map (.answer i)) ++
    [.fail 0, .fail 1, .make, .core] ++ ([0, 1].flatMap fun i => [true, false].map (.admit i)) ++
    [.move, .run, .relaunch, .hear, .leave]

/-- The page posts a call made under its read `l`. -/
def State.post (s : State) (l : Last) : State :=
  match l with
  | .unread => { s with phase := .held }
  | .token w =>
    { s with phase := .posted, owner := some w, toCore := s.toCore ++ [.post (.bearer w)] }
  | .failed => { s with phase := .posted, toCore := s.toCore ++ [.post .store] }

/-- The core hears a read naming `w`: a waiting call binds to it, a guessed one only if it names
the guess. One naming no one ends the calls made before it, and one naming a person ends a call
still waiting as no one's. -/
def State.read (s : State) (w : Who) : State :=
  let phase := match s.phase, w with
    | .guessed p, _ => if w = some p then Phase.bound w else .refused
    | .unread, none => .refused
    | .unread, _ => .bound w
    | .bound (some _), none => .refused
    | .bound none, some _ => .refused
    | ph, _ => ph
  let bond := match s.phase, phase with
    | .bound _, _ => s.bond
    | _, .bound _ => some w
    | _, _ => s.bond
  { s with named := some w, given := false, failed := false, phase, bond }

/-- The core may guess once its own read failed and none of its own is in flight. -/
def State.guessable (s : State) : Bool :=
  s.failed && !(s.asks.any Ask.isOwn) &&
    !(s.toCore.any fun | .ans _ a => a.isOwn | .post _ | .clear => false)

/-- The deployment accepted a session as `w`, or the store holds `w`'s identity. -/
def State.accepts (s : State) (w : Who) : Bool :=
  s.admitted = some w || (s.held && w = some s.stand)

/-- The link gives up the source after refusing `w`'s token (`Session::refuse`, `Effect::Refused`;
docs/spec/sync/auth/switch.yaml, Refused): the calls bound to `w` end `signedOut`, the socket
reopens under no token, a session no read was dialed with, whose identity moves the store off
whoever it holds, `w` or not, and the page is told. -/
def State.giveUp (s : State) (w : Who) : State :=
  let phase := match s.phase with
    | .bound v => if v = w && w.isSome then Phase.refused else .bound v
    | .unread | .guessed _ => .refused
    | ph => ph
  { s with
    admitted := some none, phase, held := false, rejections := 0, refusing := none
    given := s.named.any Option.isSome, report := true }

/-- The core takes the page's clear: its source names no one, and no ask or session of it counts. -/
def State.clear (s : State) : State :=
  { s.read none with asks := [], pending := [], refusing := none, rejections := 0 }

/-- The core takes a call: refused while the person its source named stands given up and the page
has not said it heard, else its source's last read's. -/
def State.take (r : Rule) (s : State) : State :=
  if s.given then
    if r.heard then { s with phase := .refused }
    else { s with phase := .bound none, bond := some none }
  else match s.named with
    | some w =>
      if w = none && !r.nobody && s.admitted ≠ some none then { s with phase := .refused }
      else { s with phase := .bound w, bond := some w }
    | none => { s with phase := if s.guessable then .guessed s.stand else .unread }

/-- The call is refused or ran: nothing after changes whom it ran as. -/
def State.decided (s : State) : Bool :=
  match s.phase with
  | .refused | .ran _ => true
  | _ => false

def act (r : Rule) (s : State) : Event → Option State
  | .ask =>
    if s.ops ≥ r.budget || s.given || s.cleared then none
    else some { s with asks := s.asks ++ [.own false], ops := s.ops + 1 }
  | .dial =>
    if s.ops ≥ r.budget || s.given || s.cleared then none
    else some { s with asks := s.asks ++ [.link false], ops := s.ops + 1 }
  | .answer i t =>
    if s.cleared then none else
    match s.asks[i]? with
    | none => none
    | some a =>
      let s := { s with asks := s.asks.eraseIdx i, toCore := s.toCore ++ [Msg.ans t a] }
      if r.noRead && t = none && !a.forced then some s
      else
        let s := { s with last := .token t }
        if s.phase = .held then some (s.post s.last) else some s
  | .fail i =>
    if s.cleared then none else
    match s.asks[i]? with
    | none => none
    | some a =>
      let s := { s with asks := s.asks.eraseIdx i, failed := s.failed || a.isOwn }
      if s.last ≠ .unread then some s
      else
        let s := { s with last := .failed }
        if s.phase = .held then some (s.post .failed) else some s
  | .make => if s.phase ≠ .idle then none else some (s.post s.last)
  | .core =>
    match s.toCore with
    | [] => none
    | m :: rest =>
      let s := { s with toCore := rest }
      match m with
      | .ans t a =>
        if t = none && !a.forced && (r.reasked || a.isOwn) then
          some { s with asks := s.asks ++ [a.again], ops := s.ops + 1 }
        else
          match a, s.refusing with
          | .link true, some p =>
            if t = none then some ((s.read t).giveUp p)
            else
              let s := { s with pending := s.pending ++ [(t, true)] }
              if r.linkReads then some (s.read t) else some s
          | _, _ =>
            let s := if a.isOwn then s else { s with pending := s.pending ++ [(t, a.forced)] }
            if a.isOwn || r.linkReads then some (s.read t) else some s
      | .post _ => some (s.take r)
      | .clear => some s.clear
  | .admit i accepted =>
    match s.pending[i]? with
    | none => none
    | some (w, _) =>
      let s := { s with pending := s.pending.eraseIdx i }
      if !accepted then
        let rejections := s.rejections + 1
        if !r.retried || rejections > r.attempts then some (s.giveUp w)
        else
          let asks := s.asks ++ [.link true]
          some { s with asks, ops := s.ops + 1, rejections, refusing := some w }
      else
        let s := { s with
          admitted := some w, held := s.held && w.isSome, rejections := 0, refusing := none }
        if !r.linkReads && s.phase = .unread then some { s with phase := .bound w } else some s
  | .move => if s.moved then none else some { s with stand := .bob, moved := true }
  | .run =>
    match s.phase with
    | .bound w => if s.accepts w then some { s with phase := .ran w } else none
    | _ => none
  | .relaunch =>
    let fresh (phase : Phase) (bond : Option Who) : Option State :=
      some { s with
        phase, bond, asks := [], last := .unread, toCore := [], named := none, failed := false,
        given := false, report := false, cleared := false,
        pending := [], rejections := 0, refusing := none, admitted := none }
    match s.phase with
    | .bound none => fresh .refused s.bond
    | .bound _ => fresh s.phase s.bond
    | .unread => fresh .refused s.bond
    | .guessed p => if r.unpromoted then fresh .refused s.bond else fresh (.bound (some p)) s.bond
    | _ => none
  | .hear =>
    if !s.report then none
    else some { s with
      report := false, cleared := true, last := .token none, toCore := s.toCore ++ [.clear] }
  | .leave =>
    if s.named = some none && (s.held || s.admitted ≠ some none) then
      some { s with admitted := some none, held := false }
    else none

def step (r : Rule) (s : State) (e : Event) : Option State :=
  if s.decided then none else act r s e

/-- The core bound the call by a read naming the person it is bound to, the read the page made it
under where there was one, and ran it only as a person the deployment or the store's hold accepts. -/
def agrees (s : State) : Bool :=
  let own (w : Who) : Bool := s.owner.all (· = w) && s.bond = some w
  match s.phase with
  | .bound w => own w
  | .ran w => own w && s.accepts w
  | _ => true

def run (r : Rule) (s : State) : List Event → Option State
  | [] => some s
  | e :: es => (step r s e).bind (run r · es)

/-- A cheap mix of a state's shape: equal states mix alike, so the search files each state by its
mix and compares it only with the states filed beside it. -/
def State.mix (s : State) : Nat :=
  let phase := match s.phase with
    | .idle => 0 | .held => 1 | .posted => 2 | .unread => 3 | .guessed _ => 4 | .bound _ => 5
    | .refused => 6 | .ran _ => 7
  let who : Option Who → Nat := fun
    | none => 0 | some none => 1 | some (some .ada) => 2 | some (some .bob) => 3
  let last := match s.last with
    | .unread => 0 | .token w => 1 + who (some w) | .failed => 5
  [phase, last, if s.held then 1 else 0, s.ops, s.asks.length, s.toCore.length, s.pending.length, who s.named,
    who s.admitted, who s.owner, who s.bond, if s.failed then 1 else 0, if s.moved then 1 else 0,
    if s.given then 1 else 0, if s.report then 1 else 0, if s.cleared then 1 else 0].foldl
    (fun h x => h * 11 + x) 0

/-- Every event but `move`, `run`, `relaunch` and `leave`. -/
def calm : List Event :=
  events.filter fun e => e ≠ .move && e ≠ .run && e ≠ .relaunch && e ≠ .leave

theorem run_eq (r : Rule) (s : State) (es : List Event) : run r s es = es.foldlM (step r) s := by
  induction es generalizing s with
  | nil => rfl
  | cons e es ih => simp only [run, List.foldlM_cons]; cases step r s e <;> simp [ih]

closed_states quick : State by State.mix, step { attempts := 0 }, calm, agrees from {}

/-- Every interleaving of the design with two reads, each refusal giving the source up at once:
in every state it reaches the core bound a call as the read it was made under, and ran it only as
accepted. -/
theorem new_safe (es : List Event) (within : ∀ e ∈ es, e ∈ calm) (s : State)
    (ran : run { attempts := 0 } {} es = some s) : agrees s = true :=
  Embedded.Closed.every_run State.mix (step { attempts := 0 }) calm quick {} (by decide +kernel)
    quick.closed es within s (run_eq .. ▸ ran)

closed_states confirmed : State by State.mix, step { budget := 1 }, events, agrees from
  { held := true }

/-- Every interleaving of one read with the link's confirmation attempts, from a store holding
Ada, `move`, `run` and `relaunch` included. The two searches together leave out two reads with
confirmations, which an `#eval` of the search closes at 22,096 states from a store holding no one
and 65,420 from one holding Ada with every event, all agreeing. -/
theorem new_confirmed_safe (es : List Event) (within : ∀ e ∈ es, e ∈ events) (s : State)
    (ran : run { budget := 1 } { held := true } es = some s) : agrees s = true :=
  Embedded.Closed.every_run State.mix (step { budget := 1 }) events confirmed { held := true }
    (by decide +kernel) confirmed.closed es within s (run_eq .. ▸ ran)

#guard (Embedded.Closed.reached State.mix (step { attempts := 0 }) calm {}).size = 3946
#guard (Embedded.Closed.reached State.mix (step { budget := 1 }) events { held := true }).size = 1272

/-- Main's core names no link read: a call made under Ada's link read is unread to the core, and
the admitted gate binds it to Bob, whose later session the deployment accepts. -/
theorem old_linkReads :
    ((run { linkReads := false } {} [.dial, .dial, .answer 0 (some .ada), .make,
      .answer 0 (some .bob), .core, .core, .core, .admit 1 true]).map agrees) = some false := by
  decide +kernel

/-- Finding 3: main's page reads an unforced empty answer as signed out and posts the call under
it, while the core asks again forced and binds it to Ada. -/
theorem old_forced :
    ((run { noRead := false } {} [.ask, .answer 0 none, .make, .core, .core,
      .answer 0 (some .ada), .core]).map agrees) = some false := by
  decide +kernel

/-- The call made after the unforced empty answer waits in the page until the forced read names
Ada, and is bound to Ada. -/
theorem new_forced :
    ((run {} {} [.ask, .answer 0 none, .make, .core, .answer 0 (some .ada), .core, .core]).map
      fun s => agrees s && s.phase == .bound (some .ada)) = some true := by
  decide +kernel

/-- E1 round 3: main's link connects on its unforced empty answer, a read naming no one that the
page never saw, and the call made under Ada's read is bound to no one. -/
theorem old_reasked :
    ((run { reasked := false } {} [.ask, .dial, .answer 0 (some .ada), .core, .answer 0 none,
      .core, .make, .core]).map agrees) = some false := by
  decide +kernel

/-- The link asks again forced; its forced empty answer is a read the page saw, naming no one. -/
theorem new_reasked :
    ((run {} {} [.ask, .dial, .answer 0 (some .ada), .core, .answer 0 none, .core,
      .answer 0 none, .core, .make, .core]).map fun s =>
        agrees s && s.phase == .bound none) = some true := by
  decide +kernel

/-- E1 round 2: a call made under Ada's read, then Bob's read and his session accepted: the call
stays Ada's and does not run as Bob. -/
theorem new_switched :
    ((run {} {} [.ask, .dial, .answer 0 (some .ada), .make, .answer 0 (some .bob), .core, .core,
      .core, .admit 0 true]).map fun s =>
        agrees s && s.phase == .bound (some .ada) && s.admitted == some (some .bob)) =
      some true := by
  decide +kernel

/-- E7 round 2: the deployment accepts the session dialed with Bob's older read after Ada's newer
read; the call made under Ada's read is Ada's, and runs only once Ada's session is accepted. -/
theorem new_late :
    ((run {} {} [.dial, .dial, .answer 0 (some .bob), .answer 0 (some .ada), .core, .core,
      .admit 0 true, .make, .core]).map fun s =>
        agrees s && s.phase == .bound (some .ada) && (step {} s .run).isNone) = some true ∧
    ((run {} {} [.dial, .dial, .answer 0 (some .bob), .answer 0 (some .ada), .core, .core,
      .admit 0 true, .make, .core, .admit 0 true, .run]).map fun s =>
        agrees s && s.phase == .ran (some .ada)) = some true := by
  decide +kernel

/-- E7 round 3: Bob's token, which the deployment refuses past its confirmation attempts, the
link giving the provider up: the call made under it is refused, never run signed out. -/
theorem new_refused :
    ((run {} {} [.dial, .answer 0 (some .bob), .make, .core, .core, .admit 0 false,
      .answer 0 (some .bob), .core, .admit 0 false, .answer 0 (some .bob), .core,
      .admit 0 false]).map fun s =>
        agrees s && s.phase == .refused) = some true := by
  decide +kernel

/-- E7, round 1 of this design: Ada's cached token, expired on the deployment's clock, is refused
once on an unforced dial. Ending the call there makes her save a `rejected` revision, though she
was never signed out. -/
theorem old_retried :
    ((run { retried := false } {} [.dial, .answer 0 (some .ada), .make, .core, .core,
      .admit 0 false]).map fun s => s.phase == .refused) = some true := by
  decide +kernel

/-- The link asks again forced, a fresh token of Ada's is accepted, and her save runs once. -/
theorem new_retried :
    ((run {} {} [.dial, .answer 0 (some .ada), .make, .core, .core, .admit 0 false,
      .answer 0 (some .ada), .core, .admit 0 true, .run]).map fun s =>
        agrees s && s.phase == .ran (some .ada)) = some true := by
  decide +kernel

/-- Case 3 offline: a store holding Ada, her token read succeeding with no deployment; her save
runs at once, as the store's identity is admitted offline. A store holding no one waits. -/
theorem new_held :
    ((run {} { held := true } [.ask, .answer 0 (some .ada), .make, .core, .core, .run]).map
      fun s => agrees s && s.phase == .ran (some .ada)) = some true ∧
    ((run {} {} [.ask, .answer 0 (some .ada), .make, .core, .core]).map fun s =>
      (step {} s .run).isNone) = some true := by
  decide +kernel

/-- E7 round 1: two reads in flight answered Ada then Bob; a call made between them is Ada's. -/
theorem new_two :
    ((run {} {} [.ask, .dial, .answer 0 (some .ada), .make, .answer 0 (some .bob), .core, .core,
      .core]).map fun s => agrees s && s.phase == .bound (some .ada)) = some true := by
  decide +kernel

/-- A format-1 store stamp: the core's own read fails, the call is stamped with the store's key
while it stands for Ada, the store moves to Bob before the core takes it, so its guess is Bob, and
the link's read naming Ada refuses it. -/
theorem new_moved :
    ((run {} {} [.ask, .fail 0, .make, .move, .core, .dial, .answer 0 (some .ada), .core]).map
      fun s => agrees s && s.phase == .refused) = some true := by
  decide +kernel

/-- E8, the code's round 1: a call laid on a guess of Ada as though a read had bound it, the app
relaunched before any read: Bob's read leaves it bound to Ada, whom no read named for it. -/
theorem old_promoted :
    ((run { unpromoted := false } {} [.ask, .fail 0, .make, .core, .relaunch, .dial,
      .answer 0 (some .bob), .core]).map fun s =>
        s.phase == .bound (some .ada) && !agrees s) = some true := by
  decide +kernel

/-- A guess is laid naming no account, so a relaunch ends it `signedOut` as it ends an unread call;
a call a read bound keeps its person across one, and runs once she is accepted. -/
theorem new_relaunched :
    ((run {} {} [.ask, .fail 0, .make, .core, .relaunch]).map fun s =>
      agrees s && s.phase == .refused) = some true ∧
    ((run {} {} [.dial, .answer 0 (some .ada), .make, .core, .core, .relaunch, .dial,
      .answer 0 (some .ada), .core, .admit 0 true, .run]).map fun s =>
        agrees s && s.phase == .ran (some .ada)) = some true := by
  decide +kernel

/-- E1, the code's round 1: a store standing for Ada, Bob's refused source given up: the socket
reopened under no token moves the store off Ada too. -/
theorem new_left :
    ((run {} { held := true } [.dial, .answer 0 (some .bob), .core, .admit 0 false,
      .answer 0 none, .core]).map fun s =>
        !s.held && s.admitted == some none) = some true := by
  decide +kernel

/-- Ada's source given up, every call after it no one's: the save she made before her page heard,
crossing the give-up, runs signed out. -/
theorem old_heard :
    ((run { heard := false, attempts := 0 } { held := true } [.dial, .answer 0 (some .ada), .core,
      .make, .admit 0 false, .core, .run]).map fun s =>
        s.phase == .ran none && !agrees s) = some true := by
  decide +kernel

/-- That save is refused, never run signed out; one made once the page heard runs signed out. -/
theorem new_out :
    ((run { attempts := 0 } { held := true } [.dial, .answer 0 (some .ada), .core, .make,
      .admit 0 false, .core]).map fun s => agrees s && s.phase == .refused) = some true ∧
    ((run { attempts := 0 } { held := true } [.dial, .answer 0 (some .ada), .core, .admit 0 false,
      .hear, .make, .core, .core, .run]).map fun s =>
        agrees s && s.phase == .ran none) = some true := by
  decide +kernel

/-- Refusing a call until the store has moved: made after the read naming no one, it is refused
just before the move and runs signed out just after it. -/
theorem old_nobody :
    ((run { nobody := false } { held := true } [.ask, .answer 0 none, .core, .answer 0 none, .core,
      .make, .core]).map fun s => s.phase == .refused) = some true ∧
    ((run { nobody := false } { held := true } [.ask, .answer 0 none, .core, .answer 0 none, .core,
      .leave, .make, .core, .run]).map fun s => s.phase == .ran none) = some true := by
  decide +kernel

/-- It waits for the move, never running on the store's hold of Ada, and runs signed out; one made
after the move does too. -/
theorem new_nobody :
    ((run {} { held := true } [.ask, .answer 0 none, .core, .answer 0 none, .core, .make,
      .core]).map fun s => s.phase == .bound none && (step {} s .run).isNone) = some true ∧
    ((run {} { held := true } [.ask, .answer 0 none, .core, .answer 0 none, .core, .make, .core,
      .leave, .run]).map fun s => agrees s && s.phase == .ran none) = some true ∧
    ((run {} { held := true } [.ask, .answer 0 none, .core, .answer 0 none, .core, .leave, .make,
      .core, .run]).map fun s => agrees s && s.phase == .ran none) = some true := by
  decide +kernel

/-- A read naming Bob before the store has moved ends the call that waits as no one's: it never runs
as Bob. -/
theorem new_crossed :
    ((run {} { held := true } [.ask, .dial, .answer 1 none, .core, .answer 1 none, .core, .make,
      .core, .answer 0 (some .bob), .core]).map fun s =>
        agrees s && s.phase == .refused) = some true := by
  decide +kernel

/-- E7 round 2: Ada's expired token refused, and the fresh one refused too (clock skew, or a key
the deployment has not fetched): attempts remain, the link asks forced again, the third token is
accepted as Ada, and her save runs once. -/
theorem new_skewed :
    ((run {} {} [.dial, .answer 0 (some .ada), .make, .core, .core, .admit 0 false,
      .answer 0 (some .ada), .core, .admit 0 false, .answer 0 (some .ada), .core,
      .admit 0 true, .run]).map fun s => agrees s && s.phase == .ran (some .ada)) =
      some true := by
  decide +kernel

/-- E7 round 2: Ada's token refused, and the forced read after it names no one: the link gives up,
and her waiting save ends `signedOut`, that read being her signout on the provider
(docs/spec/runtime/kernel.yaml, Gated). -/
theorem new_signedout :
    ((run {} {} [.dial, .answer 0 (some .ada), .make, .core, .core, .admit 0 false,
      .answer 0 none, .core]).map fun s => agrees s && s.phase == .refused) = some true := by
  decide +kernel

end Embedded.Made
