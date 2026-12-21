import Embedded.Bare

/-!
# A write on an unlanded field, re-keyed at its fold by position

The model of `docs/spec/fields/log.yaml, Unlanded` and `Reseeded`. A device that holds a row's
value but none of its held field's log seeds a local fold from the value, keying each item by its
position under a slot no writer holds (`seedOf`), and its record goes at once, carrying that
value's digest. At the record's place the fold takes the field's head (`P`) and, where `P`
renders the value the digest names, spells each seed key `k` as the id of the `k`-th live item of
`P` (`rekey`), every other id left as it is. One rule for every kind: a char has no `_id`, a position names it as it names an item.

- The re-key is its own inverse on a head whose live ids are distinct and stand under no seed
  slot (`rekey_rekey`), so it names no two ids alike (`rekey_inj`), and it takes the seed of
  `P`'s render to the start of that render (`seed_spelled`).
- The record keyed on the seed of a value the head renders, re-keyed, is refused on the head
  exactly where the device's ops are refused on its seed, and renders what they render there,
  respelled (`rekey_seed`): it is the record the device would have written had it held the head.
- Without the digest's agreement the position names another item (`rekey_moved`), so a record
  whose head renders another value runs at head as plain Convex
  (`docs/spec/fields/merge.yaml, Head`).
-/

namespace Embedded.Rekey

open Embedded.Bare

variable {V : Type} [DecidableEq V]

/-- A device's local fold seeded from a value: each item keyed by its position under `σ`. -/
def seedOf (σ : Nat) (r : List V) : St V :=
  ⟨r.zipIdx.map (fun p => (⟨σ, p.2⟩, p.1)), []⟩

/-- The re-key at the head whose live ids are `ids`: seed key `k` is the `k`-th id, the `k`-th id
is seed key `k`, and every other id stands. -/
def rekey (σ : Nat) (ids : List Id) (d : Id) : Id :=
  if d.slot = σ then (if h : d.counter < ids.length then ids[d.counter] else d)
  else if d ∈ ids then ⟨σ, ids.idxOf d⟩ else d

theorem rekey_rekey (σ : Nat) (ids : List Id) (hn : ids.Nodup) (ho : ∀ i ∈ ids, i.slot ≠ σ)
    (d : Id) : rekey σ ids (rekey σ ids d) = d := by
  obtain ⟨s, c⟩ := d
  by_cases hs : s = σ
  · subst hs
    by_cases hc : c < ids.length
    · have hm : ids[c] ∈ ids := List.getElem_mem hc
      have hoff : ids[c].slot ≠ s := ho _ hm
      simp [rekey, hc, hoff, hm, List.Nodup.idxOf_getElem hn c hc]
    · simp [rekey, hc]
  · by_cases hm : (⟨s, c⟩ : Id) ∈ ids
    · have hl : ids.idxOf (⟨s, c⟩ : Id) < ids.length := List.idxOf_lt_length_of_mem hm
      simp [rekey, hs, hm, hl, List.getElem_idxOf hl]
    · simp [rekey, hs, hm]

theorem rekey_inj (σ : Nat) (ids : List Id) (hn : ids.Nodup) (ho : ∀ i ∈ ids, i.slot ≠ σ) :
    Inj (rekey σ ids) := fun a b e => by
  rw [← rekey_rekey σ ids hn ho a, ← rekey_rekey σ ids hn ho b, e]

omit [DecidableEq V] in
/-- The seed of a state's render, re-keyed at that state, is the start of the render. -/
theorem seed_spelled (σ : Nat) (P : St V) :
    mapSt (rekey σ (liveIds P)) (seedOf σ ((render P).map (·.2))) = start (render P) := by
  simp only [mapSt, seedOf, start, render, List.map_nil, St.mk.injEq, and_true, List.map_map]
  apply List.ext_getElem
  · simp
  · intro k h1 h2
    have hk : k < P.live.length := by simpa using h2
    have hk' : k < (liveIds P).length := by simpa [liveIds] using hk
    simp [List.getElem_zipIdx, rekey, liveIds, hk]

omit [DecidableEq V] in
theorem names_map (f : Id → Id) (o : Op V) : names (mapOp f o) = (names o).map f := by
  cases o with
  | ins a i v => cases a <;> simp [names, mapOp]
  | del i => simp [names, mapOp]
  | set i v => simp [names, mapOp]

omit [DecidableEq V] in
/-- A record keyed on the seed of a value `r` the head `P` renders (`hr`, the digest's
agreement), re-keyed at `P`, is refused on `P` exactly where its ops are refused on the seed, and
renders what they render there, respelled: each of its ids is a seed key, or one no item of `P`
holds (its writer's own, minted fresh). -/
theorem rekey_seed (σ : Nat) (P : St V) (r : List V) (hr : (render P).map (·.2) = r)
    (os : List (Op V)) (hw : Wf P)
    (hn : (liveIds P).Nodup) (ho : ∀ i ∈ liveIds P, i.slot ≠ σ) (hd : ∀ i ∈ P.dead, i.slot ≠ σ)
    (own : ∀ o ∈ os, ∀ i ∈ names o, i.slot = σ ∨ (i ∉ liveIds P ∧ i ∉ P.dead)) :
    (run P (os.map (mapOp (rekey σ (liveIds P))))).map render =
        (run (seedOf σ r) os).map (fun t => render (mapSt (rekey σ (liveIds P)) t)) ∧
      (run P (os.map (mapOp (rekey σ (liveIds P))))).isSome = (run (seedOf σ r) os).isSome := by
  subst hr
  have hf := rekey_inj σ (liveIds P) hn ho
  have avoid : ∀ o ∈ os.map (mapOp (rekey σ (liveIds P))), ∀ i ∈ names o, i ∉ P.dead := by
    intro o' ho' i hi
    obtain ⟨o, hos, rfl⟩ := List.mem_map.mp ho'
    rw [names_map] at hi
    obtain ⟨j, hj, rfl⟩ := List.mem_map.mp hi
    rcases own o hos j hj with hs | ⟨hl, hdj⟩
    · by_cases hc : j.counter < (liveIds P).length
      · simp only [rekey, hs, hc, ite_true, dite_true]
        exact hw _ (List.getElem_mem hc)
      · simp only [rekey, hs, hc, ite_true, dite_false]
        exact fun h => hd _ h hs
    · by_cases hs : j.slot = σ
      · by_cases hc : j.counter < (liveIds P).length
        · simp only [rekey, hs, hc, ite_true, dite_true]
          exact hw _ (List.getElem_mem hc)
        · simp only [rekey, hs, hc, ite_true, dite_false]
          exact hdj
      · simp only [rekey, hs, hl, ite_false]
        exact hdj
  obtain ⟨hr, hsome⟩ := bare_same P _ avoid
  have hm := run_map hf os (seedOf σ ((render P).map (·.2)))
  rw [seed_spelled σ P] at hm
  rw [hr, hm, hsome, hm]
  constructor
  · cases run (seedOf σ ((render P).map (·.2))) os <;> rfl
  · cases run (seedOf σ ((render P).map (·.2))) os <;> rfl

/-- Re-keyed at a head that renders another value (an item placed before the one the device set),
the position names that other item. -/
theorem rekey_moved :
    let a : Id := ⟨1, 0⟩
    let b : Id := ⟨1, 1⟩
    let P : St Nat := ⟨[(a, 7), (b, 8)], []⟩
    run P ([Op.set ⟨0, 0⟩ 9].map (mapOp (rekey 0 (liveIds P)))) =
      some ⟨[(a, 9), (b, 8)], []⟩ := by
  decide

end Embedded.Rekey
