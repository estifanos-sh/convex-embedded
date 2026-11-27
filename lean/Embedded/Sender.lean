/-!
# A value's wait for its sender record

The executable model of `docs/spec/sync/keys.yaml, Sender` as one audience generation's handle
keeps it (`crates/kernel/src/sealer/keys.rs`, `Keys::sender` and `senders_answered`): the records
held whose id the value's handle prefixes, whether the value waits on them (its handle held for
the deployment's read), and whether that read, asked after the value was met, answered without a
new one. An answer is the deployment's read or a link's records (`docs/spec/sync/peers.yaml,
Keyrings`): one verifier takes both, so the model has one event for them.

A record is held as what the verifier finds of it: whether it decodes as a sender record, whether
the log admits its signer, and whether the value opens under its key. The open is `opened` under
an admitted record that opens it, `forged` when a record its handle names decodes and none opens
it, and otherwise a wait: `loading` online until the read answered without one, `pending` after.

What is proved: once the writer's own record is held, whichever answer carried it and in whatever
order the answers came, the value opens (`opens_after`); a value no decoded record names is never
refused forged (`unnamed_waits`); and online, the read's answer without the record ends the
loading (`answered_pending`).
-/

namespace Embedded.Sender

/-- A record whose id the value's handle prefixes, as the verifier finds it. -/
structure Rec where
  decodes : Bool
  admitted : Bool
  opens : Bool
deriving DecidableEq, Repr

structure State where
  held : List Rec
  waiting : Bool
  exhausted : Bool
deriving DecidableEq, Repr

inductive Outcome where
  | opened | forged | loading | pending
deriving DecidableEq, Repr

def opener (r : Rec) : Bool := r.decodes && r.admitted && r.opens

/-- The open of the value, online or not. -/
def outcome (s : State) (online : Bool) : Outcome :=
  if s.held.any opener then .opened
  else if s.held.any Rec.decodes then .forged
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

inductive Event where
  | meet (online : Bool)
  | answer (rs : List Rec)
deriving DecidableEq, Repr

def step (s : State) : Event → State
  | .meet online => meet s online
  | .answer rs => answer s rs

def run (s : State) (es : List Event) : State := es.foldl step s

theorem step_held (s : State) (e : Event) (r : Rec) (h : r ∈ s.held) : r ∈ (step s e).held := by
  cases e with
  | meet online =>
    simp only [step, meet]
    split <;> exact h
  | answer rs => simp [step, answer, h]

theorem run_held (s : State) (es : List Event) (r : Rec) (h : r ∈ s.held) :
    r ∈ (run s es).held := by
  induction es generalizing s with
  | nil => exact h
  | cons e t ih => exact ih (step s e) (step_held s e r h)

theorem opened_of (s : State) (online : Bool) (r : Rec) (h : r ∈ s.held) (o : opener r = true) :
    outcome s online = .opened := by
  have : s.held.any opener = true := List.any_eq_true.mpr ⟨r, h, o⟩
  simp [outcome, this]

/-- Whichever answer carries the writer's record `r`, among any events before and after it, the
value opens: the outcome does not hang on which of the value and its record arrived first. -/
theorem opens_after (s : State) (pre post : List Event) (rs : List Rec) (r : Rec)
    (hr : r ∈ rs) (o : opener r = true) (online : Bool) :
    outcome (run s (pre ++ .answer rs :: post)) online = .opened := by
  apply opened_of _ _ r _ o
  simp only [run, List.foldl_append, List.foldl_cons]
  apply run_held
  simp [step, answer, hr]

/-- A value no held record names as a decoded sender record is never refused forged. -/
theorem unnamed_waits (s : State) (online : Bool) (h : ∀ r ∈ s.held, r.decodes = false) :
    outcome s online ≠ .forged := by
  have hd : s.held.any Rec.decodes = false := by
    rw [List.any_eq_false]; intro r m; simp [h r m]
  have ho : s.held.any opener = false := by
    rw [List.any_eq_false]; intro r m; simp [opener, h r m]
  unfold outcome
  rw [ho, hd]
  cases hx : s.exhausted <;> cases online <;> simp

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
    cases hx : s.exhausted <;> simp
  have hmeet : meet s true = { s with waiting := true } := by simp [meet, hno]
  rw [hmeet]
  simp [answer, outcome, ho, hd]

/-- The run that went red live: the value met online, the deployment's read answering without the
writer's record (it was on the writer alone), then a link carrying it. -/
example :
    let writer : Rec := ⟨true, true, true⟩
    let s := run ⟨[], false, false⟩ [.meet true, .answer []]
    outcome s true = .pending ∧ outcome (answer s [writer]) true = .opened := by
  decide

/-- A tampered value, whose writer's admitted record does not open it, is refused forged. -/
example : outcome ⟨[⟨true, true, false⟩], true, false⟩ true = .forged := by decide

end Embedded.Sender
