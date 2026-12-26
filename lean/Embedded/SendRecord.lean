/-!
# A hosted call's record

Where one call stands on its way to the deployment, as one record (`Call`) and one total step
(`step`). The core keeps these as six collections of calls, an index from a call to its row and a
barrier queue beside an unanswered set (`crates/kernel/src/hosted.rs`, `barriers.rs`). Here a call
stands in at most one place by construction, and what it holds the push lane at is one field.

A call handed to the deployment has no place; a mutation bars until it is answered, and one the
client hands back unsent is queued again. A reset leaves every barrier it names unnamed, wherever
its call stands, until it is placed again. An event a call does not take changes nothing.

Proved: a call leaves its place only by a named exit (`leaves_by_exit`); a mutation is never
withdrawn (`mutation_stays`); places hold only the kind of call they are for (`step_shaped`); only an
answer, a settlement, a recall, a move of partition, a reset's rejoin or a close lifts a barrier
(`barrier_lifts`); a settled call stands nowhere and bars nothing (`settled_gone`); a handed mutation
returns with its barrier (`returned_queued`); naming and placing a barrier leaves the call where it
stood (`replaced_where_it_stood`).

Order is not a property of one record, so the port keeps it apart from this model. The barred calls
are sent in one order: a relaunch sorts its calls into a leading group by barrier and a reset's
placement merges every call it places into that group by barrier, ties in both kept in the order
each was relaunched or called; the rest follow as called. The queued mutations
go in the order called, returned ones ahead. The push lane is held at the least barrier that bars.
-/

namespace Embedded.SendRecord

set_option linter.unusedSimpArgs false

inductive Place where
  /-- An action whose arguments are yet to be mapped and sent. -/
  | asked
  /-- Waiting on a row's Convex id. -/
  | parked
  /-- An action held until a session starts or ends. -/
  | session
  /-- A mutation the next session takes. -/
  | queued
  /-- A mutation behind its barrier. -/
  | barred
  /-- A barred one a reset took out of the send order until its barrier is placed again. -/
  | unplaced
  /-- Carried past a reset, until its kept record rejoins it. -/
  | carried
deriving DecidableEq, Repr

/-- What the call holds the push lane at. -/
inductive Bar where
  | none
  | placed
  /-- A reset's: named by the push past it, awaiting its place among the replayed ones. -/
  | unnamed
deriving DecidableEq, Repr

structure Call where
  mutation : Bool
  /-- A replicated mutation, kept in the outbox. -/
  forwards : Bool
  place : Option Place
  bar : Bar
deriving DecidableEq, Repr

inductive Exit where
  | sent
  | settled
  | recalled
  | left
  | withdrawn
  | closed
deriving DecidableEq, Repr

/-- What mapping a call's arguments and sending it came to. -/
inductive Send where
  | sent
  | session
  | parked
  | unmapped
  | waits
deriving DecidableEq, Repr

inductive Event where
  /-- An action the host called (`ask`), or a mutation deferred (`mutate`, `relaunch`). -/
  | ask
  | send (s : Send)
  /-- The client hands a sent mutation back: unanswered, unbound, closed or past a limit. -/
  | returned
  /-- The row it waits on has its id. -/
  | mapped
  /-- A session started or ended. -/
  | session
  /-- No deployment answers: `lays` stays behind its barrier to run on the device. -/
  | unreachable (lays : Bool)
  /-- The deployment refuses or is not there, for a call not yet behind a barrier. -/
  | refused
  /-- Every push up to its barrier settled; `wedged` refuses it. -/
  | ready (wedged : Bool)
  | answered
  /-- A reset names its barrier. -/
  | unname
  | place
  /-- A reset whose barriers can never be named: the store ended. -/
  | unanchored
  /-- A reopen over an emptied store. -/
  | rejoin
  /-- The carried one is never claimed: unread, or nothing left to claim it. -/
  | unclaimed
  /-- The store moved to another partition. -/
  | leave
  /-- The instance reopens. -/
  | carry
  | abandon
  | close
deriving DecidableEq, Repr

abbrev Step := Call × Option Exit

def Call.kept (c : Call) : Step := (c, none)

def Call.to (c : Call) (p : Place) : Step := ({ c with place := some p }, none)

def Call.settle (c : Call) : Step := ({ c with place := none, bar := .none }, some .settled)

def Call.unname (c : Call) : Call :=
  { c with bar := if c.bar = .none then .none else .unnamed }

def Call.replace (c : Call) : Call :=
  { c with bar := if c.bar = .unnamed then .placed else c.bar }

def outside (c : Call) : Event → Step
  | .ask =>
    if c.mutation then ({ c with place := some .barred, bar := .placed }, none) else c.to .asked
  | .returned => if c.mutation then c.to .queued else c.kept
  | .answered => ({ c with bar := .none }, none)
  | .unname => (c.unname, none)
  | .place => (c.replace, none)
  | _ => c.kept

/-- A call in the place `at_`. -/
def held (c : Call) (at_ : Place) : Event → Step
  | .ask | .returned => c.kept
  | .send s =>
    match at_ with
    | .asked =>
      match s with
      | .sent => ({ c with place := none }, some .sent)
      | .session => c.to .session
      | .parked => c.to .parked
      | .unmapped => c.settle
      | .waits => c.kept
    | .queued =>
      match s with
      | .sent => ({ c with place := none }, some .sent)
      | .parked => c.to .parked
      | .unmapped => c.settle
      | .session | .waits => c.kept
    | _ => c.kept
  | .mapped =>
    match at_ with
    | .parked => c.to (if c.mutation then .queued else .asked)
    | _ => c.kept
  | .session =>
    match at_ with
    | .session => c.to .asked
    | _ => c.kept
  | .unreachable lays =>
    match at_ with
    | .parked => c.to (if c.mutation then .queued else .asked)
    | .session => c.to .asked
    | .barred =>
      if lays then c.kept
      else if c.forwards then ({ c with place := none, bar := .none }, some .recalled)
      else c.to .queued
    | _ => c.kept
  | .refused =>
    match at_ with
    | .asked | .queued => c.settle
    | _ => c.kept
  | .ready wedged =>
    match at_ with
    | .barred => if wedged then c.settle else c.to .queued
    | _ => c.kept
  | .answered => ({ c with bar := .none }, none)
  | .unname =>
    match at_ with
    | .barred => if c.bar = .none then c.kept else ({ c.unname with place := some .unplaced }, none)
    | _ => (c.unname, none)
  | .place =>
    match at_ with
    | .unplaced => ({ c.replace with place := some .barred }, none)
    | _ => (c.replace, none)
  | .unanchored =>
    match at_ with
    | .barred => c.settle
    | _ => c.kept
  | .rejoin =>
    match at_ with
    | .queued | .barred | .parked =>
      if c.forwards then ({ c with place := some .carried, bar := .none }, none) else c.kept
    | _ => c.kept
  | .unclaimed =>
    match at_ with
    | .carried => c.settle
    | _ => c.kept
  | .leave =>
    match at_ with
    | .queued | .barred | .parked | .carried =>
      if c.forwards then ({ c with place := none, bar := .none }, some .left) else c.kept
    | _ => c.kept
  | .carry =>
    match at_ with
    | .parked => c.to (if c.mutation then .queued else .asked)
    | .session => c.to .asked
    | _ => c.kept
  | .abandon =>
    match at_ with
    | .asked | .session | .parked =>
      if c.mutation then c.kept else ({ c with place := none }, some .withdrawn)
    | _ => c.kept
  | .close => ({ c with place := none, bar := .none }, some .closed)

/-- A carried call a relaunch claims goes back behind its barrier. -/
def claimed (c : Call) : Step :=
  match c.place with
  | some .carried => ({ c with place := some .barred, bar := .placed }, none)
  | _ => c.kept

def step (c : Call) (e : Event) : Step :=
  match c.place with
  | none => outside c e
  | some .carried => if e = .ask then claimed c else held c .carried e
  | some at_ => held c at_ e

/-! ## Laws -/

/-- Each place holds only the kind of call it is for, and only a mutation bars. -/
def Shaped (c : Call) : Prop :=
  (c.forwards = true → c.mutation = true) ∧ (c.bar ≠ .none → c.mutation = true) ∧
    match c.place with
    | some .asked | some .session => c.mutation = false
    | some .queued | some .barred | some .unplaced => c.mutation = true
    | some .carried => c.forwards = true
    | some .parked | none => True

theorem step_shaped (c : Call) (e : Event) (h : Shaped c) : Shaped (step c e).1 := by
  obtain ⟨mutation, forwards, place, bar⟩ := c
  rcases place with _ | (_ | _ | _ | _ | _ | _ | _) <;>
    cases e <;> cases mutation <;> cases forwards <;> cases bar <;>
    simp_all [Shaped, step, outside, held, claimed, Call.kept, Call.to, Call.settle,
      Call.unname, Call.replace] <;>
    (try (rename_i x; cases x <;>
      simp_all [Shaped, held, Call.kept, Call.to, Call.settle, Call.unname, Call.replace]))

theorem leaves_by_exit (c : Call) (e : Event) (h : c.place ≠ none)
    (h' : (step c e).1.place = none) : (step c e).2 ≠ none := by
  obtain ⟨mutation, forwards, place, bar⟩ := c
  rcases place with _ | (_ | _ | _ | _ | _ | _ | _) <;>
    cases e <;> cases mutation <;> cases forwards <;> cases bar <;>
    simp_all [step, outside, held, claimed, Call.kept, Call.to, Call.settle,
      Call.unname, Call.replace] <;>
    (try (rename_i x; cases x <;>
      simp_all [held, Call.kept, Call.to, Call.settle, Call.unname, Call.replace]))

theorem mutation_stays (c : Call) (e : Event) (h : c.mutation = true) :
    (step c e).2 ≠ some .withdrawn := by
  obtain ⟨mutation, forwards, place, bar⟩ := c
  rcases place with _ | (_ | _ | _ | _ | _ | _ | _) <;>
    cases e <;> cases forwards <;> cases bar <;>
    simp_all [step, outside, held, claimed, Call.kept, Call.to, Call.settle,
      Call.unname, Call.replace] <;>
    (try (rename_i x; cases x <;>
      simp_all [held, Call.kept, Call.to, Call.settle, Call.unname, Call.replace]))

theorem barrier_lifts (c : Call) (e : Event) (h : c.bar ≠ .none)
    (h' : (step c e).1.bar = .none) :
    e = .answered ∨ e = .rejoin ∨ e = .close ∨ e = .unreachable false ∨ e = .leave ∨
      (step c e).2 = some .settled := by
  obtain ⟨mutation, forwards, place, bar⟩ := c
  rcases place with _ | (_ | _ | _ | _ | _ | _ | _) <;>
    cases e <;> cases mutation <;> cases forwards <;> cases bar <;>
    simp_all [step, outside, held, claimed, Call.kept, Call.to, Call.settle,
      Call.unname, Call.replace] <;>
    (try (rename_i x; cases x <;>
      simp_all [held, Call.kept, Call.to, Call.settle, Call.unname, Call.replace]))

theorem settled_gone (c : Call) (e : Event) (h : (step c e).2 = some .settled) :
    (step c e).1.place = none ∧ (step c e).1.bar = .none := by
  obtain ⟨mutation, forwards, place, bar⟩ := c
  rcases place with _ | (_ | _ | _ | _ | _ | _ | _) <;>
    cases e <;> cases mutation <;> cases forwards <;> cases bar <;>
    simp_all [step, outside, held, claimed, Call.kept, Call.to, Call.settle,
      Call.unname, Call.replace] <;>
    (try (rename_i x; cases x <;>
      simp_all [held, Call.kept, Call.to, Call.settle, Call.unname, Call.replace]))

theorem returned_queued (c : Call) (h : c.mutation = true) (p : c.place = none) :
    (step c .returned).1.place = some .queued ∧ (step c .returned).1.bar = c.bar := by
  obtain ⟨mutation, forwards, place, bar⟩ := c
  subst p h
  simp [step, outside, Call.to]

theorem replaced_where_it_stood (c : Call) (h : c.bar = .placed) (p : c.place ≠ some .unplaced) :
    (step (step c .unname).1 .place).1 = c := by
  obtain ⟨mutation, forwards, place, bar⟩ := c
  subst h
  rcases place with _ | (_ | _ | _ | _ | _ | _ | _) <;>
    simp_all [step, outside, held, claimed, Call.kept, Call.to, Call.unname, Call.replace]

end Embedded.SendRecord
