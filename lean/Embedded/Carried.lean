/-!
# A waiting call, handed to the core with whom it was made as

The model of the core's half of `docs/spec/storage/stage.yaml, Stamped`,
`docs/spec/runtime/tabs.yaml, Carried` and `docs/spec/runtime/kernel.yaml, Gated`, for one call that
waits: a frame whose page is gone, or a gated call in the outbox. A carrier hands a frame to the
core with its `As`, whenever it opens, attaches or hears that the store moved. A gated call is one
the core hands itself, in the turn it opens or moves, so its steps are some of a frame's; only one
laid naming a subject is meant, for an open ends one laid naming none. `frame` is the place it waits
in, the stage or the outbox. The core first looks for the call by its mutation
id: a receipt answers it and a laid call is joined. Only a call it does not hold is judged, by its
`As`, by whether the answers record names its subject's person (`known`) and by where the store
stands:

- a subject the record names runs where the store stands for that person, under whichever session,
  and otherwise waits, across her sign-out and anyone else's stay;
- a subject it does not name waits for that session's own answer, the core holding the call, its
  arguments with it, in memory (`held`), and the commit that signs the store out refuses it;
- a signed-out call runs where the store stands signed out, and otherwise waits;
- an unset one runs where the store stands signed out, and otherwise is refused;
- an unnamed one, whose source had named no one, is refused.

A laid call the store moves away from before it is sent is unlaid and waits, so where the store
stands as it is sent decides it. One already sent stays laid until the deployment answers it,
wherever the store goes. The application may discard a waiting call. Every refusal keeps a
`rejected` revision and writes the call's receipt in the same commit.

No record marks a held call. Refused in the sign-out's own commit, it stays refused through a
restart; before one, a core that restarts holds it again from its next hand, which a carrier owes at
every open, and an outbox holds a gated call through it. A frame the core does not hold when the
store signs out, after a restart or a power cut, is judged as one first handed after it: it waits,
for its session may have its first answer on its way, and the next sign-out ends it.

`Rule` makes four of these choices: what finds a refused call again, whether a move unlays, whether
it takes back a sent call too, and whether a call the record names outlives its person's sign-out.
`good` is the design.

Assumed: a carrier's frames reach the core in the order they were posted and behind the dead page's
(tabs.yaml, Superseded), so an answer to a hand comes once no earlier post of the call is left. The
record keeps a pair while a waiting call names its subject, through a clear too, so `known` never
goes back. A call's text is not modelled here: a named call's is kept until its run takes it
(`Embedded.Typed`), and an unnamed call, its maker unknown, is refused unrun, so nothing needs that
call's text saved (`unrun`). Another live provider naming the account is not
modelled, nor is a power cut.
-/

namespace Embedded.Carried

inductive Account where
  | out | ada | bob
deriving DecidableEq, Repr

/-- The session an answer admits. The call was made under Ada's first; `ada2` is her next sign-in.
-/
inductive Session where
  | ada1 | ada2 | bob
deriving DecidableEq, Repr

def Session.person : Session → Account
  | .ada1 | .ada2 => .ada
  | .bob => .bob

/-- Whom the call says it was made as: `ada` is the subject of her first session. It has no step:
nothing rewrites a dead page's. -/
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
  /-- A move unlays a call its new account may not run. -/
  unlays : Bool
  /-- A move treats a sent call as one not sent. -/
  recalls : Bool
  /-- A call the record names waits through its person's sign-out. -/
  outlives : Bool
deriving DecidableEq, Repr

def good : Rule := ⟨.receipt, true, false, true⟩

structure World where
  made : As
  /-- The record names Ada as the person of her first session. -/
  known : Bool
  frame : Bool := true
  /-- The core is owed a hand: a carrier opened, or the store moved. -/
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
  /-- The core holds it in memory, its subject unnamed. -/
  held : Bool := false
deriving DecidableEq, Repr

inductive Op where
  | hand
  | judge
  | send
  /-- The deployment runs it and answers. -/
  | run
  /-- The application discards a waiting call. -/
  | discard
  /-- The carrier hears the answer, removes the frame and the receipt goes. -/
  | hear
  /-- The carrier dies and another page takes the client's lock. -/
  | die
  /-- The core dies, what it had not stored with it, and the next opens on the same store. -/
  | restart
  | dismiss
  | admit (s : Session)
  | signout
deriving DecidableEq, Repr

/-- The account `a` may run it: hers only once the record names its subject. -/
def World.serves (w : World) (a : Account) : Bool :=
  w.made.owner == some a && (w.made != .ada || w.known)

def refuse (r : Rule) (w : World) : World :=
  { w with
    laid := false, revision := true, refusals := w.refusals + 1, answer := true,
    receipt := w.receipt || decide (r.finds = .receipt), held := false }

def holds (r : Rule) (w : World) : Bool :=
  w.receipt || w.laid || (decide (r.finds = .revision) && w.revision)

/-- A sign-out may end it: the record does not name its person. -/
def ends (r : Rule) (w : World) : Bool := w.made == .ada && !(w.known && r.outlives)

def judged (r : Rule) (w : World) : World :=
  if holds r w then { w with answer := w.answer || w.receipt || w.revision }
  else if w.serves w.stands then { w with laid := true }
  else match w.made with
    | .ada => { w with held := ends r w }
    | .signedOut => w
    | .unset | .unnamed => refuse r w

/-- The store comes to stand elsewhere. -/
def moved (r : Rule) (a : Account) (w : World) : World :=
  { w with
    stands := a, owes := true,
    held := w.held && ends r w,
    laid := w.laid && (w.sent && !r.recalls || !r.unlays || w.serves a) }

def step (r : Rule) (w : World) : Op → Option World
  | .hand => if w.frame ∧ w.owes then some { w with posted := true, owes := false } else none
  | .judge => if w.posted then some (judged r { w with posted := false }) else none
  | .send =>
    if w.laid ∧ w.sent = false then
      some { w with sent := true, foreign := w.foreign || !w.serves w.stands }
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
  | .restart =>
    some { w with answer := false, owes := true, posted := false, held := false }
  | .dismiss => if w.revision then some { w with revision := false } else none
  | .admit s => some (moved r s.person { w with known := w.known || s == .ada1 })
  | .signout =>
    if w.stands = .out then none else some (moved r .out (if w.held then refuse r w else w))

def start (m : As) (a : Account) (known : Bool) : World := { made := m, stands := a, known }

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

inductive Reach (r : Rule) : World → Prop where
  | start (m : As) (a : Account) (known : Bool) : Reach r (start m a known)
  | step {w v : World} (o : Op) : Reach r w → step r w o = some v → Reach r v

/-! ## The design -/

def Inv (w : World) : Prop :=
  w.foreign = false ∧ w.runs + w.refusals ≤ 1 ∧
  (w.laid = true → (w.sent = true ∨ w.serves w.stands = true) ∧ w.runs + w.refusals = 0 ∧
    w.receipt = false) ∧
  (w.sent = true → w.laid = true) ∧
  (w.runs + w.refusals = 0 → w.frame = true ∧ w.answer = false ∧ w.receipt = false) ∧
  (w.runs + w.refusals = 1 → w.frame = true → w.receipt = true) ∧
  (w.frame = false → w.posted = false ∧ w.runs + w.refusals = 1) ∧
  (w.revision = true → w.refusals = 1) ∧
  (w.held = true → w.made = .ada ∧ w.known = false ∧ w.runs + w.refusals = 0 ∧
    w.laid = false) ∧
  -- A call the core neither holds nor has been asked about waits only where it may not run.
  (w.runs + w.refusals = 0 → w.laid = false → w.posted = false → w.owes = false →
    w.serves w.stands = false ∧ w.made ≠ .unset ∧ w.made ≠ .unnamed)

theorem step_inv {w v : World} (i : Inv w) (o : Op) (h : step good w o = some v) : Inv v := by
  have inv : ∀ u : World, some u = some v → Inv u → Inv v := by
    intro u e j
    injection e with e
    exact e ▸ j
  obtain ⟨made, known, frame, owes, posted, laid, sent, receipt, answer, revision, runs, refusals,
    foreign, stands, held⟩ := w
  cases o with
  | judge | send | admit s | signout =>
    (try cases s) <;> simp only [step] at h <;> (try split at h) <;> (try contradiction) <;>
      refine inv _ h ?_ <;> clear h inv <;> cases made <;> cases stands <;> cases known <;>
      simp [judged, holds, refuse, moved, ends, good, Inv, World.serves, As.owner, Session.person]
        at i ⊢ <;> grind
  | hand | run | discard | hear | die | restart | dismiss =>
    simp only [step] at h <;> (try split at h) <;> (try contradiction) <;>
      refine inv _ h ?_ <;> clear h inv <;>
      simp only [holds, refuse, good, Inv, World.serves] at * <;> grind

theorem reach_inv {w : World} (h : Reach good w) : Inv w := by
  induction h with
  | start m a k => cases m <;> simp [Inv, start]
  | step o _ e ih => exact step_inv ih o e

/-- It is sent only as the account it was made as, hers only once the record names her: an unset or
signed-out call as no one, an unnamed one never. -/
theorem own {w : World} (h : Reach good w) : w.foreign = false := (reach_inv h).1

/-- It has one end: it runs once or is refused once, never both. -/
theorem once {w : World} (h : Reach good w) : w.runs + w.refusals ≤ 1 := (reach_inv h).2.1

/-- Until its end it stays. -/
theorem kept {w : World} (h : Reach good w) (n : w.runs + w.refusals = 0) : w.frame = true :=
  ((reach_inv h).2.2.2.2.1 n).1

/-- It waits, no one asked about it, only while the store stands where it may not run. An unset or
unnamed call never waits. -/
theorem waits {w : World} (h : Reach good w) (n : w.runs + w.refusals = 0) (l : w.laid = false)
    (p : w.posted = false) (o : w.owes = false) :
    w.serves w.stands = false ∧ w.made ≠ .unset ∧ w.made ≠ .unnamed :=
  (reach_inv h).2.2.2.2.2.2.2.2.2 n l p o

/-- An unnamed call is never laid and never runs, so nothing needs its text kept for a run. Of a call
a read named, this says nothing: `Embedded.Typed` keeps its text. -/
theorem unrun {w : World} (h : Reach good w) (m : w.made = .unnamed) :
    w.laid = false ∧ w.sent = false ∧ w.runs = 0 := by
  induction h with
  | start => exact ⟨rfl, rfl, rfl⟩
  | step o _ e ih =>
    cases o <;> simp only [step, judged, refuse, moved, World.serves, good] at e <;>
      grind [As.owner]

/-- A sent call stays laid until its answer, so every later hand of it joins it. -/
theorem joined {w : World} (h : Reach good w) (s : w.sent = true) : w.laid = true :=
  (reach_inv h).2.2.2.1 s

/-- Once the record names its person only a discard refuses it, whoever signs out or in. -/
theorem outlives {w v : World} (r : Reach good w) (o : Op) (m : w.made = .ada)
    (k : w.known = true) (h : step good w o = some v) (d : o ≠ .discard) :
    v.refusals = w.refusals := by
  have u : w.held = false := by have := (reach_inv r).2.2.2.2.2.2.2.2.1; grind
  cases o <;> simp only [step, judged, refuse, moved, good] at h <;> grind

/-- A held call ends in the commit that signs the store out, with its receipt. -/
theorem signs {w v : World} (h : step good w .signout = some v) (l : w.held = true) :
    v.refusals = w.refusals + 1 ∧ v.revision = true ∧ v.receipt = true := by
  simp only [step, refuse, moved, good] at h
  grind

/-- A restart ends nothing, undoes no end, and changes no hand's verdict: none reads what the core
held in memory. -/
theorem restarts {w v : World} (h : step good w .restart = some v) :
    v.refusals = w.refusals ∧ v.receipt = w.receipt ∧ v.revision = w.revision ∧
      (judged good v).refusals = (judged good w).refusals ∧
      (judged good v).laid = (judged good w).laid ∧
      (judged good v).runs = (judged good w).runs := by
  simp [step] at h
  subst h
  simp only [judged, holds, refuse, World.serves, ends]
  grind

/-- What the record names it names for as long as the call waits. -/
theorem named {r : Rule} {w v : World} (o : Op) (k : w.known = true) (h : step r w o = some v) :
    v.known = true := by
  cases o <;> simp only [step, judged, refuse, moved] at h <;> grind

/-- Nothing rewrites whom it was made as. -/
theorem fixed {r : Rule} {w v : World} (o : Op) (h : step r w o = some v) : v.made = w.made := by
  cases o <;> simp only [step, judged, refuse, moved] at h <;> grind

/-! ## Traces -/

/-- Laid as Ada's, it waits through her sign-out and Bob's stay, his sign-out too, and runs once as
hers when she signs in under another session. -/
example : (trace good (start .ada .ada true)
      [.hand, .judge, .signout, .hand, .judge, .admit .bob, .hand, .judge, .signout, .hand, .judge,
        .admit .ada2, .hand, .judge, .send, .run, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals, w.foreign)) = some (false, 1, 0, false) := by decide

/-- Refused at a sign-out though the record names her, her return runs nothing. -/
example : (trace { good with outlives := false } (start .ada .bob true)
      [.hand, .judge, .signout, .hand, .judge, .hear, .admit .ada2]).map
    (fun w => (w.runs, w.refusals)) = some (0, 1) := by decide

/-- The core restarts under Bob between: it still runs once, as hers. -/
example : (trace good (start .ada .ada true)
      [.hand, .judge, .signout, .admit .bob, .restart, .hand, .judge, .admit .ada2, .hand, .judge,
        .send, .run]).map
    (fun w => (w.runs, w.refusals, w.foreign)) = some (1, 0, false) := by decide

/-- Her session never answered here, it is not run under her next one, and Bob's sign-out ends it.
-/
example : (trace good (start .ada .out false)
      [.hand, .judge, .admit .ada2, .hand, .judge, .admit .bob, .hand, .judge, .signout, .hand,
        .judge, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide

/-- Handed at an open, the store signed out and her session about to be answered, it waits and runs:
standing signed out ends nothing, a sign-out does. -/
example : (trace good (start .ada .out false)
      [.hand, .judge, .admit .ada1, .hand, .judge, .send, .run]).map
    (fun w => (w.runs, w.refusals)) = some (1, 0) := by decide

/-- The core restarts between Bob's sign-out and the next hand, or before the sign-out once the call
was handed again: refused all the same, and never run. -/
example : (trace good (start .ada .bob false)
      [.hand, .judge, .signout, .restart, .admit .ada1, .hand, .judge, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide
example : (trace good (start .ada .bob false)
      [.hand, .judge, .restart, .hand, .judge, .signout, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide

/-- A sign-out no core held it through leaves it, a restart before the hand or none: it waits, and
still runs only as hers. -/
example : (trace good (start .ada .bob false)
      [.hand, .judge, .restart, .signout, .hand, .judge]).map World.refusals = some 0 := by decide
example : (trace good (start .ada .bob false) [.signout, .hand, .judge]).map
    World.refusals = some 0 := by decide

/-- Left at the hand after that sign-out, it is held again, and the next sign-out refuses it. -/
example : (trace good (start .ada .bob false)
      [.hand, .judge, .restart, .signout, .hand, .judge, .admit .bob, .signout, .hand, .judge,
        .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide

/-- An app with no sign-in: its unset call runs. -/
example : (trace good (start .unset .out false) [.hand, .judge, .send, .run, .hear]).map
    (fun w => (w.runs, w.refusals)) = some (1, 0) := by decide

/-- The same call is refused where Ada stands, and where she comes to stand before it is sent. -/
example : (trace good (start .unset .ada true) [.hand, .judge]).map World.refusals = some 1 := by
  decide
example : (trace good (start .unset .out true)
      [.hand, .judge, .admit .ada1, .hand, .judge]).map
    (fun w => (w.runs, w.refusals)) = some (0, 1) := by decide

/-- Made while Ada stood, carried once she signed out: it runs as no one. -/
example : (trace good (start .unset .ada true) [.signout, .hand, .judge, .send, .run]).map
    (fun w => (w.runs, w.foreign)) = some (1, false) := by decide

/-- Judged once and never unlaid, a signed-out call is sent as the Ada who signed in meanwhile. -/
example : (trace { good with unlays := false } (start .signedOut .out true)
      [.hand, .judge, .admit .ada1, .send]).map World.foreign = some true := by decide

/-- A refusal nothing finds again: its carrier dies before it hears, her own session is answered at
last, and the refused call runs. -/
example : (trace { good with finds := .nothing } (start .ada .bob false)
      [.hand, .judge, .signout, .hand, .judge, .die, .admit .ada1, .hand, .judge, .send, .run]).map
    (fun w => (w.runs, w.refusals)) = some (1, 1) := by decide

/-- Found by its revision alone, it runs once the application dismisses that revision. -/
example : (trace { good with finds := .revision } (start .ada .bob false)
      [.hand, .judge, .signout, .hand, .judge, .die, .dismiss, .admit .ada1, .hand, .judge, .send,
        .run]).map
    (fun w => (w.runs, w.refusals)) = some (1, 1) := by decide

/-- The same steps with its receipt: refused once, and never run. -/
example : (trace good (start .ada .bob false)
      [.hand, .judge, .signout, .hand, .judge, .die, .dismiss, .admit .ada1, .hand, .judge,
        .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide

/-- She signs out with her call sent: the deployment's answer is its one end. -/
example : (trace good (start .ada .ada true)
      [.hand, .judge, .send, .signout, .hand, .judge, .run, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 1, 0) := by decide

/-- Taken back at her sign-out though it was sent, it can be discarded, and runs as well. -/
example : (trace { good with recalls := true } (start .ada .ada true)
      [.hand, .judge, .send, .signout, .discard, .run]).map
    (fun w => (w.runs, w.refusals)) = some (1, 1) := by decide

/-- Waiting under Bob, it is discarded: refused once, and never run when she is back. -/
example : (trace good (start .ada .bob true)
      [.hand, .judge, .discard, .admit .ada2, .hand, .judge, .hear]).map
    (fun w => (w.frame, w.runs, w.refusals)) = some (false, 0, 1) := by decide

end Embedded.Carried
