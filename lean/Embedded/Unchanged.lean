/-!
# A row a page's answer repeats

The model of `docs/spec/sync/pages.yaml, Unchanged` and `Rewritten` for one row the device holds
and the pages listing it. A landing of a page's answer either runs the row (`full`) or skips it.
A page keeps the fingerprint of the row it last answered and a mark; the landing skips the row
where the answer repeats the fingerprint and the mark is clear.

`skips`: after any steps, running a skipped row would change nothing the device holds of it.
`settles`: a row run with no write standing is skipped when its page repeats it, so a landing costs
the rows that moved, not the rows its page holds. The two counterexamples are what each mark is
for: a row a write stands over stays marked, for its landing is what releases an applied write
(Applied), and a row another landing or write changes is marked in every page listing it.
-/

namespace Embedded.Unchanged

/-- What a write leaves on a row until it is released. -/
inductive Over where
  | none
  /-- A write the deployment has not answered. -/
  | unanswered
  /-- An applied write, released by the next answer of a page listing the row. -/
  | applied
deriving DecidableEq, Repr

structure Page where
  /-- The row as this page's last run answer had it. -/
  print : Option Nat
  marked : Bool
deriving DecidableEq

structure State where
  /-- The row the device's reads see. -/
  doc : Option Nat
  /-- The deployment's row under a standing write. -/
  base : Option Nat
  over : Over
  pages : Nat → Page

def empty : State := ⟨none, none, .none, fun _ => ⟨none, true⟩⟩

/-- Every page but `keep` marked. -/
def marks (keep : Option Nat) (pages : Nat → Page) : Nat → Page :=
  fun q => if keep = some q then pages q else { pages q with marked := true }

/-- The landing that runs the row of page `p`'s answer `a`. -/
def State.full (s : State) (p a : Nat) : State :=
  match s.over with
  | .none =>
    let others := if s.doc = some a then s.pages else marks (some p) s.pages
    { s with doc := some a
             pages := fun q => if q = p then ⟨some a, false⟩ else others q }
  | .unanswered =>
    { s with base := some a
             pages := fun q => if q = p then ⟨some a, true⟩ else marks none s.pages q }
  | .applied =>
    { doc := some a, base := none, over := .none
      pages := fun q => if q = p then ⟨some a, true⟩ else marks none s.pages q }

def State.skipped (s : State) (p a : Nat) : Bool :=
  decide ((s.pages p).print = some a) && !(s.pages p).marked

def State.land (s : State) (p a : Nat) : State :=
  if s.skipped p a then s else s.full p a

inductive Step where
  | land (p a : Nat)
  /-- A write of the row by anything but a page's answer. -/
  | write (v : Nat)
  /-- The deployment applies the standing write. -/
  | answered
  /-- The store writes the row over outside a landing, nothing standing anew: a rename of an id it
  names. -/
  | rewrite (v : Nat)
  /-- The store empties its documents and keeps running. -/
  | emptied

def State.step (s : State) : Step → State
  | .land p a => s.land p a
  | .write v =>
    { s with doc := some v, over := .unanswered, pages := marks none s.pages }
  | .answered =>
    match s.over with
    | .unanswered => { s with over := .applied }
    | _ => s
  | .rewrite v => { s with doc := some v, pages := marks none s.pages }
  | .emptied => ⟨none, none, .none, marks none s.pages⟩

def State.run (s : State) (steps : List Step) : State := steps.foldl State.step s

/-- A clear mark says no write stands and the row is the one its page last answered. -/
def Inv (s : State) : Prop :=
  ∀ p, (s.pages p).marked = false → s.over = .none ∧ (s.pages p).print = s.doc

theorem empty_inv : Inv empty := by
  intro p h
  simp [empty] at h

theorem full_inv (s : State) (p a : Nat) (h : Inv s) : Inv (s.full p a) := by
  intro q hq
  unfold State.full at hq ⊢
  split at hq <;> rename_i over <;> simp only [over] <;>
    by_cases same : q = p
  · subst same; simp
  · simp only [same, ite_false] at hq ⊢
    by_cases kept : s.doc = some a
    · simp only [kept, ite_true] at hq ⊢
      exact ⟨trivial, ((h q hq).2).trans kept⟩
    · simp [kept, marks, Ne.symm same] at hq
  · simp [same] at hq
  · simp [same, marks] at hq
  · simp [same] at hq
  · simp [same, marks] at hq

theorem step_inv (s : State) (o : Step) (h : Inv s) : Inv (s.step o) := by
  cases o with
  | land p a =>
    simp only [State.step, State.land]
    split
    · exact h
    · exact full_inv s p a h
  | write v =>
    intro q hq
    simp [State.step, marks] at hq
  | answered =>
    simp only [State.step]
    split
    · rename_i over
      intro q hq
      have := (h q hq).1
      simp [over] at this
    · exact h
  | rewrite v =>
    intro q hq
    simp [State.step, marks] at hq
  | emptied =>
    intro q hq
    simp [State.step, marks] at hq

theorem run_inv (steps : List Step) (s : State) (h : Inv s) : Inv (s.run steps) := by
  induction steps generalizing s with
  | nil => exact h
  | cons o steps ih => exact ih _ (step_inv s o h)

/-- Running a row the landing skips would change nothing the device holds of it. -/
theorem skips (steps : List Step) (p a : Nat)
    (skipped : (empty.run steps).skipped p a = true) :
    ((empty.run steps).full p a).doc = (empty.run steps).doc ∧
      ((empty.run steps).full p a).base = (empty.run steps).base ∧
      ((empty.run steps).full p a).over = (empty.run steps).over ∧
      ∀ q, ((empty.run steps).full p a).pages q = (empty.run steps).pages q := by
  have h := run_inv steps empty empty_inv
  generalize empty.run steps = s at skipped h ⊢
  simp only [State.skipped, Bool.and_eq_true, decide_eq_true_eq, Bool.not_eq_eq_eq_not,
    Bool.not_true] at skipped
  obtain ⟨print, marked⟩ := skipped
  obtain ⟨over, doc⟩ := h p marked
  have doc : s.doc = some a := doc.symm.trans print
  refine ⟨?_, ?_, ?_, ?_⟩ <;> simp only [State.full, over]
  · exact doc.symm
  intro q
  by_cases same : q = p
  · subst same
    simp only [ite_true]
    cases page : s.pages q
    simp_all
  · simp [same, doc]

/-- A row run with no write standing is skipped when its page repeats it. -/
theorem settles (s : State) (p a : Nat) (over : s.over = .none) :
    (s.full p a).skipped p a = true := by
  simp [State.full, over, State.skipped]

/-- Were a row under a standing write left unmarked, an applied write would never release: its
page repeats the row it answered before the write, and skipping it leaves the write standing. -/
theorem standing_unmarked_never_releases :
    let s := empty.run [.land 0 1, .write 2, .answered]
    let unmarked := { s with pages := fun _ => (⟨some 1, false⟩ : Page) }
    (unmarked.land 0 1).over = .applied ∧ (s.land 0 1).over = .none ∧
      (s.land 0 1).doc = some 1 := by
  decide

/-- Were another page's landing to leave this one unmarked, this one's repeated answer would keep
the other's row. -/
theorem unmarked_keeps_another :
    let s := empty.run [.land 0 1, .land 1 2]
    let unmarked := { s with pages := fun _ => (⟨some 1, false⟩ : Page) }
    (unmarked.land 0 1).doc = some 2 ∧ (s.land 0 1).doc = some 1 := by
  decide

/-- Were a rename to leave the row unmarked, its page's repeated answer would keep the old id. -/
theorem renamed_unmarked_keeps_old :
    let s := empty.run [.land 0 1, .rewrite 2]
    let unmarked := { s with pages := fun _ => (⟨some 1, false⟩ : Page) }
    (unmarked.land 0 1).doc = some 2 ∧ (s.land 0 1).doc = some 1 := by
  decide

/-- Were emptying the store to keep its marks clear, the next answer would list a row no document
holds. -/
theorem emptied_unmarked_holds_nothing :
    let s := empty.run [.land 0 1, .emptied]
    let unmarked := { s with pages := fun _ => (⟨some 1, false⟩ : Page) }
    (unmarked.land 0 1).doc = none ∧ (s.land 0 1).doc = some 1 := by
  decide

example : (empty.run [.land 0 1, .land 0 1]).skipped 0 1 = true := by decide

end Embedded.Unchanged
