/-!
# A refusal the deployment did not record

A push runs its handler in its own mutation, so a handler that throws rolls the call back and the
deployment records nothing of it. Its device keeps the record as a rejected revision. Where the
device only states the refused counter on its next push (`Step.skip`), the counter stays unspent
until then, and a copy of the record a carrier holds (mutations/admission.yaml, Carried) may run it
and commit: applied at the deployment, rejected at its author (`a_carrier_applies_a_skipped_record`).

Filing the refusal is one call that spends the counter and records it refused, or, where the
counter is already spent, answers what it was spent on (`Step.file`). The author stores a refusal it
was answered before it files it, and takes its outcome from a receipt alone, so whatever answers a
network or a crash loses (`Event`), it ends with the one outcome the deployment keeps
(`one_outcome`), and a filing that is answered settles it (`filing_settles`).
-/

namespace Embedded.Unrecorded

inductive Outcome where
  | applied
  | refused
deriving DecidableEq, Repr

/-- One writer's admission: the counter admitted through, and each spent counter's receipt. -/
structure Deployment where
  through : Nat
  receipts : List (Nat × Outcome)
deriving DecidableEq, Repr

def Deployment.receipt (d : Deployment) (c : Nat) : Option Outcome := d.receipts.lookup c

inductive Step where
  /-- A push of counter `c`, its author's or a carrier's; `commits` is what its handler does. -/
  | push (c : Nat) (commits : Bool)
  /-- A push of counter `c + 1` that states `c` refused. -/
  | skip (c : Nat) (commits : Bool)
  /-- The author files `c` refused. -/
  | file (c : Nat)
deriving DecidableEq, Repr

def spend (d : Deployment) (c : Nat) (o : Outcome) : Deployment :=
  ⟨c, (c, o) :: d.receipts⟩

def step (d : Deployment) : Step → Deployment
  | .push c commits => if c = d.through + 1 ∧ commits then spend d c .applied else d
  | .skip c commits =>
    if c = d.through + 1 ∧ commits then spend d (c + 1) .applied else d
  | .file c => if c = d.through + 1 then spend d c .refused else d

def run (d : Deployment) (steps : List Step) : Deployment := steps.foldl step d

def fresh : Deployment := ⟨0, []⟩

/-- The author's push of 1 throws, and before its next push a carrier's copy of 1 commits. -/
theorem a_carrier_applies_a_skipped_record :
    (run fresh [.push 1 false, .push 1 true, .skip 1 true]).receipt 1 = some .applied := by decide

/-- Filed first, the carrier's copy changes nothing. -/
theorem a_filed_refusal_holds :
    (run fresh [.push 1 false, .file 1, .push 1 true, .push 2 true]).receipts =
      [(2, .applied), (1, .refused)] := by decide

/-- Filed after a carrier's copy committed, the call answers applied, which the author takes. -/
theorem filing_late_finds_it_applied :
    (run fresh [.push 1 false, .push 1 true, .file 1]).receipt 1 = some .applied := by decide

theorem lookup_spend (d : Deployment) (c k : Nat) (o : Outcome) (h : k ≠ c) :
    (spend d c o).receipt k = d.receipt k := by
  simp only [spend, Deployment.receipt, List.lookup_cons]
  have : (k == c) = false := by simpa using h
  simp [this]

theorem step_keeps (d : Deployment) (s : Step) (k : Nat) (spent : k ≤ d.through) :
    (step d s).receipt k = d.receipt k ∧ k ≤ (step d s).through := by
  cases s with
  | push c commits =>
    simp only [step]
    split
    · next h => exact ⟨lookup_spend d c k _ (by omega), by simp only [spend]; omega⟩
    · exact ⟨rfl, spent⟩
  | skip c commits =>
    simp only [step]
    split
    · next h => exact ⟨lookup_spend d (c + 1) k _ (by omega), by simp only [spend]; omega⟩
    · exact ⟨rfl, spent⟩
  | file c =>
    simp only [step]
    split
    · next h => exact ⟨lookup_spend d c k _ (by omega), by simp only [spend]; omega⟩
    · exact ⟨rfl, spent⟩

/-- A spent counter's receipt stands whatever comes after, so what the filing call answers is what
the deployment keeps. -/
theorem filed_stands (steps : List Step) (d : Deployment) (k : Nat) (spent : k ≤ d.through) :
    (run d steps).receipt k = d.receipt k := by
  induction steps generalizing d with
  | nil => rfl
  | cons s rest ih =>
    have kept := step_keeps d s k spent
    exact (ih (step d s) kept.2).trans kept.1

/-- Where the author stands on counter `c`; each is in its store before it acts on it. -/
inductive Author where
  /-- Unsettled: it pushes the record again. -/
  | unsent
  /-- Answered a refusal it has not yet seen filed: it files it, again after any loss. -/
  | refused
  | settled (outcome : Outcome)
deriving DecidableEq, Repr

/-- What may happen to counter `c`. A lost answer and a crash before the author stored it are the
same: its store stands as it was. -/
inductive Event where
  /-- The author's push; `heard` is whether it stored the answer. -/
  | push (commits heard : Bool)
  /-- A carrier's copy. -/
  | carry (commits : Bool)
  /-- The author's filing call. -/
  | file (heard : Bool)
deriving DecidableEq, Repr

def answered (d : Deployment) (c : Nat) (otherwise : Author) : Author :=
  match d.receipt c with
  | some outcome => .settled outcome
  | none => otherwise

def act (c : Nat) : Deployment × Author → Event → Deployment × Author
  | (d, .unsent), .push commits heard =>
    let after := step d (.push c commits)
    (after, if heard then answered after c .refused else .unsent)
  | (d, author), .carry commits => (step d (.push c commits), author)
  | (d, .refused), .file heard =>
    let after := step d (.file c)
    (after, if heard then answered after c .refused else .refused)
  | state, _ => state

def acts (c : Nat) (state : Deployment × Author) (events : List Event) : Deployment × Author :=
  events.foldl (act c) state

/-- The author's settled outcome is the deployment's receipt. -/
def Agrees (c : Nat) (state : Deployment × Author) : Prop :=
  ∀ outcome, state.2 = .settled outcome → state.1.receipt c = some outcome ∧ c ≤ state.1.through

/-- A counter with a receipt is spent. -/
def Kept (c : Nat) (d : Deployment) : Prop := ∀ outcome, d.receipt c = some outcome → c ≤ d.through

theorem step_keeps_kept (c : Nat) (d : Deployment) (s : Step) (kept : Kept c d)
    (mine : s = .push c true ∨ s = .push c false ∨ s = .file c) : Kept c (step d s) := by
  intro outcome held
  have same : step d s = d ∨ (step d s).through = c := by
    rcases mine with rfl | rfl | rfl <;> simp only [step] <;> split <;>
      first | exact Or.inl rfl | exact Or.inr rfl
  rcases same with same | same
  · rw [same] at held ⊢; exact kept outcome held
  · omega

theorem act_agrees (c : Nat) (state : Deployment × Author) (event : Event)
    (kept : Kept c state.1) (agrees : Agrees c state) :
    Kept c (act c state event).1 ∧ Agrees c (act c state event) := by
  obtain ⟨d, author⟩ := state
  have took : ∀ (after : Deployment), Kept c after → ∀ (other : Author),
      (∀ o, other ≠ .settled o) → ∀ (heard : Bool) (held : Author),
      (∀ o, held ≠ .settled o) →
      Agrees c (after, if heard then answered after c other else held) := by
    intro after keptAfter other unsettled heard held unheard outcome done
    cases heard with
    | false => exact absurd done (unheard outcome)
    | true =>
      simp only [ite_true, answered] at done
      split at done
      · next found receipt => cases done; exact ⟨receipt, keptAfter _ receipt⟩
      · exact absurd done (unsettled outcome)
  have carried : ∀ (commits : Bool), Kept c (step d (.push c commits)) := by
    intro commits
    exact step_keeps_kept c d _ kept (by cases commits <;> simp)
  have stays : ∀ (commits : Bool) (who : Author), Agrees c (d, who) →
      Agrees c (step d (.push c commits), who) := by
    intro commits who was outcome done
    have old := was outcome done
    have still := step_keeps d (.push c commits) c old.2
    exact ⟨still.1.trans old.1, still.2⟩
  cases author <;> cases event <;> simp only [act] <;>
    first
    | exact ⟨kept, agrees⟩
    | exact ⟨carried _, stays _ _ agrees⟩
    | exact ⟨carried _, took _ (carried _) _ (by simp) _ _ (by simp)⟩
    | exact ⟨step_keeps_kept c d _ kept (by simp),
        took _ (step_keeps_kept c d _ kept (by simp)) _ (by simp) _ _ (by simp)⟩

/-- Whatever the network and crashes do, a settled author holds the outcome the deployment keeps. -/
theorem one_outcome (c : Nat) (events : List Event) (d : Deployment) (unspent : d.receipt c = none) :
    Agrees c (acts c (d, .unsent) events) := by
  have general : ∀ (events : List Event) (state : Deployment × Author),
      Kept c state.1 → Agrees c state → Agrees c (acts c state events) := by
    intro events
    induction events with
    | nil => exact fun _ _ agrees => agrees
    | cons event rest ih =>
      intro state kept agrees
      have next := act_agrees c state event kept agrees
      exact ih _ next.1 next.2
  exact general events _ (fun o held => by simp [unspent] at held) (fun o done => by simp at done)

/-- A heard filing call settles the author: its counter is the next one, or already spent. -/
theorem filing_settles (c : Nat) (d : Deployment)
    (at' : c = d.through + 1 ∨ d.receipt c ≠ none) :
    ∃ outcome, (act c (d, .refused) (.file true)).2 = .settled outcome := by
  have held : (step d (.file c)).receipt c ≠ none := by
    simp only [step]
    split
    · simp [spend, Deployment.receipt]
    · next other => exact at'.resolve_left other
  cases found : (step d (.file c)).receipt c with
  | none => exact absurd found held
  | some outcome => exact ⟨outcome, by simp [act, answered, found]⟩

/-- A crash after the refusal was stored, and a lost filing answer, both end refused. -/
theorem lost_filing_ends_refused :
    (acts 1 (fresh, .unsent) [.push false true, .file false, .file true]).2 = .settled .refused := by
  decide

/-- A refusal the author never stored pushes again, and may then apply: it was told nothing. -/
theorem unheard_refusal_runs_again :
    (acts 1 (fresh, .unsent) [.push false false, .push true true]).2 = .settled .applied := by decide

/-- A carrier's copy commits between the refusal and its filing: the author takes applied. -/
theorem carried_before_filing :
    (acts 1 (fresh, .unsent) [.push false true, .carry true, .file true]).2 = .settled .applied := by
  decide

end Embedded.Unrecorded
