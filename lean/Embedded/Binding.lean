/-!
# A call runs only as the owner the deployment answered it into

The model of the call binding design (Call binding design) for one call of one page, beside its
source's token changes, the deployment's admission answers in any order, the page's death, its
carriers' lookups and the core's restarts.

A token's subject names a session, so Ada's second sign-in is another subject of the same user
(docs/spec/sync/auth/partitions.yaml, Principal). A partition `Key` is a principal's, or the
signed-out one (`none`). The page sends a call and the core takes it off its queue later
(`send`, `receive`), so the page can die, and a carrier look the call up, between the two.

A call keeps the source it was made under: `unread r` before its source's token read `r`
arrives, else the token's subject. That is fixed once, at the send or at its own generation's
read, and never written again (`subject_fixed`, `unread_read`). Who the call belongs to is never
stored: `State.owner` derives it, wherever it is read, from the subject and `seen`, the subjects
the deployment answered as (issuer, subject) → K. A subject not in `seen` is the design's
`named`; one in it is `owner (key t)`. So no step can forget to resolve a call, and a `named` call
whose subject was answered cannot be written down. Only an owned call runs, only where the store
stands in its partition with the session answered into it at the read it holds. `seen` keeps a
subject while a live call or frame of it remains: the sign-out that ends every unanswered call
drops every other.

`Rule` holds the six choices the design makes, each `true`; a `false` is the rule it replaces:

- `perRead`: a grant belongs to one token read of the current install. Its replacement scopes it
  to the install, which a forced or scheduled refetch keeps (docs/spec/sync/auth/switch.yaml,
  Refreshed).
- `byKey`: release compares the owner the deployment answered. Its replacement binds a call to
  its token's subject (crates/kernel/src/identity/token.rs, Subject).
- `persist`: the answers the core got survive its restart. Its replacement keeps them in memory
  only, which a carrier's death loses.
- `lookup`: every ending of a frame looks its call up by mutation id first. Its replacement ends a
  frame naming a subject at a sign-out by its text.
- `ordered`: a carrier's lookup runs after every message the dead page sent. Its replacement
  refuses a frame whose call is still on the core's queue.
- `guessed`: a call sent once its source's read has failed with no read in flight, or waiting on
  the read that failed, keeps the person the store stands for as its `guess` (`failed`), and the
  source's next read binds it only to a token naming the guess, refusing it otherwise. A call sent
  while a read is in flight takes no guess and is that read's, as Convex's client runs it
  (`new_inflight`). In the model the core's ask and the link's are one `fetched`: the
  deployment's admission of the source's session is a read the core hears (Guessed call
  binding). Its replacement binds it to whatever the read names (crates/kernel/src/calls.rs,
  `Calls::named`), so Ada's call runs as Bob (`old_rebound`). The
  guess is the core's, held with the call's account, so it survives every restart the core keeps
  a read across; a guess never binds, it only refuses.

Ghosts: `ran`, the partition of the token on the socket at each push, which is what the
deployment runs it as; `refused`, an `EMBEDDED_REJECTED` `signedOut` answer. `Call.maker` is the
partition of the subject the call was made under. `safe` holds where every push ran as the maker,
at most once, and never beside a refusal.

`State.Inv` holds at the start and `step_inv` proves every step of the design keeps it, so
`new_safe` holds for every run, whatever its length or number of token changes and restarts.
`Call.guessOk` likewise holds through every step (`guess_step`), so `guess_safe`: a call sent on
a guess runs only as the guess.
`push_enabled` shows a laid call is held only by events still to come: its subject's answer, its
partition's grant of the current read, and the store standing in it. `old_*` reach each replaced
rule's fault on one trace, which `safe`, and so `State.Inv`, rules out; `persist` and `byKey` fail
by a call that never runs. `new_*` drive every earlier trace under the design: the forced refetch
and reordered answers (design goals 2, 4, 5, 9), the same person's second sign-in (3), a dead
page's call still on the core's queue (7), a call taken, read or carried after its subject's
answer, across its carrier's death (8, 10), an answer of any position among those outstanding
arriving first (4), a stale frame at another account's sign-out (10), and seed 93 (6, 11).

Outside the model: a live page's own worker restarting (the page hands its calls again from the
install it made them under), the stage's account switch (Laid.lean), and a format-1 stage frame
stamped with the store's identity, which a carrier runs as the store's person whoever's source
made it: that needs the guess in the stage's stamp, the stage's next format.
-/

namespace Embedded.Binding

inductive Person where
  | ada | bob
  deriving DecidableEq, Repr

inductive Subj where
  | ada1 | ada2 | bob1
  deriving DecidableEq, Repr

def Subj.person : Subj → Person
  | .ada1 => .ada | .ada2 => .ada | .bob1 => .bob

abbrev Key := Option Person

def key (t : Option Subj) : Key := t.map Subj.person

/-- The source a call was made under: its generation's read still to come, or the token's
subject, `none` for a token naming no one. -/
inductive Source where
  | unread (read : Nat)
  | token (t : Option Subj)
  deriving DecidableEq, Repr

/-- A frame's `as`: `undecided`, the stage's `{pending}`, or the subject its page learned. -/
inductive Frame where
  | undecided
  | subject (t : Option Subj)
  deriving DecidableEq, Repr

/-- The call as the core holds it: `sent` posted by the page and not yet taken off the core's
queue, `received` in memory, `laid` in the outbox. -/
inductive Core where
  | absent
  | sent
  | received
  | laid
  | pushed
  | answered
  | refused
  deriving DecidableEq, Repr

structure Call where
  made : Bool := false
  frame : Option Frame := none
  core : Core := .absent
  source : Option Source := none
  ran : List Key := []
  refused : Bool := false
  /-- The person the store stood for when the call was sent unread: a guess, which its read may
  only confirm or refuse. -/
  guess : Option Person := none
  deriving DecidableEq, Repr

def Source.maker : Source → Option Key
  | .unread _ => none
  | .token t => some (key t)

def Call.maker (c : Call) : Option Key := c.source.bind Source.maker

/-- The core holds the call: on its queue, in memory or in the outbox. -/
def Core.held : Core → Bool
  | .sent | .received | .laid => true
  | _ => false

structure Rule where
  perRead : Bool := true
  byKey : Bool := true
  persist : Bool := true
  lookup : Bool := true
  ordered : Bool := true
  guessed : Bool := true

/-- `since`: the first read of the source's install. `asks`: the admission questions on the wire,
each the read it asks about and its token. `grant`: the read the session was answered at, and the
partition it was answered into. `seen`: the subjects the deployment answered, which the core keeps
in its store. -/
structure State where
  read : Nat := 0
  since : Nat := 0
  fetching : Bool := false
  /-- The source's last read failed and no read is in flight since. -/
  failed : Bool := false
  token : Option Subj := none
  asks : List (Nat × Option Subj) := []
  grant : Option (Nat × Key) := some (0, none)
  seen : List Subj := []
  stand : Key := none
  alive : Bool := true
  call : Call := {}
  changes : Nat := 3
  restarts : Nat := 2
  deriving DecidableEq, Repr

inductive Event where
  | auth
  | refresh
  | fetched (t : Option Subj)
  | failed
  | answer (i : Nat)
  | make
  | send
  | receive
  | rewrite
  | lay
  | push
  | ack
  | die
  | carry
  | restart
  deriving DecidableEq, Repr

/-- An answer to read `n` counts: a read of the current install, and under `perRead` the current
read itself. -/
def State.admits (r : Rule) (s : State) (n : Nat) : Bool :=
  decide (s.since ≤ n) && (!r.perRead || decide (n = s.read))

def State.granted (r : Rule) (s : State) : Option Key :=
  s.grant.bind fun (n, k) => if s.admits r n then some k else none

/-- Whom a call of subject `x` belongs to: the signed-out partition, or the answered subject's
partition; `none` while the subject is unanswered (`named`). -/
def State.ownerOf (s : State) : Option Subj → Option Key
  | none => some none
  | some t => if t ∈ s.seen then some (key (some t)) else none

/-- Whom the call belongs to, derived wherever it is read. -/
def State.owner (s : State) (c : Call) : Option Key :=
  match c.source with
  | some (.token x) => s.ownerOf x
  | _ => none

def Call.refuse (c : Call) : Call := { c with core := .refused, refused := true }

/-- The store stood in `p` and now stands signed out: `p`'s calls and every unanswered one end. -/
def State.ends (s : State) (p : Person) : Option Subj → Bool
  | none => false
  | some t => !(decide (t ∈ s.seen)) || decide (t.person = p)

/-- What the lookup finds at a sign-out from `p`. -/
def State.ended (s : State) (p : Person) (c : Call) : Call :=
  if c.core.held then
    match c.source with
    | some (.token x) => if s.ends p x then c.refuse else c
    | _ => c
  else if c.core = .absent then
    match c.frame with
    | some (.subject x) => if s.ends p x then { c.refuse with frame := none } else c
    | _ => c
  else c

/-- Without `lookup`, a frame naming a subject ends by its text. -/
def State.signOut (r : Rule) (p : Person) (s : State) (c : Call) : Call :=
  let ended := s.ended p c
  match ended.frame with
  | some (.subject (some _)) =>
    if r.lookup then ended else { ended with refused := true, frame := none }
  | _ => ended

/-- A subject still named by a call the core holds, or by a frame a carrier may take. -/
def Call.names (c : Call) (u : Subj) : Bool :=
  (c.core.held || (c.core = .absent && c.frame.isSome)) && c.source = some (.token (some u))

/-- The token read `n` brings: an `unread n` call becomes the token's, or, where it was sent on a
guess the token does not name, is refused. This, or the send, is the one moment a call's subject
is fixed. -/
def Call.read (r : Rule) (n : Nat) (t : Option Subj) (c : Call) : Call :=
  if c.source = some (.unread n) then
    match c.guess with
    | some p => if !r.guessed || key t = some p then { c with source := some (.token t) } else c.refuse
    | none => { c with source := some (.token t) }
  else c

/-- The read a call waits on failed with no other in flight: the call keeps the person the store
stands for as its guess. -/
def Call.failed (r : Rule) (n : Nat) (p : Key) (c : Call) : Call :=
  if r.guessed && c.source = some (.unread n) && c.guess = none then { c with guess := p } else c

/-- A new source: its unread calls end, as their source no longer survives. -/
def Call.replaced (c : Call) : Call :=
  match c.source with
  | some (.unread _) => if c.core.held then c.refuse else c
  | _ => c

def State.withCall (s : State) (c : Call) : State := { s with call := c }

def step (r : Rule) (s : State) : Event → Option State
  | .auth =>
    if s.changes = 0 then none
    else
      some { s with
        changes := s.changes - 1, fetching := true, failed := false, since := s.read + 1,
        grant := none, call := s.call.replaced }
  | .refresh =>
    if s.changes = 0 || s.fetching then none
    else some { s with changes := s.changes - 1, fetching := true }
  | .fetched t =>
    if !s.fetching then none
    else
      let n := s.read + 1
      let grant := if r.perRead then none else s.grant
      some { s with
        read := n, token := t, fetching := false, failed := false, asks := s.asks ++ [(n, t)],
        grant, call := s.call.read r n t }
  | .failed =>
    if !s.fetching then none
    else some { s with fetching := false, failed := true, call := s.call.failed r (s.read + 1) s.stand }
  | .answer i =>
    match s.asks[i]? with
    | none => none
    | some (n, t) =>
      let s := { s with asks := s.asks.eraseIdx i }
      if !s.admits r n then some s
      else
        let k := key t
        let seen := match t with
          | some u => u :: s.seen
          | none => s.seen
        let s := { s with grant := some (n, k), seen }
        match s.stand, k with
        | some p, none =>
          let c := s.signOut r p s.call
          some { s with stand := k, call := c, seen := s.seen.filter c.names }
        | _, _ => some { s with stand := k }
  | .make =>
    if !s.alive || s.call.made then none
    else some (s.withCall { s.call with made := true, frame := some .undecided })
  | .send =>
    if !s.alive || !s.call.made || s.call.core ≠ .absent || s.call.frame ≠ some .undecided ||
        s.call.source ≠ none then
      none
    else
      let source := if s.fetching || s.failed then Source.unread (s.read + 1) else .token s.token
      let guess := if r.guessed && !s.fetching && s.failed then s.stand else none
      some (s.withCall { s.call with core := .sent, source := some source, guess })
  | .receive =>
    if s.call.core ≠ .sent then none
    else some (s.withCall { s.call with core := .received })
  | .rewrite =>
    if !s.alive || !(s.call.core = .received || s.call.core = .laid) then none
    else match s.call.source with
      | some (.token x) =>
        if s.call.frame = some (.subject x) then none
        else some (s.withCall { s.call with frame := some (.subject x) })
      | _ => none
  | .lay =>
    if s.call.core ≠ .received then none
    else some (s.withCall { s.call with core := .laid })
  | .push =>
    let runs := s.call.core = .laid && match s.call.source with
      | some (.token x) =>
        if r.byKey then
          match s.owner s.call with
          | some k => s.granted r = some k && s.stand = k
          | none => false
        else s.token = x && s.granted r = some (key x) && s.stand = key x
      | _ => false
    if !runs then none
    else some (s.withCall { s.call with core := .pushed, ran := s.call.ran ++ [key s.token] })
  | .ack =>
    if s.call.core ≠ .pushed then none
    else
      let frame := if s.alive then none else s.call.frame
      some (s.withCall { s.call with core := .answered, frame })
  | .die => if !s.alive then none else some { s with alive := false }
  | .carry =>
    if s.alive then none
    else match s.call.frame with
      | none => none
      | some f => match s.call.core with
        | .absent =>
          if f = .undecided then some (s.withCall { s.call.refuse with frame := none })
          else some (s.withCall { s.call with core := .received })
        | .sent =>
          if r.ordered || f ≠ .undecided then none
          else some (s.withCall { s.call with refused := true, frame := none })
        | .answered | .refused => some (s.withCall { s.call with frame := none })
        | _ => none
  | .restart =>
    if s.alive || s.restarts = 0 then none
    else
      let core := match s.call.core with
        | .sent | .received => Core.absent
        | c => c
      let asks := if s.fetching then [] else [(s.read, s.token)]
      let seen := if r.persist then s.seen else []
      some { s with
        restarts := s.restarts - 1, grant := none, seen, asks, call := { s.call with core } }

def run (r : Rule) (s : State) : List Event → Option State
  | [] => some s
  | e :: es => (step r s e).bind (run r · es)

def safe (s : State) : Bool :=
  let c := s.call
  c.ran.all (fun k => c.maker = some k) && c.ran.length ≤ 1 && !(c.refused && !c.ran.isEmpty)

/-! ## The invariant every step of the design keeps -/

/-- Nothing has run before a push, a pushed call ran as its maker, a refused call holds nothing
that could run, and a frame names the subject its call was made under. -/
def Call.ok (c : Call) : Prop :=
  (match c.core with
    | .sent | .received | .laid => c.source ≠ none ∧ c.ran = [] ∧ c.refused = false
    | .absent => c.ran = [] ∧ c.refused = false
    | .pushed | .answered => (∃ k, c.ran = [k] ∧ c.maker = some k) ∧ c.refused = false
    | .refused => c.ran = []) ∧
  (match c.frame with
    | some (.subject x) => c.source = some (.token x)
    | _ => True)

/-- A call sent on a guess is bound only to a token naming the guess. -/
def Call.guessOk (c : Call) : Prop :=
  ∀ p x, c.guess = some p → c.source = some (.token x) → key x = some p

/-- An ask of the current read carries the current token, and a grant of it names its partition. -/
def State.Inv (s : State) : Prop :=
  (∀ p ∈ s.asks, p.1 ≤ s.read ∧ (p.1 = s.read → p.2 = s.token)) ∧
  (∀ n k, s.grant = some (n, k) → n = s.read → k = key s.token) ∧
  s.call.ok

theorem safe_of_ok {s : State} (h : s.call.ok) : safe s = true := by
  obtain ⟨hc, -⟩ := h
  unfold safe
  split at hc <;> simp_all <;> grind

theorem granted_key {s : State} {k : Key}
    (hg : ∀ n k, s.grant = some (n, k) → n = s.read → k = key s.token)
    (h : s.granted {} = some k) : k = key s.token := by
  unfold State.granted State.admits at h
  cases hs : s.grant with
  | none => simp [hs] at h
  | some p =>
    obtain ⟨n, k'⟩ := p
    simp [hs] at h
    grind

theorem ownerOf_key {s : State} {x : Option Subj} {k : Key} (h : s.ownerOf x = some k) :
    k = key x := by
  unfold State.ownerOf at h
  split at h <;> (try split at h) <;> simp_all [key]

theorem Call.ok_read {c : Call} {n : Nat} {t : Option Subj} (h : c.ok) :
    (c.read {} n t).ok := by
  unfold Call.read
  split
  · rename_i hs
    obtain ⟨made, frame, core, source, ran, refused, guess⟩ := c
    simp only at hs; subst hs
    rcases frame with _ | (_ | _) <;> cases core <;> rcases guess with _ | p
    all_goals simp only [Call.ok, Call.maker, Call.refuse] at h ⊢
    all_goals (try split) <;> (try split) <;> simp_all [Source.maker]
  · exact h

theorem Call.ok_replaced {c : Call} (h : c.ok) : c.replaced.ok := by
  unfold Call.replaced
  repeat' split
  all_goals simp_all only [Call.ok, Call.refuse, Core.held]
  all_goals grind

theorem State.ok_ended {s : State} {c : Call} {p : Person} (h : c.ok) : (s.ended p c).ok := by
  unfold State.ended
  repeat' split
  all_goals simp_all only [Call.ok, Call.refuse, Core.held]
  all_goals grind

theorem State.signOut_lookup {s : State} {c : Call} {p : Person} :
    s.signOut {} p c = s.ended p c := by
  unfold State.signOut
  dsimp only
  generalize s.ended p c = e
  cases hf : e.frame with
  | none => simp
  | some f => rcases f with _ | (_ | _) <;> simp

theorem step_inv {s t : State} {e : Event} (hs : s.Inv) (h : step {} s e = some t) : t.Inv := by
  obtain ⟨ha, hg, hc⟩ := hs
  cases e with
  | auth =>
    simp only [step] at h; split at h <;> simp at h; subst h
    exact ⟨ha, by simp, Call.ok_replaced hc⟩
  | failed =>
    simp only [step] at h; split at h <;> simp at h; subst h
    refine ⟨ha, hg, ?_⟩
    simp only [Call.failed]
    split
    · simp only [Call.ok] at hc ⊢; exact hc
    · exact hc
  | refresh =>
    simp only [step] at h; split at h <;> simp at h; subst h
    exact ⟨ha, hg, hc⟩
  | fetched x =>
    simp only [step] at h; split at h <;> simp at h; subst h
    refine ⟨?_, by simp, Call.ok_read hc⟩
    intro p hp
    simp only [List.mem_append, List.mem_singleton] at hp
    rcases hp with hp | rfl
    · have := ha p hp; grind
    · simp
  | answer i =>
    simp only [step] at h
    split at h
    · simp at h
    · rename_i n x hx
      have hmem : (n, x) ∈ s.asks := List.mem_of_getElem? hx
      have ha' : ∀ p ∈ s.asks.eraseIdx i, p.1 ≤ s.read ∧ (p.1 = s.read → p.2 = s.token) :=
        fun p hp => ha p (List.mem_of_mem_eraseIdx hp)
      split at h
      · simp at h; subst h; exact ⟨ha', hg, hc⟩
      · rename_i hadm
        have hn : n = s.read := by simp [State.admits] at hadm; omega
        have hxt : x = s.token := (ha _ hmem).2 hn
        have hg' : ∀ n' k', some (n, key x) = some (n', k') → n' = s.read → k' = key s.token := by
          intro n' k' hk _; simp at hk; grind
        split at h <;> simp at h <;> subst h
        · exact ⟨ha', hg', by rw [State.signOut_lookup]; exact State.ok_ended hc⟩
        · exact ⟨ha', hg', hc⟩
  | make =>
    simp only [step] at h; split at h <;> simp at h; subst h
    refine ⟨ha, hg, ?_⟩
    simp [State.withCall, Call.ok, Call.maker] at hc ⊢
    grind
  | send =>
    simp only [step] at h; split at h
    · simp at h
    simp at h; subst h
    rename_i hpre
    simp at hpre
    refine ⟨ha, hg, ?_⟩
    simp only [Call.ok, State.withCall, hpre] at hc ⊢
    exact ⟨⟨by simp, hc.1.1, hc.1.2⟩, trivial⟩
  | receive | lay =>
    simp only [step] at h; split at h <;> simp at h; subst h
    rename_i hcore
    simp at hcore
    refine ⟨ha, hg, ?_⟩
    simp only [Call.ok, State.withCall, hcore] at hc ⊢
    exact hc
  | rewrite =>
    cases hcore : s.call.core
    case received | laid =>
      cases hsrc : s.call.source with
      | none => simp [step, hcore, hsrc] at h
      | some src =>
        cases src with
        | unread n => simp [step, hcore, hsrc] at h
        | token x =>
          simp [step, hcore, hsrc] at h
          obtain ⟨-, -, rfl⟩ := h
          refine ⟨ha, hg, ?_⟩
          simp only [Call.ok, State.withCall, hcore, hsrc] at hc ⊢
          exact ⟨hc.1, trivial⟩
    all_goals simp [step, hcore] at h
  | push =>
    cases hcore : s.call.core
    case laid =>
      cases hsrc : s.call.source with
      | none => simp [step, hcore, hsrc] at h
      | some src =>
        cases src with
        | unread n => simp [step, hcore, hsrc] at h
        | token x =>
          cases hk : s.owner s.call with
          | none => simp [step, hcore, hsrc, hk] at h
          | some k =>
            simp [step, hcore, hsrc, hk] at h
            obtain ⟨⟨hgr, -⟩, rfl⟩ := h
            have h1 := granted_key hg hgr
            have h2 : k = key x := by
              simp only [State.owner, hsrc] at hk; exact ownerOf_key hk
            refine ⟨ha, hg, ?_⟩
            simp only [Call.ok, State.withCall, hcore, Call.maker, hsrc] at hc ⊢
            exact ⟨⟨⟨k, by simp [hc.1.2.1, h1], by simp [Source.maker, h2]⟩, hc.1.2.2⟩, hc.2⟩
    all_goals simp [step, hcore] at h
  | ack =>
    simp only [step] at h; split at h <;> simp at h; subst h
    rename_i hcore
    refine ⟨ha, hg, ?_⟩
    simp at hcore
    simp only [Call.ok, State.withCall, hcore] at hc ⊢
    refine ⟨hc.1, ?_⟩
    cases s.alive <;> simp
    exact hc.2
  | die =>
    simp only [step] at h; split at h <;> simp at h; subst h
    exact ⟨ha, hg, hc⟩
  | carry =>
    cases hcore : s.call.core with
    | absent =>
      cases hf : s.call.frame with
      | none => simp [step, hf] at h
      | some f =>
        cases f <;> simp [step, hcore, hf] at h <;> obtain ⟨-, rfl⟩ := h
        all_goals refine ⟨ha, hg, ?_⟩
        all_goals simp only [Call.ok, Call.refuse, State.withCall, hcore, hf] at hc ⊢
        · exact ⟨hc.1.1, trivial⟩
        · exact ⟨⟨by simp [hc.2], hc.1⟩, hc.2⟩
    | answered | refused =>
      cases hf : s.call.frame <;> simp [step, hcore, hf] at h
      obtain ⟨-, rfl⟩ := h
      refine ⟨ha, hg, ?_⟩
      simp only [Call.ok, State.withCall, hcore] at hc ⊢
      exact ⟨hc.1, trivial⟩
    | _ => cases hf : s.call.frame <;> simp [step, hcore, hf] at h
  | restart =>
    simp only [step] at h; split at h <;> simp at h; subst h
    refine ⟨?_, by simp, ?_⟩
    · split <;> simp
    · simp only [Call.ok, Call.maker] at hc ⊢
      split at hc <;> rename_i hcore <;> simp [hcore] <;> grind

theorem run_inv {s t : State} {es : List Event} (hs : s.Inv) (h : run {} s es = some t) :
    t.Inv := by
  induction es generalizing s with
  | nil => simp [run] at h; exact h ▸ hs
  | cons e es ih =>
    simp only [run, Option.bind_eq_some_iff] at h
    obtain ⟨u, hu, hr⟩ := h
    exact ih (step_inv hs hu) hr

/-- Every run of the design, from any budget of token changes and restarts, is safe. -/
theorem new_safe {t : State} {es : List Event} {changes restarts : Nat}
    (h : run {} { changes, restarts } es = some t) : safe t = true :=
  safe_of_ok
    (run_inv (s := { changes, restarts }) ⟨by simp, by simp [key], by simp [Call.ok]⟩ h).2.2

/-- A laid call waits only for its subject's answer, its partition's grant of the current read,
and the store standing in that partition: once all three hold, it is pushed. -/
theorem push_enabled {s : State} {k : Key} (h1 : s.call.core = .laid)
    (h2 : s.owner s.call = some k) (h3 : s.granted {} = some k) (h4 : s.stand = k) :
    (step {} s .push).isSome = true := by
  unfold State.owner at h2
  split at h2
  · rename_i x hsrc
    simp [step, h1, hsrc, State.owner, h2, h3, h4]
  · simp at h2

/-- A call's subject, once fixed, is never written again. -/
theorem subject_fixed {r : Rule} {s t : State} {e : Event} {x : Option Subj}
    (hx : s.call.source = some (.token x)) (h : step r s e = some t) :
    t.call.source = some (.token x) := by
  cases e <;> simp only [step] at h
  all_goals (repeat' split at h) <;> simp at h <;> (try subst h)
  all_goals simp_all [State.withCall, Call.replaced, Call.read, Call.refuse, State.signOut,
    State.ended, Call.failed]
  all_goals (repeat' split) <;> simp_all

/-- An unread call takes a subject only at its own generation's read, which gives it that read's
token. -/
theorem unread_read {r : Rule} {s t : State} {e : Event} {n : Nat}
    (hn : s.call.source = some (.unread n)) (h : step r s e = some t)
    (hm : t.call.source ≠ some (.unread n)) :
    ∃ x, e = .fetched x ∧ n = s.read + 1 ∧ t.call.source = some (.token x) := by
  cases e <;> simp only [step] at h
  all_goals (repeat' split at h) <;> simp at h <;> (try subst h)
  all_goals simp_all [State.withCall, Call.replaced, Call.read, Call.refuse, State.signOut,
    State.ended, Call.failed]
  all_goals (repeat' split at hm) <;> simp_all

/-! ## A guess may refuse a call, never run it as someone else -/

/-- Every run of a call sent on a guess was as the guess. -/
def guessed (s : State) : Bool :=
  match s.call.guess with
  | some p => s.call.ran.all (· = some p)
  | none => true

theorem guess_step {s t : State} {e : Event} (hs : s.call.guessOk) (h : step {} s e = some t) :
    t.call.guessOk := by
  cases e <;> simp only [step] at h
  all_goals (repeat' split at h) <;> simp at h <;> (try subst h)
  all_goals simp_all [Call.guessOk, State.withCall, Call.replaced, Call.read, Call.refuse,
    State.signOut, State.ended, Call.failed]
  all_goals (repeat' split) <;> simp_all

theorem run_guess {s t : State} {es : List Event} (hs : s.call.guessOk)
    (h : run {} s es = some t) : t.call.guessOk := by
  induction es generalizing s with
  | nil => simp [run] at h; exact h ▸ hs
  | cons e es ih =>
    simp only [run, Option.bind_eq_some_iff] at h
    obtain ⟨u, hu, hr⟩ := h
    exact ih (guess_step hs hu) hr

theorem guessed_of {s : State} (h : s.call.ok) (g : s.call.guessOk) : guessed s = true := by
  obtain ⟨hc, -⟩ := h
  unfold guessed
  cases hp : s.call.guess with
  | none => rfl
  | some p =>
    simp only [List.all_eq_true, decide_eq_true_eq]
    intro k hk
    cases hcore : s.call.core <;> simp only [hcore] at hc
    all_goals (try simp_all)
    all_goals obtain ⟨⟨k', hr, hm⟩, -⟩ := hc
    all_goals cases hs : s.call.source with
      | none => simp [Call.maker, hs] at hm
      | some src => cases src with
        | unread n => simp [Call.maker, hs, Source.maker] at hm
        | token x =>
          simp [Call.maker, hs, Source.maker] at hm
          have := g p x hp hs
          simp_all

/-- Every run of the design: a call sent while its source's read was still to come, with the store
standing for a person, runs only as that person. -/
theorem guess_safe {t : State} {es : List Event} {changes restarts : Nat}
    (h : run {} { changes, restarts } es = some t) : guessed t = true :=
  guessed_of
    (run_inv (s := { changes, restarts }) ⟨by simp, by simp [key], by simp [Call.ok]⟩ h).2.2
    (run_guess (by simp [Call.guessOk]) h)

/-! ## Every earlier trace, replayed -/

/-- The trace runs, and then event `e` cannot step. -/
def stuck (r : Rule) (s : State) (es : List Event) (e : Event) : Bool :=
  match run r s es with
  | some t => (step r t e).isNone
  | none => false

/-- Ada's token read and answered: the store stands in Ada's partition. -/
def ada : List Event := [.auth, .fetched (some .ada1), .answer 0]

/-- Ada's call, sent, taken and laid. -/
def laid : List Event := [.make, .send, .receive, .lay]

/-- E4, round 2 of the design (docs/spec/sync/auth/switch.yaml, Refreshed): Ada's call is laid as
hers, and a forced refetch brings Bob's token with no `setAuth`. A grant scoped to the install
still stands, and the call is pushed on Bob's session. -/
theorem old_refreshed :
    ((run { perRead := false } {} (ada ++ laid ++ [.refresh, .fetched (some .bob1), .push])).map
      safe) = some false := by decide +kernel

/-- The grant ends with the read it answered: nothing is pushed until the session is answered
again, into Bob, where Ada's call never runs. -/
theorem new_refreshed :
    stuck {} {} (ada ++ laid ++ [.refresh, .fetched (some .bob1)]) .push = true ∧
    stuck {} {} (ada ++ laid ++ [.refresh, .fetched (some .bob1), .answer 0]) .push = true := by
  decide +kernel

/-- E4, round 2 of the design: Ada's answer arrives after a forced refetch brought Bob's token,
within one install. Scoped to the install, it resolves Ada's call and pushes it on Bob's session. -/
theorem old_reordered :
    ((run { perRead := false } {} ([.auth, .fetched (some .ada1)] ++ laid ++
      [.refresh, .fetched (some .bob1), .answer 0, .push])).map safe) = some false := by
  decide +kernel

/-- Ada's call made under her unanswered token, then a forced refetch brings Bob's, and both
answers arrive, Ada's first. -/
def reordered : List Event :=
  [.auth, .fetched (some .ada1)] ++ laid ++ [.refresh, .fetched (some .bob1), .answer 0, .answer 0]

/-- A reply to a superseded read resolves nothing: the call stays unanswered, and Bob's own answer
leaves it waiting. -/
theorem new_reordered :
    ((run {} {} reordered).map fun s =>
      s.call.core == .laid && s.owner s.call == none && s.stand == some .bob) = some true ∧
    stuck {} {} reordered .push = true := by decide +kernel

/-- Ada's call laid as hers, Bob's token answered, then Ada's second sign-in, another subject. -/
def resigned : List Event :=
  ada ++ laid ++ [.auth, .fetched (some .bob1), .answer 0, .auth, .fetched (some .ada2), .answer 0]

/-- The parked gate's resigned row: bound to its token's subject, Ada's call never runs under her
second session. -/
theorem old_resigned : stuck { byKey := false } {} resigned .push = true := by decide +kernel

/-- Owned by the partition the deployment answered, it runs once, as Ada. -/
theorem new_resigned :
    ((run {} {} (resigned ++ [.push, .ack])).map fun s =>
      safe s && s.call.ran == [some .ada] && s.call.core == .answered) = some true := by
  decide +kernel

/-- A dead page's frame, carried after its first carrier died, answered, its second carrier dead
too; then Ada's second session is answered. -/
def carried : List Event :=
  [.auth, .fetched (some .ada1), .make, .send, .receive, .rewrite, .die, .restart, .carry,
    .answer 0, .restart, .auth, .fetched (some .ada2), .answer 1]

/-- E4, round 2 of the design: kept in memory only, the answer dies with the carrier; the next
carrier has only the frame's old subject, and Ada's second session never frees it. -/
theorem old_carried :
    stuck { persist := false } {} (carried ++ [.carry, .lay]) .push = true := by decide +kernel

/-- Kept in the store, the answer survives the carrier, and the next carrier's call runs once, as
Ada. -/
theorem new_carried :
    ((run {} {} (carried ++ [.carry, .lay, .push, .ack, .carry])).map fun s =>
      safe s && s.call.ran == [some .ada] && s.call.frame.isNone) = some true := by
  decide +kernel

/-- A dead page's frame whose call was laid and answered as Ada's; Bob signs in, then out; Ada
signs in again and the call is pushed. -/
def signedOut : List Event :=
  [.auth, .fetched (some .ada1), .make, .send, .receive, .rewrite, .die, .answer 0, .lay, .auth,
    .fetched (some .bob1), .answer 0, .auth, .fetched none, .answer 0, .auth, .fetched (some .ada2),
    .answer 0, .push]

/-- E1, round 3 of the design: ended by its text at Bob's sign-out, the frame is refused while the
outbox runs its call as Ada: two outcomes for one call. -/
theorem old_signedOut :
    ((run { lookup := false } { changes := 4 } signedOut).map safe) = some false := by
  decide +kernel

/-- Looked up first, the frame finds the laid call, Bob's sign-out keeps the answer its subject
got, and the call gets its one answer. -/
theorem new_signedOut :
    ((run {} { changes := 4 } (signedOut ++ [.ack, .carry])).map fun s =>
      safe s && !s.call.refused && s.call.ran == [some .ada] && s.call.frame.isNone) =
      some true := by
  decide +kernel

/-- A dead page's frame the core never received is refused `signedOut`, never run; one it holds
is joined and runs once (docs/spec/runtime/tabs.yaml, Suspended). -/
theorem new_undecided :
    ((run {} {} (ada ++ [.make, .die, .carry])).map fun s =>
      s.call.refused && s.call.ran.isEmpty) = some true ∧
    stuck {} {} (ada ++ [.make, .send, .receive, .die]) .carry = true ∧
    ((run {} {} (ada ++ [.make, .send, .receive, .die, .lay, .push, .ack, .carry])).map fun s =>
      safe s && s.call.ran == [some .ada] && s.call.frame.isNone) = some true := by
  decide +kernel

/-- Seed 93 (docs/spec/runtime/kernel.yaml, Gated): a call made before its source's token is read
ends `signedOut` when the source is set again, on the core's queue or taken; one whose own read
arrives takes the token's subject and runs as it. -/
theorem new_unread :
    ((run {} {} [.auth, .make, .send, .receive, .auth]).map fun s =>
      s.call.refused && s.call.ran.isEmpty) = some true ∧
    ((run {} {} [.auth, .make, .send, .auth]).map fun s =>
      s.call.refused && s.call.ran.isEmpty) = some true ∧
    ((run {} {} ([.auth] ++ laid ++ [.fetched (some .ada1), .answer 0, .push])).map fun s =>
      safe s && s.call.ran == [some .ada]) = some true := by decide +kernel

/-- Ada's call laid under her unanswered token, then a new source, and her token's answer. -/
def superseded : List Event := [.auth, .fetched (some .ada1)] ++ laid ++ [.auth, .answer 0]

/-- E4, round 1 of the model: Ada's answer to her read arrives after a new source was set and
before its token is read. It answers a read of the replaced install and resolves nothing. -/
theorem new_superseded :
    stuck {} {} superseded .push = true ∧
    ((run {} {} superseded).map fun s => s.owner s.call == none) = some true := by decide +kernel

/-- E4, round 1 of the model: Ada's answer lands while her dead page's frame waits for a carrier.
The carrier takes the frame, its subject already answered, and the call runs once, as Ada. -/
theorem new_settled :
    ((run {} {} [.auth, .fetched (some .ada1), .make, .send, .receive, .rewrite, .die, .restart,
      .answer 0, .carry, .lay, .push, .ack, .carry]).map fun s =>
        safe s && s.call.ran == [some .ada] && s.call.frame.isNone) = some true := by
  decide +kernel

/-- E1, round 1 of the model: a lookup that does not wait for the dead page's messages refuses the
frame while its call is on the core's queue, and the call then runs: two outcomes for one call. -/
theorem old_unordered :
    ((run { ordered := false } {} (ada ++ [.make, .send, .die, .carry, .receive, .lay, .push])).map
      safe) = some false := by decide +kernel

/-- The lookup waits for the call to leave the queue, then joins it. -/
theorem new_ordered :
    stuck {} {} (ada ++ [.make, .send, .die]) .carry = true ∧
    ((run {} {} (ada ++ [.make, .send, .die, .receive, .lay, .push, .ack, .carry])).map fun s =>
      safe s && s.call.ran == [some .ada] && s.call.frame.isNone) = some true := by decide +kernel

/-- E4, round 2 of the model: Ada's answer lands while her call is still on the core's queue, and
her second session is answered before the core takes it. -/
theorem new_queued :
    ((run {} {} [.auth, .fetched (some .ada1), .make, .send, .answer 0, .auth,
      .fetched (some .ada2), .answer 0, .receive, .lay, .push]).map fun s =>
        safe s && s.call.ran == [some .ada]) = some true := by decide +kernel

/-- E4, round 2 of the model: the fifth of five outstanding answers arrives first, and the others
still answer. -/
theorem new_fifth :
    ((run {} { changes := 5 } [.auth, .fetched (some .ada1), .refresh, .fetched (some .ada1),
      .refresh, .fetched (some .ada1), .refresh, .fetched (some .ada1), .refresh,
      .fetched (some .ada1), .answer 4, .answer 0, .answer 0, .answer 0, .answer 0]).map fun s =>
        s.asks.isEmpty && s.grant == some (5, some .ada)) = some true := by decide +kernel

/-- E4, round 3 of the model: a call made unread during a refetch is laid, its read brings Ada's
first subject, already answered, and then her second sign-in is answered. -/
theorem new_reread :
    ((run {} { changes := 4 } [.auth, .fetched (some .ada1), .answer 0, .refresh, .make, .send,
      .receive, .lay, .fetched (some .ada1), .auth, .fetched (some .ada2), .answer 1, .answer 0,
      .push]).map fun s => safe s && s.call.ran == [some .ada]) = some true := by decide +kernel

/-- Ada's store under a new source: Ada's call is sent while its first read is in flight, laid,
and the read fails; the link's next read then brings Bob's token, which is answered (the carried
row's rebound block, the parked gate's admitted row). -/
def rebound : List Event := ada ++ [.auth, .make, .send, .receive, .lay, .failed, .refresh,
  .fetched (some .bob1), .answer 0]

/-- Bound by the read alone, Ada's call runs as Bob. -/
theorem old_rebound :
    ((run { guessed := false } {} (rebound ++ [.push])).map fun s => s.call.ran) =
      some [some .bob] := by
  decide +kernel

/-- Case 1 of the design: a call sent while the read is in flight takes the guess when that read
fails, keeps waiting for the next read, and is refused when it names Bob; it never runs. A call
sent after the failure takes the guess at its send. -/
theorem new_rebound :
    ((run {} {} (ada ++ [.auth, .make, .send, .receive, .lay, .failed])).map fun s =>
      s.call.guess == some .ada && s.call.core == .laid && !s.call.refused) = some true ∧
    ((run {} {} rebound).map fun s => s.call.refused && s.call.ran.isEmpty) = some true ∧
    stuck {} {} rebound .push = true ∧
    ((run {} {} (ada ++ [.auth, .failed, .make, .send, .receive, .lay, .refresh,
      .fetched (some .bob1), .answer 0])).map fun s =>
        s.call.refused && s.call.ran.isEmpty) = some true := by decide +kernel

/-- The ruling: a call sent while its source's first read is in flight is that read's, and runs
once as Bob when the read names him, as Convex's client runs it (the parked gate's inflight row). -/
theorem new_inflight :
    ((run {} {} (ada ++ [.auth, .make, .send, .receive, .lay, .fetched (some .bob1), .answer 0,
      .push])).map fun s => safe s && s.call.guess == none && s.call.ran == [some .bob]) =
      some true := by decide +kernel

/-- A read naming the guess binds the call to it, and it runs once, as Ada. -/
theorem new_confirmed :
    ((run {} {} (ada ++ [.auth, .make, .send, .receive, .lay, .failed, .refresh,
      .fetched (some .ada1), .answer 0, .push])).map fun s =>
        safe s && guessed s && s.call.ran == [some .ada]) = some true := by
  decide +kernel

/-- Case 3 of the design: Ada's device opens offline in her partition and her source's read
fails; her call, made after the failure, waits laid, as main lays a call its provider has not yet
admitted, and runs once as Ada when a read names her. -/
theorem new_offline :
    stuck {} {} (ada ++ [.auth, .failed, .make, .send, .receive, .lay]) .push = true ∧
    ((run {} {} (ada ++ [.auth, .failed, .make, .send, .receive, .lay, .refresh,
      .fetched (some .ada1), .answer 0, .push])).map fun s =>
        safe s && guessed s && s.call.ran == [some .ada]) = some true := by
  decide +kernel

/-- Case 2 of the design: a read that never returns leaves the call laid and unrefused, pushed by
nothing; a new source ends it, as does a read naming no one after a failure. -/
theorem new_guess_ends :
    ((run {} {} (ada ++ [.auth, .make, .send, .receive, .lay])).map fun s =>
      s.call.core == .laid && !s.call.refused) = some true ∧
    stuck {} {} (ada ++ [.auth, .make, .send, .receive, .lay]) .push = true ∧
    ((run {} {} (ada ++ [.auth, .make, .send, .receive, .lay, .auth])).map fun s =>
      s.call.refused && s.call.ran.isEmpty) = some true ∧
    ((run {} {} (ada ++ [.auth, .make, .send, .receive, .lay, .failed, .refresh, .fetched none])).map
      fun s => s.call.refused && s.call.ran.isEmpty) = some true := by decide +kernel

end Embedded.Binding
