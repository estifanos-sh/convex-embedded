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
- Across several resets, each mints past the index the one before minted under as well as past the
  field's dictionary, and every dictionary after one indexes its writers past it, so no id any era
  held is one a later reset or writer gives (`resets_fresh`, `eras_apart`); under the dictionary's
  size alone, resets reading 5, 2 and 5 writers mint index 5 twice (`restarted_reused`).
- An operator's import of the stamp between two resets replaces the `contracts` row, so the index a
  reset minted under, kept on that row, is gone, and the next reset reading an empty dictionary
  mints an index an earlier era held (`imported_reused`); kept on a row of its own, which an import
  of the stamp never names, the resets across the import mint as though none came between
  (`imported_apart`), so no id an era before it held is given after it (`imported_fresh`).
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

/-! ## Several resets

Each reset mints under `next`: past every index the field's dictionary gave since the reset before
(`held`, its size), and past the index that reset minted under, which the deployment keeps and no
reset clears (`minted`). Every dictionary after a reset indexes its writers past the index
it minted under, so every id a field holds until the next reset names that index or one past it
(`After`). -/

/-- The index a reset mints under, `m` the one the reset before minted under. -/
def next (m : Option Nat) (held : Nat) : Nat :=
  match m with
  | none => held
  | some p => max held (p + 1)

theorem next_held (m : Option Nat) (held : Nat) : held ≤ next m held := by
  cases m with
  | none => simp [next]
  | some p => simp only [next]; omega

theorem next_minted (p held : Nat) : p < next (some p) held := by
  simp [next]
  omega

/-- The indexes a sequence of resets mints under, each reading its dictionary's size from `hs`. -/
def mints : Option Nat → List Nat → List Nat
  | _, [] => []
  | m, h :: hs => next m h :: mints (some (next m h)) hs

/-- Every later reset mints past an earlier one. -/
theorem mints_past (p : Nat) (hs : List Nat) : ∀ q ∈ mints (some p) hs, p < q := by
  induction hs generalizing p with
  | nil => simp [mints]
  | cons h hs ih =>
    intro q hq
    simp only [mints, List.mem_cons] at hq
    have hn := next_minted p h
    rcases hq with rfl | hq
    · exact hn
    · have := ih (next (some p) h) q hq
      omega

/-- What the field holds after a reset minting under `n`: ids naming `n` or past it. -/
def After (n : Nat) (H : List Id) : Prop := ∀ i ∈ H, n ≤ i.slot

/-- No id a field held before a reset, `H` below its dictionary's size `held`, is one any later
reset mints or any writer a dictionary after one indexes: each names an index at or past the next
reset's, past `held`. -/
theorem resets_fresh {held : Nat} {H : List Id} (hb : Below held H) (m : Option Nat)
    (hs : List Nat) (q : Nat) (hq : q ∈ mints m (held :: hs)) (i : Id) (hi : q ≤ i.slot) :
    i ∉ H := by
  intro hH
  have hlt := hb _ hH
  have hn := next_held m held
  simp only [mints, List.mem_cons] at hq
  rcases hq with rfl | hq
  · omega
  · have := mints_past (next m held) hs q hq
    omega

/-- So the field's ids across every reset are told apart: an era after a later reset holds none
of an earlier era's. -/
theorem eras_apart {held : Nat} {H H' : List Id} (hb : Below held H) (m : Option Nat)
    (hs : List Nat) (q : Nat) (hq : q ∈ mints m (held :: hs)) (ha : After q H') :
    ∀ i ∈ H', i ∉ H := fun i hi => resets_fresh hb m hs q hq i (ha i hi)

/-- Minting under the dictionary's size alone, as a reset after one whose fields held fewer writers
reads it, mints the index of a reset two before again: three resets reading 5, 2 and 5 writers
mint item 0 under index 5 twice, which `next` mints under 5, 6 and 7. -/
theorem restarted_reused :
    ([5, 2, 5] : List Nat)[0]? = ([5, 2, 5] : List Nat)[2]? ∧ mints none [5, 2, 5] = [5, 6, 7] := by
  decide

/-! ## An import between resets

An operator's import of the stamp replaces the `contracts` row whole, so what that row kept is
gone. The index the resets mint past is kept `apart` from it, on a row of its own the import never
names, or on the stamp itself, where the reset after the import reads none. -/

/-- The index the resets in `hs` leave for the next to mint past, `m` the one before them. -/
def last : Option Nat → List Nat → Option Nat
  | m, [] => m
  | m, h :: hs => last (some (next m h)) hs

theorem mints_append (m : Option Nat) (a b : List Nat) :
    mints m (a ++ b) = mints m a ++ mints (last m a) b := by
  induction a generalizing m with
  | nil => simp [mints, last]
  | cons h t ih => simp [mints, last, ih]

/-- The indexes the resets in `a`, then an import of the stamp, then the resets in `b` mint
under, the index kept `apart` from the stamp or on it. -/
def imported (apart : Bool) (m : Option Nat) (a b : List Nat) : List Nat :=
  mints m a ++ mints (if apart then last m a else none) b

/-- Kept apart, the resets across the import mint as though no import came between. -/
theorem imported_apart (m : Option Nat) (a b : List Nat) :
    imported true m a b = mints m (a ++ b) := by
  simp [imported, mints_append]

/-- Kept apart, no id a field held before a reset is one any reset after it mints, an import of
the stamp between them or not. -/
theorem imported_fresh {held : Nat} {H : List Id} (hb : Below held H) (m : Option Nat)
    (hs b : List Nat) (q : Nat) (hq : q ∈ imported true m (held :: hs) b) (i : Id)
    (hi : q ≤ i.slot) : i ∉ H := by
  rw [imported_apart] at hq
  exact resets_fresh hb m (hs ++ b) q (by simpa using hq) i hi

/-- Kept on the stamp, a reset reading 5 writers, an import, and a reset reading none, every
field's state cleared by the one before, mint index 0 after 5: the era before the first reset,
`Below 5`, held it, so the second reset gives an id read before the first (`stale_refused` no
longer holds of it). -/
theorem imported_reused :
    imported false none [5] [0] = [5, 0] ∧ Below 5 [(⟨0, 0⟩ : Id)] ∧
      (⟨0, 0⟩ : Id) ∈ liveIds (start (remint 0 [((⟨0, 0⟩ : Id), (0 : Nat))])) := by
  refine ⟨by decide, ?_, ?_⟩
  · intro i hi
    simp at hi
    subst hi
    decide
  · simp [liveIds, start, remint]

end Embedded.ResetIds
