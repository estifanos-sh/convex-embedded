import Embedded.Bare

/-!
# A reset mints every list item's `_id` again

The model of the owner's ruling of 2026-10-28 against `docs/spec/sync/reset.md, Ids` and
`docs/spec/fields/merge.yaml, Born`. A field's items are named by an id, a writer's index in the
field's dictionary and a counter (`Embedded.Bare.Id`). Every id the field ever held, live or
retracted, names an index below the dictionary's size, which the field's control keeps
(`chunkHeads.writers`). A reset clears the dictionary with the rest of the field's state and keeps
the row's value; Born then starts the field from that value keeping every id it names.

- Kept as Born keeps them, an id read before the reset stands after it, so a device's write
  naming it, offline across the reset, applies (`kept_applies`), and the index the restarted
  dictionary gives a writer past the row's reserve meets an index a retracted item named before
  (`kept_reused`): a new item takes an id read before the reset.
- Minted again by the reset under one index past every one the field held (`remint`), the row's
  items keep their order and values (`remint_values`) and take ids none of which the field held
  (`remint_fresh`); Born's start of that row then reserves past the remint's index, so every id a
  writer mints after it is fresh too (`after_fresh`), and a write naming an id read before the
  reset is refused (`stale_refused`): it ends a rejected revision on its device, never placed on
  another item.
-/

namespace Embedded.ResetIds

open Embedded.Bare

variable {V : Type} [DecidableEq V]

/-- The row's items minted again under index `fresh`, counters from 0 in order. -/
def remint (fresh : Nat) (r : List (Id × V)) : List (Id × V) :=
  (List.range r.length).zip r |>.map fun (k, (_, v)) => (⟨fresh, k⟩, v)

omit [DecidableEq V] in
theorem remint_length (fresh : Nat) (r : List (Id × V)) : (remint fresh r).length = r.length := by
  simp [remint]

omit [DecidableEq V] in
/-- The remint keeps the row's values in order. -/
theorem remint_values (fresh : Nat) (r : List (Id × V)) :
    (remint fresh r).map (·.2) = r.map (·.2) := by
  simp only [remint, List.map_map]
  apply List.ext_getElem
  · simp
  · intro n h1 h2
    simp

omit [DecidableEq V] in
/-- Every id the remint gives names its index. -/
theorem remint_slot (fresh : Nat) (r : List (Id × V)) : ∀ x ∈ remint fresh r, x.1.slot = fresh := by
  intro x hx
  simp only [remint, List.mem_map] at hx
  obtain ⟨⟨k, p⟩, _, rfl⟩ := hx
  rfl

/-- What the field ever held: each id below the dictionary's size `held`. -/
def Below (held : Nat) (H : List Id) : Prop := ∀ i ∈ H, i.slot < held

omit [DecidableEq V] in
/-- No id the remint gives is one the field held before the reset. -/
theorem remint_fresh {held fresh : Nat} {H : List Id} (hb : Below held H) (hf : held ≤ fresh)
    (r : List (Id × V)) : ∀ x ∈ liveIds (start (remint fresh r)), x ∉ H := by
  intro x hx hH
  simp only [liveIds, start, List.mem_map] at hx
  obtain ⟨p, hp, rfl⟩ := hx
  have := hb _ hH
  rw [remint_slot fresh r p hp] at this
  omega

omit [DecidableEq V] in
/-- Born's start of the reminted row indexes its writers past the remint's index, so every id
minted after it, at an index past `fresh`, is none the field held before the reset. -/
theorem after_fresh {held fresh : Nat} {H : List Id} (hb : Below held H) (hf : held ≤ fresh)
    (i : Id) (hi : fresh < i.slot) : i ∉ H := by
  intro hH
  have := hb _ hH
  omega

omit [DecidableEq V] in
/-- A write naming an id read before the reset is refused on the reminted start. -/
theorem stale_refused {held fresh : Nat} {H : List Id} (hb : Below held H) (hf : held ≤ fresh)
    (r : List (Id × V)) (i : Id) (hi : i ∈ H) (v : V) :
    apply (start (remint fresh r)) (.set i v) = none ∧
      apply (start (remint fresh r)) (.del i) = none := by
  have hl : i ∉ liveIds (start (remint fresh r)) := fun h => remint_fresh hb hf r i h hi
  have hd : i ∉ (start (remint fresh r) : St V).dead := by simp [start]
  simp [apply, hl, hd]

omit [DecidableEq V] in
/-- Kept as Born keeps them: an id the row names before the reset names an item after it, so a
write naming it applies. -/
theorem kept_applies (r : List (Id × V)) (i : Id) (v : V) (hi : i ∈ r.map (·.1)) :
    apply (start r) (.set i v) ≠ none := by
  have : i ∈ liveIds (start r) := by simpa [liveIds, start] using hi
  simp [apply, this]

/-- Kept as Born keeps them, with the dictionary restarted past the row's reserve: an item the
field retracted before the reset under an index past every one the row names is met again by the
writer the restarted dictionary gives that index, at the same counter. -/
theorem kept_reused :
    ∃ (r : List (Id × Nat)) (gone : Id),
      (∀ x ∈ r, x.1.slot < gone.slot) ∧ gone ∉ r.map (·.1) ∧
        apply (start r) (.ins none ⟨gone.slot, gone.counter⟩ 0) ≠ none := by
  refine ⟨[(⟨0, 0⟩, 1)], ⟨1, 0⟩, ?_, ?_, ?_⟩
  · intro x hx
    simp at hx
    subst hx
    decide
  · decide
  · decide

/-! ## The sequenced log

A field the sequenced log holds names an item by a writer and a clock: here `slot` the writer and
`counter` the clock. Its start compiles the empty value to the row's, so the reset leaves the row
naming no id, and the start mints the deployment writer `w`'s next clocks past `c`, the greatest
the reset kept of `w` in the field (`fieldClocks`). -/

/-- The row's values as the start after the reset names them: `w`'s clocks past `c`, in order. -/
def unnamed (w c : Nat) (vs : List V) : List (Id × V) :=
  (List.range vs.length).zip vs |>.map fun (k, v) => (⟨w, c + 1 + k⟩, v)

omit [DecidableEq V] in
/-- No id the start after the reset mints is one the field held before it, when the reset kept
`w`'s greatest clock. -/
theorem unnamed_fresh {w c : Nat} {H : List Id} (hb : ∀ i ∈ H, i.slot = w → i.counter ≤ c)
    (vs : List V) : ∀ x ∈ liveIds (start (unnamed w c vs)), x ∉ H := by
  intro x hx hH
  simp only [liveIds, start, unnamed, List.mem_map] at hx
  obtain ⟨p, hp, rfl⟩ := hx
  obtain ⟨⟨k, v⟩, _, rfl⟩ := hp
  have := hb _ hH rfl
  simp only at this
  omega

omit [DecidableEq V] in
/-- A write naming an id read before the reset is refused on the start after it. -/
theorem unnamed_refused {w c : Nat} {H : List Id} (hb : ∀ i ∈ H, i.slot = w → i.counter ≤ c)
    (vs : List V) (i : Id) (hi : i ∈ H) (v : V) :
    apply (start (unnamed w c vs)) (.set i v) = none ∧
      apply (start (unnamed w c vs)) (.del i) = none := by
  have hl : i ∉ liveIds (start (unnamed w c vs)) := fun h => unnamed_fresh hb vs i h hi
  have hd : i ∉ (start (unnamed w c vs) : St V).dead := by simp [start]
  simp [apply, hl, hd]

end Embedded.ResetIds
