/-!
# A seed item with no pair on a log born from another value

The model of `docs/spec/fields/log.yaml, Rekeyed,
Stray` for a held list a device seeded from the row's
value while the log was born from another value: the seed's ids name that value's positions and
none of the log's, so a seed item pairs with the log's item by exact identity alone, the one item
of the log whose whole value equals its own, where no other item of either side holds that value
(`pairs`). An item's identity (`id`) is what a write means; neither side can read the other's.

- A stray is an item of the log no seed item pairs with (`stray`). While one stands, a drop of a
  seed item with no pair is refused (`stray_refuses`), for the stray may be that item changed
  since, and dropping nothing would lose the delete (`stray_loses`).
- Where every item of the log pairs, a drop of a seed item with no pair is one of nothing, and the
  log ends holding exactly the items whose values the device kept (`paired_drops`): another
  writer's removal of an item the device dropped too leaves the rest of the write to land.
-/

namespace Embedded.Paired

structure Item where
  id : Nat
  value : Int
deriving DecidableEq, Repr

/-- `v` is held by exactly one item of `l`. -/
def once (l : List Item) (v : Int) : Bool := (l.map (·.value)).count v == 1

/-- A value pairs a seed item with a log item: each side holds it once. -/
def pairs (seed log : List Item) (v : Int) : Bool := once seed v && once log v

/-- An item of the log no seed item pairs with. -/
def stray (seed log : List Item) : Bool := log.any fun y => !pairs seed log y.value

/-- The re-key of a write dropping the seed items of values `drops`: a paired one drops the log's
item of its value; one with no pair refuses the write while a stray stands, and is nothing
otherwise. -/
def rekey (seed log : List Item) (drops : List Int) : Option (List Item) :=
  if (drops.any fun v => !pairs seed log v) && stray seed log then none
  else some (log.filter fun y => !(drops.contains y.value && pairs seed log y.value))

/-- The rule before: a drop with no pair is nothing whatever the log holds. -/
def blind (seed log : List Item) (drops : List Int) : List Item :=
  log.filter fun y => !(drops.contains y.value && pairs seed log y.value)

theorem stray_refuses (seed log : List Item) (drops : List Int)
    (h : (drops.any fun v => !pairs seed log v) = true) (hs : stray seed log = true) :
    rekey seed log drops = none := by
  simp [rekey, h, hs]

/-- Every item of the log pairs: the log ends holding the items whose values the device kept. -/
theorem paired_drops (seed log : List Item) (drops : List Int) (h : stray seed log = false) :
    rekey seed log drops = some (log.filter fun y => !drops.contains y.value) := by
  have hp : ∀ y ∈ log, pairs seed log y.value = true := by
    intro y hy
    simp only [stray, List.any_eq_false] at h
    simpa using h y hy
  simp only [rekey, h, Bool.and_false, Bool.false_eq_true, ite_false, Option.some.injEq]
  apply List.filter_congr
  intro y hy
  simp [hp y hy]

/-- Seed `[1]`; another writer changed item 1, so the log's item 1 holds another value and pairs
with nothing. A drop of it that is nothing leaves the item the device deleted on the log; the
re-key refuses it. -/
theorem stray_loses :
    let seed : List Item := [⟨1, 10⟩]
    let log : List Item := [⟨1, 11⟩]
    (blind seed log [10]).any (·.id == 1) = true ∧ rekey seed log [10] = none := by
  decide

/-- Seed `[1, 2]`; another writer removed 1. The device's write dropping 1 and keeping 2 lands
as the device wrote it. -/
theorem removed_lands :
    let seed : List Item := [⟨1, 1⟩, ⟨2, 2⟩]
    let log : List Item := [⟨7, 2⟩]
    rekey seed log [1] = some [⟨7, 2⟩] := by
  decide

end Embedded.Paired
