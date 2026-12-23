/-!
# A value's wait for its sender record and its signer's log

The executable model of `docs/spec/sync/keys.yaml, Sender` as one audience generation's handle
keeps it (`crates/kernel/src/sealer/keys/senders.rs`, `Keys::sender`, and
`crates/kernel/src/sealer/keys/answers.rs`, `senders_answered`, over
`crates/seal/src/log.rs`, `Log::sender`): the records held whose id the value's handle prefixes,
whether the value waits on them (its handle held for the deployment's read), whether that read,
asked after the value was met, answered without a new one, and whether the logs that admit a
signer under the generation are held as far as any later entry of theirs could still admit one
(`covered`). An answer is the deployment's read or a link's records (`docs/spec/sync/peers.yaml,
Keyrings`): one verifier takes both, so the model has one event for them, and one for the
signer's log landing, by either.

A record is held as what the verifier finds of it: whether it decodes as a sender record, whether
the complete log admits its signer, whether its signature holds, and whether the value opens
under its key. Before the log covers the generation, a signer it does not yet admit is a wait on
that log, never a refusal. The handle is the first 8 bytes of a sender key's id, so two writers'
records can share it: by chance, or because a member grinds a key whose id begins with another
writer's handle, or files bytes that do not verify under an id it chose. A held record that does
not open the value says nothing of a record not yet held, which may open it, so no set of held
records refuses a value. The open is `opened` under a record the covered log admits whose
signature holds and whose key opens it; `forged` for bytes that are no envelope (`bare`), and for an
envelope naming a generation the held log lacks once a read of that log asked after the value was met
answered without it (`absent`); a wait for that read before it answers (`unread`); a wait on the log
while a decoded record's signer is not yet covered; and otherwise the wait for a record: `loading`
online until the read answered without a new one, `pending` after.

One read of an audience's log is in flight at a time (`Ask`). Whether it was asked after the value was
met is what the state held as it was asked, never what its answer says of itself, and a value met
while an earlier read is in flight waits for the next, which that read's answer asks. The deployment
may refuse a read of the audience: that ends the read in flight, and a value waiting on it is
unheld until the deployment next answers the audience, which asks for the value again. So a value
loads for a missing generation only while a read that ends its wait is in flight (`loads_reading`).

A generation the log lacks may be ordered later: by the deployment's own order racing the read, or by
a writer that sealed under a generation before its `Key` was ordered, which no honest device does.
So that `forged` stands only until a log that holds the generation lands, which alone runs the value
again: were it final, a device that read before the `Key` and one that read after would disagree for
good.

What is proved: once the writer's record is held and its signer's log landed, whichever answers
carried them and in whatever order, and whatever records sharing its handle were held before, the
value opens (`opens_after`); a value is never refused forged before its signer's log covers the
generation (`uncovered_waits`) nor while no decoded record names it (`unnamed_waits`); bytes that
are no envelope are forged for good (`forged_final`), and a missing generation only once a read asked
after the value was met lacks it (`forged_iff`, `unread_waits`, `stale_waits`, `read_ends`,
`queued_ends`, `refused_ends`, `forged_follows`), until a
log that holds it lands (`forged_stands`, `ordered_opens`); that landing alone, once each, keeps a
watch's answer the one a run would give (`watched_current`, `landing_opens`, `retried_bounded`);
wherever a record could still admit the value, it opens the value once it and the log are held
(`admitting_opens`); a record
sharing the handle that verifies and does not open the value is a wait, never a refusal
(`collided_waits`); online, the read's answer without the record ends the loading
(`answered_pending`); and over every record the verifier can find and every order of the value,
its record and its signer's log, and every order of a record under a colliding handle beside the
writer's, the outcome at the end is one, and no order refuses forged on the way an outcome that
is not forged at the end (`orders`, `collisions`, `generations`); where a read that lacks the
generation answers beside the log that holds it, forged may be said between them, and every order
still ends as one (`races`).
-/

namespace Embedded.Sender

/-- A record whose id the value's handle prefixes, as the verifier finds it once its signer's log
covers the generation. -/
structure Rec where
  decodes : Bool
  admitted : Bool
  signed : Bool
  opens : Bool
deriving DecidableEq, Repr

/-- What the bytes and the held log say of the generation: the bytes are no envelope and name none;
the log holds it; the log lacks it and no read asked after the value was met has answered; or such a
read answered without it. -/
inductive Named where
  | bare | held | unread | absent
deriving DecidableEq, Repr

/-- The one read of the audience's log in flight: none, one asked before the value was met, or one
asked after. -/
inductive Ask where
  | idle | early | after
deriving DecidableEq, Repr

structure State where
  held : List Rec
  waiting : Bool
  exhausted : Bool
  covered : Bool
  named : Named
  met : Bool
  ask : Ask
  refused : Bool
deriving DecidableEq, Repr

inductive Outcome where
  | opened | forged | awaited | unheld
deriving DecidableEq, Repr

def opener (r : Rec) : Bool := r.decodes && r.admitted && r.signed && r.opens

/-- The open of the value, online or not. -/
def outcome (s : State) (online : Bool) : Outcome :=
  if s.named = .bare ∨ s.named = .absent then .forged
  else if s.named = .unread then (if online && !s.refused then .awaited else .unheld)
  else if s.covered && s.held.any opener then .opened
  else if !s.covered && s.held.any Rec.decodes && online then .awaited
  else if s.exhausted || !online then .unheld
  else .awaited

/-- The open marks the handle waiting unless it opened, and online asks the log where it lacks the
generation and no read is in flight. -/
def meet (s : State) (online : Bool) : State :=
  if outcome s online = .opened then { s with waiting := false, exhausted := false, met := true }
  else
    { s with
      waiting := true
      met := true
      ask := if online && s.named = .unread && !s.refused && s.ask = .idle then .after else s.ask }

/-- The deployment answers the audience after it refused it: a value still waiting is run again, and
asks. -/
def recover (s : State) : State :=
  if s.refused then
    { s with refused := false, ask := if s.met && s.named = .unread then .after else .idle }
  else s

/-- An answer carrying `rs`, the records of the handle it holds that the device did not: new
records end the exhaustion, and an answer of a waiting handle carrying none marks it. -/
def answer (s : State) (rs : List Rec) : State :=
  recover { s with held := s.held ++ rs, exhausted := rs.isEmpty && (s.exhausted || s.waiting) }

/-- The signer's log lands as far as the generation: a later entry admits no other signer. -/
def land (s : State) : State := { s with covered := true }

/-- Whether a read of the log is asked after the value was met is what the state says as it is asked.
A read in flight is not asked again, nor one of an audience the deployment refused. -/
def ask (s : State) : State :=
  if s.ask = .idle ∧ s.refused = false then { s with ask := if s.met then .after else .early } else s

/-- What a log that holds the generation or not makes of what is known of it. A held generation stays
held: a log only grows. -/
def settle (n : Named) (holds after : Bool) : Named :=
  if n = .bare then n
  else if holds then .held
  else if after && n = .unread then .absent
  else n

/-- The deployment answers the read in flight, or, with none in flight, moves the log it answered
before. Where the value was met past the asking and still waits, the next read is asked at once. -/
def log (s : State) (holds : Bool) : State :=
  let named := settle s.named holds (s.ask = .after)
  recover { s with
    named
    ask := if s.ask = .early && s.met && named = .unread then .after else .idle }

/-- The log lands otherwise than by that answer: a link's entries, or another read's. -/
def heard (s : State) (holds : Bool) : State :=
  recover { s with named := settle s.named holds false }

/-- The deployment refuses a read of the audience, which ends the one in flight. -/
def refuse (s : State) : State := { s with ask := .idle, refused := true }

inductive Event where
  | meet (online : Bool)
  | answer (rs : List Rec)
  | land
  | ask
  | log (holds : Bool)
  | heard (holds : Bool)
  | refuse
deriving DecidableEq, Repr

def step (s : State) : Event → State
  | .meet online => meet s online
  | .answer rs => answer s rs
  | .land => land s
  | .ask => ask s
  | .log holds => log s holds
  | .heard holds => heard s holds
  | .refuse => refuse s

def run (s : State) (es : List Event) : State := es.foldl step s

def start : State := ⟨[], false, false, false, .held, false, .idle, false⟩

def unnamed : State := { start with named := .unread }

@[simp] theorem recover_held (s : State) : (recover s).held = s.held := by
  unfold recover; split <;> rfl

@[simp] theorem recover_covered (s : State) : (recover s).covered = s.covered := by
  unfold recover; split <;> rfl

@[simp] theorem recover_named (s : State) : (recover s).named = s.named := by
  unfold recover; split <;> rfl

@[simp] theorem recover_met (s : State) : (recover s).met = s.met := by
  unfold recover; split <;> rfl

theorem step_held (s : State) (e : Event) (r : Rec) (h : r ∈ s.held) : r ∈ (step s e).held := by
  cases e with
  | meet online =>
    simp only [step, meet]
    split <;> exact h
  | answer rs => simp [step, answer, h]
  | land => exact h
  | ask =>
    simp only [step, ask]
    split <;> exact h
  | log holds => simpa [step, log] using h
  | heard holds => simpa [step, heard] using h
  | refuse => exact h

theorem step_covered (s : State) (e : Event) (h : s.covered = true) :
    (step s e).covered = true := by
  cases e with
  | meet online =>
    simp only [step, meet]
    split <;> exact h
  | answer rs => simpa [step, answer] using h
  | land => rfl
  | ask =>
    simp only [step, ask]
    split <;> exact h
  | log holds => simpa [step, log] using h
  | heard holds => simpa [step, heard] using h
  | refuse => exact h

theorem step_named (s : State) (e : Event) (h : s.named = .held) : (step s e).named = .held := by
  cases e with
  | meet online =>
    simp only [step, meet]
    split <;> exact h
  | answer rs => simpa [step, answer] using h
  | land => exact h
  | ask =>
    simp only [step, ask]
    split <;> exact h
  | log holds => simp [step, log, settle, h]
  | heard holds => simp [step, heard, settle, h]
  | refuse => exact h

theorem run_named (s : State) (es : List Event) (h : s.named = .held) :
    (run s es).named = .held := by
  induction es generalizing s with
  | nil => exact h
  | cons e t ih => exact ih (step s e) (step_named s e h)

theorem run_held (s : State) (es : List Event) (r : Rec) (h : r ∈ s.held) :
    r ∈ (run s es).held := by
  induction es generalizing s with
  | nil => exact h
  | cons e t ih => exact ih (step s e) (step_held s e r h)

theorem run_covered (s : State) (es : List Event) (h : s.covered = true) :
    (run s es).covered = true := by
  induction es generalizing s with
  | nil => exact h
  | cons e t ih => exact ih (step s e) (step_covered s e h)

theorem run_append (s : State) (es fs : List Event) : run s (es ++ fs) = run (run s es) fs := by
  simp [run, List.foldl_append]

theorem run_cons (s : State) (e : Event) (es : List Event) : run s (e :: es) = run (step s e) es :=
  rfl

theorem opened_of (s : State) (online : Bool) (r : Rec) (h : r ∈ s.held) (o : opener r = true)
    (c : s.covered = true) (f : s.named = .held) : outcome s online = .opened := by
  have : s.held.any opener = true := List.any_eq_true.mpr ⟨r, h, o⟩
  simp [outcome, this, c, f]

/-- Whichever answer carries the writer's record `r` and wherever its signer's log lands among
any events, before the answer or after it, the value opens: the outcome does not hang on which
of the value, its record and the log arrived first. -/
theorem opens_after (s : State) (pre mid post : List Event) (rs : List Rec) (r : Rec)
    (hr : r ∈ rs) (o : opener r = true) (online : Bool) (f : s.named = .held) :
    outcome (run s (pre ++ .answer rs :: mid ++ .land :: post)) online = .opened ∧
    outcome (run s (pre ++ .land :: mid ++ .answer rs :: post)) online = .opened := by
  have carried : ∀ t : State, r ∈ (step t (.answer rs)).held := fun t => by
    simp [step, answer, hr]
  constructor
  · rw [List.append_assoc, run_append, List.cons_append, run_cons, run_append, run_cons]
    apply opened_of _ _ r _ o
    · exact run_covered _ _ rfl
    · exact run_named _ _ (step_named _ _ (run_named _ _ (step_named _ _ (run_named _ _ f))))
    · exact run_held _ _ r (step_held _ _ r (run_held _ _ r (carried _)))
  · rw [List.append_assoc, run_append, List.cons_append, run_cons, run_append, run_cons]
    apply opened_of _ _ r _ o
    · exact run_covered _ _ (step_covered _ _ (run_covered _ _ rfl))
    · exact run_named _ _ (step_named _ _ (run_named _ _ (step_named _ _ (run_named _ _ f))))
    · exact run_held _ _ r (carried _)

/-- A value whose signer's log does not yet cover its generation is never refused forged. -/
theorem uncovered_waits (s : State) (online : Bool) (h : s.covered = false)
    (f : s.named = .held) : outcome s online ≠ .forged := by
  unfold outcome
  rw [h, f]
  cases s.held.any Rec.decodes <;> cases s.exhausted <;> cases online <;> simp

/-- A value no held record names as a decoded sender record is never refused forged. -/
theorem unnamed_waits (s : State) (online : Bool) (h : ∀ r ∈ s.held, r.decodes = false)
    (f : s.named = .held) : outcome s online ≠ .forged := by
  have hd : s.held.any Rec.decodes = false := by
    rw [List.any_eq_false]; intro r m; simp [h r m]
  have ho : s.held.any opener = false := by
    rw [List.any_eq_false]; intro r m; simp [opener, h r m]
  unfold outcome
  rw [ho, hd, f]
  cases s.covered <;> cases s.exhausted <;> cases online <;> simp

/-- Forged is said exactly of bytes that are no envelope, and where a read of the log asked after the
value was met answered without its generation. -/
theorem forged_iff (s : State) (online : Bool) :
    outcome s online = .forged ↔ s.named = .bare ∨ s.named = .absent := by
  unfold outcome
  cases s.named <;> cases s.covered <;> cases s.held.any opener <;>
    cases s.held.any Rec.decodes <;> cases s.exhausted <;> cases s.refused <;> cases online <;>
    simp

/-- A generation the held log lacks waits: loading online unless the deployment refused the audience,
pending there and offline. -/
theorem unread_waits (s : State) (h : s.named = .unread) :
    outcome s true = (if s.refused then .unheld else .awaited) ∧ outcome s false = .unheld := by
  cases f : s.refused <;> simp [outcome, h, f]

/-- A read asked before the value was met stays so until it is answered or refused. -/
theorem early_stays (s : State) (es : List Event) (a : s.ask = .early) (f : s.refused = false)
    (n : ∀ e ∈ es, e ≠ .refuse ∧ ∀ holds, e ≠ .log holds) : (run s es).ask = .early := by
  induction es generalizing s with
  | nil => exact a
  | cons e t ih =>
    have n' := fun x m => n x (List.mem_cons_of_mem e m)
    cases e with
    | meet online =>
      refine ih (step s _) ?_ ?_ n' <;> simp only [step, meet] <;> split <;> simp [a, f]
    | answer rs =>
      refine ih (step s (.answer rs)) ?_ ?_ n' <;> simp [step, answer, recover, f, a]
    | land => exact ih (step s .land) a f n'
    | ask => exact ih (step s .ask) (by simp [step, ask, a]) (by simp [step, ask, a, f]) n'
    | log holds => exact absurd rfl ((n _ List.mem_cons_self).2 holds)
    | heard holds =>
      refine ih (step s (.heard holds)) ?_ ?_ n' <;> simp [step, heard, recover, f, a]
    | refuse => exact absurd rfl (n _ List.mem_cons_self).1

theorem quiet (s : State) (es : List Event) (h : s.named ≠ .absent)
    (n : ∀ e ∈ es, ∀ holds, e ≠ .log holds) : (run s es).named ≠ .absent := by
  induction es generalizing s with
  | nil => exact h
  | cons e t ih =>
    refine ih (step s e) ?_ fun x m => n x (List.mem_cons_of_mem _ m)
    cases e with
    | meet online => simp only [step, meet]; split <;> exact h
    | answer rs => simpa [step, answer] using h
    | land => exact h
    | ask => simp only [step, ask]; split <;> exact h
    | log holds => exact absurd rfl (n _ List.mem_cons_self holds)
    | heard holds => cases holds <;> cases m : s.named <;> simp_all [step, heard, settle]
    | refuse => exact h

/-- A read asked before the value was met never refuses it, whatever comes between the asking and
the answer, the meeting included, and whatever it answers. -/
theorem stale_waits (s : State) (es : List Event) (holds : Bool) (m : s.met = false)
    (i : s.ask = .idle) (f : s.refused = false) (h : s.named ≠ .absent)
    (n : ∀ e ∈ es, e ≠ .refuse ∧ ∀ holds, e ≠ .log holds) :
    (run s (.ask :: es ++ [.log holds])).named ≠ .absent := by
  have a : (step s .ask).ask = .early := by simp [step, ask, i, m, f]
  have d : (step s .ask).named ≠ .absent := by simpa [step, ask, i, f] using h
  have g : (step s .ask).refused = false := by simp [step, ask, i, f]
  have a' := early_stays _ es a g n
  have d' := quiet _ es d fun e m => (n e m).2
  rw [List.cons_append, run_cons, run_append]
  generalize run (step s .ask) es = t at a' d'
  cases holds <;> cases k : t.named <;> simp_all [run, step, log, settle]

/-- A read asked once the value was met ends its wait, whatever it answers. -/
theorem read_ends (s : State) (holds : Bool) (m : s.met = true) (i : s.ask = .idle)
    (f : s.refused = false) :
    (log (ask s) holds).named ≠ .unread := by
  cases holds <;> cases h : s.named <;> simp [log, ask, settle, h, m, i, f]

/-- Met while an earlier read is in flight, a value waits for one read more and no longer: that
read's answer asks the next. -/
theorem queued_ends (s : State) (first second : Bool) (m : s.met = true) (a : s.ask = .early) :
    (log (log s first) second).named ≠ .unread := by
  cases first <;> cases second <;> cases h : s.named <;> cases f : s.refused <;>
    simp [log, settle, recover, h, m, a, f]

/-- A refused read ends the loading; the next answer of the audience, a record's or a log's, asks
again for a value still waiting, and that read ends its wait whatever it answers. -/
theorem refused_ends (s : State) (rs : List Rec) (holds : Bool) (m : s.met = true)
    (h : s.named = .unread) :
    outcome (refuse s) true = .unheld ∧
      (log (answer (refuse s) rs) holds).named ≠ .unread ∧
      (log (heard (refuse s) false) holds).named ≠ .unread := by
  cases holds <;> simp [outcome, refuse, answer, heard, log, settle, recover, h, m]

/-- A value waiting on the log has a read in flight, or the deployment refused the audience. -/
def Asked (s : State) : Prop :=
  s.met = true → s.named = .unread → s.refused = true ∨ s.ask ≠ .idle

theorem meet_reading (s : State) : Asked (meet s true) := by
  intro _ n
  have u : s.named = .unread := by unfold meet at n; split at n <;> exact n
  have o : outcome s true ≠ .opened := by
    unfold outcome
    cases s.refused <;> simp [u]
  cases f : s.refused <;> cases a : s.ask <;> simp [meet, o, u, f, a]

theorem step_reading (s : State) (e : Event) (n : e ≠ .meet false) (h : Asked s) :
    Asked (step s e) := by
  cases e with
  | meet online =>
    cases online
    · exact absurd rfl n
    · exact meet_reading s
  | answer rs =>
    cases f : s.refused <;> simp_all [Asked, step, answer, recover]
  | land => exact h
  | ask =>
    cases a : s.ask <;> cases f : s.refused <;> cases m : s.met <;>
      simp_all [Asked, step, ask]
  | log holds =>
    cases holds <;> cases a : s.ask <;> cases f : s.refused <;> cases m : s.met <;>
      cases k : s.named <;> simp_all [Asked, step, log, settle, recover]
  | heard holds =>
    cases holds <;> cases f : s.refused <;> cases k : s.named <;>
      simp_all [Asked, step, heard, settle, recover]
  | refuse => intro _ _; exact .inl rfl

/-- Once a value was met online, it loads for a generation the log lacks only while a read that ends
its wait is in flight, whatever was answered or refused since. -/
theorem loads_reading (s : State) (es : List Event) (n : ∀ e ∈ es, e ≠ .meet false) :
    let t := run (meet s true) es
    t.met = true → t.named = .unread → outcome t true = .awaited → t.ask ≠ .idle := by
  have inv : ∀ (t : State), Asked t → Asked (run t es) := by
    induction es with
    | nil => exact fun _ h => h
    | cons e t ih =>
      exact fun s h => ih (fun x m => n x (List.mem_cons_of_mem _ m)) _
        (step_reading s e (n e List.mem_cons_self) h)
  intro t m u o
  rcases inv _ (meet_reading s) m u with f | a
  · have : t.refused = true := f
    simp [outcome, u, this] at o
  · exact a

/-- The wait that nothing ended: a refusal that left its read as one in flight. Once the audience is
answered again the value loads, and no event asks the read that would end it. -/
example : ((([Event.heard false, .answer [], .land, .meet true, .ask] : List Event).flatMap fun a =>
    [Event.heard false, .answer [], .land, .meet true, .ask].map fun b => [a, b]).all fun es =>
      outcome (run { unnamed with met := true, ask := .after } es) true == .awaited) = true := by
  decide

theorem step_bare (s : State) (e : Event) (h : s.named = .bare) : (step s e).named = .bare := by
  cases e with
  | meet online =>
    simp only [step, meet]
    split <;> exact h
  | answer rs => simpa [step, answer] using h
  | land => exact h
  | ask =>
    simp only [step, ask]
    split <;> exact h
  | log holds => simp [step, log, settle, h]
  | heard holds => simp [step, heard, settle, h]
  | refuse => exact h

/-- Bytes that are no envelope are forged for good: no answer or landing names them a generation. -/
theorem forged_final (s : State) (online : Bool) (h : s.named = .bare) (es : List Event) :
    outcome (run s es) online = .forged := by
  rw [forged_iff]
  left
  induction es generalizing s with
  | nil => exact h
  | cons e t ih => exact ih (step s e) (step_bare s e h)

/-- Whether an event is the landing of a log that holds the generation. -/
def Event.orders : Event → Bool
  | .log holds | .heard holds => holds
  | _ => false

theorem forged_step (s : State) (online : Bool) (e : Event) (h : outcome s online = .forged)
    (n : e.orders = false) : outcome (step s e) online = .forged := by
  rw [forged_iff] at h ⊢
  cases e with
  | meet online => simp only [step, meet]; split <;> exact h
  | answer rs => simpa [step, answer] using h
  | land => exact h
  | ask =>
    simp only [step, ask]
    split <;> exact h
  | log holds =>
    simp only [Event.orders] at n
    subst n
    rcases h with h | h <;> simp [step, log, settle, h]
  | heard holds =>
    simp only [Event.orders] at n
    subst n
    rcases h with h | h <;> simp [step, heard, settle, h]
  | refuse => exact h

/-- Forged stands under every event but the landing of a log that holds the generation. -/
theorem forged_stands (s : State) (online : Bool) (h : outcome s online = .forged)
    (es : List Event) (n : ∀ e ∈ es, e.orders = false) :
    outcome (run s es) online = .forged := by
  induction es generalizing s with
  | nil => exact h
  | cons e t ih =>
    exact ih (step s e) (forged_step s online e h (n e List.mem_cons_self))
      fun x m => n x (List.mem_cons_of_mem _ m)

/-- A generation ordered after the read that lacked it: the value opens on that device as on one
that read later, so which came first decides nothing. -/
theorem ordered_opens (s : State) (online : Bool) (r : Rec) (o : opener r = true)
    (e : s.named ≠ .bare) :
    outcome (land (answer (log s true) [r])) online = .opened ∧
      outcome (land (answer (heard s true) [r])) online = .opened :=
  ⟨opened_of _ _ r (by simp [land, answer]) o rfl (by simp [land, answer, log, settle, e]),
    opened_of _ _ r (by simp [land, answer]) o rfl (by simp [land, answer, heard, settle, e])⟩

/-- A watch that read the value: what it last answered, and how often a forged answer was run
again. -/
structure Watch where
  state : State
  answered : Outcome
  retried : Nat
deriving DecidableEq, Repr

/-- A forged answer is run again by the landing of a log that holds its generation and by no other
event; any other answer by what moves it. -/
def hear (online : Bool) (w : Watch) (e : Event) : Watch :=
  let s := step w.state e
  if w.answered = .forged then
    if e.orders then ⟨s, outcome s online, w.retried + 1⟩ else { w with state := s }
  else ⟨s, outcome s online, w.retried⟩

def hears (online : Bool) (w : Watch) (es : List Event) : Watch := es.foldl (hear online) w

/-- That one event is enough: a watch always shows what a run of its value would now answer. -/
theorem watched_current (online : Bool) (w : Watch) (es : List Event)
    (h : w.answered = outcome w.state online) :
    (hears online w es).answered = outcome (hears online w es).state online := by
  induction es generalizing w with
  | nil => exact h
  | cons e t ih =>
    apply ih
    unfold hear
    by_cases f : w.answered = .forged
    · cases o : e.orders
      · simp only [f, ite_true]
        exact (forged_step _ _ e (h ▸ f) o).symm
      · simp [f]
    · simp [f]

/-- A watch that answered forged opens the value on the landing of the log that holds its generation,
its record and signer's log held, with no other event. -/
theorem landing_opens (online : Bool) (w : Watch) (e : Event) (l : e.orders = true) (r : Rec)
    (hr : r ∈ w.state.held) (o : opener r = true) (c : w.state.covered = true)
    (a : w.state.named = .absent) (f : w.answered = .forged) :
    (hear online w e).answered = .opened := by
  simp only [hear, f, l, ite_true]
  apply opened_of _ _ r _ o
  · exact step_covered _ _ c
  · cases e <;> simp_all [Event.orders, step, log, heard, settle]
  · exact step_held _ _ r hr

/-- No event but such a landing runs a forged answer again, and each runs it at most once. -/
theorem retried_bounded (online : Bool) (w : Watch) (es : List Event) :
    (hears online w es).retried ≤ w.retried + es.countP Event.orders := by
  induction es generalizing w with
  | nil => simp [hears]
  | cons e t ih =>
    refine Nat.le_trans (ih (hear online w e)) ?_
    have : (hear online w e).retried ≤ w.retried + if e.orders then 1 else 0 := by
      unfold hear
      cases e.orders <;> by_cases f : w.answered = .forged <;> simp [f]
    rw [List.countP_cons]
    omega

/-- Wherever a record that admits the value could still arrive, the envelope naming a generation,
its arrival and the log's landing open the value, whatever was held before. -/
theorem admitting_opens (s : State) (online : Bool) (r : Rec) (o : opener r = true)
    (f : s.named = .held) : outcome (land (answer s [r])) online = .opened :=
  opened_of _ _ r (by simp [land, answer]) o (by simp [land]) (by simpa [land, answer] using f)

/-- A record its handle names that the covered log admits, whose signature holds and whose key
does not open the value, a colliding writer's, waits for the record that could still open it,
never refuses the value: whatever such records are held, the outcome is not forged. -/
theorem collided_waits (s : State) (online : Bool) (f : s.named = .held) :
    outcome s online ≠ .forged := by
  unfold outcome
  rw [f]
  cases s.covered <;> cases s.held.any opener <;> cases s.held.any Rec.decodes <;>
    cases s.exhausted <;> cases online <;> simp

/-- Online, a met value loads until the read answers without its record, then is pending. -/
theorem answered_pending (s : State) (h : ∀ r ∈ s.held, r.decodes = false) (f : s.named = .held) :
    outcome (answer (meet s true) []) true = .unheld := by
  have hd : s.held.any Rec.decodes = false := by
    rw [List.any_eq_false]; intro r m; simp [h r m]
  have ho : s.held.any opener = false := by
    rw [List.any_eq_false]; intro r m; simp [opener, h r m]
  have hno : outcome s true ≠ .opened := by
    unfold outcome
    rw [ho, hd, f]
    cases s.covered <;> cases s.exhausted <;> simp
  have hmeet : meet s true = { s with waiting := true, met := true } := by
    simp [meet, hno, f]
  rw [hmeet]
  cases g : s.refused <;> simp [answer, outcome, recover, ho, hd, f]

def bools : List Bool := [false, true]

/-- Every record the verifier can find. -/
def records : List Rec :=
  bools.flatMap fun d => bools.flatMap fun a => bools.flatMap fun g => bools.map fun o =>
    ⟨d, a, g, o⟩

/-- Every order of the value met, its record's answer and its signer's log landing. -/
def orders3 (online : Bool) (r : Rec) : List (List Event) :=
  let m := Event.meet online
  let a := Event.answer [r]
  let l := Event.land
  [[m, a, l], [m, l, a], [a, m, l], [a, l, m], [l, m, a], [l, a, m]]

/-- The outcome after each prefix of `es`, the value read at each. -/
def trace (online : Bool) (es : List Event) : List Outcome :=
  (List.range (es.length + 1)).map fun k => outcome (run start (es.take k)) online

/-- One outcome at the end of every order, and none refused forged on the way unless forged at
the end. -/
def agrees (online : Bool) (r : Rec) : Bool :=
  let last := outcome (run start [.meet online, .answer [r], .land]) online
  (orders3 online r).all fun es =>
    outcome (run start es) online == last &&
      (trace online es).all fun o => o != .forged || last == .forged

theorem orders : (bools.all fun online => records.all (agrees online)) = true := by
  decide

def inserts (x : Event) : List Event → List (List Event)
  | [] => [[x]]
  | y :: ys => (x :: y :: ys) :: (inserts x ys).map (y :: ·)

def perms : List Event → List (List Event)
  | [] => [[]]
  | x :: xs => (perms xs).flatMap (inserts x)

/-- Every order of the value met, a record under its handle by another writer, the writer's own
record and the signer's log landing. -/
def orders4 (online : Bool) (c w : Rec) : List (List Event) :=
  perms [Event.meet online, .answer [c], .answer [w], .land]

/-- With a record `c` sharing the handle beside the writer's `w`, every order ends opened, and none
refuses forged on the way. -/
def collides (online : Bool) (c : Rec) : Bool :=
  let w : Rec := ⟨true, true, true, true⟩
  (orders4 online c w).all fun es =>
    outcome (run start es) online == .opened && (trace online es).all (· != .forged)

theorem collisions : (bools.all fun online => records.all (collides online)) = true := by
  decide

/-- Every order of the value met, its record, its signer's log, a read of the audience's log and its
answer that holds the generation: the read is asked before the value is met in half of them. -/
def reads (online : Bool) (r : Rec) : List (List Event) :=
  perms [Event.meet online, .answer [r], .land, .ask, .log true]

/-- A generation the held log lacks as the value is met: every order ends as it does for one held
from the first, and none refuses forged on the way. -/
def named (online : Bool) (r : Rec) : Bool :=
  let last := outcome (run start [.meet online, .answer [r], .land]) online
  (reads online r).all fun es =>
    outcome (run unnamed es) online == last &&
      ((List.range (es.length + 1)).all fun k => outcome (run unnamed (es.take k)) online != .forged)

theorem generations : (bools.all fun online => records.all (named online)) = true := by
  decide +kernel

/-- The read that lacks the generation raced by the log that holds it, in every order with the value,
its record and its signer's log: a device that read before the `Key` ends as one that read after. Records that do not decode are
left to `orders` and `generations`, which cover them: `log false` moves only what is known of the
generation. -/
def raced (online : Bool) (r : Rec) : Bool :=
  let last := outcome (run start [.meet online, .answer [r], .land]) online
  (perms [Event.meet online, .answer [r], .land, .ask, .log false, .heard true]).all fun es =>
    outcome (run unnamed es) online == last

theorem races : (bools.all fun online => (records.filter Rec.decodes).all (raced online)) = true := by
  decide +kernel

/-- Every run of at most `n` events that carry neither the generation nor a record. -/
def words : Nat → List (List Event)
  | 0 => [[]]
  | n + 1 => [] :: [Event.meet true, .ask, .log false, .heard false, .refuse].flatMap fun e =>
      (words n).map (e :: ·)

/-- Read from the events alone: an answer past the meeting, and past it another where a read asked
before the meeting was still in flight at it, none refused. -/
def follows (es : List Event) : Bool :=
  let before := es.takeWhile (· != .meet true)
  let early := !es.contains .refuse && (before.reverse.takeWhile (· != .log false)).contains .ask
  (if early then [Event.meet true, .log false, .log false] else [.meet true, .log false]).isSublist es

/-- In every such run the value is forged only where a read asked after it was met has answered, and
a value met is forged once the audience is answered and two reads after. -/
theorem forged_follows : ((words 5).all fun es =>
    (outcome (run unnamed es) true != .forged || follows es) &&
      (!es.contains (.meet true) ||
        outcome (run unnamed (es ++ [.heard false, .log false, .log false])) true == .forged))
      = true := by
  decide +kernel

/-- The run that went red live: the value met online, the deployment's read answering without the
writer's record (it was on the writer alone), then a link carrying it and the writer's log. -/
example :
    let writer : Rec := ⟨true, true, true, true⟩
    let s := run start [.meet true, .answer []]
    outcome s true = .unheld ∧ outcome (land (answer s [writer])) true = .opened := by
  decide

/-- A value whose record arrived before its signer's log: loading online, never forged, opened
once the log lands. -/
example :
    let writer : Rec := ⟨true, true, true, true⟩
    let s := run start [.meet true, .answer [writer]]
    outcome s true = .awaited ∧ outcome (land s) true = .opened := by
  decide

/-- Left open: a member's record under the writer's handle, verifying and
not opening the value, held before the writer's: the value loads, then is pending once the read
answers without a new record, never forged, and opens when the writer's record arrives. -/
example :
    let collider : Rec := ⟨true, true, true, false⟩
    let writer : Rec := ⟨true, true, true, true⟩
    let s := run start [.land, .answer [collider], .meet true]
    outcome s true = .awaited ∧ outcome (answer s []) true = .unheld ∧
      outcome (answer (answer s []) [writer]) true = .opened := by
  decide

/-- A tampered value, which no held record opens, and a record whose signer the complete log
refuses, wait as a value no record names does: a record that opens it could still arrive. Before
the log covers the generation, a decoded record's signer is a wait on the log. An envelope naming
a generation a read asked after it lacks is forged. -/
example :
    outcome ⟨[⟨true, true, true, false⟩], true, true, true, .held, true, .idle, false⟩ true = .unheld ∧
    outcome ⟨[⟨true, false, true, true⟩], true, false, true, .held, true, .idle, false⟩ true = .awaited ∧
    outcome ⟨[⟨true, false, true, true⟩], true, false, false, .held, true, .idle, false⟩ true = .awaited ∧
    outcome ⟨[], true, false, true, .absent, true, .idle, false⟩ true = .forged := by
  decide

end Embedded.Sender
