/-!
# A dead page's staged call, handed to the core with whom it was made as

The model of the core's half of `docs/spec/storage/stage.yaml, Stamped` and
`docs/spec/runtime/tabs.yaml, Carried`, for one frame whose page is gone. A carrier hands the
frame to the core with its `As`, whenever it opens, attaches or hears that the store moved. The
core first looks for the call by its mutation id: a receipt answers it and a laid call is joined.
Only a call it does not hold is judged, by its `As` and by where the store stands:

- a subject runs where the store stands for it, is refused where that person was the newest to
  sign out, and otherwise stays staged (`Left`);
- a signed-out call runs where the store stands signed out, and otherwise stays staged;
- an unset one runs where the store stands signed out, and otherwise is refused;
- an unnamed one, whose source had named no one, is refused.

A laid call the store moves away from before it is sent is unlaid and stays staged, so where the
store stands as it is sent decides it. One already sent stays laid until the deployment answers it,
wherever the store goes. A frame left staged ends when its own account is back, or when the
application discards it. Every refusal keeps a `rejected` revision and writes the call's receipt in
the same commit.

`Rule` makes three of these choices: what finds a refused call again, whether a move unlays, and
whether a move or a sign-out ends a sent call too. `good` is the design.

Assumed: a carrier's frames reach the core in the order they were posted and behind the dead page's
(tabs.yaml, Superseded), so an answer to a hand comes once no earlier post of the call is left. No
power cut is modelled. One subject stands for each person, so a second session of hers is not
modelled.
-/

namespace Embedded.Carried

inductive Account where
  | out | ada | bob
deriving DecidableEq, Repr

/-- Whom the frame says its call was made as. It has no step: nothing rewrites a dead page's. -/
inductive As where
  | ada | signedOut | unset | unnamed
deriving DecidableEq, Repr

/-- The one account the call may run as. -/
def As.owner : As → Option Account
  | .ada => some .ada
  | .signedOut | .unset => some .out
  | .unnamed => none

/-- What finds a call that was refused, its answer lost with its carrier. -/
inductive Finds where
  | nothing | revision | receipt
deriving DecidableEq, Repr

structure Rule where
  finds : Finds
  /-- A move unlays a call its new account may not run, and its run is the store's owner's. -/
  unlays : Bool
  /-- A move or a sign-out treats a sent call as one not sent. -/
  recalls : Bool
deriving DecidableEq, Repr

def good : Rule := ⟨.receipt, true, false⟩

structure World where
  made : As
  frame : Bool := true
  /-- The carrier owes the core a hand: it opened, or the store moved. -/
  owes : Bool := true
  posted : Bool := false
  laid : Bool := false
  /-- The deployment has it, and has not answered. -/
  sent : Bool := false
  receipt : Bool := false
  /-- An answer is on its way to the carrier. -/
  answer : Bool := false
  /-- The `rejected` revision, until the application dismisses it. -/
  revision : Bool := false
  runs : Nat := 0
  refusals : Nat := 0
  foreign : Bool := false
  stands : Account
  /-- Ada is the newest person to sign out, and has not come back. -/
  off : Bool := false
deriving DecidableEq, Repr

inductive Op where
  | hand
  | judge
  | send
  /-- The deployment runs it and answers. -/
  | run
  /-- The application discards a call left staged. -/
  | discard
  /-- The carrier hears the answer, removes the frame and the receipt goes. -/
  | hear
  /-- The carrier dies and another page takes the client's lock. -/
  | die
  /-- The core dies, what it had not laid with it, and the next opens on the same store. -/
  | restart
  | dismiss
  | admit (a : Account)
  | signout
deriving DecidableEq, Repr

def refuse (r : Rule) (w : World) : World :=
  { w with
    laid := false, revision := true, refusals := w.refusals + 1, answer := true,
    receipt := w.receipt || decide (r.finds = .receipt) }

def holds (r : Rule) (w : World) : Bool :=
  w.receipt || w.laid || (decide (r.finds = .revision) && w.revision)

def judged (r : Rule) (w : World) : World :=
  if holds r w then { w with answer := w.answer || w.receipt || w.revision }
  else if w.made.owner = some w.stands then { w with laid := true }
  else match w.made with
    | .ada => if w.off then refuse r w else w
    | .signedOut => w
    | .unset | .unnamed => refuse r w

/-- The store comes to stand elsewhere. -/
def moved (r : Rule) (a : Account) (w : World) : World :=
  { w with
    stands := a, owes := true,
    laid := w.laid && (w.sent && !r.recalls || !r.unlays || w.made.owner == some a) }

def step (r : Rule) (w : World) : Op → Option World
  | .hand => if w.frame ∧ w.owes then some { w with posted := true, owes := false } else none
  | .judge => if w.posted then some (judged r { w with posted := false }) else none
  | .send =>
    if w.laid ∧ w.sent = false then
      some { w with sent := true, foreign := w.foreign || w.made.owner != some w.stands }
    else none
  | .run =>
    if w.sent then
      some { w with
        laid := false, sent := false, receipt := true, answer := true, runs := w.runs + 1 }
    else none
  | .discard => if w.frame ∧ holds r w = false then some (refuse r w) else none
  | .hear =>
    if w.frame ∧ w.answer ∧ w.posted = false then
      some { w with frame := false, answer := false, receipt := false }
    else none
  | .die => some { w with answer := false, owes := true }
  | .restart => some { w with answer := false, owes := true, posted := false, off := false }
  | .dismiss => if w.revision then some { w with revision := false } else none
  | .admit a =>
    if a = .out ∨ a = w.stands then none
    else some { moved r a w with off := w.off && a != .ada }
  | .signout =>
    if w.stands = .out then none
    else
      let w := if w.laid && (!w.sent || r.recalls) && w.stands == .ada then refuse r w else w
      some { moved r .out w with off := w.stands == .ada }

def start (m : As) (a : Account) : World := { made := m, stands := a }

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

inductive Reach (r : Rule) : World → Prop where
  | start (m : As) (a : Account) : Reach r (start m a)
  | step {w v : World} (o : Op) : Reach r w → step r w o = some v → Reach r v

/-! ## The design -/

def Inv (w : World) : Prop :=
  w.foreign = false ∧ w.runs + w.refusals ≤ 1 ∧
  (w.laid = true → (w.sent = true ∨ w.made.owner = some w.stands) ∧ w.runs + w.refusals = 0 ∧
    w.receipt = false) ∧
  (w.sent = true → w.laid = true) ∧
  (w.runs + w.refusals = 0 → w.frame = true ∧ w.answer = false ∧ w.receipt = false) ∧
  (w.runs + w.refusals = 1 → w.frame = true → w.receipt = true) ∧
  (w.frame = false → w.posted = false ∧ w.runs + w.refusals = 1) ∧
  (w.off = true → w.stands ≠ .ada) ∧ (w.revision = true → w.refusals = 1) ∧
  -- A frame the core neither holds nor has been asked about waits only where it may not run.
  (w.runs + w.refusals = 0 → w.laid = false → w.posted = false → w.owes = false →
    w.made.owner ≠ some w.stands ∧ w.made ≠ .unset ∧ w.made ≠ .unnamed ∧
      (w.made = .ada → w.off = false))

theorem step_inv {w v : World} (i : Inv w) (o : Op) (h : step good w o = some v) : Inv v := by
  have inv : ∀ u : World, some u = some v → Inv u → Inv v := by
    intro u e j
    injection e with e
    exact e ▸ j
  obtain ⟨made, frame, owes, posted, laid, sent, receipt, answer, revision, runs, refusals, foreign,
    stands, off⟩ := w
  cases o <;> simp only [step] at h <;> (try split at h) <;> (try contradiction) <;>
    refine inv _ h ?_ <;> cases made <;> cases stands <;>
    simp [judged, holds, refuse, moved, good, Inv, As.owner] at i ⊢ <;> grind [holds, good]

theorem reach_inv {w : World} (h : Reach good w) : Inv w := by
  induction h with
  | start m a => cases m <;> simp [Inv, start]
  | step o _ e ih => exact step_inv ih o e

/-- It runs only as the account its frame names: an unset or signed-out call as no one, an unnamed
one never. -/
theorem own {w : World} (h : Reach good w) : w.foreign = false := (reach_inv h).1

/-- It has one end: it runs once or is refused once, never both. -/
theorem once {w : World} (h : Reach good w) : w.runs + w.refusals ≤ 1 := (reach_inv h).2.1

/-- Until its end its frame stays. -/
theorem kept {w : World} (h : Reach good w) (n : w.runs + w.refusals = 0) : w.frame = true :=
  ((reach_inv h).2.2.2.2.1 n).1

/-- It waits, no one asked about it, only while the store stands for another: an unset or unnamed
call never waits, nor one the store stands for. -/
theorem waits {w : World} (h : Reach good w) (n : w.runs + w.refusals = 0) (l : w.laid = false)
    (p : w.posted = false) (o : w.owes = false) :
    w.made.owner ≠ some w.stands ∧ w.made ≠ .unset ∧ w.made ≠ .unnamed :=
  let ⟨a, b, c, _⟩ := (reach_inv h).2.2.2.2.2.2.2.2.2 n l p o
  ⟨a, b, c⟩

/-- A sent call stays laid until its answer, so every later hand of its frame joins it. -/
theorem joined {w : World} (h : Reach good w) (s : w.sent = true) : w.laid = true :=
  (reach_inv h).2.2.2.1 s

/-- Nothing rewrites whom it was made as. -/
theorem fixed {r : Rule} {w v : World} (o : Op) (h : step r w o = some v) : v.made = w.made := by
  cases o <;> simp only [step, judged, refuse, moved] at h <;> grind

/-! ## Traces -/

/-- Ada's call waits through Bob's stay and runs once as hers. -/
example : (trace good (start .ada .bob)
      [.hand, .judge, .admit .ada, .hand, .judge, .send, .run, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 1, 0) := by decide

/-- She signs out before it is handed: it is refused, though Bob came between. -/
example : (trace good (start .ada .ada)
      [.signout, .admit .bob, .hand, .judge, .hear, .admit .ada]).map
    (fun w => (w.frame, w.runs, w.refusals, w.revision)) = some (false, 0, 1, true) := by decide

/-- Every carrier dead until she is back, the sign-out missed: it runs once, as hers. -/
example : (trace good (start .ada .ada)
      [.signout, .restart, .admit .ada, .hand, .judge, .send, .run]).map
    (fun w => (w.runs, w.refusals, w.foreign)) = some (1, 0, false) := by decide

/-- An app with no sign-in: its unset call runs. -/
example : (trace good (start .unset .out) [.hand, .judge, .send, .run, .hear]).map
    (fun w => (w.runs, w.refusals)) = some (1, 0) := by decide

/-- The same call is refused where Ada stands, and where she comes to stand before it runs. -/
example : (trace good (start .unset .ada) [.hand, .judge]).map World.refusals = some 1 := by decide
example : (trace good (start .unset .out) [.hand, .judge, .admit .ada, .hand, .judge]).map
    (fun w => (w.runs, w.refusals)) = some (0, 1) := by decide

/-- Made while Ada stood, carried once she signed out: it runs as no one. -/
example : (trace good (start .unset .ada) [.signout, .hand, .judge, .send, .run]).map
    (fun w => (w.runs, w.foreign)) = some (1, false) := by decide

/-- Judged once and never unlaid, a signed-out call runs as the Ada who signed in meanwhile. -/
example : (trace { good with unlays := false } (start .unset .out)
      [.hand, .judge, .admit .ada, .send, .run]).map World.foreign = some true := by decide

/-- A refusal nothing finds again: her carrier dies before it hears, and the refused call runs. -/
example : (trace { good with finds := .nothing } (start .ada .ada)
      [.hand, .judge, .signout, .die, .admit .ada, .hand, .judge, .send, .run]).map
    (fun w => (w.runs, w.refusals)) = some (1, 1) := by decide

/-- Found by its revision alone, it runs once the application dismisses that revision. -/
example : (trace { good with finds := .revision } (start .ada .ada)
      [.hand, .judge, .signout, .die, .dismiss, .admit .ada, .hand, .judge, .send, .run]).map
    (fun w => (w.runs, w.refusals)) = some (1, 1) := by decide

/-- The same steps with its receipt: refused once, and never run. -/
example : (trace good (start .ada .ada)
      [.hand, .judge, .signout, .die, .dismiss, .admit .ada, .hand, .judge, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide

/-- She signs out with her call sent: the deployment's answer is its one end. -/
example : (trace good (start .ada .ada)
      [.hand, .judge, .send, .signout, .hand, .judge, .run, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 1, 0) := by decide

/-- Refused at her sign-out though it was sent, it runs as well. -/
example : (trace { good with recalls := true } (start .ada .ada)
      [.hand, .judge, .send, .signout, .run]).map
    (fun w => (w.runs, w.refusals)) = some (1, 1) := by decide

/-- Left staged under Bob, it is discarded: refused once, and never run when she is back. -/
example : (trace good (start .ada .bob)
      [.hand, .judge, .discard, .admit .ada, .hand, .judge, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide

end Embedded.Carried
