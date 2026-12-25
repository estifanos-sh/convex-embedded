/-!
# A run and a row only dormant pages list

A dormant page keeps its rows with nothing watching them (`docs/spec/sync/pages.yaml`, Held,
CatchUp), so a row the deployment deleted stays in the store. A query does not trust such a row
online (`docs/spec/queries/watches.yaml`, Upgraded). This model is one row, the dormant pages that
list it, one mutation whose run reads it, and one push queued before it whose answer a page answer
waits behind.

Two rules:

- `today`: the run reads the store as it stands, and an online run acts on the deleted row
  (`today_acts`).
- `waits`: an online run that finds the row on no counted page commits nothing and wakes one dormant
  page that lists it, then the next, until a counted page returns the row or no page lists it, and
  runs again, or runs offline once the core is out of reach (`docs/spec/runtime/dispatch.yaml`,
  Reach). An answer and a refusal both take the page off the dormant list (`shrinks`): a refused
  page holds no row, a page whose query the app no longer has or whose arguments no longer validate
  included. Under a state reset a page refused `EMBEDDED_PROTOCOL_MISMATCH` keeps its rows until the
  reset ends. An account that leaves answers the call `left` and keeps it laid, never run on the
  store (`docs/spec/mutations/online.yaml`, Offline). No online run acts on a row deleted before the
  device asked (`waits_current`), and every held call that is not ready has an event that brings it
  nearer (`progress`).

That the earlier push never waits on the held run is the model's assumption, which the driver must
keep: `pushed` asks nothing of the call. Replication ending is the link lost. The queue of later mutations behind the held one, and a row created since a page went dormant,
are not modelled.

Forwarding the call instead is not a rule here: the deployment refuses a forwarded call that
inserts a membership row (`docs/spec/sync/keys.yaml`, Forwarded).
-/

namespace Embedded.DormantRows

inductive Rule
  | today
  | waits
deriving DecidableEq, Repr

inductive Call
  | idle
  | held
  /-- What the run read, and whether it ran with the link up. -/
  | ran (read online : Bool)
deriving DecidableEq, Repr

structure World where
  deployed : Bool := true
  /-- The dormant pages that list the row. -/
  listers : Nat := 1
  /-- A counted page returns the row. -/
  counted : Bool := false
  /-- One dormant page is woken and unanswered. -/
  asked : Bool := false
  online : Bool := true
  /-- A push queued before the call is unanswered. -/
  behind : Bool := false
  call : Call := .idle
  /-- The row was already deleted when the run first met it on dormant pages alone. -/
  lapsed : Bool := false
  /-- The deployment's state is being reset. -/
  resetting : Bool := false
deriving DecidableEq, Repr

def World.stored (w : World) : Bool := w.counted || decide (0 < w.listers)

/-- Whether the run may read the row as it stands. -/
def World.ready (w : World) : Bool := w.counted || decide (w.listers = 0)

inductive Op
  | delete
  | run
  | pushed
  | answer
  | refuse
  | reset
  | settled
  | leave
  | close
  | opened
deriving DecidableEq, Repr

def step (r : Rule) (w : World) : Op → Option World
  | .delete => some { w with deployed := false }
  | .run => match w.call with
    | .idle =>
      let lapsed := !w.deployed && !w.ready
      if r = .waits ∧ w.online = true ∧ w.ready = false then
        some { w with call := .held, asked := true, lapsed }
      else some { w with call := .ran w.stored w.online, lapsed }
    | .held =>
      if w.ready = true ∨ w.online = false then
        some { w with call := .ran w.stored w.online }
      else none
    | .ran _ _ => none
  | .pushed =>
    if w.online = true ∧ w.behind = true then some { w with behind := false } else none
  | .answer =>
    if w.online = true ∧ w.behind = false ∧ w.resetting = false ∧ w.asked = true then
      some { w with
        listers := w.listers - 1
        counted := w.counted || w.deployed
        asked := !(w.counted || w.deployed) && decide (0 < w.listers - 1) }
    else none
  | .refuse =>
    if w.online = true ∧ w.behind = false ∧ w.resetting = false ∧ w.asked = true then
      some { w with
        listers := w.listers - 1
        asked := !w.counted && decide (0 < w.listers - 1) }
    else none
  | .reset => if w.resetting = true then none else some { w with resetting := true }
  | .settled => if w.resetting = true then some { w with resetting := false } else none
  | .leave => if w.call = .held then some { w with call := .idle, asked := false } else none
  | .close =>
    if w.online = true then
      some { w with
        online := false
        asked := false
        counted := false
        listers := if w.counted then w.listers + 1 else w.listers }
    else none
  | .opened =>
    if w.online = true then none
    else some { w with
      online := true
      asked := decide (w.call = .held) && !w.ready }

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

/-- The member joins again on a row the deployment already deleted. -/
example : ((trace .today {} [.delete, .run]).map fun w => (w.call, w.lapsed)) =
    some (.ran true true, true) := by decide

/-- The same history under the rule, the woken page refused as `NOT_FOUND`. -/
example : ((trace .waits {} [.delete, .run, .refuse, .run]).map fun w => (w.call, w.lapsed)) =
    some (.ran false true, true) := by decide

/-- The account leaves while the call is held: it stays laid and runs in the next session. -/
example : ((trace .waits {} [.delete, .run, .leave]).map (·.call)) = some .idle := by decide

/-- Two dormant pages list a row that still exists: one answer counts it. -/
example : ((trace .waits { listers := 2 } [.run, .answer, .run]).map
    fun w => (w.call, w.listers)) = some (.ran true true, 1) := by decide

theorem today_acts : ∃ w, trace .today {} [.delete, .run] = some w ∧
    w.lapsed = true ∧ w.call = .ran true true :=
  ⟨_, rfl, by decide, by decide⟩

inductive Reach (r : Rule) : World → Prop where
  | start (listers : Nat) (behind : Bool) : Reach r { listers, behind }
  | step {w v : World} (o : Op) : Reach r w → step r w o = some v → Reach r v

/-- What every step of `waits` keeps. -/
def Kept (w : World) : Prop :=
  (w.call = .held → w.online = true → w.asked = (!w.counted && decide (0 < w.listers))) ∧
  (w.lapsed = true → w.deployed = false ∧ w.counted = false ∧ w.call ≠ .ran true true)

theorem kept_step {w v : World} (o : Op) (k : Kept w) (h : step .waits w o = some v) :
    Kept v := by
  rcases w with ⟨d, n, c, a, u, b, q, l, z⟩
  cases o <;> cases q <;> simp only [step] at h <;> (try split at h) <;> cases h <;>
    cases c <;> cases u <;> cases l <;> cases z <;> simp_all [Kept, World.ready, World.stored] <;>
    cases n <;> simp_all

theorem kept_reach {w : World} (h : Reach .waits w) : Kept w := by
  induction h with
  | start n b => simp [Kept]
  | step o _ s ih => exact kept_step o ih s

/-- No online run acts on a row deleted before the device asked. -/
theorem waits_current {w : World} (h : Reach .waits w) (lapsed : w.lapsed = true) :
    w.call ≠ .ran true true :=
  ((kept_reach h).2 lapsed).2.2

/-- An answer and a refusal each take one page off the dormant list. -/
theorem shrinks {w v : World} (o : Op) (page : o = .answer ∨ o = .refuse)
    (some : 0 < w.listers) (h : step .waits w o = .some v) : v.listers < w.listers := by
  rcases page with rfl | rfl <;> simp only [step] at h <;> split at h <;> simp at h <;>
    subst h <;> simp <;> omega

/-- What a held call still waits for. -/
def World.left (w : World) : Nat :=
  2 * w.listers + (if w.behind then 1 else 0) + (if w.resetting then 1 else 0)

/-- A held call that is not ready, with the core in reach, always has an event of the deployment's
that brings it nearer. -/
theorem progress {w : World} (h : Reach .waits w) (held : w.call = .held) (up : w.online = true)
    (unready : w.ready = false) :
    ∃ o v, (o = .pushed ∨ o = .settled ∨ o = .answer ∨ o = .refuse) ∧
      step .waits w o = some v ∧ v.call = .held ∧ v.left < w.left := by
  have asked := (kept_reach h).1 held up
  rcases w with ⟨d, n, c, a, u, b, q, l, z⟩
  subst held up
  cases c
  · cases n with
    | zero => simp [World.ready] at unready
    | succ n =>
      have woken : a = true := by simpa using asked
      subst woken
      cases b
      · cases z
        · refine ⟨.refuse, ⟨d, n, false, decide (0 < n), true, false, .held, l, false⟩,
            by simp, by simp [step], rfl, ?_⟩
          simp [World.left]
        · refine ⟨.settled, ⟨d, n + 1, false, true, true, false, .held, l, false⟩,
            by simp, by simp [step], rfl, ?_⟩
          simp [World.left]
      · refine ⟨.pushed, ⟨d, n + 1, false, true, true, false, .held, l, z⟩,
          by simp, by simp [step], rfl, ?_⟩
        simp [World.left]
  · simp [World.ready] at unready

end Embedded.DormantRows
