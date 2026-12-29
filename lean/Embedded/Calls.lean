/-!
Model for landing 5 of designs/watches.md, corrected at main b51dd01689: one call, one record, one
stage, and the event its wait is filed under.
Rules: runtime/kernel.yaml Gated, Admitted, Loaded, Decided, Recorded, Awaited, Barred, Sessioned,
Mapped, Reopened, Broken; mutations/online.yaml Barrier, Offline; sync/hosted.yaml Action,
Indeterminate, Resolved; storage/outbox.md Parked, Forwarded; storage/end.md Sync, Failed;
storage/close.md Drained.

Part A: `step`, the whole transition of one call, and what holds of every call and every event.
  `judge` is `Calls::arrive`: where a call that is not running stands, by the facts alone. `door`
  is what identity's events do to a call in a device wait. `hold` is the one place that puts a
  call in a wait, and it lays (Gated).
Part B: a call's whole life: its caller hears once.
Part C: no wait without the event that ends it (general), and every call ends (bounded).
Part D: the table: arrival order; the index, whose keys are a function of the record alone
  (`keys`, `reach`, `wake_all`, `wake_only`, `wake_ordered`, `index_kept`, `index_wakes`,
  `reach_names`, `load_keys`); and
  the line of mutations behind one that waits.
Part E: the outbox row beside the record: a process end and a refused store step.
Part F: the barrier as landing 5 keeps it (a sequence, placed again after a reset).
Part G: the fault this landing removes, under today's holders and under the one table.
Part H: which mutations a turn took, read off the stage.
Part N: Gated's lay and binding, general: no step leaves a replicated mutation waiting without
  its row (`laid_before_waits`); a call that waits is bound to the account it ran under
  (`waits_bound`); a judgement binds a free call only to the account the store stands as
  (`judge_free`).

General (every call, fact state and event, by proof): Parts A, B, D, E, H, N, and `wakes`,
`filed_kept` of Part C. Bounded (`#guard`: evaluated at each build, not proved): the 6,000 calls
of Part C and the barrier traces of Part F.
Left out: what a run does; the content of arguments, receipts and acks; everything delivery holds
after an answer is decided.
-/
set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option maxRecDepth 4096
namespace Embedded.Calls

inductive Kind where
  /-- a replicated mutation: runs on the device, the deployment decides a throw -/
  | replicated
  /-- a device-only mutation -/
  | local
  /-- a device action: runs until it settles or awaits -/
  | action
  /-- a mutation the deployment alone runs -/
  | plain
  /-- an action the deployment runs -/
  | hosted
  /-- a query: the first answer of a watch -/
  | query
  deriving DecidableEq, Repr

/-- Whom a call runs as (Gated): bound once. `free` runs as its stand admits; an unread or guessed
one is whoever its source's next read names, and the source is its wait's alone. -/
inductive Bound where
  | free | unread | guessed (s : Nat) | named (s : Nat) | nobody
  deriving DecidableEq, Repr

/-- The event a waiting call is filed under. -/
inductive Until where
  /-- its place in the line -/
  | turn
  /-- a token read of its source -/
  | source (src : Nat)
  /-- its provider's admission -/
  | gate (p : Nat)
  /-- a live provider naming its account while the store stands there -/
  | account (s : Nat)
  /-- a pack that serves -/
  | pack
  /-- the device slot's answer -/
  | slot
  /-- what its run met: keys, a looked-up row, a page, bytes, or the reach -/
  | loaded
  /-- a read the store failed, read again -/
  | store
  /-- the call it joined -/
  | call (id : Nat)
  /-- its query's first answer -/
  | watch (w : Nat)
  /-- every push up to its barrier settled and placed -/
  | push (seq : Nat)
  /-- its barrier placed again after a reset -/
  | placed
  /-- the sync that covers its forward -/
  | fence (n : Nat)
  /-- a session that takes it -/
  | session
  /-- the pending write that maps an id in its arguments -/
  | row (r : Nat)
  /-- its outbox row's settle -/
  | write
  /-- whether its commit outlived its instance -/
  | sync
  deriving DecidableEq, Repr

inductive Told where
  | answer | threw | refused | unheld | signedOut | left | offline | unmapped | failed | lost
  | closed | indeterminate
  deriving DecidableEq, Repr

/-- What the call does next; a wait names the event that lets it. -/
inductive Stage where
  /-- next: its run on the device -/
  | waits (u : Until)
  /-- the engine holds its run -/
  | runs
  /-- its commit is made, the commit's own step owed -/
  | lands
  /-- the deployment decides it; not on the socket -/
  | goes (u : Until)
  /-- on the socket under its request id -/
  | sent
  /-- its answer is decided, one step owed before it leaves -/
  | told (t : Told) (u : Until)
  deriving DecidableEq, Repr

structure Call where
  /-- The provider it stands on (`request.stand`); none: any. A later event moves it to another
  provider, never to another subject (Gated). -/
  stand : Option Nat
  kind : Kind
  subject : Bound
  /-- the outbox holds its row (Parked, Forwarded) -/
  laid : Bool
  /-- a host call still waits to hear -/
  caller : Bool
  stage : Stage
  deriving DecidableEq, Repr

/-- How a run on the device ended, as the turn reduces `handlers::Ran` (Decided, Loaded, Recorded). -/
inductive Outcome where
  /-- answered, nothing to land -/
  | returned
  /-- its commit is made -/
  | committed
  /-- its commit is made and its sync failed (storage/end.md, Sync) -/
  | unsettled
  | threw | unheld | refused
  /-- the engine holds it -/
  | awaits
  /-- it met what a mutation waits for -/
  | unready
  /-- a read the platform failed -/
  | unread
  /-- the lay or forward its verdict owed was refused by the store -/
  | unstored
  deriving DecidableEq, Repr

/-- Whether a deployment can answer (Offline; sync/replication.yaml, Terminal). -/
inductive Deployment where
  | none | reachable | unreachable | ended
  deriving DecidableEq, Repr

/-- A provider's admission (Admitted). -/
inductive Gate where
  | awaited | admitted | offline
  deriving DecidableEq, Repr

/-- The facts a judgement reads, each owned once outside the call (Gated): `Calls::gates`, the
`live` list `Identity::named` answers, and `Calls::stands`. -/
structure Facts where
  /-- Each live provider's admission. -/
  gates : List (Nat × Gate)
  /-- The account each live provider's last read names. -/
  live : List (Nat × Nat)
  /-- The account the store stands as. -/
  stands : Option Nat
  /-- Whether a call standing on no provider names a partition the store is not in
  (`Stand::Partition`, calls.rs:1444-1450). False for one standing on `Any`. -/
  apart : Bool
  deriving DecidableEq, Repr

def Facts.gate (f : Facts) (p : Nat) : Option Gate := (f.gates.find? fun g => g.1 == p).map (·.2)

/-- Another live provider naming `s` (`Calls::naming`). -/
def Facts.other (f : Facts) (s but : Nat) : Option Nat :=
  (f.live.find? fun n => n.2 == s && n.1 != but).map (·.1)

inductive Verdict where
  | serve | wait (p : Nat) | left | offline (p : Nat)
  deriving DecidableEq, Repr

/-- `Calls::verdict`: where a call stands by its provider's admission alone. -/
def Facts.verdict (f : Facts) : Option Nat → Verdict
  | none => if f.apart then .left else .serve
  | some p =>
    match f.gate p with
    | some .admitted => .serve
    | some .awaited => .wait p
    | some .offline => .offline p
    | none => .left

/-- What identity tells the calls (`Calls::gate`, `named`, `end_unread`, `given_up`, `forget`,
`stood`, `landed`), each after the fact it carries has moved in `Facts`. -/
inductive Door where
  | gate (p : Nat) (g : Gate)
  | read (p src : Nat) (names : Option Nat)
  | endUnread (p : Nat) (nobody : Bool)
  | givenUp (p : Nat) (who : Option Nat)
  | retired (p : Nat)
  | stood (moved named : Bool)
  | moved
  deriving DecidableEq, Repr

inductive Event where
  | door (x : Door)
  /-- its turn; `last` the highest queued push -/
  | turn (last : Nat) (synced : Bool)
  | ran (o : Outcome) (last : Nat) (synced : Bool)
  | engineGone
  | landed
  /-- its barrier is passed; the fence its forward waits for -/
  | passed (fence : Option Nat)
  | placedAt (seq : Nat)
  /-- an emptied reopen numbered the pushes again -/
  | reset
  | fenced
  | session
  /-- a pending write may map an id in its arguments -/
  | queued (r : Nat)
  | mapped (r : Nat)
  | unmappable
  /-- no deployment can answer any more -/
  | undeployed
  | answered (returned : Bool)
  /-- the driver ended with it, numbered -/
  | unsent
  /-- the socket was lost -/
  | lost
  | wrote (ok : Bool)
  | survived (whole : Bool)
  /-- the call it joined was told -/
  | heard (id : Nat) (t : Told)
  | shown (w : Nat)
  | abandon
  /-- the store left the partition it was forwarded in -/
  | left
  /-- the store began to close, or its instance ended -/
  | halted
  /-- the store is closed -/
  | closed
  deriving DecidableEq, Repr

structure Next where
  call : Option Call
  told : Option Told
  deriving DecidableEq, Repr

def stay (c : Call) : Next := ⟨some c, none⟩
/-- The call leaves the table told `t`: its caller hears it, and with none a laid call keeps it. -/
def tell (t : Told) : Next := ⟨none, some t⟩
/-- The caller is told and the record stays, no caller on it. -/
def part (c : Call) (t : Told) : Next := ⟨some { c with caller := false }, some t⟩
/-- The record leaves with nobody to tell: its caller withdrew or already heard. -/
def drop : Next := ⟨none, none⟩

def wait (u : Until) (c : Call) : Call := { c with stage := .waits u }
/-- A replicated mutation that waits is laid before it waits (Loaded, Parked). -/
def lay (c : Call) : Call := { c with laid := c.laid || c.kind == .replicated }

def bound : Bound → Bool
  | .named _ | .nobody => true
  | .free | .unread | .guessed _ => false

def decides : Deployment → Bool
  | .reachable | .unreachable => true
  | .none | .ended => false

def mutation : Kind → Bool
  | .replicated | .local | .plain => true
  | .action | .hosted | .query => false

/-- A forward waits at its barrier for the sync that covers it (storage/durability.md, Sent). -/
def barred (last : Nat) (synced : Bool) : Until := if synced then .push last else .fence last

/-- The waits a run met (`Held::Unlanded`): a mutation in one holds the line behind it. -/
def loads : Until → Bool
  | .pack | .slot | .loaded | .store => true
  | _ => false

/-- `Calls::admitted`: a replicated mutation bound to no account is bound, as it becomes ready, to
the account the store stands as. -/
def admit (f : Facts) (c : Call) : Call :=
  match c.subject, c.kind, c.stand, f.stands with
  | .free, .replicated, some _, some s => { c with subject := .named s }
  | _, _, _, _ => c

/-- serve.rs, `Open::load`: any call that waits once taken up is bound to the account it ran
under (Gated). -/
def ranAs (f : Facts) (c : Call) : Call :=
  match c.subject, c.stand, f.stands with
  | .free, some _, some s => { c with subject := .named s }
  | _, _, _ => c

/-- Whether a read has yet to bind it: such a call stays under its source. -/
def unbound : Bound → Bool
  | .unread | .guessed _ => true
  | _ => false

/-- Gated: the turn that makes a call wait lays it before it waits. One place lays. -/
def hold (u : Until) (c : Call) : Next :=
  stay (if unbound c.subject then lay c else wait u (lay c))

/-- `Calls::arrive`: where a call that is not running stands, by the facts alone. Every entry to
the line and every move of a fact it reads passes here. -/
def judge (f : Facts) (c : Call) : Next :=
  match f.verdict c.stand with
  | .serve =>
    match c.subject, c.stand with
    | .unread, _ | .guessed _, _ => hold .turn c
    | .nobody, some p => if f.stands.isSome then hold (.gate p) c else stay (wait .turn c)
    | .named s, _ => if f.stands = some s then stay (wait .turn c) else hold (.account s) c
    | _, _ => stay (wait .turn (admit f c))
  | .wait p => hold (.gate p) c
  | .left =>
    match c.subject, c.kind with
    | .named s, .replicated => hold (.account s) c
    | _, _ => tell .left
  | .offline p => if c.laid then hold (.gate p) (admit f c) else tell .offline

/-- A judgement moves a call in the line; one a run's wait holds keeps its place until the line
moves (`Calls::landed`). -/
def settle (f : Facts) (u : Until) (c : Call) : Next := if loads u then stay c else judge f c

/-- A call in a device wait `u`, told what identity tells the calls. The index delivers it only
where one of the record's keys is one the event reaches (`keys`, `reach`). -/
def door (f : Facts) (c : Call) (u : Until) : Door → Next
  | .gate p g =>
    match u with
    | .turn => judge f c
    | .gate _ | .source _ => if g = .awaited then stay c else judge f c
    | .account s =>
      if g = .admitted ∧ f.stands = some s then judge f { c with stand := some p } else stay c
    | _ => stay c
  | .read p src names =>
    match u, c.subject with
    | .source s, .unread =>
      if s = src then
        match names with
        | some n => judge f { c with subject := .named n }
        | none => tell .signedOut
      else stay c
    | .source s, .guessed g =>
      if s = src ∧ names = some g then judge f { c with subject := .named g }
      else if s = src then tell .signedOut
      else stay c
    | .account s, _ => if names = some s then judge f { c with stand := some p } else stay c
    | .turn, _ => stay c
    | _, .nobody => if names.isSome then tell .signedOut else stay c
    | u, .named s =>
      if c.stand = some p then
        if names = some s then stay c
        else
          match f.other s p, names with
          | some q, _ => settle f u { c with stand := some q }
          | none, none => tell .signedOut
          | none, some _ => hold (.account s) c
      else if names = some s ∧ loads u ∧ c.stand.map f.gate = some none then
        stay { c with stand := some p }
      else stay c
    | _, _ => stay c
  | .endUnread _ nobody =>
    match u, c.subject with
    | .turn, _ | .account _, _ => stay c
    | _, .unread | _, .guessed _ => tell .signedOut
    | _, .nobody => if nobody then tell .signedOut else stay c
    | _, _ => stay c
  | .givenUp _ who =>
    match u, c.subject with
    | .turn, _ => stay c
    | _, .unread | _, .guessed _ => tell .signedOut
    | _, .named s => if who = some s then tell .signedOut else stay c
    | _, _ => stay c
  | .retired p =>
    match c.subject with
    | .unread | .guessed _ | .nobody => tell .signedOut
    | .named s =>
      match f.other s p with
      | some q => settle f u { c with stand := some q }
      | none => settle f u c
    | .free => settle f u c
  | .stood moved named =>
    match u with
    | .turn => if moved ∨ named then judge f c else stay c
    | .account s =>
      if named ∧ ¬moved ∧ f.stands = some s ∧ c.stand.isSome then judge f c else stay c
    | _ => stay c
  | .moved => if loads u then judge f c else stay c

/-- What a run's ending makes of its call. -/
def verdict (f : Facts) (d : Deployment) (c : Call) (o : Outcome) (last : Nat) (synced : Bool) : Next :=
  match o with
  | .returned => tell .answer
  | .committed => stay { c with stage := .lands, laid := false }
  | .unsettled => stay { c with stage := .told .answer .sync, laid := false }
  | .awaits => stay { c with stage := .runs }
  | .unready => stay (wait .loaded (lay (ranAs f c)))
  | .refused => tell .refused
  | .unread => if c.laid then stay (wait .store (ranAs f c)) else tell .failed
  | .unstored => tell .failed
  | .threw =>
    if c.kind == .replicated && decides d then
      stay { c with stage := .goes (.push last), laid := true }
    else tell .threw
  | .unheld =>
    if c.kind == .replicated && decides d then
      stay { c with stage := .goes (.push last), laid := true }
    else if c.laid then stay (wait .loaded (ranAs f c))
    else tell .unheld

/-- Its turn: a device function runs, the deployment's go to their lane, a query to its watch. -/
def served (c : Call) (last : Nat) : Next :=
  match c.kind with
  | .replicated | .local | .action => stay { c with stage := .runs }
  | .plain => stay { c with stage := .goes (.push last) }
  | .hosted => stay { c with stage := .goes .session }
  | .query => stay { c with stage := .waits (.watch 0) }

def step (f : Facts) (d : Deployment) (c : Call) : Event → Next
  | .door x =>
    match c.stage with
    | .waits u => door f c u x
    | _ => stay c
  | .turn last _ =>
    match c.stage with
    | .waits .turn => served c last
    | _ => stay c
  | .ran o last synced =>
    match c.stage with
    | .runs => verdict f d c o last synced
    | _ => stay c
  | .engineGone =>
    match c.stage, c.kind with
    | .runs, .action => tell .indeterminate
    | .runs, _ | .waits .turn, _ => if c.laid then stay (wait .pack c) else tell .failed
    | _, _ => stay c
  | .landed =>
    match c.stage with
    | .lands => tell .answer
    | _ => stay c
  | .passed fence =>
    match c.stage, fence with
    | .goes (.push _), some n => stay { c with stage := .goes (.fence n) }
    | .goes (.push _), none => stay { c with stage := .goes .session }
    | _, _ => stay c
  | .placedAt seq =>
    match c.stage with
    | .goes .placed => stay { c with stage := .goes (.push seq) }
    | _ => stay c
  | .reset =>
    match c.stage with
    | .goes (.push _) | .goes (.fence _) => stay { c with stage := .goes .placed }
    | _ => stay c
  | .fenced =>
    match c.stage with
    | .goes (.fence _) => stay { c with stage := .goes .session }
    | _ => stay c
  | .session =>
    match c.stage with
    | .goes .session => stay { c with stage := .sent }
    | _ => stay c
  | .queued r =>
    match c.stage with
    | .goes .session => stay { c with stage := .goes (.row r) }
    | _ => stay c
  | .mapped r =>
    match c.stage with
    | .goes (.row q) => if q = r then stay { c with stage := .goes .session } else stay c
    | _ => stay c
  | .unmappable =>
    match c.stage with
    | .goes .session | .goes (.row _) => if c.laid then stay { c with stage := .told .unmapped .write } else tell .unmapped
    | _ => stay c
  | .undeployed =>
    match c.stage, c.kind with
    | .goes (.push _), .replicated | .goes .placed, .replicated | .goes (.fence _), .replicated =>
      stay (wait .loaded c)
    | .goes .session, .replicated | .goes (.row _), .replicated =>
      if d = .none then stay c
      else if c.laid then stay { c with stage := .told .offline .write } else tell .offline
    | .goes _, _ => tell .offline
    | _, _ => stay c
  | .answered returned =>
    match c.stage, c.kind with
    | .sent, .hosted => tell (if returned then .answer else .threw)
    | .sent, _ =>
      if c.laid then
        if returned then part { c with stage := .told .answer .write } .answer
        else stay { c with stage := .told .threw .write }
      else tell (if returned then .answer else .threw)
    | _, _ => stay c
  | .unsent =>
    match c.stage with
    | .sent => stay { c with stage := .goes .session }
    | _ => stay c
  | .lost =>
    match c.stage, c.kind with
    | .sent, .hosted => tell .lost
    | _, _ => stay c
  | .wrote ok =>
    match c.stage with
    | .told t .write => if ok then (if c.caller then tell t else drop) else stay c
    | _ => stay c
  | .survived whole =>
    match c.stage with
    | .told t .sync => if whole then tell t else tell .failed
    | _ => stay c
  | .heard id t =>
    match c.stage with
    | .waits (.call j) => if j = id then (if t = .left then judge f { c with stage := .waits .turn } else tell t) else stay c
    | _ => stay c
  | .shown w =>
    match c.stage with
    | .waits (.watch v) => if v = w then tell .answer else stay c
    | _ => stay c
  | .abandon =>
    match c.stage, c.kind with
    | .waits _, .action | .waits _, .hosted | .waits _, .query | .goes _, .hosted =>
      if c.laid then stay c else drop
    | _, _ => stay c
  | .left =>
    match c.stage with
    | .goes _ | .sent => if c.laid then tell .left else stay c
    | _ => stay c
  | .halted =>
    match c.stage with
    | .waits .turn | .runs | .lands => stay c
    | .waits _ | .goes _ => tell .closed
    | .sent => tell .indeterminate
    | .told t .write => if c.caller then tell t else drop
    | .told _ _ => stay c
  | .closed =>
    match c.stage with
    | .waits _ | .goes _ => tell .closed
    | .runs | .sent => tell .indeterminate
    | .lands => tell .answer
    | .told t .write => if c.caller then tell t else drop
    | .told _ _ => tell .indeterminate

/-! ## Part A: one step -/

/-- What a judgement leaves of a waiting call: itself in a wait, by the same caller, laid if it
was or if it is a replicated mutation, and bound as it was. -/
structure Like (c c' : Call) : Prop where
  kind : c'.kind = c.kind
  caller : c'.caller = c.caller
  laid : c'.laid = c.laid ∨ (c'.laid = true ∧ c.kind = .replicated)
  subject : bound c.subject = true → c'.subject = c.subject
  waits : ∃ u, c'.stage = .waits u

@[simp] theorem ranAs_kind (f : Facts) (c : Call) : (ranAs f c).kind = c.kind := by
  unfold ranAs; split <;> rfl
@[simp] theorem ranAs_caller (f : Facts) (c : Call) : (ranAs f c).caller = c.caller := by
  unfold ranAs; split <;> rfl
@[simp] theorem ranAs_laid (f : Facts) (c : Call) : (ranAs f c).laid = c.laid := by
  unfold ranAs; split <;> rfl
@[simp] theorem ranAs_stage (f : Facts) (c : Call) : (ranAs f c).stage = c.stage := by
  unfold ranAs; split <;> rfl
@[simp] theorem ranAs_stand (f : Facts) (c : Call) : (ranAs f c).stand = c.stand := by
  unfold ranAs; split <;> rfl
@[simp] theorem ranAs_unread (f : Facts) (c : Call) :
    (ranAs f c).subject = .unread ↔ c.subject = .unread := by
  unfold ranAs; split <;> simp_all
@[simp] theorem ranAs_guessed (f : Facts) (c : Call) (g : Nat) :
    (ranAs f c).subject = .guessed g ↔ c.subject = .guessed g := by
  unfold ranAs; split <;> simp_all
theorem ranAs_subject (f : Facts) (c : Call) (h : bound c.subject = true) :
    (ranAs f c).subject = c.subject := by
  unfold ranAs; split <;> simp_all [bound]

/-- The events that end in a judgement: what identity tells the calls, and a joined replay whose
original was told `left` and is taken as a new call. -/
def gatedE : Event → Bool
  | .door _ | .heard _ _ => true
  | _ => false

theorem judge_like (f : Facts) (c₀ c : Call) (hk : c₀.kind = c.kind) (hc : c₀.caller = c.caller)
    (hl : c₀.laid = c.laid) (hs : bound c.subject = true → c₀.subject = c.subject)
    (hw : ∃ u, c₀.stage = .waits u) :
    (∃ t, judge f c₀ = tell t) ∨ ∃ c', judge f c₀ = stay c' ∧ Like c c' := by
  obtain ⟨u, hu⟩ := hw
  unfold judge hold
  repeat' split
  all_goals first
    | exact Or.inl ⟨_, rfl⟩
    | (refine Or.inr ⟨_, rfl, ?_⟩
       constructor <;> (try unfold admit) <;> (try split) <;>
         simp_all [wait, lay, bound, unbound] <;>
         (try (cases hl' : c.laid <;> cases hk' : c.kind <;> simp_all)) <;>
         (try (cases hsub : c.subject <;> simp_all [bound, unbound])))

theorem door_like (f : Facts) (c : Call) (u : Until) (x : Door) (h : c.stage = .waits u) :
    (∃ t, door f c u x = tell t) ∨ ∃ c', door f c u x = stay c' ∧ Like c c' := by
  have self : Like c c := ⟨rfl, rfl, Or.inl rfl, fun _ => rfl, ⟨u, h⟩⟩
  cases x <;> simp only [door, settle, hold] <;> (repeat' split) <;> first
    | exact Or.inl ⟨_, rfl⟩
    | exact Or.inr ⟨c, rfl, self⟩
    | exact judge_like f _ c rfl rfl rfl (by simp_all [bound]) ⟨_, by first | exact h | rfl⟩
    | (refine Or.inr ⟨_, rfl, ?_⟩
       constructor <;> simp_all [wait, lay, bound, unbound] <;>
         (try (cases hl' : c.laid <;> cases hk' : c.kind <;> simp_all)))

theorem gated_like (f : Facts) (d : Deployment) (c : Call) (e : Event) (hg : gatedE e = true) :
    step f d c e = stay c ∨ (∃ t, step f d c e = tell t) ∨
      ∃ c' u, c.stage = .waits u ∧ step f d c e = stay c' ∧ Like c c' := by
  cases e <;> simp [gatedE] at hg
  case door x =>
    simp only [step]
    split
    · rename_i u hu
      rcases door_like f c u x hu with ⟨t, ht⟩ | ⟨c0, h0, l0⟩
      · exact Or.inr (Or.inl ⟨t, ht⟩)
      · exact Or.inr (Or.inr ⟨c0, u, hu, h0, l0⟩)
    · exact Or.inl rfl
  case heard id t =>
    simp only [step]
    repeat' split
    all_goals first
      | exact Or.inl rfl
      | exact Or.inr (Or.inl ⟨_, rfl⟩)
      | (rcases judge_like f { c with stage := .waits .turn } c rfl rfl rfl (fun _ => rfl)
           ⟨_, rfl⟩ with ⟨t', ht⟩ | ⟨c0, h0, l0⟩
         · exact Or.inr (Or.inl ⟨_, ht⟩)
         · exact Or.inr (Or.inr ⟨c0, _, by assumption, h0, l0⟩))


/-- NoLoss: a call whose caller waits leaves the table only told, save by that caller's abandon. -/
theorem never_vanishes (f : Facts) (d : Deployment) (c : Call) (e : Event) :
    c.caller = true → e ≠ .abandon → (step f d c e).call = none → (step f d c e).told ≠ none := by
  intro hc he h
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · simp_all [stay]
    · simp_all [tell]
    · simp_all [stay]
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] at h ⊢ <;> (repeat' split at h) <;>
    simp_all [stay, tell, part, drop, verdict, served, wait, lay] <;>
    (repeat' split) <;> simp_all [stay, tell, part, drop]

/-- An answer and a record together mean the record has no caller left: nobody is told twice. -/
theorem told_once (f : Facts) (d : Deployment) (c c' : Call) (e : Event) (t : Told) :
    (step f d c e).told = some t → (step f d c e).call = some c' → c'.caller = false := by
  intro ht hc
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · simp_all [stay]
    · simp_all [tell]
    · simp_all [stay]
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] at ht hc <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (try (subst_vars; simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]))

/-- A step that tells nobody leaves the caller as it was. -/
theorem caller_kept (f : Facts) (d : Deployment) (c c' : Call) (e : Event) :
    (step f d c e).call = some c' → (step f d c e).told = none → c'.caller = c.caller := by
  intro hc ht
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · simp_all [stay]
    · simp_all [tell]
    · have := l0.caller; simp_all [stay]
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] at ht hc <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (try (subst_vars; simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]))

/-- Authorization, Explicit: a bound subject never changes. -/
theorem subject_once (f : Facts) (d : Deployment) (c c' : Call) (e : Event) :
    bound c.subject = true → (step f d c e).call = some c' → c'.subject = c.subject := by
  intro hb hc
  have hr := ranAs_subject f c hb
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · simp_all [stay]
    · simp_all [tell]
    · have := l0.subject hb; simp_all [stay]
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] at hc <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (try (subst_vars; simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]))

/-- Only a replicated mutation is laid (Parked), and every step keeps that. -/
def wf (c : Call) : Prop := c.laid = true → c.kind = .replicated

theorem wf_kept (f : Facts) (d : Deployment) (c c' : Call) (e : Event) :
    wf c → (step f d c e).call = some c' → wf c' := by
  intro hw hc
  unfold wf at hw ⊢
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · simp_all [stay]
    · simp_all [tell]
    · have hk0 := l0.kind; rcases l0.laid with h1 | h1 <;> simp_all [stay]
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] at hc <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound]) <;> (try (subst_vars; simp_all [stay, tell, part, drop, verdict, served, wait, lay, bound])) <;>
    (try (rintro (h | h) <;> simp_all))

/-- The events that may end a laid call bound to an account: its run's verdict, a refusal of its
subject (a read, a signout, a give-up), the deployment's answer, its row's settle, and its store's
leaving or closing. -/
def own : Event → Bool
  | .door (.read _ _ _) | .door (.endUnread _ _) | .door (.givenUp _ _) | .ran _ _ _ | .landed
  | .answered _ | .wrote _ | .survived _ | .undeployed | .unmappable | .heard _ _ | .shown _ | .left
  | .halted | .closed => true
  | _ => false

/-- A laid call bound to an account ends by no other event (Gated): never because its provider's
admission moved or the provider retired, the store moved, the handlers were dropped, a socket was
lost, the driver ended, a reset renumbered the pushes, or a caller abandoned it. -/
theorem laid_kept (f : Facts) (d : Deployment) (c : Call) (e : Event) (s : Nat) :
    c.laid = true → c.kind = .replicated → c.subject = .named s → own e = false →
    (step f d c e).call ≠ none := by
  intro hl hk hs ho
  cases e
  case door x =>
    simp only [step]
    split
    · cases x <;> simp only [own] at ho <;> simp only [door, settle, judge, hold] <;>
        (repeat' split) <;> simp_all [stay, tell, unbound]
    · simp [stay]
  all_goals
    simp only [own] at ho <;> simp only [step] <;> (repeat' split) <;>
      simp_all [stay, tell, part, drop, served, wait, lay]

/-- A parked mutation whose handlers are dropped waits for the next pack (Awaited); an action in
flight ends. On main since eb427060b4 and 8d288a41ca; here it is one arm. -/
theorem engine_gone_waits (f : Facts) (d : Deployment) (c : Call) :
    c.stage = .runs → c.kind ≠ .action → c.laid = true →
    step f d c .engineGone = stay (wait .pack c) := by
  intro hs hk hl
  cases hkind : c.kind <;> simp_all [step]

/-! ## Part B: a whole life -/

/-- Whether a host hears this step's answer. -/
def hears (c : Call) (n : Next) : Nat := if c.caller = true ∧ n.told.isSome = true then 1 else 0

/-- Every event in turn until the call leaves: how often its caller heard, and what is left. -/
def life (f : Facts) (d : Deployment) : Call → List Event → Nat × Option Call
  | c, [] => (0, some c)
  | c, e :: es =>
    match (step f d c e).call with
    | none => (hears c (step f d c e), none)
    | some c' => (hears c (step f d c e) + (life f d c' es).1, (life f d c' es).2)

theorem callerless_silent (f : Facts) (d : Deployment) : ∀ (es : List Event) (c : Call),
    c.caller = false → (life f d c es).1 = 0 := by
  intro es
  induction es with
  | nil => intro c _; rfl
  | cons e es ih =>
    intro c hc
    simp only [life]
    cases hcall : (step f d c e).call with
    | none => simp [hears, hc]
    | some c' =>
      have h' : c'.caller = false := by
        cases htold : (step f d c e).told with
        | none => rw [caller_kept f d c c' e hcall htold]; exact hc
        | some t => exact told_once f d c c' e t htold hcall
      simp [hears, hc, ih c' h']

/-- Proved for every call, deployment and list of events: its caller hears at most once. -/
theorem heard_at_most_once (f : Facts) (d : Deployment) : ∀ (es : List Event) (c : Call),
    (life f d c es).1 ≤ 1 := by
  intro es
  induction es with
  | nil => intro c; simp [life]
  | cons e es ih =>
    intro c
    simp only [life]
    cases hcall : (step f d c e).call with
    | none => simp only [hears]; split <;> simp
    | some c' =>
      cases htold : (step f d c e).told with
      | none => simpa [hears, htold] using ih c'
      | some t =>
        have h' := told_once f d c c' e t htold hcall
        simp only [callerless_silent f d es c' h', hears]; split <;> simp

/-- Proved for every call, deployment and list of events: a call its caller did not abandon,
once it has left the table, was heard exactly once. -/
theorem heard_once (f : Facts) (d : Deployment) : ∀ (es : List Event) (c : Call),
    c.caller = true → Event.abandon ∉ es → (life f d c es).2 = none → (life f d c es).1 = 1 := by
  intro es
  induction es with
  | nil => intro c _ _ h; simp [life] at h
  | cons e es ih =>
    intro c hc hab hend
    have he : e ≠ .abandon := fun h => hab (by simp [h])
    have hes : Event.abandon ∉ es := fun h => hab (by simp [h])
    simp only [life] at hend ⊢
    cases hcall : (step f d c e).call with
    | none =>
      have hv := never_vanishes f d c e hc he hcall
      cases htold : (step f d c e).told with
      | none => exact absurd htold hv
      | some t => simp [hears, hc, htold]
    | some c' =>
      simp only [hcall] at hend
      cases htold : (step f d c e).told with
      | none =>
        have h' : c'.caller = true := by rw [caller_kept f d c c' e hcall htold]; exact hc
        simp [hears, htold, ih c' h' hes hend]
      | some t =>
        have h' := told_once f d c c' e t htold hcall
        simp [hears, hc, htold, callerless_silent f d es c' h']

/-! ## Part C: no wait without the event that ends it -/

/-- A stage waits only on an event of its own: the line's, the lane's or the telling's. -/
def fits : Stage → Bool
  | .waits .turn | .waits (.source _) | .waits (.gate _) | .waits (.account _) | .waits .pack
  | .waits .slot | .waits .loaded | .waits .store | .waits (.call _) | .waits (.watch _) => true
  | .goes (.push _) | .goes .placed | .goes (.fence _) | .goes .session | .goes (.row _) => true
  | .told _ .write | .told _ .sync => true
  | .runs | .lands | .sent => true
  | _ => false

/-- A call is filed where its subject is: an unread or guessed one under a source and no other
call there (Gated: it runs only once a read binds it). -/
def filed (c : Call) : Bool :=
  fits c.stage &&
    match c.subject, c.stage with
    | .unread, .waits (.source _) | .guessed _, .waits (.source _) => true
    | .unread, _ | .guessed _, _ => false
    | _, .waits (.source _) => false
    | _, _ => true

theorem admit_filed (f : Facts) (c : Call) : filed (admit f c) = filed c := by
  unfold admit
  split
  · cases hs : c.stage <;> simp_all [filed, fits]
    all_goals (rename_i u; cases u <;> simp_all)
  · rfl

theorem admit_unbound (f : Facts) (c : Call) : unbound (admit f c).subject = unbound c.subject := by
  unfold admit
  split <;> simp_all [unbound]

theorem hold_filed (u : Until) (c c' : Call)
    (hu : (∃ p, u = .gate p) ∨ (∃ s, u = .account s) ∨ unbound c.subject = true)
    (hp : filed c = true ∨ unbound c.subject = false) (hc : ∃ w, c.stage = .waits w) :
    hold u c = stay c' → filed c' = true := by
  intro h
  simp only [hold, stay, Next.mk.injEq, Option.some.injEq, and_true] at h
  subst h
  obtain ⟨w, hw⟩ := hc
  cases hsub : c.subject <;> rcases hu with ⟨p, rfl⟩ | ⟨s, rfl⟩ | hu <;>
    simp_all [filed, fits, wait, lay, unbound]

theorem turn_filed (c : Call) (h : unbound c.subject = false) : filed (wait .turn c) = true := by
  cases hs : c.subject <;> simp_all [filed, fits, wait, unbound]

theorem judge_filed (f : Facts) (c₀ c' : Call) (hu : ∃ u, c₀.stage = .waits u)
    (hp : filed c₀ = true ∨ (c₀.subject ≠ .unread ∧ ∀ g, c₀.subject ≠ .guessed g)) :
    judge f c₀ = stay c' → filed c' = true := by
  have hp' : filed c₀ = true ∨ unbound c₀.subject = false := by
    rcases hp with h | ⟨h1, h2⟩
    · exact Or.inl h
    · right; cases hs : c₀.subject <;> simp_all [unbound]
  have hua : ∃ u, (admit f c₀).stage = .waits u := by
    unfold admit; split <;> simpa using hu
  unfold judge
  repeat' split
  all_goals first
    | (intro h; simp [tell, stay] at h; done)
    | (refine hold_filed _ _ _ ?_ hp' hu; simp_all [unbound]; done)
    | (refine hold_filed _ _ _ ?_ ?_ hua
       · simp
       · rw [admit_filed, admit_unbound]; exact hp')
    | (intro h
       simp only [stay, Next.mk.injEq, Option.some.injEq, and_true] at h
       subst h
       first
         | (refine turn_filed _ ?_; cases hs : c₀.subject <;> simp_all [unbound]; done)
         | (refine turn_filed _ ?_; rw [admit_unbound]; cases hs : c₀.subject <;> simp_all [unbound]))

theorem door_filed (f : Facts) (c c' : Call) (u : Until) (x : Door) (hu : c.stage = .waits u)
    (hf : filed c = true) : door f c u x = stay c' → filed c' = true := by
  cases x <;> simp only [door, settle, hold] <;> (repeat' split) <;>
    first
    | exact judge_filed f _ c' ⟨_, hu⟩ (Or.inl hf)
    | exact judge_filed f _ c' ⟨_, hu⟩ (Or.inr (by simp))
    | (intro h <;>
       simp only [hold, stay, tell, Next.mk.injEq, reduceCtorEq, and_true, and_false,
         Option.some.injEq] at h <;>
       (try subst h) <;>
       simp_all [filed, fits, wait, lay, unbound] <;>
       (try (cases u <;> simp_all)))

theorem filed_kept (f : Facts) (d : Deployment) (c c' : Call) (e : Event) :
    filed c = true → (step f d c e).call = some c' → filed c' = true := by
  intro hf hc
  cases e
  case door x =>
    simp only [step] at hc
    split at hc
    · rename_i u hu
      rcases door_like f c u x hu with ⟨t, ht⟩ | ⟨c0, h0, _⟩
      · rw [ht] at hc; simp [tell] at hc
      · rw [h0] at hc
        simp only [stay, Option.some.injEq] at hc
        subst hc
        exact door_filed f c _ u x hu hf h0
    · simp only [stay, Option.some.injEq] at hc; subst hc; exact hf
  case heard id t =>
    simp only [step] at hc
    repeat' split at hc
    all_goals first
      | (simp only [stay, Option.some.injEq] at hc; subst hc; exact hf)
      | (simp [tell] at hc; done)
      | (rcases judge_like f { c with stage := .waits .turn } c rfl rfl rfl (fun _ => rfl)
           ⟨_, rfl⟩ with ⟨t', ht⟩ | ⟨c0, h0, _⟩
         · rw [ht] at hc; simp [tell] at hc
         · rw [h0] at hc
           simp only [stay, Option.some.injEq] at hc
           subst hc
           refine judge_filed f _ _ ⟨_, rfl⟩ (Or.inr ?_) h0
           cases hsub : c.subject <;> simp_all [filed])
  all_goals
    simp only [step] at hc <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, filed, fits]) <;>
    (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, filed, fits]) <;>
    (try (subst_vars; simp_all [stay, tell, part, drop, verdict, served, wait, lay, filed, fits])) <;>
    (try (obtain ⟨h1, h2⟩ := hf; subst_vars; simp_all [fits])) <;>
    (try (split at hf <;> simp_all [fits])) <;>
    (try (split <;> simp_all [fits]))

/-- Facts under which the event a wait names lets its call through: its provider admitted, the
store standing as its account. -/
def fit (c : Call) : Facts :=
  ⟨[(c.stand.getD 0, .admitted)], [],
    match c.subject with
    | .named s => some s
    | .guessed g => some g
    | .unread => some 0
    | _ => none, false⟩

/-- Provider 0 admitted and naming account `s`, the store standing as it. -/
def home (s : Nat) : Facts := ⟨[(0, .admitted)], [(0, s)], some s, false⟩

/-- The event each stage names: what its wait is filed under, or what its holder answers with. -/
def ender (c : Call) : Event :=
  match c.stage with
  | .waits .turn => .turn 0 true
  | .waits (.source s) =>
    .door (.read (c.stand.getD 0) s (some (match c.subject with | .guessed g => g | _ => 0)))
  | .waits (.gate _) => .door (.gate (c.stand.getD 0) .admitted)
  | .waits (.account s) => .door (.read (c.stand.getD 0) 0 (some s))
  | .waits .pack | .waits .slot | .waits .loaded | .waits .store => .door .moved
  | .waits (.call j) => .heard j .answer
  | .waits (.watch w) => .shown w
  | .runs => .ran .returned 0 true
  | .lands => .landed
  | .goes (.push _) => .passed none
  | .goes .placed => .placedAt 0
  | .goes (.fence _) => .fenced
  | .goes .session => .session
  | .goes (.row r) => .mapped r
  | .sent => .answered true
  | .told _ .write => .wrote true
  | .told _ .sync => .survived true
  | _ => .closed

/-- Proved for every filed call: the event its stage names moves it, under facts that let it
through. No stage waits on nothing. -/
theorem wakes (d : Deployment) (c : Call) : filed c = true → step (fit c) d c (ender c) ≠ stay c := by
  intro hf h
  obtain ⟨stand, kind, subject, laid, caller, stage⟩ := c
  cases stage with
  | waits u =>
    cases u <;> cases subject <;> cases kind <;> cases stand <;>
      simp_all [ender, step, stay, tell, part, drop, served, wait, lay, filed, fits, door, judge,
        hold, settle, unbound, admit, fit, loads, Facts.verdict, Facts.gate] <;>
      (try (split at h <;> simp_all))
  | runs => simp_all [ender, step, stay, tell, verdict]
  | lands => simp_all [ender, step, stay, tell]
  | goes u => cases u <;> simp_all [ender, step, stay, tell, filed, fits]
  | sent =>
    cases kind <;> cases laid <;> simp_all [ender, step, stay, tell, part]
  | told t u =>
    cases u <;> cases caller <;> simp_all [ender, step, stay, tell, drop, filed, fits]

/-- Whether the named events, one after another, end the call within `n`. -/
def drive (d : Deployment) : Nat → Call → Bool
  | 0, _ => false
  | n + 1, c =>
    match (step (fit c) d c (ender c)).call with
    | none => true
    | some c' => drive d n c'

def kinds : List Kind := [.replicated, .local, .action, .plain, .hosted, .query]
def bounds : List Bound := [.free, .unread, .guessed 1, .named 0, .nobody]
def tolds : List Told :=
  [.answer, .threw, .refused, .unheld, .signedOut, .left, .offline, .unmapped, .failed, .lost,
   .closed, .indeterminate]
def stages : List Stage :=
  [.waits .turn, .waits (.source 0), .waits (.gate 0), .waits (.account 0), .waits .pack,
   .waits .slot, .waits .loaded, .waits .store, .waits (.call 0), .waits (.watch 0), .runs, .lands,
   .goes (.push 0), .goes .placed, .goes (.fence 0), .goes .session, .goes (.row 0), .sent] ++
  tolds.flatMap fun t => [.told t .write, .told t .sync]
/-- Every filed call over one source, one provider, one account, one row and one watch. -/
def every : List Call :=
  ([none, some 0].flatMap fun p => kinds.flatMap fun k => bounds.flatMap fun b =>
    [true, false].flatMap fun l => [true, false].flatMap fun w =>
      stages.map fun s => ⟨p, k, b, l, w, s⟩).filter filed

-- Explored, bounded: each of the filed calls of that universe, under every deployment, has left
-- the table after at most six of the events its stages name, each under facts that let it through.
#guard every.length = 6000
#guard [Deployment.none, .reachable, .unreachable, .ended].all fun d =>
  every.all fun c => drive d 6 c
#guard !(every.all fun c => drive .reachable 5 c)

/-! ## Part D: the table -/

/-- Calls by arrival, oldest first; a call's place is its arrival, which no step can change. -/
abbrev Table := List (Nat × Call)

def ordered : List Nat → Prop
  | [] => True
  | x :: rest => (∀ y ∈ rest, x < y) ∧ ordered rest

/-- What a waiting record is filed under: the event that ends its wait, the provider it stands
on, and, in a wait its run met, the account it is bound to. -/
inductive Key where
  | wait (u : Until) | on (p : Nat) | of (s : Nat)
  deriving DecidableEq, Repr

/-- The waits identity's events reach (`Calls`' queues on main). -/
def gated : Until → Bool
  | .turn | .source _ | .gate _ | .account _ | .pack | .slot | .loaded | .store => true
  | _ => false

/-- A record's keys, a function of the record alone: the index holds no fact of its own. -/
def keys (c : Call) : List Key :=
  match c.stage with
  | .waits u =>
    .wait u ::
      (if gated u then
        (match c.stand with | some p => [.on p] | none => []) ++
          (match loads u, c.subject with | true, .named s => [.of s] | _, _ => [])
      else [])
  | .goes u | .told _ u => [.wait u]
  | .runs | .lands | .sent => []

/-- The keys an event of identity reaches (each of `Calls`' walks on main). -/
def reach (f : Facts) : Door → List Key
  | .gate p g =>
    .on p :: (match g, f.stands with | .admitted, some s => [.wait (.account s)] | _, _ => [])
  | .read p _ names =>
    .on p :: (match names with | some s => [.wait (.account s), .of s] | none => [])
  | .endUnread p _ | .givenUp p _ | .retired p => [.on p]
  | .stood moved named =>
    .wait .turn ::
      (match named && !moved, f.stands with | true, some s => [.wait (.account s)] | _, _ => [])
  | .moved => [.wait .pack, .wait .slot, .wait .loaded, .wait .store]

def woken (ks : List Key) (c : Call) : Bool := (keys c).any fun k => ks.contains k

/-- `Waits::wake`: the calls filed under any of an event's keys, each once, in the table's order. -/
def wake (ks : List Key) : Table → List Nat
  | [] => []
  | (id, c) :: rest => if woken ks c then id :: wake ks rest else wake ks rest

theorem wake_within (ks : List Key) (t : Table) : ∀ id ∈ wake ks t, id ∈ t.map Prod.fst := by
  induction t with
  | nil => intro id h; simp [wake] at h
  | cons x rest ih =>
    obtain ⟨xid, xc⟩ := x
    intro id h
    simp only [wake] at h
    split at h
    · cases h with
      | head => simp
      | tail _ hin => simp [ih id hin]
    · simp [ih id h]

/-- Proved for every table: an event wakes every call filed under one of its keys. -/
theorem wake_all (ks : List Key) (t : Table) (id : Nat) (c : Call) :
    (id, c) ∈ t → woken ks c = true → id ∈ wake ks t := by
  intro h hw
  induction t with
  | nil => cases h
  | cons x rest ih =>
    obtain ⟨xid, xc⟩ := x
    simp only [wake]
    rcases List.mem_cons.mp h with heq | hin
    · cases heq; simp [hw]
    · split <;> simp [ih hin]

/-- And no other. -/
theorem wake_only (ks : List Key) (t : Table) (id : Nat) :
    id ∈ wake ks t → ∃ c, (id, c) ∈ t ∧ woken ks c = true := by
  induction t with
  | nil => intro h; simp [wake] at h
  | cons x rest ih =>
    obtain ⟨xid, xc⟩ := x
    intro h
    simp only [wake] at h
    split at h
    · rename_i hw
      rcases List.mem_cons.mp h with heq | hin
      · exact ⟨xc, by simp [heq], hw⟩
      · obtain ⟨c, hc, hw'⟩ := ih hin
        exact ⟨c, by simp [hc], hw'⟩
    · obtain ⟨c, hc, hw'⟩ := ih h
      exact ⟨c, by simp [hc], hw'⟩

/-- Proved for every table: what an event wakes, it wakes in arrival order (Gated, Loaded,
Sessioned: "in the order called", "ahead of the calls made since"). -/
theorem wake_ordered (ks : List Key) (t : Table) :
    ordered (t.map Prod.fst) → ordered (wake ks t) := by
  induction t with
  | nil => intro _; simp [wake, ordered]
  | cons x rest ih =>
    obtain ⟨xid, xc⟩ := x
    intro ha
    obtain ⟨hlt, hrest⟩ := ha
    simp only [wake]
    split
    · exact ⟨fun y hy => hlt y (wake_within ks rest y hy), ih hrest⟩
    · exact ih hrest

/-- No event of identity names a source's or a gate's wait: a call there is reached by its
provider (`Key.on`), so the index files no key for either. -/
theorem reach_names (f : Facts) (x : Door) (k : Key) (h : k ∈ reach f x) :
    (∀ s, k ≠ .wait (.source s)) ∧ (∀ p, k ≠ .wait (.gate p)) := by
  cases x <;> simp only [reach] at h <;> (repeat' split at h) <;> simp_all <;>
    (try (rcases h with h | h | h | h <;> simp_all))

/-- The four waits a run met are woken together and by `moved` alone (`Calls::landed`): one key
serves them. -/
theorem load_keys (f : Facts) (x : Door) (u : Until) (hu : loads u = true)
    (h : Key.wait u ∈ reach f x) : x = .moved := by
  cases x <;> simp only [reach] at h <;> (repeat' split at h) <;> cases u <;> simp_all [loads]

/-- The index as it is stored (`Waits::by`), and the table by id. -/
abbrev Index := List (Key × Nat)
abbrev Rows := Nat → Option Call

def keysOf : Option Call → List Key
  | some c => keys c
  | none => []

/-- The index holds exactly the keys of the records in the table. -/
def indexed (t : Rows) (ix : Index) : Prop := ∀ k id, (k, id) ∈ ix ↔ k ∈ keysOf (t id)

/-- `Open::deliver`'s one write: unfile the keys the record had, file those it has now. -/
def put (t : Rows) (ix : Index) (id : Nat) (c' : Option Call) : Rows × Index :=
  (fun i => if i = id then c' else t i,
    (ix.filter fun e => !(e.2 == id && (keysOf (t id)).contains e.1)) ++
      (keysOf c').map fun k => (k, id))

/-- Proved for every table, index, record and next record: the one write keeps the index the
table's own, under one key or three. -/
theorem index_kept (t : Rows) (ix : Index) (id : Nat) (c' : Option Call) :
    indexed t ix → indexed (put t ix id c').1 (put t ix id c').2 := by
  intro hs k i
  have hki := hs k i
  by_cases hi : i = id
  · subst hi
    simp only [put, ite_true, List.mem_append, List.mem_filter, List.mem_map]
    constructor
    · rintro (⟨hin, hno⟩ | ⟨k', hk', heq⟩)
      · have := hki.mp hin
        simp_all
      · cases heq; exact hk'
    · intro h
      exact Or.inr ⟨k, h, rfl⟩
  · simp only [put, hi, ite_false, List.mem_append, List.mem_filter, List.mem_map]
    constructor
    · rintro (⟨hin, _⟩ | ⟨k', _, heq⟩)
      · exact hki.mp hin
      · cases heq; exact absurd rfl hi
    · intro h
      exact Or.inl ⟨hki.mpr h, by simp [hi]⟩

/-- What the stored index answers for a key. -/
def filedUnder (k : Key) (ix : Index) : List Nat := (ix.filter fun e => e.1 == k).map (·.2)

/-- Proved for every sound index: a key answers every record filed under it and no other. -/
theorem index_wakes (t : Rows) (ix : Index) (k : Key) (id : Nat) :
    indexed t ix → (id ∈ filedUnder k ix ↔ k ∈ keysOf (t id)) := by
  intro hs
  simp only [filedUnder, List.mem_map, List.mem_filter]
  constructor
  · rintro ⟨⟨k', i⟩, ⟨hin, hk⟩, rfl⟩
    have : k' = k := by simpa using hk
    subst this
    exact (hs k' i).mp hin
  · intro h
    exact ⟨(k, id), ⟨(hs k id).mpr h, by simp⟩, rfl⟩

/-- A mutation in a wait its run met holds the mutations after it (Loaded). -/
def holds (c : Call) : Bool :=
  mutation c.kind &&
    match c.stage with
    | .waits .loaded | .waits .store | .waits .slot | .waits .pack => true
    | _ => false

/-- One pass of the line, oldest first. `out` is how each run ends; `held` whether an older
mutation waits. A mutation behind one that waits is laid and waits for the line to move (Loaded),
as `serve.rs` loads it today; a query or an action passes. Answers: who ran, in order, and the table after. -/
def serve (f : Facts) (d : Deployment) (out : Nat → Outcome) : Bool → Table → List Nat × Table
  | _, [] => ([], [])
  | held, (id, c) :: rest =>
    if c.stage = .waits .turn then
      if mutation c.kind && held then
        ((serve f d out true rest).1, (id, wait .loaded (lay (ranAs f c))) :: (serve f d out true rest).2)
      else
        let ran : Next := match (step f d c (.turn 0 true)).call with
          | some c' => if c'.stage = .runs then step f d c' (.ran (out id) 0 true) else stay c'
          | none => drop
        let after := match ran.call with
          | some c' => holds c'
          | none => false
        (id :: (serve f d out (held || after) rest).1,
          match ran.call with
          | some c' => (id, c') :: (serve f d out (held || after) rest).2
          | none => (serve f d out (held || after) rest).2)
    else
      ((serve f d out (held || holds c) rest).1, (id, c) :: (serve f d out (held || holds c) rest).2)

/-- Proved for every table: behind a mutation that waits, no mutation runs. -/
theorem serve_behind (f : Facts) (d : Deployment) (out : Nat → Outcome) (t : Table) :
    ∀ id ∈ (serve f d out true t).1, ∃ c, (id, c) ∈ t ∧ mutation c.kind = false := by
  induction t with
  | nil => intro id h; simp [serve] at h
  | cons x rest ih =>
    obtain ⟨xid, xc⟩ := x
    intro id h
    simp only [serve] at h
    split at h
    · split at h
      · obtain ⟨c, hc, hm⟩ := ih id h
        exact ⟨c, by simp [hc], hm⟩
      · rename_i hno
        simp only [Bool.true_or] at h
        cases h with
        | head => exact ⟨xc, by simp, by simpa using hno⟩
        | tail _ hin =>
          obtain ⟨c, hc, hm⟩ := ih id hin
          exact ⟨c, by simp [hc], hm⟩
    · simp only [Bool.true_or] at h
      obtain ⟨c, hc, hm⟩ := ih id h
      exact ⟨c, by simp [hc], hm⟩

/-- Proved for every table: the mutations after one that already waits on what its run met do
not run in this pass, whatever held before it. -/
theorem held_behind (f : Facts) (d : Deployment) (out : Nat → Outcome) (h : Bool) (i : Nat) (c : Call)
    (rest : Table) : holds c = true →
    ∀ id ∈ (serve f d out h ((i, c) :: rest)).1, ∃ c', (id, c') ∈ rest ∧ mutation c'.kind = false := by
  intro hh id hid
  have hs : c.stage ≠ .waits .turn := by
    intro hs; simp [holds, hs] at hh
  simp only [serve, hs, ite_false, hh, Bool.or_true] at hid
  exact serve_behind f d out rest id hid

theorem serve_within (f : Facts) (d : Deployment) (out : Nat → Outcome) : ∀ (t : Table) (h : Bool),
    ∀ id ∈ (serve f d out h t).1, id ∈ t.map Prod.fst := by
  intro t
  induction t with
  | nil => intro h id hid; simp [serve] at hid
  | cons x rest ih =>
    obtain ⟨xid, xc⟩ := x
    intro h id hid
    simp only [serve] at hid
    split at hid
    · split at hid
      · simp [ih _ id hid]
      · cases hid with
        | head => simp
        | tail _ hin => simp [ih _ id hin]
    · simp [ih _ id hid]

/-- Proved for every table: a pass runs calls in the order they arrived (Gated). -/
theorem serve_ordered (f : Facts) (d : Deployment) (out : Nat → Outcome) : ∀ (t : Table) (h : Bool),
    ordered (t.map Prod.fst) → ordered (serve f d out h t).1 := by
  intro t
  induction t with
  | nil => intro h _; simp [serve, ordered]
  | cons x rest ih =>
    obtain ⟨xid, xc⟩ := x
    intro h ha
    obtain ⟨hlt, hrest⟩ := ha
    simp only [serve]
    split
    · split
      · exact ih _ hrest
      · exact ⟨fun y hy => hlt y (serve_within f d out rest _ y hy), ih _ hrest⟩
    · exact ih _ hrest

/-- Not vacuous: the second mutation loads behind the first and is laid, the action between them
runs, and the third mutation waits too. -/
example : (serve (home 0) .reachable (fun id => if id = 1 then .unready else .returned) false
    [(1, ⟨none, .replicated, .named 0, false, true, .waits .turn⟩),
     (2, ⟨none, .action, .named 0, false, true, .waits .turn⟩),
     (3, ⟨none, .replicated, .named 0, false, true, .waits .turn⟩),
     (4, ⟨none, .local, .named 0, false, true, .waits .turn⟩)]) =
    ([1, 2],
     [(1, ⟨none, .replicated, .named 0, true, true, .waits .loaded⟩),
      (3, ⟨none, .replicated, .named 0, true, true, .waits .loaded⟩),
      (4, ⟨none, .local, .named 0, false, true, .waits .loaded⟩)]) := by decide +kernel

/-! ## Part E: the outbox row beside the record

A laid call has a row in the store's outbox (storage/outbox.md, Parked, Forwarded). A transition
makes at most one durable write, its last fallible act (Broken; storage/lifecycle.yaml, Owed), so a
process that ends inside a transition ended before that write or after it, and memory is lost
either way: what an open finds is the row alone. -/

inductive Row where
  /-- never laid -/
  | none
  /-- laid to run on its device (Parked, Gated) -/
  | parked
  /-- laid for the deployment, its barrier beside it (Forwarded) -/
  | forwarded
  /-- its run's commit replaced it, in that commit's transaction -/
  | committed
  /-- answered or refused: the row is gone, a refusal kept as a revision -/
  | settled
  deriving DecidableEq, Repr

/-- The one durable write of a transition. A close, an instance's end and a partition left write
nothing: the store keeps the row. -/
def writes (e : Event) (n : Next) (r : Row) : Row :=
  match e with
  | .halted | .closed | .left => r
  | _ =>
    match n.call with
    | some c' =>
      match c'.stage with
      | .lands | .told _ .sync => .committed
      | .told _ _ => r
      | .goes _ | .sent => if c'.laid then .forwarded else r
      | .waits _ | .runs => if c'.laid then (if r = .forwarded then .forwarded else .parked) else r
    | none => if r = .parked ∨ r = .forwarded then .settled else r

/-- The row a record stands beside. -/
def agrees (c : Call) (r : Row) : Prop :=
  match c.stage with
  | .lands | .told _ .sync => r = .committed ∧ c.laid = false
  | .told _ _ => c.laid = true ∧ (r = .parked ∨ r = .forwarded)
  | .goes _ | .sent => if c.laid then r = .forwarded else r = .none
  | .waits _ | .runs => if c.laid then (r = .parked ∨ r = .forwarded) else r = .none

theorem agrees_stay (c : Call) (r : Row) (e : Event) (he : gatedE e = true) :
    agrees c r → agrees c (writes e (stay c) r) := by
  intro ha
  cases e <;> simp [gatedE] at he <;>
    (simp only [writes, stay]
     cases hst : c.stage <;> simp_all [agrees] <;>
       (try (split <;> simp_all)) <;> (try (split at ha <;> simp_all)) <;>
       (try (rcases ha with h | h <;> simp_all)))

theorem agrees_like (c c' : Call) (r : Row) (e : Event) (u : Until) (he : gatedE e = true)
    (hu : c.stage = .waits u) (l : Like c c') : agrees c r → agrees c' (writes e (stay c') r) := by
  intro ha
  obtain ⟨u', hu'⟩ := l.waits
  have hl := l.laid
  cases e <;> simp [gatedE] at he <;>
    (simp only [writes, stay, hu']
     simp only [agrees, hu, hu'] at ha ⊢
     cases h1 : c.laid <;> cases h2 : c'.laid <;> simp_all <;>
       (try (split <;> simp_all)) <;> (try (rcases ha with h | h <;> simp_all)))

set_option maxHeartbeats 4000000 in
/-- Proved for every call and event: the record and its row move together. -/
theorem agrees_kept (f : Facts) (d : Deployment) (c c' : Call) (e : Event) (r : Row) :
    agrees c r → (step f d c e).call = some c' → agrees c' (writes e (step f d c e) r) := by
  intro ha hc
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · rw [h0] at hc ⊢
      simp only [stay, Option.some.injEq] at hc
      subst hc
      exact agrees_stay c r e hg ha
    · rw [h0] at hc; simp [tell] at hc
    · rw [h0] at hc ⊢
      simp only [stay, Option.some.injEq] at hc
      subst hc
      exact agrees_like c _ r e u0 hg hu0 l0 ha
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] at hc ⊢ <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, agrees, writes]) <;>
    (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, agrees, writes]) <;>
    (try (subst_vars; simp_all [stay, tell, part, drop, verdict, served, wait, lay, agrees, writes])) <;>
    (try (split at ha <;> simp_all [agrees, writes])) <;>
    (try (split <;> simp_all [agrees, writes])) <;>
    (try (rcases ha with h | h <;> simp_all [agrees, writes])) <;>
    (try (intro h; simp_all [agrees, writes]))

/-- Loses nothing: a laid call's row goes only at its commit, or settled with an answer decided
in this step or the one that owed the settle. -/
theorem row_kept (f : Facts) (d : Deployment) (c : Call) (e : Event) (r : Row) :
    agrees c r → (r = .parked ∨ r = .forwarded) →
    writes e (step f d c e) r = .parked ∨ writes e (step f d c e) r = .forwarded ∨
    writes e (step f d c e) r = .committed ∨
    (writes e (step f d c e) r = .settled ∧
      ((step f d c e).told ≠ none ∨ ∃ t, c.stage = .told t .write)) := by
  intro ha hr
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · have h1 := agrees_stay c r e hg ha
      rw [h0]
      cases e <;> simp [gatedE] at hg <;>
        (simp only [writes, stay] at h1 ⊢
         cases hst : c.stage <;> simp_all [agrees] <;>
           (try (split <;> simp_all)) <;> (try (rcases hr with h | h <;> simp_all)))
    · rw [h0]
      cases e <;> simp [gatedE] at hg <;>
        (rcases hr with h | h <;> simp [writes, tell, h])
    · obtain ⟨u', hu'⟩ := l0.waits
      rw [h0]
      cases e <;> simp [gatedE] at hg <;>
        (simp only [writes, stay, hu']
         rcases hr with h | h <;> cases h2 : c0.laid <;> simp_all)
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] <;> (repeat' split) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, agrees, writes]) <;>
    (repeat' split) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, agrees, writes]) <;>
    (try (rcases hr with h | h <;> simp_all [agrees, writes])) <;>
    (try (split at ha <;> simp_all [agrees, writes]))

/-- Repeats nothing: once its commit replaced the row, no step lays the call again. -/
theorem committed_stays (f : Facts) (d : Deployment) (c : Call) (e : Event) :
    agrees c .committed → writes e (step f d c e) .committed = .committed := by
  intro ha
  by_cases hg : gatedE e = true
  · rcases gated_like f d c e hg with h0 | ⟨t0, h0⟩ | ⟨c0, u0, hu0, h0, l0⟩
    · rw [h0]
      cases e <;> simp [gatedE] at hg <;>
        (simp only [writes, stay]
         cases hst : c.stage <;> simp_all [agrees] <;> (try (split <;> simp_all)))
    · rw [h0]
      cases e <;> simp [gatedE] at hg <;> simp [writes, tell]
    · simp only [agrees, hu0] at ha
      split at ha <;> simp_all
  · cases e <;> (try simp [gatedE] at hg) <;> simp only [step] <;> (repeat' split) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, agrees, writes]) <;>
    (repeat' split) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay, agrees, writes])

/-- What an open makes of a row (Loaded, Barred): a waiting call waits again as the store's own,
a forwarded one is placed again at its barrier, and a committed or settled one is no call. -/
def reopened (c : Call) : Row → Option Call
  | .parked => some { c with laid := true, caller := false, stage := .waits .turn }
  | .forwarded => some { c with laid := true, caller := false, stage := .goes .placed }
  | .none | .committed | .settled => none

theorem reopened_agrees (c c' : Call) (r : Row) : reopened c r = some c' → agrees c' r := by
  intro h
  cases r <;> simp [reopened] at h <;> subst h <;> simp [agrees]

/-- A step or the end of the process. -/
inductive Act where
  | event (e : Event)
  | ends
  deriving DecidableEq, Repr

/-- The device's own commits of one call over any acts: the record, its row, and the count. -/
def world (f : Facts) (d : Deployment) : Option Call → Row → List Act → Nat
  | _, _, [] => 0
  | none, _, _ :: _ => 0
  | some c, r, .ends :: acts => world f d (reopened c r) r acts
  | some c, r, .event e :: acts =>
    (if r ≠ .committed ∧ writes e (step f d c e) r = .committed then 1 else 0) +
      world f d (step f d c e).call (writes e (step f d c e) r) acts

theorem committed_never (f : Facts) (d : Deployment) : ∀ (acts : List Act) (m : Option Call),
    (∀ c, m = some c → agrees c .committed) → world f d m .committed acts = 0 := by
  intro acts
  induction acts with
  | nil => intro m _; cases m <;> rfl
  | cons a acts ih =>
    intro m hm
    cases m with
    | none => rfl
    | some c =>
      cases a with
      | ends => simp [world, reopened, ih]
      | event e =>
        have hc := committed_stays f d c e (hm c rfl)
        simp only [world, hc]
        simp only [ne_eq, not_true_eq_false, false_and, ite_false, Nat.zero_add]
        apply ih
        intro c' hc'
        have := agrees_kept f d c c' e .committed (hm c rfl) hc'
        rwa [hc] at this

/-- Proved for every call, deployment and list of steps and process ends: the device commits a
call at most once. A process end between any two transitions repeats no commit. -/
theorem commits_once (f : Facts) (d : Deployment) : ∀ (acts : List Act) (c : Call) (r : Row),
    agrees c r → world f d (some c) r acts ≤ 1 := by
  intro acts
  induction acts with
  | nil => intro c r _; simp [world]
  | cons a acts ih =>
    intro c r ha
    cases a with
    | ends =>
      simp only [world]
      cases hr : reopened c r with
      | none => cases acts <;> simp [world]
      | some c' => exact ih c' r (reopened_agrees c c' r hr)
    | event e =>
      simp only [world]
      by_cases hcommit : r ≠ .committed ∧ writes e (step f d c e) r = .committed
      · have hz : world f d (step f d c e).call .committed acts = 0 := by
          apply committed_never
          intro c' hc'
          have := agrees_kept f d c c' e r ha hc'
          rwa [hcommit.2] at this
        have h1 : (if r ≠ .committed ∧ writes e (step f d c e) r = .committed then 1 else 0) = 1 := by
          simp [hcommit]
        rw [h1, hcommit.2, hz]
        exact Nat.le_refl 1
      · simp only [hcommit, ite_false, Nat.zero_add]
        cases hcall : (step f d c e).call with
        | none => cases acts <;> simp [world]
        | some c' => exact ih c' _ (agrees_kept f d c c' e r ha hcall)

/-- Loses nothing: after a process end, a call whose row stands is a record again. -/
theorem end_keeps (c : Call) (r : Row) : (r = .parked ∨ r = .forwarded) → reopened c r ≠ none := by
  intro h; rcases h with h | h <;> simp [h, reopened]

/-- A refused store step. A settle the store refuses leaves record and row as they were. -/
theorem refused_settle (f : Facts) (d : Deployment) (c : Call) (r : Row) :
    step f d c (.wrote false) = stay c ∧ (agrees c r → writes (.wrote false) (step f d c (.wrote false)) r = r) := by
  constructor
  · simp only [step]; (repeat' split) <;> simp_all [stay]
  · intro ha
    simp only [step]; (repeat' split) <;> simp_all [stay, writes, agrees] <;>
      (repeat' split) <;> simp_all [agrees] <;> (try (split at ha <;> simp_all))

/-- A read the store fails under a laid call's run keeps the call, its row untouched, to read
again (storage/end.md, Failed). -/
theorem refused_read (f : Facts) (d : Deployment) (c : Call) (r : Row) (l : Nat) (s : Bool) :
    c.stage = .runs → c.laid = true → agrees c r →
    step f d c (.ran .unread l s) = stay (wait .store (ranAs f c)) ∧
    writes (.ran .unread l s) (step f d c (.ran .unread l s)) r = r := by
  intro hs hl ha
  simp_all [step, verdict, stay, wait, writes, agrees]
  rcases ha with h | h <;> simp [h]

/-- A lay or a forward the store refuses ends the call as that failure (Broken: a handler's run
answers its caller by the code its call settles with), and no row is left half written. -/
theorem refused_write (f : Facts) (d : Deployment) (c : Call) (r : Row) (l : Nat) (s : Bool) :
    c.stage = .runs → agrees c r →
    step f d c (.ran .unstored l s) = tell .failed ∧
    writes (.ran .unstored l s) (step f d c (.ran .unstored l s)) r ≠ .parked ∧
    writes (.ran .unstored l s) (step f d c (.ran .unstored l s)) r ≠ .forwarded := by
  intro hs ha
  simp_all [step, verdict, tell, writes, agrees]
  split at ha <;> (try (rcases ha with h | h)) <;> simp_all

/-! ## Part F: the barrier, as landing 5 keeps it

Pushes queue oldest first and settle from the front. The driver's push lane and the store's record
name a barrier by commit sequence (`Client::bar`, `storage::Forwarded`), which landing 9 changes
and landing 5 does not. A reset's reopen replays the pushes under new sequences, so a call at its
barrier is `Goes(Placed)` until the reopened outbox places it again. -/

structure Lane where
  /-- the sequence number of the queue's head -/
  base : Nat
  /-- mutation ids, oldest first -/
  queue : List Nat
  deriving DecidableEq, Repr

inductive Move where
  | push (id : Nat) | settle | reset
  deriving DecidableEq, Repr

/-- Sendable by sequence (`hosted/send.rs`, `send_deferred`): the lowest queued is past it. -/
def bySeq (barrier : Option Nat) (l : Lane) : Bool :=
  match barrier, l.queue with
  | none, _ => true
  | some _, [] => true
  | some b, _ :: _ => l.base > b

/-- By id (landing 9): sendable once the push it names has left the queue. -/
def byId (after : Option Nat) (l : Lane) : Bool :=
  match after with
  | none => true
  | some p => !l.queue.contains p

/-- Before the reopen, a barrier is named by the first push queued past it (`Open::anchor`). -/
def anchor (b : Nat) (l : Lane) : Option Nat := l.queue[b + 1 - l.base]?

/-- After it, placed one before that push's new sequence, or behind every push the reopened
outbox replays where it names none (`place_hosted`). -/
def place (named : Option Nat) (l : Lane) : Nat :=
  match named.bind fun id => l.queue.idxOf? id with
  | some i => l.base + i - 1
  | none => l.base + l.queue.length - 1

def settled (l : Lane) : Lane :=
  match l.queue with
  | [] => l
  | _ :: rest => ⟨l.base + 1, rest⟩

/-- A reset numbers the replayed pushes from 1, so 0 is before them all. -/
def renumbered (l : Lane) : Lane := { l with base := 1 }

/-- The lane and one call's barrier, the barrier left where it stood across a reset. -/
def unplaced : Lane × Option Nat → Move → Lane × Option Nat
  | (l, b), .push id => ({ l with queue := l.queue ++ [id] }, b)
  | (l, b), .settle => (settled l, b)
  | (l, b), .reset => (renumbered l, b)

/-- The same, the barrier named before the reset and placed after it. -/
def replaced : Lane × Option Nat → Move → Lane × Option Nat
  | (l, b), .push id => ({ l with queue := l.queue ++ [id] }, b)
  | (l, b), .settle => (settled l, b)
  | (l, b), .reset => (renumbered l, b.map fun at_ => place (anchor at_ l) (renumbered l))

/-- Every move list over `{push 10 + i, settle, reset}` of a length. -/
def traces : Nat → List (List Move)
  | 0 => [[]]
  | n + 1 => (traces n).flatMap fun t => [.push (10 + n) :: t, .settle :: t, .reset :: t]

/-- Sound: when sendable, none of the pushes queued at the deferral is still queued. -/
def sound (ok : Bool) (before : List Nat) (l : Lane) : Bool :=
  !ok || before.all fun p => !l.queue.contains p
/-- Live: once every push queued at the deferral has settled, it is sendable. -/
def live (ok : Bool) (before : List Nat) (l : Lane) : Bool :=
  ok || before.any fun p => l.queue.contains p

def starts : List Lane := [⟨5, []⟩, ⟨5, [1]⟩, ⟨5, [1, 2]⟩, ⟨5, [1, 2, 3]⟩]
def lastSeq (l : Lane) : Option Nat :=
  if l.queue.isEmpty then none else some (l.base + l.queue.length - 1)

def check (moved : Lane × Option Nat → Move → Lane × Option Nat) (len : Nat) : Bool :=
  starts.all fun l => (List.range (len + 1)).all fun n => (traces n).all fun t =>
    let after := t.foldl moved (l, lastSeq l)
    sound (bySeq after.2 after.1) l.queue after.1 && live (bySeq after.2 after.1) l.queue after.1

-- Explored, bounded (4 starts, every trace of up to 7 moves): a sequence barrier named and
-- placed again at each reset is sound and live.
#guard check replaced 7
-- Left where it stood it is not: after a reset it holds a call whose pushes all settled.
#guard !check unplaced 7
example : live (bySeq (some 6) ⟨2, [9]⟩) [1, 2] ⟨2, [9]⟩ = false := by decide +kernel
-- By id (landing 9) it needs no placing: explored over the same traces.
#guard starts.all fun l => (List.range 8).all fun n => (traces n).all fun t =>
  let after := (t.foldl unplaced (l, none)).1
  sound (byId l.queue.getLast? after) l.queue after &&
    live (byId l.queue.getLast? after) l.queue after

/-! ## Part G: the faults -/

/-- Main b51dd01689: the holders of a call nobody has answered. -/
structure Today where
  /-- `Calls::records`: blocked, unbound, ready, loaded, deferred -/
  records : List Nat
  /-- `Calls::landings` -/
  landings : List Nat
  /-- `Hosted`: waiting, sessions, awaiting, mutations, deferred, placing -/
  hosted : List Nat
  /-- `Life::Held` -/
  carried : List Nat
  /-- `Outbox::held`, `firsts`, `pushes` -/
  held : List Nat
  /-- `Handlers::runs`: an action in flight is held here alone -/
  engine : List Nat
  deriving Repr

/-- `Core::close` (`stop.rs`): `refuse_calls`, `send_hosted` and `fence`, which does not ask
whether a handler runs as `conclude` does; the closed unit then answers what each table holds
(`refuse_carried`, `release_landings`, `Outbox::end`). None of them reads the engine. -/
def todayClosed (t : Today) : List Nat := t.records ++ t.landings ++ t.hosted ++ t.carried ++ t.held

/-- faults.md, "`Core::close` with no `Close` answered fences without waiting for running
handlers, so an action in flight is never answered": reproduced under today's holders. -/
example : ∃ t : Today, ∃ id, id ∈ t.engine ∧ id ∉ todayClosed t :=
  ⟨⟨[1], [2], [3], [], [4], [7]⟩, 7, by decide, by decide⟩

/-- Refuted under the one table, for every call: a close leaves no record. -/
theorem closed_empties (f : Facts) (d : Deployment) (c : Call) : (step f d c .closed).call = none := by
  simp only [step]; (repeat' split) <;> simp_all [tell, drop]

/-- And a caller that waits is told, whatever its stage: an action in flight among them. -/
theorem closed_tells (f : Facts) (d : Deployment) (c : Call) :
    c.caller = true → (step f d c .closed).told ≠ none :=
  fun hc => never_vanishes f d c .closed hc (by simp) (closed_empties f d c)

example : step (home 0) .reachable ⟨none, .action, .named 0, false, true, .runs⟩ .closed = tell .indeterminate := rfl

/-- Suspected by reading, not in faults.md and not run. Main b51dd01689: a forward recalled from
its barrier once replication has ended runs under a newly minted id (`start_call` asks
`Outbox::waited`, which names a parked row and not a forwarded one), so its commit leaves the
forwarded row standing until `coordinate` settles it in a later transaction. -/
def todayRecalled : List Act → Row × Nat
  | [] => (.forwarded, 0)
  | .event (.ran .committed _ _) :: rest =>
    match todayRecalled rest with
    | (.forwarded, n) => (.forwarded, n + 1)
    | w => w
  | .event (.wrote true) :: rest => ((todayRecalled rest).1 |> fun _ => .settled, (todayRecalled rest).2)
  | _ :: rest => todayRecalled rest

/-- Acts are read newest first: a commit, the process ends before the settle, the reopened call
commits again. Two pushes of one call. -/
example : (todayRecalled [.event (.ran .committed 0 true), .ends, .event (.ran .committed 0 true)]).2 = 2 :=
  rfl

/-- Under the one record the run names the row it stands beside and its commit replaces it
(`agrees_kept`, `commits_once`): the same acts commit once. -/
example : world (home 0) .ended (some ⟨none, .replicated, .named 0, true, false, .runs⟩) .forwarded
    [.event (.ran .committed 0 true), .ends, .event (.turn 0 true), .event (.ran .committed 0 true)] = 1 := by
  decide +kernel

/-- Not vacuous. A throw online waits at its barrier and its fence, goes, is lost and sent again,
is answered, and leaves when its row settles; its caller heard once, at the answer. -/
example : life (home 1) .reachable ⟨some 0, .replicated, .unread, false, true, .waits (.source 3)⟩
    [.door (.read 0 3 (some 1)), .turn 4 false, .ran .threw 4 false, .passed (some 9), .fenced,
     .session, .lost, .unsent, .session, .answered true, .wrote false, .wrote true] = (1, none) := by
  decide +kernel
/-- Out of reach of any deployment the same call runs on the device again and commits. -/
example : life (home 1) .ended ⟨none, .replicated, .named 1, true, true, .goes (.push 4)⟩
    [.undeployed, .door .moved, .turn 0 true, .ran .committed 0 true, .landed] = (1, none) := by decide +kernel
/-- A joined replay hears what the call it joined heard; a query hears its watch. -/
example : life (home 1) .reachable ⟨none, .replicated, .named 1, false, true, .waits (.call 5)⟩
    [.heard 4 .answer, .heard 5 .threw] = (1, none) := by decide +kernel

/-! ## Part H: which mutations a turn took (runtime/calls.yaml, Took; queries/watches.yaml, Taken)

Main keeps this beside the call as three flags set where it waited (`calls/records.rs`, `Waited`),
cleared again where it stopped waiting, and read at the turn's end. With one record the turn's end
reads the stage. -/

/-- The stages a turn's end takes a mutation in: it waits on its provider, on what its run met or
on the line ahead of it, or the deployment has it. Ready, waiting for its account, running, or its
commit not landed or not known to have outlived its instance, it is untaken, as on main. -/
def stands : Stage → Bool
  | .waits .turn | .waits (.account _) | .waits (.call _) | .waits (.watch _) => false
  | .waits _ => true
  | .runs | .lands => false
  | .goes _ | .sent => true
  | .told _ .sync => false
  | .told _ _ => true

/-- A host's mutation and whether the host has yet to be told a turn took it. -/
structure Owed where
  call : Option Call
  untaken : Bool
  deriving DecidableEq, Repr

/-- A step of the call, or the end of a turn. -/
inductive Beat where
  | event (e : Event)
  | turned
  deriving DecidableEq, Repr

/-- Whether the turn's end tells the host of it: untaken, and out of the table or standing. -/
def due (o : Owed) : Bool :=
  o.untaken && (match o.call with | none => true | some c => stands c.stage)

/-- The turn's end: an untaken mutation that left the table or stands is told taken. -/
def took (o : Owed) : Owed × Nat := if due o then (⟨o.call, false⟩, 1) else (o, 0)

def beat (f : Facts) (d : Deployment) (o : Owed) : Beat → Owed × Nat
  | .event e => (⟨match o.call with | some c => (step f d c e).call | none => none, o.untaken⟩, 0)
  | .turned => took o

/-- How often the host is told the mutation was taken over any beats, and what is left. -/
def takes (f : Facts) (d : Deployment) : Owed → List Beat → Nat × Owed
  | o, [] => (0, o)
  | o, b :: rest => ((beat f d o b).2 + (takes f d (beat f d o b).1 rest).1, (takes f d (beat f d o b).1 rest).2)

def owes (o : Owed) : Nat := if o.untaken then 1 else 0

theorem beat_owes (f : Facts) (d : Deployment) (o : Owed) (b : Beat) :
    (beat f d o b).2 + owes (beat f d o b).1 = owes o := by
  cases b with
  | event e => cases hu : o.untaken <;> simp [beat, owes, hu]
  | turned =>
    cases hd : due o with
    | true =>
      have hu : o.untaken = true := by
        cases hx : o.untaken with
        | true => rfl
        | false => simp [due, hx] at hd
      simp [beat, took, hd, owes, hu]
    | false => simp [beat, took, hd]

/-- Proved for every call and every list of events and turn ends: a mutation is taken once. What
the host was told and what it is still owed sum to what it was owed, so no beat owes it again. -/
theorem taken_once (f : Facts) (d : Deployment) : ∀ (bs : List Beat) (o : Owed),
    (takes f d o bs).1 + owes (takes f d o bs).2 = owes o := by
  intro bs
  induction bs with
  | nil => intro o; simp [takes]
  | cons b rest ih =>
    intro o
    have h := ih (beat f d o b).1
    have hb := beat_owes f d o b
    simp only [takes]
    omega

/-- Main's `taken_waits` (`lean/Embedded/CallRecord.lean`), read off the stage: a turn's end takes
only a mutation that left the table or stands. -/
theorem taken_stands (o : Owed) : (took o).2 = 1 →
    o.call = none ∨ ∃ c, o.call = some c ∧ stands c.stage = true := by
  intro h
  cases hd : due o with
  | false => simp [took, hd] at h
  | true =>
    cases hc : o.call with
    | none => exact Or.inl rfl
    | some c =>
      refine Or.inr ⟨c, rfl, ?_⟩
      simp [due, hc] at hd
      exact hd.2

/-- A mutation whose call has left the table is taken by the next turn's end: none stays owed
behind an answer. -/
theorem left_taken (o : Owed) : o.call = none → owes (took o).1 = 0 := by
  intro h
  cases hu : o.untaken <;> simp [took, due, h, hu, owes]

/-- One still owed after a turn's end is in the table and does not stand: it is ready, waits for
its account, runs, or its commit has not landed, and `wakes` names the event that moves it. -/
theorem untaken_moves (o : Owed) : owes (took o).1 = 1 →
    ∃ c, o.call = some c ∧ stands c.stage = false := by
  intro h
  cases hc : o.call with
  | none => rw [left_taken o hc] at h; simp at h
  | some c =>
    refine ⟨c, rfl, ?_⟩
    cases hu : o.untaken <;> cases hs : stands c.stage <;> simp [took, due, hc, hu, hs, owes] at h ⊢

/-- Not vacuous. A mutation that meets rows it lacks is taken at that turn's end and not again when
it runs and commits; one whose account the store has left stays untaken while it waits for it. -/
example : takes (home 0) .reachable ⟨some ⟨none, .replicated, .named 0, false, true, .waits .turn⟩, true⟩
    [.event (.turn 0 true), .event (.ran .unready 0 true), .turned, .event (.door .moved),
     .event (.turn 0 true), .event (.ran .committed 0 true), .event .landed, .turned] =
    (1, ⟨none, false⟩) := by decide +kernel
example : takes ⟨[(0, .admitted)], [(0, 0)], some 1, false⟩ .reachable
    ⟨some ⟨some 0, .replicated, .named 0, false, true, .waits .turn⟩, true⟩
    [.event (.door (.stood false true)), .turned] =
    (0, ⟨some ⟨some 0, .replicated, .named 0, true, true, .waits (.account 0)⟩, true⟩) := by decide +kernel
/-- A run that commits is untaken until its commit lands (Took). -/
example : takes (home 0) .reachable ⟨some ⟨none, .local, .free, false, true, .waits .turn⟩, true⟩
    [.event (.turn 0 true), .event (.ran .committed 0 true), .turned, .event .landed, .turned] =
    (1, ⟨none, false⟩) := by decide +kernel

/-! ## Part N: laid before it waits, and bound as it ran

Gated: "The turn that binds it lays it in the outbox … before it waits." At b51dd01689 three sites
lay (order.rs:68-85 as a call is taken, serve.rs `Open::load`, `Open::defer`), and a call made
ready and then judged again in the same exchange passes none of them. Here one function places a
call in a wait, and it lays. -/

/-- A replicated mutation that waits past its turn, or that the deployment has, has its row. -/
def rowed (c : Call) : Prop :=
  c.kind = .replicated →
    match c.stage with
    | .waits .turn | .waits (.call _) | .waits (.watch _) | .runs | .lands | .told _ _ => True
    | .waits _ | .goes _ | .sent => c.laid = true

theorem judge_rowed (f : Facts) (c₀ c' : Call) : judge f c₀ = stay c' → rowed c' := by
  unfold judge hold
  repeat' split
  all_goals
    intro h <;>
    simp only [hold, stay, tell, Next.mk.injEq, reduceCtorEq, and_true, and_false,
      Option.some.injEq] at h <;>
    (try subst h) <;>
    (try unfold admit) <;> (try split) <;>
    (unfold rowed; intro hk; simp_all [wait, lay, unbound]) <;>
    (try (split <;> simp_all))

theorem door_rowed (f : Facts) (c c' : Call) (u : Until) (x : Door) (hu : c.stage = .waits u)
    (hr : rowed c) : door f c u x = stay c' → rowed c' := by
  cases x <;> simp only [door, settle, hold] <;> (repeat' split) <;>
    first
    | exact judge_rowed f _ c'
    | (intro h <;>
       simp only [hold, stay, tell, Next.mk.injEq, reduceCtorEq, and_true, and_false,
         Option.some.injEq] at h <;>
       (try subst h) <;>
       (unfold rowed at hr ⊢; intro hk; simp_all [wait, lay, unbound]) <;>
       (try (split <;> simp_all)))

/-- Proved for every call, fact and event: no step leaves a replicated mutation waiting without
its row. The state a probe found at b51dd01689 has no step that reaches it. -/
theorem laid_before_waits (f : Facts) (d : Deployment) (c c' : Call) (e : Event) :
    rowed c → (step f d c e).call = some c' → rowed c' := by
  intro hr hc
  cases e
  case door x =>
    simp only [step] at hc
    split at hc
    · rename_i u hu
      rcases door_like f c u x hu with ⟨t, ht⟩ | ⟨c0, h0, _⟩
      · rw [ht] at hc; simp [tell] at hc
      · rw [h0] at hc
        simp only [stay, Option.some.injEq] at hc
        subst hc
        exact door_rowed f c _ u x hu hr h0
    · simp only [stay, Option.some.injEq] at hc; subst hc; exact hr
  case heard id t =>
    simp only [step] at hc
    repeat' split at hc
    all_goals first
      | (simp only [stay, Option.some.injEq] at hc; subst hc; exact hr)
      | (simp [tell] at hc; done)
      | (rcases judge_like f { c with stage := .waits .turn } c rfl rfl rfl (fun _ => rfl)
           ⟨_, rfl⟩ with ⟨t', ht⟩ | ⟨c0, h0, _⟩
         · rw [ht] at hc; simp [tell] at hc
         · rw [h0] at hc
           simp only [stay, Option.some.injEq] at hc
           subst hc
           exact judge_rowed f _ _ h0)
  all_goals
    unfold rowed at hr ⊢ <;> simp only [step] at hc <;> (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay]) <;>
    (repeat' split at hc) <;>
    (try simp_all [stay, tell, part, drop, verdict, served, wait, lay]) <;>
    (try (subst_vars; simp_all [stay, tell, part, drop, verdict, served, wait, lay])) <;>
    (try (intro hk; simp_all)) <;>
    (try (split at hr <;> simp_all)) <;>
    (try (split <;> simp_all))

/-- The probe's case under the one record: the retire, which leaves no provider and the store
standing as account 0, lays the call as it starts to wait for its account, tells nobody, and a
process end finds its row (`end_keeps`). -/
example : step ⟨[], [], some 0, false⟩ .reachable ⟨some 0, .replicated, .named 0, false, true, .waits .turn⟩
    (.door (.retired 0)) =
    stay ⟨some 0, .replicated, .named 0, true, true, .waits (.account 0)⟩ := by decide +kernel

/-- A host's call as the core takes it (`Open::order`, `Calls::take`): bound to whom its
provider's source names where it cannot run now, then judged. `made` is that account, `src` its
source. -/
def gates (f : Facts) (c : Call) (made : Bound) : Bool :=
  match f.verdict c.stand, made with
  | .wait _, _ => true
  | .serve, .named s => f.stands != some s
  | .serve, .guessed _ => true
  | .serve, .unread | .serve, .nobody => f.stands.isSome
  | _, _ => false

def take (f : Facts) (c : Call) (made : Bound) (src : Nat) : Next :=
  let binds := (mutation c.kind && c.stand.isSome && gates f c made) || made == .nobody
  let subject := if binds then made else .free
  judge f { c with
    subject := subject
    stage := match subject with
      | .unread | .guessed _ => .waits (.source src)
      | _ => .waits .turn }

/-- A call taken is ready, told, or waits with its row. -/
theorem take_rowed (f : Facts) (c c' : Call) (made : Bound) (src : Nat) :
    take f c made src = stay c' → rowed c' := judge_rowed f _ c'

/-- Gated: a call bound to no account is bound by a judgement only to the account the store
stands as. -/
theorem judge_free (f : Facts) (c c' : Call) : c.subject = .free → judge f c = stay c' →
    c'.subject = .free ∨ ∃ s, f.stands = some s ∧ c'.subject = .named s := by
  intro hs
  unfold judge hold
  repeat' split
  all_goals
    intro h <;>
    simp only [hold, stay, tell, Next.mk.injEq, reduceCtorEq, and_true, and_false,
      Option.some.injEq] at h <;>
    (try subst h) <;>
    (try unfold admit) <;> (try split) <;> simp_all [wait, lay, unbound]

/-- serve.rs, `Open::load`: a call that starts to wait where its run stopped is bound to the
account it ran under. The first model kept it bound to none, and it would have run as whoever
the store stood for next. -/
theorem waits_bound (f : Facts) (d : Deployment) (c : Call) (l p s : Nat) (sy : Bool) :
    c.stage = .runs → c.subject = .free → c.stand = some p → f.stands = some s →
    ∃ c', step f d c (.ran .unready l sy) = stay c' ∧ c'.subject = .named s ∧
      c'.stage = .waits .loaded := by
  intro h1 h2 h3 h4
  refine ⟨_, by simp only [step, h1, verdict]; rfl, ?_, ?_⟩ <;>
    simp [wait, lay, ranAs, h2, h3, h4]

/-- A device-only mutation runs as account 0, meets rows it lacks, and the store moves to
account 1: it waits for account 0, and does not run. -/
example : (step ⟨[(0, .admitted)], [(0, 1)], some 1, false⟩ .reachable
    ⟨some 0, .local, .named 0, false, true, .waits .loaded⟩ (.door .moved)) =
    stay ⟨some 0, .local, .named 0, false, true, .waits (.account 0)⟩ := by decide +kernel

end Embedded.Calls
