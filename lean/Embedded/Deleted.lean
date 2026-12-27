/-!
# An applied delete of a row only dormant pages list

A push answer names no row the run deleted, so a device cannot tell a delete the deployment ran
from one it skipped (`docs/spec/sync/pages.yaml`, Applied). This model is one row, one applied and
unreleased delete of it, the dormant pages that list the row, and whether a watched page does.

Two rules:

- `today`: the release applies the device's own delete over the last copy where no watched page
  lists the row, so a row the deployment kept leaves the device (`today_hides`).
- `waits`: the release waits while a dormant page lists the row and no watched page does, waking one
  at a time. A released device shows the row only if the deployment holds it, and hides it only
  where no page lists it (`released`), and a held release always has a step toward its end
  (`progress`).

A page that answers without a row the deployment still holds (`miss`) is one whose query no longer
returns it. A page a reset refused (`refuse`) answers nothing until the reset ends, so the release
keeps the row it lists instead of waiting. Later writes to the row, and patches, are not
modelled.
-/

namespace Embedded.Deleted

inductive Rule
  | today
  | waits
deriving DecidableEq, Repr

structure World where
  /-- The deployment holds the row. -/
  deployed : Bool := true
  /-- The dormant pages that list the row. -/
  listers : Nat := 1
  /-- A watched page lists the row. -/
  live : Bool := false
  /-- One dormant page is woken and unanswered. -/
  asked : Bool := false
  /-- The applied delete is unreleased. -/
  pending : Bool := true
  /-- The store shows the row. -/
  shown : Bool := false
  /-- A page a reset refused lists the row. -/
  refused : Bool := false
  /-- The release kept the row for a refused page. -/
  kept : Bool := false
deriving DecidableEq, Repr

inductive Op
  | wake
  | answer
  | miss
  | refuse
  | release
  | restart
deriving DecidableEq, Repr

def step (r : Rule) (w : World) : Op → Option World
  | .wake =>
    if w.pending && !w.live && decide (0 < w.listers) && !w.asked then
      some { w with asked := true }
    else none
  | .answer =>
    if w.asked && decide (0 < w.listers) then
      some { w with listers := w.listers - 1, asked := false, live := w.deployed, refused := false }
    else none
  | .miss =>
    if w.asked && decide (0 < w.listers) then
      some { w with listers := w.listers - 1, asked := false, live := false, refused := false }
    else none
  | .refuse =>
    if w.pending && decide (0 < w.listers) then some { w with refused := true } else none
  | .release =>
    if w.pending && (decide (r = .today) || w.live || w.refused || decide (w.listers = 0)) then
      some { w with pending := false, shown := w.live || w.refused, kept := w.refused }
    else none
  | .restart =>
    let back := w.listers + (if w.live then 1 else 0)
    some { w with listers := back, live := false, asked := false, refused := false }

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

/-- The deployment kept the row, and the restarted device hides it. -/
theorem today_hides : ∃ w, trace .today {} [.release] = some w ∧
    w.deployed = true ∧ w.listers = 1 ∧ w.shown = false :=
  ⟨_, rfl, by decide, by decide, by decide⟩

/-- The same history under the rule: the woken page brings the row back. -/
example : ((trace .waits {} [.wake, .answer, .release]).map (·.shown)) = some true := by decide

/-- A delete the deployment ran: two dormant pages answer without the row, and it stays gone. -/
example : ((trace .waits { deployed := false, listers := 2 }
    [.wake, .answer, .wake, .answer, .release]).map (·.shown)) = some false := by decide

/-- A restart mid-wait asks again. -/
example : ((trace .waits {} [.wake, .restart, .wake, .answer, .release]).map (·.shown)) =
    some true := by decide

inductive Reach (r : Rule) : World → Prop where
  | start (deployed : Bool) (listers : Nat) : Reach r { deployed, listers }
  | step {w v : World} (o : Op) : Reach r w → step r w o = some v → Reach r v

/-- A woken page a reset refused: the release keeps the row without waiting for the reset. -/
example : ((trace .waits {} [.wake, .refuse, .release]).map (·.shown)) = some true := by decide

/-- What every step of `waits` keeps. -/
def Kept (w : World) : Prop :=
  (w.live = true → w.deployed = true) ∧
  (w.pending = false → (w.kept = false → w.shown = true → w.deployed = true) ∧
    (w.shown = false → w.live = false ∧ w.listers = 0))

theorem kept_step {w v : World} (o : Op) (k : Kept w) (h : step .waits w o = some v) :
    Kept v := by
  rcases w with ⟨d, n, l, a, p, s, f, q⟩
  cases o <;> simp only [step] at h <;> (try split at h) <;> cases h <;>
    cases l <;> cases p <;> cases a <;> cases f <;> simp_all [Kept] <;>
    (intro hs; have := k.2 hs; omega)

theorem kept_reach {w : World} (h : Reach .waits w) : Kept w := by
  induction h with
  | start d n => simp [Kept]
  | step o _ s ih => exact kept_step o ih s

theorem released {w : World} (h : Reach .waits w) (done : w.pending = false) :
    (w.kept = false → w.shown = true → w.deployed = true) ∧
      (w.shown = false → w.live = false ∧ w.listers = 0) :=
  (kept_reach h).2 done

/-- What a held release still waits for. -/
def World.left (w : World) : Nat :=
  2 * w.listers + (if w.asked then 0 else 1)

theorem progress (w : World) (held : w.pending = true) :
    (∃ v, step .waits w .release = some v ∧ v.pending = false) ∨
      (∃ o v, (o = .wake ∨ o = .answer) ∧ step .waits w o = some v ∧ v.left < w.left) := by
  rcases w with ⟨d, n, l, a, p, s, f, q⟩
  subst held
  cases f
  · cases l
    · cases n with
      | zero => exact .inl ⟨⟨d, 0, false, a, false, false, false, false⟩, by simp [step], rfl⟩
      | succ n =>
        refine .inr ?_
        cases a
        · exact ⟨.wake, ⟨d, n + 1, false, true, true, s, false, q⟩, .inl rfl, by simp [step],
            by simp [World.left]⟩
        · exact ⟨.answer, ⟨d, n, d, false, true, s, false, q⟩, .inr rfl, by simp [step],
            by simp [World.left]; omega⟩
    · exact .inl ⟨⟨d, n, true, a, false, true, false, false⟩, by simp [step], rfl⟩
  · exact .inl ⟨⟨d, n, l, a, false, true, true, true⟩, by simp [step], rfl⟩

end Embedded.Deleted
