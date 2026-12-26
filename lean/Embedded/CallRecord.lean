/-!
# A gated call's record

Where one call stands before it runs, as one record (`Call`) and one total step (`step`). The core
keeps these as five structures, each with its own index from a call to its place, and three lists of
call ids beside them (`crates/kernel/src/calls.rs`: `blocked`, `unbound`, `ready`, `loading`,
`deferred`; `renamed`, `untaken`, `waited`). Here a call stands in one place by construction, and
every queue the core reads is a function of the records.

An event a call does not take changes nothing. `none` is a call the gates do not hold.

Proved: a held call leaves only by a named exit (`leaves_by_exit`) and an exit is answered only when
it leaves (`exit_leaves`); a mutation is never withdrawn (`mutation_stays`); a refused turn settles
every call the gates queue but a ready one (`refusal_settles`); a mutation is told taken only once it waits
where an event wakes it (`taken_waits`).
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
  /-- Sent to the deployment to run; recalled if it cannot. -/
  | deferred
  /-- Handed to the run loop. -/
  | served
  /-- The deployment's to answer; the gates hold no more of it. -/
  | sent
deriving DecidableEq, Repr

/-- What a mutation has waited on since it was made. -/
inductive Wait where
  | provider
  | loaded
  | deployment
deriving DecidableEq, Repr

/-- Whether the host has been told a mutation was taken. -/
inductive Taken where
  | told
  | owed (on : Option Wait)
deriving DecidableEq, Repr

structure Call where
  mutation : Bool
  place : Place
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

inductive Exit where
  | settled
  | carried
  | withdrawn
deriving DecidableEq, Repr

inductive Event where
  | arrive (mutation : Bool) (v : Verdict)
  /-- A kept call read back from the store, or a served one put back to wait on rows. -/
  | load (mutation : Bool)
  /-- A served call deferred to the deployment, or one a reopen carried so. -/
  | defer (mutation : Bool)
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
  | sent
  | recall
  | withdraw
  | unblock
  | carry
  | relaid
  /-- Arriving bound an account to a laid call. -/
  | bound
  | settled
  /-- The turn's end tells the host which mutations were taken. -/
  | turned
deriving DecidableEq, Repr

abbrev Step := Option Call × Option Exit

def Taken.wait (w : Wait) : Taken → Taken
  | .told => .told
  | .owed _ => .owed (some w)

/-- Rows landed or the turn refused: waiting on rows no longer counts. -/
def Taken.unload : Taken → Taken
  | .owed (some .loaded) => .owed none
  | t => t

def stands (c : Call) : Verdict → Step
  | .ready => (some { c with place := .ready }, none)
  | .blocked => (some { c with place := .blocked, taken := c.taken.wait .provider }, none)
  | .unbound => (some { c with place := .unbound }, none)
  | .settle => (none, some .settled)

def fresh (mutation : Bool) (place : Place) (w : Option Wait) : Call :=
  { mutation, place, renamed := false, taken := if mutation then .owed w else .told }

def held (c : Call) : Event → Step
  | .arrive .. => (some c, none)
  | .load _ =>
    match c.place with
    | .served => (some { c with place := .unlanded, taken := c.taken.wait .loaded }, none)
    | .blocked | .unbound | .ready | .unlanded | .deferred | .sent => (some c, none)
  | .defer _ =>
    match c.place with
    | .served => (some { c with place := .deferred, taken := c.taken.wait .deployment }, none)
    | .blocked | .unbound | .ready | .unlanded | .deferred | .sent => (some c, none)
  | .gate awaited v =>
    match c.place with
    | .ready | .unbound => stands c v
    | .blocked => if awaited then (some c, none) else stands c v
    | .unlanded | .deferred | .served | .sent => (some c, none)
  | .stood v =>
    match c.place with
    | .ready | .unbound => stands c v
    | .blocked | .unlanded | .deferred | .served | .sent => (some c, none)
  | .named read v =>
    match c.place with
    | .blocked =>
      match read with
      | .refused => (none, some .settled)
      | .bound => stands { c with renamed := true } v
      | .other => stands c v
    | .unlanded =>
      match read with
      | .refused => (none, some .settled)
      | .bound => (some { c with renamed := true }, none)
      | .other => if v = .unbound then stands c .unbound else (some c, none)
    | .unbound =>
      match read with
      | .bound => stands c v
      | .refused | .other => (some c, none)
    | .ready | .deferred | .served | .sent => (some c, none)
  | .forget v =>
    match c.place with
    | .blocked | .ready => stands c v
    | .unbound | .unlanded | .deferred | .served | .sent => (some c, none)
  | .ended =>
    match c.place with
    | .blocked | .unbound | .unlanded => (none, some .settled)
    | .ready | .deferred | .served | .sent => (some c, none)
  | .serve refused =>
    match c.place with
    | .ready => (some { c with place := .served }, none)
    | .blocked | .unbound | .unlanded | .deferred =>
      if refused then (none, some .settled) else (some c, none)
    | .served | .sent => (some c, none)
  | .landed v =>
    match c.place with
    | .unlanded => stands { c with taken := c.taken.unload } v
    | .blocked | .unbound | .ready | .deferred | .served | .sent => (some c, none)
  | .sent =>
    match c.place with
    | .deferred => (some { c with place := .sent }, none)
    | .blocked | .unbound | .ready | .unlanded | .served | .sent => (some c, none)
  | .recall =>
    match c.place with
    | .deferred => (some { c with place := .unlanded, taken := c.taken.wait .loaded }, none)
    | .blocked | .unbound | .ready | .unlanded | .served | .sent => (some c, none)
  | .withdraw =>
    match c.place with
    | .blocked | .ready => if c.mutation then (some c, none) else (none, some .withdrawn)
    | .unbound | .unlanded | .deferred | .served | .sent => (some c, none)
  | .unblock =>
    match c.place with
    | .blocked | .unbound | .ready | .unlanded => (none, some .settled)
    | .deferred | .served | .sent => (some c, none)
  | .carry => (none, some .carried)
  | .relaid => (some { c with renamed := false }, none)
  | .bound => (some { c with renamed := true }, none)
  | .settled => (none, some .settled)
  | .turned =>
    match c.taken with
    | .told | .owed none => (some c, none)
    | .owed (some .provider) =>
      (some { c with taken := if c.place = .blocked then .told else .owed none }, none)
    | .owed (some .loaded) | .owed (some .deployment) =>
      (some { c with taken := .told }, none)

def step : Option Call → Event → Step
  | some c, e => held c e
  | none, .arrive m v => stands (fresh m .ready none) v
  | none, .load m => (some (fresh m .unlanded (some .loaded)), none)
  | none, .defer m => (some (fresh m .deferred (some .deployment)), none)
  | none, _ => (none, none)

/-! ## Laws -/

/-- Every case of one held call's step: its two fields that pick the arm, then the event. -/
local macro "cases_step" c:ident e:ident : tactic => `(tactic|
  (obtain ⟨mutation, place, renamed, taken⟩ := $c:ident
   cases $e:ident with
   | arrive m v => cases place <;> simp_all [step, held]
   | load m => cases place <;> simp_all [step, held]
   | defer m => cases place <;> simp_all [step, held]
   | gate awaited v => cases awaited <;> cases v <;> cases place <;> simp_all [step, held, stands]
   | stood v => cases v <;> cases place <;> simp_all [step, held, stands]
   | named read v => cases read <;> cases v <;> cases place <;> simp_all [step, held, stands]
   | forget v => cases v <;> cases place <;> simp_all [step, held, stands]
   | landed v => cases v <;> cases place <;> simp_all [step, held, stands]
   | serve refused => cases refused <;> cases place <;> simp_all [step, held]
   | withdraw => cases mutation <;> cases place <;> simp_all [step, held]
   | turned =>
     cases taken with
     | told => simp_all [step, held]
     | owed on =>
       cases on with
       | none => simp_all [step, held]
       | some w => cases w <;> simp_all [step, held]
   | _ => cases place <;> simp_all [step, held]))

theorem leaves_by_exit (c : Call) (e : Event) (h : (step (some c) e).1 = none) :
    (step (some c) e).2 ≠ none := by
  cases_step c e

theorem exit_leaves (c : Call) (e : Event) (h : (step (some c) e).2 ≠ none) :
    (step (some c) e).1 = none := by
  cases_step c e

theorem mutation_stays (c : Call) (e : Event) (h : c.mutation = true) :
    (step (some c) e).2 ≠ some .withdrawn := by
  cases_step c e

theorem refusal_settles (c : Call)
    (h : c.place ≠ .ready ∧ c.place ≠ .served ∧ c.place ≠ .sent) :
    (step (some c) (.serve true)).2 = some .settled := by
  obtain ⟨mutation, place, renamed, taken⟩ := c
  cases place <;> simp_all [step, held]

/-- A mutation told taken at a turn's end waited on a provider and is still blocked, or waited on
rows or the deployment. -/
theorem taken_waits (c d : Call) (h : c.taken ≠ .told) (h' : (step (some c) .turned).1 = some d)
    (t : d.taken = .told) :
    (c.taken = .owed (some .provider) ∧ c.place = .blocked) ∨
      c.taken = .owed (some .loaded) ∨ c.taken = .owed (some .deployment) := by
  obtain ⟨mutation, place, renamed, taken⟩ := c
  cases taken with
  | told => exact absurd rfl h
  | owed on =>
    cases on with
    | none =>
      simp [step, held] at h'
      subst h'
      simp at t
    | some w =>
      cases w with
      | loaded => exact Or.inr (Or.inl rfl)
      | deployment => exact Or.inr (Or.inr rfl)
      | provider =>
        cases place <;> simp [step, held] at h' <;> subst h' <;> simp at t ⊢

end Embedded.CallRecord
