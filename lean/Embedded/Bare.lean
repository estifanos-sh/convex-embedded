import Embedded.Reads

/-!
# A field born in a record that keeps no document of its own

The model of the design in `arch/bornbare.md` (lane wbornbare) against
`docs/spec/fields/log.yaml, Born` and `Unlanded`, `docs/spec/fields/merge.yaml, Born` and `Seed`,
and `docs/spec/fields/ids.yaml, Expected`. Today a held field of a row a record of the call
inserts is folded by the call's hold into its chunk documents beside the row. Under the design the
hold writes the fold's render into the row alone and the field keeps no document (it is *bare*);
its first later write, from any device, a hosted run or the next push after a plain write, starts
it from the row's value, as an unstarted field starts (`docs/spec/fields/log.yaml, Started`).

A list field is its live items in order, each an id and a value, and the ids of its retracted
items, which stand by id alone (`St`). Ops name items by id (`Op`, `docs/spec/fields/ids.yaml,
Expected`): one naming an id the state lacks is refused (`EMBEDDED_INVARIANT`,
`docs/spec/fields/ids.yaml, Mismatch`), one naming a retracted item renders nothing
(`docs/spec/fields/conflicts.yaml, Retired`).

- A start seeds the row's value keeping each item's id (`start`): it renders the row unchanged
  (`start_renders`) and re-mints no id (`start_ids`). Its writers take indices past every one a
  kept id names (`reserve`), so no id minted after it meets a kept one (`minted_fresh`); a start
  that minted from the first index would (`unreserved_meets`), and one that re-minted by position
  sends a later edit to another item (`strip_moves`) or refuses it (`strip_refuses`).
- No later write is lost or duplicated: from the bare start, any sequence of later ops that names
  no item the born call itself retracted (none can: no transaction read the row before the call
  committed, `docs/spec/fields/log.yaml, Born`, so every later view is the render or past it,
  `viewed_avoids`) is refused exactly where it is on the field's documents and renders the same
  (`bare_same`).
- The device re-keys an unsent write of a seed onto the started field by item id
  (`docs/spec/fields/log.yaml, Unlanded`): under the design the started field's ids are the
  seed's, so each pairs with itself (`rekey_self`).
- `Embedded/Reads.lean` holds with bare fields: the head a later call builds for a bare field is
  its row (`later_head`), the head the field's documents would hold (`bare_after`), so a record
  reads as the rule says (`bare_served`), across rows (`bare_cross`), however the call splits
  (`bare_split`), through the check's `S` (`bare_checked`), and a run hands no entry of a bare field
  a record has not moved (`bare_unhanded`).
-/

namespace Embedded.Bare

/-- An item's id: its writer's index in the field's dictionary and the counter its insert took
(`ItemId` in `packages/embedded/src/sequence/chunk/items.ts`). -/
structure Id where
  slot : Nat
  counter : Nat
deriving DecidableEq, Repr

variable {V : Type} [DecidableEq V]

/-- A list field as a fold holds it: its live items in order, and its retracted items' ids. -/
structure St (V : Type) where
  live : List (Id × V)
  dead : List Id
deriving DecidableEq, Repr

/-- The ids of the live items. -/
def liveIds (s : St V) : List Id := s.live.map (·.1)

/-- What the row holds: the live items, each with its `_id`. -/
def render (s : St V) : List (Id × V) := s.live

/-- A start from the row's value: every item it names, under the id it names. -/
def start (r : List (Id × V)) : St V := ⟨r, []⟩

/-- An op of a write, naming the items it expects by id. -/
inductive Op (V : Type) where
  | ins (after : Option Id) (id : Id) (v : V)
  | del (id : Id)
  | set (id : Id) (v : V)
deriving DecidableEq, Repr

/-- The ids an op names. -/
def names : Op V → List Id
  | .ins after id _ => after.toList ++ [id]
  | .del id => [id]
  | .set id _ => [id]

/-- `x` placed right after the item `a` names, first where none. -/
def insAfter (x : Id × V) : Option Id → List (Id × V) → List (Id × V)
  | none, l => x :: l
  | some _, [] => [x]
  | some a, y :: ys => if y.1 = a then y :: x :: ys else y :: insAfter x (some a) ys

/-- Whether an insert's anchor stands: first, or a live item. -/
def anchored (s : St V) : Option Id → Bool
  | none => true
  | some a => decide (a ∈ liveIds s)

/-- One op applied, or refused where it names an id the state lacks or inserts one it holds. -/
def apply (s : St V) : Op V → Option (St V)
  | .ins a i v =>
    if anchored s a && !decide (i ∈ liveIds s) && !decide (i ∈ s.dead) then
      some ⟨insAfter (i, v) a s.live, s.dead⟩
    else none
  | .del i =>
    if i ∈ liveIds s then some ⟨s.live.filter (fun p => p.1 != i), i :: s.dead⟩
    else if i ∈ s.dead then some s
    else none
  | .set i v =>
    if i ∈ liveIds s then some ⟨s.live.map (fun p => if p.1 = i then (i, v) else p), s.dead⟩
    else if i ∈ s.dead then some s
    else none

/-- The ops of the later writes applied in commit order, or refused at the first refusal. -/
def run : St V → List (Op V) → Option (St V)
  | s, [] => some s
  | s, o :: os =>
    match apply s o with
    | none => none
    | some s' => run s' os

omit [DecidableEq V] in
theorem start_renders (r : List (Id × V)) : render (start r) = r := rfl

omit [DecidableEq V] in
theorem start_ids (s : St V) : liveIds (start (render s)) = liveIds s := rfl

/-! ## Later writes on the documents and on the bare start

`S` is the field as its documents hold it after the born call, `T` the bare start of its render.
They agree on the live items, and `T`'s retracted ids are `S`'s but the born call's own (`B`):
`Sim B S T`. An op that names none of `B` keeps that (`apply_sim`): both refuse it, or both
apply it alike. -/

/-- `S` and `T` hold the same live items, and `S` retracted what `T` did and `B` besides. -/
def Sim (B : List Id) (S T : St V) : Prop :=
  S.live = T.live ∧ ∀ i, i ∈ S.dead ↔ (i ∈ B ∨ i ∈ T.dead)

/-- Two outcomes alike: both refused, or both applied to states `Sim B`. -/
def Rel (B : List Id) : Option (St V) → Option (St V) → Prop
  | none, none => True
  | some s, some t => Sim B s t
  | _, _ => False

omit [DecidableEq V] in
theorem dead_iff {B : List Id} {S T : St V} (h : Sim B S T) {i : Id} (hi : i ∉ B) :
    i ∈ S.dead ↔ i ∈ T.dead := by
  rw [h.2 i]
  constructor
  · intro h'
    rcases h' with h' | h'
    · exact absurd h' hi
    · exact h'
  · intro h'
    exact Or.inr h'

omit [DecidableEq V] in
theorem apply_sim (B : List Id) (S T : St V) (o : Op V) (h : Sim B S T)
    (avoid : ∀ i ∈ names o, i ∉ B) : Rel B (apply S o) (apply T o) := by
  obtain ⟨hl, hd⟩ := h
  have hids : liveIds S = liveIds T := by simp [liveIds, hl]
  cases o with
  | ins a i v =>
    have hi : i ∉ B := avoid i (by simp [names])
    have hdi : (i ∈ S.dead) ↔ (i ∈ T.dead) := dead_iff ⟨hl, hd⟩ hi
    have ha : anchored S a = anchored T a := by
      cases a with
      | none => rfl
      | some a => simp [anchored, hids]
    simp only [apply, ha, hids, hdi]
    split
    · exact ⟨by simp [hl], hd⟩
    · trivial
  | del i =>
    have hi : i ∉ B := avoid i (by simp [names])
    have hdi : (i ∈ S.dead) ↔ (i ∈ T.dead) := dead_iff ⟨hl, hd⟩ hi
    simp only [apply, hids, hdi]
    split
    · refine ⟨by simp [hl], ?_⟩
      intro j
      simp only [List.mem_cons]
      rw [hd j]
      constructor
      · rintro (h | h | h) <;> simp [h]
      · rintro (h | h | h) <;> simp [h]
    · split
      · exact ⟨hl, hd⟩
      · trivial
  | set i v =>
    have hi : i ∉ B := avoid i (by simp [names])
    have hdi : (i ∈ S.dead) ↔ (i ∈ T.dead) := dead_iff ⟨hl, hd⟩ hi
    simp only [apply, hids, hdi]
    split
    · exact ⟨by simp [hl], hd⟩
    · split
      · exact ⟨hl, hd⟩
      · trivial

omit [DecidableEq V] in
theorem run_sim (B : List Id) (os : List (Op V)) :
    ∀ (S T : St V), Sim B S T → (∀ o ∈ os, ∀ i ∈ names o, i ∉ B) →
      Rel B (run S os) (run T os) := by
  induction os with
  | nil => intro S T h _; exact h
  | cons o os ih =>
    intro S T h avoid
    have step := apply_sim B S T o h (avoid o (by simp))
    simp only [run]
    revert step
    cases apply S o <;> cases apply T o <;> intro step
    · trivial
    · exact absurd step id
    · exact absurd step id
    · exact ih _ _ step (fun o' ho' => avoid o' (by simp [ho']))

omit [DecidableEq V] in
/-- The renders of two outcomes alike: equal where both applied. -/
theorem rel_render {B : List Id} {x y : Option (St V)} (h : Rel B x y) :
    x.map render = y.map render := by
  cases x <;> cases y
  · rfl
  · exact absurd h id
  · exact absurd h id
  · exact congrArg some h.1

omit [DecidableEq V] in
/-- No later write is lost or duplicated: on the bare start of the field's render, any later ops
that name none of the items the born call retracted are refused exactly where the field's
documents refuse them, and render the same. -/
theorem bare_same (S : St V) (os : List (Op V)) (avoid : ∀ o ∈ os, ∀ i ∈ names o, i ∉ S.dead) :
    (run S os).map render = (run (start (render S)) os).map render ∧
      ((run S os).isSome = (run (start (render S)) os).isSome) := by
  have h : Sim S.dead S (start (render S)) := ⟨rfl, fun i => by simp [start]⟩
  have r := run_sim S.dead os S _ h avoid
  refine ⟨rel_render r, ?_⟩
  revert r
  cases run S os <;> cases run (start (render S)) os <;> intro r
  · rfl
  · exact absurd r id
  · exact absurd r id
  · rfl

/-- A state's ids are each held once: no live item is also retracted. -/
def Wf (s : St V) : Prop := ∀ i, i ∈ liveIds s → i ∉ s.dead

omit [DecidableEq V] in
/-- An id a later view shows is live in the render, so on a well-formed field it is none of the
born call's retracted ids: a later write names them only through ids it minted itself. -/
theorem viewed_avoids (S : St V) (hw : Wf S) (i : Id) (h : i ∈ liveIds S) : i ∉ S.dead :=
  hw i h

/-- At its smallest: item `⟨1, 5⟩` the born call inserted and kept, `⟨1, 6⟩` it inserted and
retracted. A later edit of `⟨1, 5⟩` and an insert after it render alike on the documents and on
the bare start. -/
example :
    let S : St Nat := ⟨[(⟨1, 5⟩, 7)], [⟨1, 6⟩]⟩
    let os : List (Op Nat) := [.set ⟨1, 5⟩ 8, .ins (some ⟨1, 5⟩) ⟨2, 0⟩ 9]
    (run S os).map render = (run (start (render S)) os).map render ∧
      (run (start (render S)) os).map render = some [(⟨1, 5⟩, 8), (⟨2, 0⟩, 9)] := by
  decide

/-! ## The ids a start keeps, and the indices it reserves -/

/-- The least index past every one an item of `r` names: the start's adoption, and every writer
after it, take theirs from here. -/
def reserve (r : List (Id × V)) : Nat := (r.map (·.1.slot)).foldr max 0 + 1

omit [DecidableEq V] in
theorem slot_le_fold (r : List (Id × V)) (p : Id × V) (hp : p ∈ r) :
    p.1.slot ≤ (r.map (·.1.slot)).foldr max 0 := by
  induction r with
  | nil => simp at hp
  | cons q r ih =>
    simp only [List.map_cons, List.foldr_cons]
    rcases List.mem_cons.mp hp with h | h
    · subst h; exact Nat.le_max_left _ _
    · exact Nat.le_trans (ih h) (Nat.le_max_right _ _)

omit [DecidableEq V] in
theorem slot_lt_reserve (r : List (Id × V)) (p : Id × V) (hp : p ∈ r) : p.1.slot < reserve r :=
  Nat.lt_succ_of_le (slot_le_fold r p hp)

omit [DecidableEq V] in
/-- An id minted at a reserved index or past it is none the start kept. -/
theorem minted_fresh (r : List (Id × V)) (i : Id) (h : reserve r ≤ i.slot) :
    i ∉ liveIds (start r) := by
  intro hi
  obtain ⟨p, hp, rfl⟩ := List.mem_map.mp hi
  exact absurd h (Nat.not_le.mpr (slot_lt_reserve r p hp))

omit [DecidableEq V] in
/-- An insert under a fresh id at a reserved index applies on the start. -/
theorem minted_applies (r : List (Id × V)) (i : Id) (v : V) (h : reserve r ≤ i.slot) :
    (apply (start r) (.ins none i v)).isSome := by
  have fresh : i ∉ liveIds (⟨r, []⟩ : St V) := minted_fresh r i h
  simp only [start] at fresh ⊢
  simp [apply, anchored, fresh]

/-- Unreserved, an adoption minting from the first index meets a kept id: the row's first item,
born under the insert's adoption at index 0, and an item the start mints there both claim
`⟨0, 0⟩`, and the insert is refused. -/
theorem unreserved_meets :
    apply (start [((⟨0, 0⟩ : Id), (1 : Nat))]) (.ins none ⟨0, 0⟩ 2) = none := by decide

/-! ## A start that re-mints by position

The alternative the design rejects: the start strips the `_id`s and mints each item again by its
position, under the adoption's index (`docs/spec/fields/merge.yaml, Born` as it stands for a value
naming no id). A later write naming an id it read is then refused, or lands on another item. -/

/-- The start re-minting each item at its position under index 0. -/
def stripStart (r : List (Id × V)) : St V :=
  ⟨(List.range r.length).zip (r.map (·.2)) |>.map (fun (k, v) => (⟨0, k⟩, v)), []⟩

/-- An edit of the item the device read as `⟨1, 5⟩` is refused. -/
theorem strip_refuses :
    apply (stripStart [((⟨1, 5⟩ : Id), (7 : Nat))]) (.set ⟨1, 5⟩ 8) = none ∧
      (apply (start [((⟨1, 5⟩ : Id), (7 : Nat))]) (.set ⟨1, 5⟩ 8)).map render =
        some [(⟨1, 5⟩, 8)] := by
  decide

/-- An edit of the item the device read as `⟨0, 0⟩`, the row's second item, lands on its first. -/
theorem strip_moves :
    (apply (stripStart [((⟨1, 5⟩ : Id), (7 : Nat)), (⟨0, 0⟩, 9)]) (.set ⟨0, 0⟩ 8)).map
        (fun s => (render s).map (·.2)) = some [8, 9] ∧
      (apply (start [((⟨1, 5⟩ : Id), (7 : Nat)), (⟨0, 0⟩, 9)]) (.set ⟨0, 0⟩ 8)).map
        (fun s => (render s).map (·.2)) = some [7, 8] := by
  decide

/-! ## The device's re-key (`docs/spec/fields/log.yaml, Unlanded`)

A device's unsent write keyed on its seed of the row's value pairs each seed item with the
started field's item of its id. Under the design the started field is the start of that value,
so each pairs with itself: the re-key moves no write. -/

/-- The started field's item an id of the seed pairs with: the one of that id, if any. -/
def pair (started : St V) (i : Id) : Option Id := (liveIds started).find? (· = i)

theorem find_self (l : List Id) (i : Id) (h : i ∈ l) : l.find? (· = i) = some i := by
  induction l with
  | nil => simp at h
  | cons q l ih =>
    by_cases hq : q = i
    · simp [hq]
    · have : i ∈ l := by
        rcases List.mem_cons.mp h with h | h
        · exact absurd h.symm hq
        · exact h
      simp [hq, ih this]

omit [DecidableEq V] in
theorem rekey_self (r : List (Id × V)) (i : Id) (h : i ∈ r.map (·.1)) :
    pair (start r) i = some i :=
  find_self _ i h

/-! ## The reads of a later call (`Embedded/Reads.lean`)

The born call's hold folds a born field's records over the head it builds (`Reads.born_head`) and
writes the render into the row; under the design it writes no document beside it. A later call's
check builds a bare field's head from the row: the start renders it unchanged
(`start_renders`). -/

open Embedded.Reads

variable {σ : Type} [DecidableEq σ] (rowOf : Nat → Nat)

/-- The head a later call's check builds: a bare field's is its row's value; any other field's is
read on the snapshot. -/
def laterHead (bare : Nat → Bool) (row s0 : Nat → σ) : Nat → σ :=
  fun f => if bare f then row f else s0 f

omit [DecidableEq σ] in
/-- Where a bare field's row holds what its documents would hold, the head a later call builds is
the snapshot's. -/
theorem later_head (bare : Nat → Bool) (row s0 : Nat → σ)
    (held : ∀ f, bare f = true → s0 f = row f) : laterHead bare row s0 = s0 := by
  funext f
  unfold laterHead
  split
  · next h => exact (held f h).symm
  · rfl

omit [DecidableEq σ] in
/-- The born call's hold writes into a born field's row the head its records reach, so a later
call reads of the bare field what the field's documents would hold. -/
theorem bare_after (born : Nat → Bool) (e s0 : Nat → σ)
    (unwritten : ∀ f, born (rowOf f) = true → s0 f = e f) (rs : List (Reads.Rec σ)) (f : Nat) :
    laterHead (fun g => born (rowOf g)) (heads (bornHead rowOf born e s0) rs) (heads s0 rs) f =
      heads s0 rs f := by
  rw [born_head rowOf born e s0 unwritten]
  unfold laterHead
  split <;> rfl

theorem bare_served (bare : Nat → Bool) (row s0 : Nat → σ)
    (held : ∀ f, bare f = true → s0 f = row f) (before : List (Reads.Rec σ)) (w : Wrote σ)
    (f : Nat) :
    served rowOf row (laterHead bare row s0) before before w f = ruled rowOf row s0 before w f := by
  rw [later_head bare row s0 held]
  exact served_ruled rowOf row s0 before w f

omit [DecidableEq σ] in
theorem bare_cross (bare : Nat → Bool) (row s0 : Nat → σ)
    (held : ∀ f, bare f = true → s0 f = row f) (before : List (Reads.Rec σ)) (r : Reads.Rec σ)
    (hr : r ∈ before) (w : Wrote σ) (f : Nat) (hf : f ∈ r.names) :
    ruled rowOf row (laterHead bare row s0) before w f = heads s0 before f := by
  rw [later_head bare row s0 held]
  exact cross_row rowOf row s0 before r hr w f hf

theorem bare_split (bare : Nat → Bool) (row s0 : Nat → σ)
    (held : ∀ f, bare f = true → s0 f = row f) (as bs : List (Reads.Rec σ)) (w : Wrote σ)
    (f : Nat) :
    served rowOf row (heads (laterHead bare row s0) as) bs (as ++ bs) w f =
      served rowOf row s0 (as ++ bs) (as ++ bs) w f := by
  rw [later_head bare row s0 held]
  exact served_split rowOf row s0 as bs w f

omit [DecidableEq σ] in
theorem bare_checked (bare : Nat → Bool) (row s0 : Nat → σ)
    (held : ∀ f, bare f = true → s0 f = row f) (ws : List (Wrote σ))
    (before : List (Reads.Rec σ)) (hb : ∀ r ∈ before, ∃ v ∈ ws, v.record = r) (w : Wrote σ)
    (hw : w ∈ ws) (f : Nat) :
    ruled rowOf row (checked rowOf row (laterHead bare row s0) ws) before w f =
      ruled rowOf row s0 before w f := by
  rw [later_head bare row s0 held]
  exact checked_ruled rowOf row s0 ws before hb w hw f

/-- A run begins handing no entry of a bare field: it reads as its row until a record moves it. -/
theorem bare_unhanded (bare : Nat → Bool) (row s0 : Nat → σ) (f : Nat) (h : bare f = true) :
    whole row (laterHead bare row s0) f = none := by
  simp [whole, entry, laterHead, h]

end Embedded.Bare
