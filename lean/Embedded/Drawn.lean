/-!
# Two store opens that draw apart never mint one id

The executable model of `docs/spec/fields/ids.yaml, Prefix` for two copies of one store, which
share a writer and so its prefix. An open draws a start and counts its ids from it; a counter the
draw took is the whole difference between their ids. Two opens whose ranges are `apart` mint no
counter twice (`apart_distinct`), and the starts that are not apart from a given range number one
fewer than the two ranges' lengths (`overlaps`), which over the space drawn from is the chance of
a shared id.

Where no counter is minted twice, the row the deployment files under an id is its minter's,
whatever inserts arrive, are refused or are lost (`filed_own`), so a call naming an id reaches its
minter's row or none: the deployment may look any minted id up. A floor the copies share undoes
this (`floored_meets`).
-/

namespace Embedded.Drawn

/-- One open: the point it drew and the ids it minted. -/
structure Open where
  start : Nat
  count : Nat
deriving DecidableEq, Repr

def mints (o : Open) (c : Nat) : Prop := o.start ≤ c ∧ c < o.start + o.count

def apart (a b : Open) : Prop := a.start + a.count ≤ b.start ∨ b.start + b.count ≤ a.start

theorem apart_distinct (a b : Open) (h : apart a b) (c : Nat) : mints a c → ¬ mints b c := by
  unfold apart mints at *
  omega

/-- Two ranges meet exactly where the second starts inside a window one shorter than the two
lengths. -/
theorem overlaps (a b : Open) :
    ¬ apart a b ↔ a.start < b.start + b.count ∧ b.start < a.start + a.count := by
  unfold apart
  omega

inductive Copy where
  | a
  | b
deriving DecidableEq, Repr

/-- The deployment's rows by counter. -/
abbrev Filed := Nat → Option Copy

/-- A copy's insert of counter `c` arrives: it files where nothing did. A refused, lost or unsent
insert is no event. -/
def insert (f : Filed) (e : Copy × Nat) : Filed :=
  fun c => if c = e.2 ∧ f c = none then some e.1 else f c

def run (es : List (Copy × Nat)) : Filed := es.foldl insert fun _ => none

theorem filed_from (es : List (Copy × Nat)) :
    ∀ (f : Filed) (c : Nat) (w : Copy), es.foldl insert f c = some w →
      f c = some w ∨ (w, c) ∈ es := by
  induction es with
  | nil => exact fun _ _ _ h => Or.inl h
  | cons e es ih =>
    intro f c w h
    rcases ih (insert f e) c w h with h | h
    · unfold insert at h
      split at h
      · rename_i hc
        cases h
        exact Or.inr (by simp [hc.1])
      · exact Or.inl h
    · exact Or.inr (List.mem_cons_of_mem _ h)

/-- Each copy inserting only what it minted, and no counter minted by both, the row under a counter
is its minter's: a call naming it reaches that row or none. -/
theorem filed_own (mine : Copy → Nat → Prop) (disjoint : ∀ c, mine .a c → ¬ mine .b c)
    (es : List (Copy × Nat)) (own : ∀ e ∈ es, mine e.1 e.2) (c : Nat) (who w : Copy)
    (minted : mine who c) (h : run es c = some w) : w = who := by
  rcases filed_from es _ c w h with h | h
  · cases h
  · have hw := own _ h
    cases w <;> cases who <;> first
      | rfl
      | exact absurd hw (disjoint c minted)
      | exact absurd minted (disjoint c hw)

/-- Drawing below a saved floor: both copies start at the floor. -/
theorem floored_meets :
    let floored := fun drawn : Nat => (⟨max 100 drawn, 1⟩ : Open)
    ¬ apart (floored 7) (floored 42) ∧ apart ⟨7, 1⟩ ⟨42, 1⟩ := by
  simp [apart]

end Embedded.Drawn
