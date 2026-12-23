/-!
# A held row's follow is released only once no page discloses it

One field, two writers. The device holds the field at a version (`base`) and its page shows the
row at a version (`page`); the deployment's field is at `head`. The device's own record folds
alone and is adopted from its push answer where the fold went from the device's base, so an
adoption never moves the base past a record the device has not applied (`adopt` needs
`base = head`); otherwise the fold is pulled like any other. The other writer's fold moves the
head, the page answers the head, and while the row is followed the follow pulls the field to the
version its page shows.

The release rule decides whether that pull can still happen. `released` is the rule
`docs/spec/sync/driver.yaml, Adopted` shipped with: a follow whose fields all left, as one does the
moment an adoption leaves the field wanting nothing, is released though its page still discloses
the row. `undisclosed` is the rule before it: a follow is released only once no page discloses its
row, and here the page always does. `strands` is the history the first allows: the device adopts its
own fold, the follow is released, the other writer's fold lands and the page shows it, and at quiet
the field stays behind its page, so the device's next edit cannot run on it. `caught` is the second's
guarantee: at quiet the field is at the deployment's head.

The model holds one row with one field, disclosed by one page, on a device that stays online and
never reopens. It leaves out a page disclosing several fields of the row (where one field's
adoption empties only that field's name), an offline device, and a reopen. `Quiet` is a premise,
not progress. Under `undisclosed` the row's one retained placement is never released while its page
discloses it, so a later pull stays possible; the model counts no follows and drops no page.
-/

namespace Embedded.Released

structure World where
  head : Nat
  base : Nat
  page : Nat
  pending : Nat
  following : Bool
  deriving DecidableEq, Repr

inductive Rule where
  | released
  | undisclosed
  deriving DecidableEq, Repr

def start : World := ⟨0, 0, 0, 0, true⟩

/-- The device wants nothing of the field: its base agrees with its page and none of its own
records waits. -/
def World.idle (w : World) : Bool := w.base == w.page && w.pending == 0

inductive Step (r : Rule) : World → World → Prop where
  | write : Step r w { w with pending := w.pending + 1 }
  | adopt (h : 0 < w.pending) (hb : w.base = w.head) :
      Step r w { w with head := w.head + 1, base := w.head + 1, pending := w.pending - 1 }
  | folded (h : 0 < w.pending) (hb : w.base ≠ w.head) :
      Step r w { w with head := w.head + 1, pending := w.pending - 1 }
  | other : Step r w { w with head := w.head + 1 }
  | paged : Step r w { w with page := w.head }
  | follow (h : w.following = true) (hb : w.base < w.page) : Step r w { w with base := w.page }
  | release (h : w.idle = true) (hr : r = .released) : Step r w { w with following := false }

inductive Reach (r : Rule) : World → Prop where
  | start : Reach r start
  | step : Reach r w → Step r w w' → Reach r w'

/-- Nothing left to do: the page shows the head, no own record waits, and no follow would pull. -/
def Quiet (w : World) : Prop :=
  w.page = w.head ∧ w.pending = 0 ∧ (w.following = false ∨ w.page ≤ w.base)

/-- Under the shipped rule a history ends quiet with the field behind its page. -/
theorem strands : ∃ w, Reach .released w ∧ Quiet w ∧ w.base < w.page := by
  have h1 : Reach .released ⟨0, 0, 0, 1, true⟩ := .step .start .write
  have h2 : Reach .released ⟨1, 1, 0, 0, true⟩ := .step h1 (.adopt (by decide) rfl)
  have h3 : Reach .released ⟨1, 1, 1, 0, true⟩ := .step h2 .paged
  have h4 : Reach .released ⟨1, 1, 1, 0, false⟩ := .step h3 (.release rfl rfl)
  have h5 : Reach .released ⟨2, 1, 1, 0, false⟩ := .step h4 .other
  have h6 : Reach .released ⟨2, 1, 2, 0, false⟩ := .step h5 .paged
  exact ⟨_, h6, ⟨rfl, rfl, .inl rfl⟩, by decide⟩

theorem disclosed_inv (h : Reach .undisclosed w) :
    w.following = true ∧ w.base ≤ w.head ∧ w.page ≤ w.head := by
  induction h with
  | start => simp [start]
  | step _ s ih => cases s <;> simp_all <;> omega

/-- Under the earlier rule every quiet state holds the field at the deployment's head. -/
theorem caught (h : Reach .undisclosed w) (q : Quiet w) : w.base = w.head := by
  obtain ⟨hp, _, hf⟩ := q
  obtain ⟨hf', hb, _⟩ := disclosed_inv h
  rcases hf with hf | hf
  · simp_all
  · omega

end Embedded.Released
