/-!
# A value's wait for its sender record and its signer's log

The executable model of `docs/spec/sync/keys.yaml, Sender` as one audience generation's handle
keeps it (`crates/kernel/src/sealer/keys.rs`, `Keys::sender` and `senders_answered`, over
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
that log, never a refusal. The open is `opened` under a record the covered log admits whose
signature holds and whose key opens it; `forged` only when a record decodes, the log covers the
generation, and none opens; a wait on the log while a decoded record's signer is not yet covered;
and otherwise the wait for a record: `loading` online until the read answered without one,
`pending` after.

What is proved: once the writer's record is held and its signer's log landed, whichever answers
carried them and in whatever order, the value opens (`opens_after`); a value is never refused
forged before its signer's log covers the generation (`uncovered_waits`) nor while no decoded
record names it (`unnamed_waits`); online, the read's answer without the record ends the loading
(`answered_pending`); and over every record the verifier can find and every order of the value,
its record and its signer's log, the outcome at the end is one, and no order refuses forged on
the way an outcome that is not forged at the end (`orders`).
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

structure State where
  held : List Rec
  waiting : Bool
  exhausted : Bool
  covered : Bool
deriving DecidableEq, Repr

inductive Outcome where
  | opened | forged | loading | pending
deriving DecidableEq, Repr

def opener (r : Rec) : Bool := r.decodes && r.admitted && r.signed && r.opens

/-- The open of the value, online or not. -/
def outcome (s : State) (online : Bool) : Outcome :=
  if s.covered && s.held.any opener then .opened
  else if s.held.any Rec.decodes then
    if s.covered then .forged
    else if online then .loading
    else .pending
  else if s.exhausted || !online then .pending
  else .loading

/-- The open marks the handle waiting unless it opened. -/
def meet (s : State) (online : Bool) : State :=
  if outcome s online = .opened then { s with waiting := false, exhausted := false }
  else { s with waiting := true }

/-- An answer carrying `rs`, the records of the handle it holds that the device did not: new
records end the exhaustion, and an answer of a waiting handle carrying none marks it. -/
def answer (s : State) (rs : List Rec) : State :=
  { s with held := s.held ++ rs, exhausted := rs.isEmpty && (s.exhausted || s.waiting) }

/-- The signer's log lands as far as the generation: a later entry admits no other signer. -/
def land (s : State) : State := { s with covered := true }

inductive Event where
  | meet (online : Bool)
  | answer (rs : List Rec)
  | land
deriving DecidableEq, Repr

def step (s : State) : Event → State
  | .meet online => meet s online
  | .answer rs => answer s rs
  | .land => land s

def run (s : State) (es : List Event) : State := es.foldl step s

theorem step_held (s : State) (e : Event) (r : Rec) (h : r ∈ s.held) : r ∈ (step s e).held := by
  cases e with
  | meet online =>
    simp only [step, meet]
    split <;> exact h
  | answer rs => simp [step, answer, h]
  | land => exact h

theorem step_covered (s : State) (e : Event) (h : s.covered = true) :
    (step s e).covered = true := by
  cases e with
  | meet online =>
    simp only [step, meet]
    split <;> exact h
  | answer rs => exact h
  | land => rfl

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
    (c : s.covered = true) : outcome s online = .opened := by
  have : s.held.any opener = true := List.any_eq_true.mpr ⟨r, h, o⟩
  simp [outcome, this, c]

/-- Whichever answer carries the writer's record `r` and wherever its signer's log lands among
any events, before the answer or after it, the value opens: the outcome does not hang on which
of the value, its record and the log arrived first. -/
theorem opens_after (s : State) (pre mid post : List Event) (rs : List Rec) (r : Rec)
    (hr : r ∈ rs) (o : opener r = true) (online : Bool) :
    outcome (run s (pre ++ .answer rs :: mid ++ .land :: post)) online = .opened ∧
    outcome (run s (pre ++ .land :: mid ++ .answer rs :: post)) online = .opened := by
  have carried : ∀ t : State, r ∈ (step t (.answer rs)).held := fun t => by
    simp [step, answer, hr]
  constructor
  · rw [List.append_assoc, run_append, List.cons_append, run_cons, run_append, run_cons]
    apply opened_of _ _ r _ o
    · exact run_covered _ _ rfl
    · exact run_held _ _ r (step_held _ _ r (run_held _ _ r (carried _)))
  · rw [List.append_assoc, run_append, List.cons_append, run_cons, run_append, run_cons]
    apply opened_of _ _ r _ o
    · exact run_covered _ _ (step_covered _ _ (run_covered _ _ rfl))
    · exact run_held _ _ r (carried _)

/-- A value whose signer's log does not yet cover its generation is never refused forged. -/
theorem uncovered_waits (s : State) (online : Bool) (h : s.covered = false) :
    outcome s online ≠ .forged := by
  unfold outcome
  rw [h]
  cases s.held.any Rec.decodes <;> cases s.exhausted <;> cases online <;> simp

/-- A value no held record names as a decoded sender record is never refused forged. -/
theorem unnamed_waits (s : State) (online : Bool) (h : ∀ r ∈ s.held, r.decodes = false) :
    outcome s online ≠ .forged := by
  have hd : s.held.any Rec.decodes = false := by
    rw [List.any_eq_false]; intro r m; simp [h r m]
  have ho : s.held.any opener = false := by
    rw [List.any_eq_false]; intro r m; simp [opener, h r m]
  unfold outcome
  rw [ho, hd]
  cases s.covered <;> cases s.exhausted <;> cases online <;> simp

/-- Online, a met value loads until the read answers without its record, then is pending. -/
theorem answered_pending (s : State) (h : ∀ r ∈ s.held, r.decodes = false) :
    outcome (answer (meet s true) []) true = .pending := by
  have hd : s.held.any Rec.decodes = false := by
    rw [List.any_eq_false]; intro r m; simp [h r m]
  have ho : s.held.any opener = false := by
    rw [List.any_eq_false]; intro r m; simp [opener, h r m]
  have hno : outcome s true ≠ .opened := by
    unfold outcome
    rw [ho, hd]
    cases s.covered <;> cases s.exhausted <;> simp
  have hmeet : meet s true = { s with waiting := true } := by simp [meet, hno]
  rw [hmeet]
  simp [answer, outcome, ho, hd]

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

def start : State := ⟨[], false, false, false⟩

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

/-- The run that went red live: the value met online, the deployment's read answering without the
writer's record (it was on the writer alone), then a link carrying it and the writer's log. -/
example :
    let writer : Rec := ⟨true, true, true, true⟩
    let s := run start [.meet true, .answer []]
    outcome s true = .pending ∧ outcome (land (answer s [writer])) true = .opened := by
  decide

/-- A value whose record arrived before its signer's log: loading online, never forged, opened
once the log lands. -/
example :
    let writer : Rec := ⟨true, true, true, true⟩
    let s := run start [.meet true, .answer [writer]]
    outcome s true = .loading ∧ outcome (land s) true = .opened := by
  decide

/-- A tampered value, whose writer's admitted record does not open it, is refused forged once the
log covers the generation, and so is a signer the complete log refuses; before, that signer waits. -/
example :
    outcome ⟨[⟨true, true, true, false⟩], true, false, true⟩ true = .forged ∧
    outcome ⟨[⟨true, false, true, true⟩], true, false, true⟩ true = .forged ∧
    outcome ⟨[⟨true, false, true, true⟩], true, false, false⟩ true = .loading := by
  decide

end Embedded.Sender
