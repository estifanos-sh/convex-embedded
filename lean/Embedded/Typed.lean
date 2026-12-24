/-!
# What was typed into a waiting call, until its run takes it

The model of the sealed argument of one waiting call (`docs/spec/fields/sealed.yaml, Laid`), made
as Ada. Whom the call may run as, and its one end, are `Embedded.Carried`'s, which refuses unrun a
call no read named; this model is of a call that names her: what the outbox saves of what she
typed, what takes it and who reads it.

The outbox saves the argument in one of two forms, in frames encrypted under the store's key:

- `sealed`, where the device holds her keys and the audience it names is filed: only her keys open it.
- `opened`, everywhere else: as she typed it. She may never have been answered here, have signed in
  on a device another person's keys are loaded on, or be creating the audience in this very call, for
  which no key exists yet even where she was answered long ago.

Nothing rewrites a form. The run takes it as it lies, and a call that ends unrun leaves it on its
`rejected` revision, under the same gate: the issuer and subject the call was made as.

A reader is anything that shows a call or its refusal outside its run: a query, the list of refused
writes, devtools, a trace, an error's `data`, a push, a forward, a peer frame. It is handed the text
only where the store stands for Ada as the deployment accepted her.

`Rule` makes the two choices the design turns on; `good` is the design, and `today` lays a null.

Assumed: the store's key and Ada's device key are read by one host through one mechanism
(`docs/spec/storage/cipher.md`, Key), so the opened form tells whoever holds the store's key nothing
the host could not read. A clear leaves a waiting call and its refusal as they lie, so with no answer
ever, the text stays until Ada discards it or the store is reset (`stays`).
-/

namespace Embedded.Typed

inductive Person where
  | ada | bob
deriving DecidableEq, Repr

inductive Form where
  | null | opened | sealed
deriving DecidableEq, Repr

inductive End where
  | waits
  /-- It ran, with what was typed or without it. -/
  | ran (whole : Bool)
  | refused
deriving DecidableEq, Repr

structure Rule where
  /-- What is laid for an argument the device cannot seal. -/
  unsealed : Form
  /-- A token's claims show the text before the deployment accepts them. -/
  claims : Bool
deriving DecidableEq, Repr

def good : Rule := ⟨.opened, false⟩
def today : Rule := ⟨.null, false⟩

structure World where
  form : Form
  /-- The process that was called lives, what it was called with in its memory. -/
  memory : Bool := true
  /-- Whom the app's token names. -/
  claimed : Option Person := some .ada
  /-- Whom the deployment last accepted, where the store stands. -/
  accepted : Option Person
  /-- The keys of the account accepted are loaded. -/
  keys : Bool
  call : End := .waits
  /-- Ada discarded it, or the store was reset. -/
  dropped : Bool := false
  /-- Someone else read it. -/
  leaked : Bool := false
deriving DecidableEq, Repr

inductive Op where
  /-- A kill, and the app opened again: the store stands where it stood. -/
  | kill
  | token (p : Person)
  | accept (p : Person)
  /-- The call's own source is refused, or its answer names someone else. -/
  | refuse
  | load
  | run
  /-- The store is found corrupt and emptied, the outbox carrying the call. -/
  | empty
  | clear
  | read
  | drop
deriving DecidableEq, Repr

/-- What the outbox lays: the audience is `filed` once the deployment answered its row. -/
def lay (r : Rule) (accepted : Option Person) (keys filed : Bool) : World :=
  { form := if accepted = some .ada ∧ keys ∧ filed then .sealed else r.unsealed
    accepted, keys }

/-- What a run finds of what was typed. -/
def World.whole (w : World) : Bool :=
  w.memory || w.form == .opened || (w.form == .sealed && w.keys)

def step (r : Rule) (w : World) : Op → Option World
  | .kill => some { w with memory := false, keys := false }
  | .token p => some { w with claimed := some p }
  | .accept p => some { w with claimed := some p, accepted := some p, keys := false }
  | .refuse => if w.call = .waits then some { w with call := .refused } else none
  | .load => if w.accepted.isSome then some { w with keys := true } else none
  | .run =>
    if w.call = .waits ∧ w.accepted = some .ada ∧ w.dropped = false ∧
        (w.form = .sealed → w.memory = false → w.keys = true) then
      some { w with call := .ran w.whole }
    else none
  | .empty => some { w with keys := false }
  | .clear => some w
  | .read =>
    if (w.accepted = some .ada ∨ (r.claims ∧ w.claimed = some .ada)) ∧ w.form ≠ .null then
      some { w with leaked := w.leaked || w.accepted != some .ada }
    else none
  | .drop =>
    if w.accepted = some .ada then some { w with dropped := true, form := .null } else none

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

inductive Reach (r : Rule) : World → Prop where
  | lay (accepted : Option Person) (keys filed : Bool) : Reach r (lay r accepted keys filed)
  | step {w v : World} (o : Op) : Reach r w → step r w o = some v → Reach r v

def Inv (w : World) : Prop :=
  w.leaked = false ∧ (w.dropped = false → w.form ≠ .null) ∧ w.call ≠ .ran false

theorem step_inv {w v : World} (i : Inv w) (o : Op) (h : step good w o = some v) : Inv v := by
  obtain ⟨form, memory, claimed, accepted, keys, call, dropped, leaked⟩ := w
  cases o with
  | run =>
    cases form <;> cases memory <;> cases keys <;>
      simp only [step, World.whole, Inv] at h i ⊢ <;> split at h <;> grind
  | _ =>
    simp only [step, good, Inv] at h i ⊢ <;> (try split at h) <;> grind

theorem reach_inv {w : World} (h : Reach good w) : Inv w := by
  induction h with
  | lay accepted keys filed => simp only [Inv, lay, good]; split <;> simp
  | step o _ e ih => exact step_inv ih o e

/-- Until Ada drops it, what she typed is saved: through a kill, a store found corrupt, a clear,
another person's stay and the call's refusal. -/
theorem kept {w : World} (h : Reach good w) (d : w.dropped = false) : w.form ≠ .null :=
  (reach_inv h).2.1 d

/-- A call that runs, runs with what she typed. -/
theorem whole {w : World} (h : Reach good w) : w.call ≠ .ran false := (reach_inv h).2.2

/-- No one else reads it. -/
theorem own {w : World} (h : Reach good w) : w.leaked = false := (reach_inv h).1

/-- One step changes a form: her drop. No answer, clear, refusal or other person does, so with none
of hers ever, it stays. -/
theorem stays {w v : World} (r : Rule) (o : Op) (h : step r w o = some v) (n : v.form ≠ w.form) :
    o = .drop ∧ w.accepted = some .ada := by
  cases o <;> simp only [step] at h <;> grind

/-- An opened form waits on no key: once she stands, it runs whole. -/
theorem keyless {w : World} (f : w.form = .opened) (a : w.accepted = some .ada)
    (c : w.call = .waits) (d : w.dropped = false) (r : Rule) :
    step r w .run = some { w with call := .ran true } := by
  simp [step, World.whole, f, a, c, d]

/-! ## Traces -/

/-- Signed in with no network and never answered here, the app killed, then opened online. -/
def newly : List Op := [.kill, .token .ada, .accept .ada, .run]

example : (trace good (lay good none false false) newly).map World.call = some (.ran true) := by
  decide
/-- As the outbox lays it today, the same steps run without it. -/
example : (trace today (lay today none false false) newly).map World.call =
    some (.ran false) := by decide
/-- Left running, today's null costs nothing: the process holds it. -/
example : (trace today (lay today none false false) [.accept .ada, .run]).map World.call =
    some (.ran true) := by decide

/-- Answered long ago, her keys loaded, creating the space the value is for: no key of it exists, so
today a kill loses this too. -/
example : (trace today (lay today (some .ada) true false) [.kill, .load, .run]).map World.call =
    some (.ran false) := by decide
example : (trace good (lay good (some .ada) true false) [.kill, .load, .run]).map World.call =
    some (.ran true) := by decide

/-- Signing in on Bob's device: he reads nothing while he stands, and it runs whole as her. -/
example : (trace good (lay good (some .bob) true true) [.read]).isNone = true := by decide
example : (trace good (lay good (some .bob) true true)
      [.kill, .load, .accept .ada, .run]).map (fun w => (w.call, w.leaked)) =
    some (.ran true, false) := by decide

/-- A token's claims alone name anyone: shown on them, it is read with no one accepted. -/
example : (trace { good with claims := true } (lay good none false false)
      [.kill, .token .ada, .read]).map World.leaked = some true := by decide

/-- Refused, it lies on its revision for her alone, and outlives a clear. -/
example : (trace good (lay good none false false) [.kill, .refuse, .clear, .accept .bob]).map
    (fun w => (w.form, (step good w .read).isNone)) = some (.opened, true) := by decide
example : (trace good (lay good none false false)
      [.kill, .refuse, .clear, .accept .ada, .read]).map
    (fun w => (w.form, w.call, w.leaked)) = some (.opened, .refused, false) := by decide

end Embedded.Typed
