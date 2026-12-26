/-!
# A gated call's record

Where one call stands before it runs, as one record (`Call`) and one total step (`step`). The core
keeps these as five structures, each with its own index from a call to its place, and three lists of
call ids beside them (`crates/kernel/src/calls.rs`: `blocked`, `unbound`, `ready`, `loading`,
`deferred`; `renamed`, `untaken`, `waited`). Here a call stands in at most one place by
construction, and every queue the core reads is a function of the records.

A call handed to the run loop or to the deployment has no place: whoever holds it answers it and
carries it. Its record stays only while the host has yet to be told it was taken. An event a call
does not take changes nothing.

Proved: a call leaves its place only by a named exit (`leaves_by_exit`); a mutation is never
withdrawn (`mutation_stays`); a refused turn settles every queued call but a ready one
(`refusal_settles`); a reopen carries only a queued call (`carry_queued_only`); only a call arriving
from the host starts owing it (`only_take_owes`); a mutation is told taken only once it has waited
where an event wakes it, or was settled (`taken_waits`).
-/

namespace Embedded.CallRecord

inductive Place where
  /-- Its token's gate, or an account not yet read. -/
  | blocked
  /-- Made as an account no live provider names. -/
  | unbound
  | ready
  /-- Rows it read have not landed. -/
  | unlanded
  /-- Held here while the deployment has yet to be sent it; recalled if it cannot be. -/
  | deferred
deriving DecidableEq, Repr

/-- What a mutation has waited on, or that it was answered, since the last turn's end. -/
inductive Wait where
  | provider
  | loaded
  | deployment
  | settled
deriving DecidableEq, Repr

/-- Whether the host has yet to be told a mutation was taken. -/
inductive Taken where
  | told
  | owed (on : Option Wait)
deriving DecidableEq, Repr

structure Call where
  mutation : Bool
  place : Option Place
  /-- Its account was bound or renamed; the outbox record is laid again. -/
  renamed : Bool
  taken : Taken
deriving DecidableEq, Repr

/-- Where an arriving or woken call goes (`Calls::arrive`). -/
inductive Verdict where
  | ready
  | blocked
  | unbound
  | settle
deriving DecidableEq, Repr

/-- What a token read says of a call that waits on it. -/
inductive Read where
  | other
  | bound
  | refused
deriving DecidableEq, Repr

/-- Why a call left its place. -/
inductive Exit where
  | served
  | sent
  | settled
  | carried
  | withdrawn
deriving DecidableEq, Repr

inductive Event where
  /-- The host's own call (`Calls::take`). -/
  | take (v : Verdict)
  /-- A kept or carried call arriving again: a regate, a reseat. -/
  | arrive (v : Verdict)
  /-- A kept call read back from the store, or a served one put back to wait on rows. -/
  | load
  /-- One a reopen carries as deferred. -/
  | defer
  /-- A provider's gate moved; `awaited` holds its blocked calls. -/
  | gate (awaited : Bool) (v : Verdict)
  /-- The store's partition or identity moved. -/
  | stood (v : Verdict)
  | named (read : Read) (v : Verdict)
  | forget (v : Verdict)
  /-- The account it was made as signed out, or was given up. -/
  | ended
  | serve (refused : Bool)
  | landed (v : Verdict)
  /-- Sent to the deployment, or refused there (`Calls::sent`). -/
  | sent
  | recall
  | withdraw
  | unblock
  | carry
  | relaid
  /-- Arriving bound an account to a laid call. -/
  | bound
  /-- The outbox settled it from outside the gates, which keep its place. -/
  | settled
  /-- The turn's end tells the host which mutations were taken. -/
  | turned
deriving DecidableEq, Repr

abbrev Step := Call × Option Exit

def Taken.wait (w : Wait) : Taken → Taken
  | .told => .told
  | .owed _ => .owed (some w)

/-- Rows landed: waiting on them no longer counts. -/
def Taken.unload : Taken → Taken
  | .owed (some .loaded) => .owed none
  | t => t

def Call.kept (c : Call) : Step := (c, none)

def Call.left (c : Call) (why : Exit) : Step := ({ c with place := none }, some why)

def Call.settle (c : Call) : Step := ({ c with taken := c.taken.wait .settled }).left .settled

def stands (c : Call) : Verdict → Step
  | .ready => ({ c with place := some .ready }, none)
  | .blocked => ({ c with place := some .blocked, taken := c.taken.wait .provider }, none)
  | .unbound => ({ c with place := some .unbound }, none)
  | .settle => c.settle

/-- A call no gate holds. -/
def outside (c : Call) : Event → Step
  | .take v =>
    stands { c with taken := if c.mutation && c.taken = .told then .owed none else c.taken } v
  | .arrive v => stands c v
  | .load => ({ c with place := some .unlanded, taken := c.taken.wait .loaded }, none)
  | .defer => ({ c with place := some .deferred, taken := c.taken.wait .deployment }, none)
  | _ => c.kept

/-- A call in the place `at_`. -/
def queued (c : Call) (at_ : Place) : Event → Step
  | .take _ | .arrive _ | .load | .defer => c.kept
  | .gate awaited v =>
    match at_ with
    | .ready | .unbound => stands c v
    | .blocked => if awaited then c.kept else stands c v
    | .unlanded | .deferred => c.kept
  | .stood v =>
    match at_ with
    | .ready | .unbound => stands c v
    | .blocked | .unlanded | .deferred => c.kept
  | .named read v =>
    match at_ with
    | .blocked =>
      match read with
      | .refused => c.settle
      | .bound => stands { c with renamed := true } v
      | .other => stands c v
    | .unlanded =>
      match read with
      | .refused => c.settle
      | .bound => ({ c with renamed := true }, none)
      | .other => if v = .unbound then stands c .unbound else c.kept
    | .unbound =>
      match read with
      | .bound => stands c v
      | .refused | .other => c.kept
    | .ready | .deferred => c.kept
  | .forget v =>
    match at_ with
    | .blocked | .ready => stands c v
    | .unbound | .unlanded | .deferred => c.kept
  | .ended =>
    match at_ with
    | .blocked | .unbound | .unlanded => c.settle
    | .ready | .deferred => c.kept
  | .serve refused =>
    match at_ with
    | .ready => c.left .served
    | .blocked | .unbound | .unlanded | .deferred => if refused then c.settle else c.kept
  | .landed v =>
    match at_ with
    | .unlanded => stands { c with taken := c.taken.unload } v
    | .blocked | .unbound | .ready | .deferred => c.kept
  | .sent =>
    match at_ with
    | .deferred => c.left .sent
    | .blocked | .unbound | .ready | .unlanded => c.kept
  | .recall =>
    match at_ with
    | .deferred => ({ c with place := some .unlanded, taken := c.taken.wait .loaded }, none)
    | .blocked | .unbound | .ready | .unlanded => c.kept
  | .withdraw =>
    match at_ with
    | .blocked | .ready => if c.mutation then c.kept else c.left .withdrawn
    | .unbound | .unlanded | .deferred => c.kept
  | .unblock =>
    match at_ with
    | .blocked | .unbound | .ready | .unlanded => c.settle
    | .deferred => c.kept
  | .carry => ({ c with taken := c.taken.unload }).left .carried
  | .relaid | .bound | .settled | .turned => c.kept

/-- What an event does wherever the call is. -/
def noted (c : Call) : Event → Call
  | .relaid => { c with renamed := false }
  | .bound => { c with renamed := true }
  | .settled => { c with taken := c.taken.wait .settled }
  | .turned =>
    match c.taken with
    | .told | .owed none => c
    | .owed (some .provider) =>
      { c with taken := if c.place = some .blocked then .told else .owed none }
    | .owed (some .loaded) | .owed (some .deployment) | .owed (some .settled) =>
      { c with taken := .told }
  | _ => c

def step (c : Call) (e : Event) : Step :=
  match c.place with
  | none => outside (noted c e) e
  | some at_ => queued (noted c e) at_ e

/-! ## Laws -/

theorem noted_place (c : Call) (e : Event) : (noted c e).place = c.place := by
  cases e <;> simp [noted] <;> (repeat' split) <;> rfl

theorem noted_told (c : Call) (e : Event) (h : c.taken = .told) : (noted c e).taken = .told := by
  cases e <;> simp [noted, h, Taken.wait]

theorem stands_exit (c : Call) (v : Verdict) (h : (stands c v).1.place = none) :
    (stands c v).2 ≠ none := by
  cases v <;> simp_all [stands, Call.settle, Call.left]

theorem stands_told (c : Call) (v : Verdict) (h : c.taken = .told) :
    (stands c v).1.taken = .told := by
  cases v <;> simp [stands, Call.settle, Call.left, Taken.wait, h]

theorem queued_exit (c : Call) (at_ : Place) (e : Event) (p : c.place ≠ none)
    (h : (queued c at_ e).1.place = none) : (queued c at_ e).2 ≠ none := by
  cases e with
  | gate awaited v =>
    cases at_ <;> cases awaited <;> simp [queued, Call.kept] at h ⊢ <;>
      first
        | exact stands_exit _ _ h
        | exact absurd h p
  | named read v =>
    cases at_ <;> cases read <;> simp [queued, Call.kept, Call.settle, Call.left] at h ⊢ <;>
      (try split at h) <;> (try split) <;>
      first
        | exact stands_exit _ _ h
        | exact absurd h p
        | contradiction
  | _ =>
    cases at_ <;> simp [queued, Call.kept, Call.settle, Call.left] at h ⊢ <;> (try split at h) <;>
      (try split) <;>
      first
        | exact stands_exit _ _ h
        | exact absurd h p
        | contradiction
        | simp_all

theorem leaves_by_exit (c : Call) (e : Event) (h : c.place ≠ none)
    (h' : (step c e).1.place = none) : (step c e).2 ≠ none := by
  have p : (noted c e).place ≠ none := by rw [noted_place]; exact h
  cases at_ : c.place with
  | none => exact absurd at_ h
  | some at_' =>
    simp only [step, at_] at h' ⊢
    exact queued_exit _ _ _ p h'

theorem stands_mutation (c : Call) (v : Verdict) : (stands c v).2 ≠ some .withdrawn := by
  cases v <;> simp [stands, Call.settle, Call.left]

theorem noted_mutation (c : Call) (e : Event) : (noted c e).mutation = c.mutation := by
  cases e <;> simp [noted] <;> (repeat' split) <;> rfl

theorem mutation_stays (c : Call) (e : Event) (h : c.mutation = true) :
    (step c e).2 ≠ some .withdrawn := by
  have m : (noted c e).mutation = true := by rw [noted_mutation]; exact h
  cases at_ : c.place with
  | none =>
    simp only [step, at_]
    cases e <;> simp [outside, Call.kept, stands_mutation]
  | some at_' =>
    simp only [step, at_]
    generalize noted c e = d at m ⊢
    cases e with
    | gate awaited v =>
      cases at_' <;> cases awaited <;> simp [queued, Call.kept, stands_mutation]
    | named read v =>
      cases at_' <;> cases read <;> simp [queued, Call.kept, Call.settle, Call.left,
        stands_mutation] <;> split <;> simp [stands_mutation]
    | serve refused =>
      cases at_' <;> cases refused <;> simp [queued, Call.kept, Call.settle, Call.left]
    | _ =>
      cases at_' <;> simp [queued, Call.kept, Call.settle, Call.left, stands_mutation, m]

theorem refusal_settles (c : Call) (at_ : Place) (h : c.place = some at_) (n : at_ ≠ .ready) :
    (step c (.serve true)).2 = some .settled := by
  obtain ⟨mutation, place, renamed, taken⟩ := c
  subst h
  cases at_ <;> simp_all [step, noted, queued, Call.left, Call.settle]

/-- A reopen leaves a call the run loop or the deployment holds to them. -/
theorem carry_queued_only (c : Call) (h : c.place = none) : step c .carry = (c, none) := by
  obtain ⟨mutation, place, renamed, taken⟩ := c
  subst h
  simp [step, noted, outside, Call.kept]

theorem only_take_owes (c : Call) (e : Event) (h : c.taken = .told)
    (h' : (step c e).1.taken ≠ .told) : ∃ v, e = .take v := by
  refine Classical.byContradiction fun n => h' ?_
  have t : (noted c e).taken = .told := noted_told c e h
  cases at_ : c.place with
  | none =>
    simp only [step, at_]
    generalize noted c e = d at t ⊢
    cases e with
    | take v => exact absurd ⟨v, rfl⟩ n
    | arrive v => exact stands_told _ _ t
    | _ => simp [outside, Call.kept, Taken.wait, t]
  | some at_' =>
    simp only [step, at_]
    generalize noted c e = d at t ⊢
    cases e with
    | gate awaited v =>
      cases at_' <;> cases awaited <;> simp [queued, Call.kept, stands_told, t]
    | named read v =>
      cases at_' <;> cases read <;>
        simp [queued, Call.kept, Call.settle, Call.left, stands_told, Taken.wait, t] <;>
        split <;> simp [stands_told, t]
    | serve refused =>
      cases at_' <;> cases refused <;>
        simp [queued, Call.kept, Call.settle, Call.left, Taken.wait, t]
    | _ =>
      cases at_' <;>
        simp [queued, Call.kept, Call.settle, Call.left, stands_told, Taken.wait, Taken.unload,
          t] <;>
        split <;> simp [t]

/-- A mutation told taken at a turn's end waited on a provider and is still blocked, or waited on
rows or the deployment, or was settled. -/
theorem taken_waits (c : Call) (h : c.taken ≠ .told) (t : (step c .turned).1.taken = .told) :
    (c.taken = .owed (some .provider) ∧ c.place = some .blocked) ∨
      c.taken = .owed (some .loaded) ∨ c.taken = .owed (some .deployment) ∨
      c.taken = .owed (some .settled) := by
  obtain ⟨mutation, place, renamed, taken⟩ := c
  cases taken with
  | told => exact absurd rfl h
  | owed on =>
    cases on with
    | none =>
      cases place with
      | none => simp [step, noted, outside, Call.kept] at t
      | some at_ => cases at_ <;> simp [step, noted, queued, Call.kept] at t
    | some w =>
      cases w with
      | loaded => exact Or.inr (Or.inl rfl)
      | deployment => exact Or.inr (Or.inr (Or.inl rfl))
      | settled => exact Or.inr (Or.inr (Or.inr rfl))
      | provider =>
        cases place with
        | none => simp [step, noted, outside, Call.kept] at t
        | some at_ => cases at_ <;> simp [step, noted, queued, Call.kept] at t ⊢

end Embedded.CallRecord
