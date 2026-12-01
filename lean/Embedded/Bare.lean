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
- The born call's judge gives its pusher, which no dictionary indexes, one past the index the
  first state adopts the inserted value under (`bareIndex`), past every id that value names
  (`bare_fresh`), so the start of the row reserves at most two indices past the inserted value's
  and the index an unindexed writer is judged at stays past every one a head holds
  (`bare_below`). The device holds its own items under the index it reads itself at while
  unindexed; respelled by any injective map of ids (`swap_inj`), its fold of the same records is
  the deployment's (`apply_map`, `run_map`), so its render's digest is the row's
  (`bare_spelled`), and its re-key pairs each of its items with the row's of the respelled id,
  none by value (`rekey_spelled`).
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

/-! ## The index the born call judges its pusher at (`bare_below`)

No dictionary of a born field indexes its pusher, and none will: the field keeps no document. Its
judge gives the pusher the index one past `a`, the one the first state adopts the inserted value
under, itself past every index the value's ids name. Every live id of what the call's records
leave is then at most that index, so the start of the row reserves at most two indices past the
inserted value's: the index an unindexed writer of a field with a dictionary is judged at stays
past every one a head holds. -/

/-- The index the born call's judge gives its pusher. -/
def bareIndex (a : Nat) : Nat := a + 1

/-- Every live item's index at most `m`. -/
def Below (m : Nat) (s : St V) : Prop := ∀ p ∈ s.live, p.1.slot ≤ m

omit [DecidableEq V] in
theorem insAfter_mem (x p : Id × V) :
    ∀ (a : Option Id) (l : List (Id × V)), p ∈ insAfter x a l → p = x ∨ p ∈ l
  | none, l, h => by
    simp only [insAfter, List.mem_cons] at h
    exact h
  | some _, [], h => by
    simp only [insAfter, List.mem_cons, List.not_mem_nil, or_false] at h
    exact Or.inl h
  | some a, y :: ys, h => by
    simp only [insAfter] at h
    split at h
    · simp only [List.mem_cons] at h
      rcases h with h | h | h
      · exact Or.inr (by simp [h])
      · exact Or.inl h
      · exact Or.inr (by simp [h])
    · simp only [List.mem_cons] at h
      rcases h with h | h
      · exact Or.inr (by simp [h])
      · rcases insAfter_mem x p (some a) ys h with h | h
        · exact Or.inl h
        · exact Or.inr (by simp [h])

omit [DecidableEq V] in
theorem apply_below (m : Nat) (s t : St V) (o : Op V) (hs : Below m s)
    (ho : ∀ a i v, o = .ins a i v → i.slot ≤ m) (h : apply s o = some t) : Below m t := by
  cases o with
  | ins a i v =>
    simp only [apply] at h
    split at h
    · injection h with h
      subst h
      intro p hp
      rcases insAfter_mem (i, v) p a s.live hp with rfl | hp
      · exact ho a i v rfl
      · exact hs p hp
    · cases h
  | del i =>
    simp only [apply] at h
    split at h
    · injection h with h
      subst h
      intro p hp
      exact hs p (List.mem_filter.mp hp).1
    · split at h
      · injection h with h
        subst h
        exact hs
      · cases h
  | set i v =>
    simp only [apply] at h
    split at h
    · injection h with h
      subst h
      intro p hp
      obtain ⟨q, hq, rfl⟩ := List.mem_map.mp hp
      split
      · next he => exact he ▸ hs q hq
      · exact hs q hq
    · split at h
      · injection h with h
        subst h
        exact hs
      · cases h

omit [DecidableEq V] in
theorem run_below (m : Nat) (os : List (Op V))
    (ho : ∀ o ∈ os, ∀ a i v, o = .ins a i v → i.slot ≤ m) :
    ∀ (s t : St V), Below m s → run s os = some t → Below m t := by
  induction os with
  | nil =>
    intro s t hs h
    simp only [run] at h
    injection h with h
    exact h ▸ hs
  | cons o os ih =>
    intro s t hs h
    simp only [run] at h
    revert h
    cases happ : apply s o with
    | none => intro h; cases h
    | some s' =>
      intro h
      exact ih (fun o' ho' => ho o' (by simp [ho'])) s' t
        (apply_below m s s' o hs (ho o (by simp)) happ) h

theorem fold_le (xs : List Nat) (m : Nat) (h : ∀ x ∈ xs, x ≤ m) : xs.foldr max 0 ≤ m := by
  induction xs with
  | nil => exact Nat.zero_le m
  | cons x xs ih =>
    simp only [List.foldr_cons]
    exact Nat.max_le.mpr ⟨h x (by simp), ih (fun y hy => h y (by simp [hy]))⟩

omit [DecidableEq V] in
/-- The born call's records, each insert under the index its judge gave the pusher, leave every
live id at most that index, so the start of the row reserves at most two past `a`. -/
theorem bare_below (r : List (Id × V)) (a : Nat) (hr : ∀ p ∈ r, p.1.slot ≤ a)
    (os : List (Op V)) (hins : ∀ o ∈ os, ∀ x i v, o = .ins x i v → i.slot = bareIndex a)
    (s : St V) (h : run (start r) os = some s) : reserve (render s) ≤ a + 2 := by
  have below : Below (bareIndex a) s :=
    run_below (bareIndex a) os
      (fun o ho x i v e => Nat.le_of_eq (hins o ho x i v e))
      (start r) s (fun p hp => Nat.le_succ_of_le (hr p hp)) h
  unfold reserve
  have := fold_le ((render s).map (·.1.slot)) (bareIndex a) (by
    intro x hx
    obtain ⟨p, hp, rfl⟩ := List.mem_map.mp hx
    exact below p hp)
  unfold bareIndex at this
  omega

omit [DecidableEq V] in
/-- The pusher's index is past every one the inserted value names and the adoption's. -/
theorem bare_fresh (r : List (Id × V)) (a : Nat) (hr : ∀ p ∈ r, p.1.slot ≤ a) (i : Id)
    (h : i.slot = bareIndex a) : i ∉ liveIds (start r) := by
  intro hi
  obtain ⟨p, hp, rfl⟩ := List.mem_map.mp hi
  have := hr p hp
  unfold bareIndex at h
  omega

/-! ## The device's spelling (`bare_spelled`, `rekey_spelled`)

The device holds its own items under the index it reads its own writer at while no dictionary
gave it one (`UNINDEXED`); the deployment's judge holds them under `bareIndex a`. Respelled by an
injective map of ids (one swapping the two indices), the device's fold of the same records is
the deployment's: each op applies or is refused alike and renders the same, so the digest the
device takes of its render, respelled, is the row's; and its re-key pairs each of its items with
the row's of the respelled id. -/

/-- A map of ids that names no two alike. -/
def Inj (f : Id → Id) : Prop := ∀ a b, f a = f b → a = b

/-- An op with its ids respelled. -/
def mapOp (f : Id → Id) : Op V → Op V
  | .ins a i v => .ins (a.map f) (f i) v
  | .del i => .del (f i)
  | .set i v => .set (f i) v

/-- A state with its ids respelled. -/
def mapSt (f : Id → Id) (s : St V) : St V :=
  ⟨s.live.map (fun p => (f p.1, p.2)), s.dead.map f⟩

theorem mem_map_inj {f : Id → Id} (hf : Inj f) (l : List Id) (i : Id) :
    f i ∈ l.map f ↔ i ∈ l := by
  constructor
  · intro h
    obtain ⟨j, hj, e⟩ := List.mem_map.mp h
    exact hf j i e ▸ hj
  · intro h
    exact List.mem_map.mpr ⟨i, h, rfl⟩

omit [DecidableEq V] in
theorem liveIds_map (f : Id → Id) (s : St V) : liveIds (mapSt f s) = (liveIds s).map f := by
  simp [liveIds, mapSt, List.map_map, Function.comp_def]

omit [DecidableEq V] in
theorem insAfter_map {f : Id → Id} (hf : Inj f) (x : Id × V) :
    ∀ (a : Option Id) (l : List (Id × V)),
      insAfter (f x.1, x.2) (a.map f) (l.map (fun p => (f p.1, p.2))) =
        (insAfter x a l).map (fun p => (f p.1, p.2))
  | none, l => by simp [insAfter]
  | some _, [] => by simp [insAfter]
  | some a, y :: ys => by
    simp only [Option.map_some, List.map_cons, insAfter]
    by_cases hy : y.1 = a
    · have : f y.1 = f a := by rw [hy]
      simp [hy]
    · have : ¬ f y.1 = f a := fun e => hy (hf _ _ e)
      have ih := insAfter_map hf x (some a) ys
      simp only [Option.map_some] at ih
      simp only [this, hy, ite_false, List.map_cons, ih]

omit [DecidableEq V] in
theorem apply_map {f : Id → Id} (hf : Inj f) (s : St V) (o : Op V) :
    apply (mapSt f s) (mapOp f o) = (apply s o).map (mapSt f) := by
  have hlive : ∀ i, (f i ∈ liveIds (mapSt f s)) = (i ∈ liveIds s) := fun i => by
    rw [liveIds_map]; exact propext (mem_map_inj hf _ _)
  have hdead : ∀ i, (f i ∈ (mapSt f s).dead) = (i ∈ s.dead) := fun i =>
    propext (mem_map_inj hf _ _)
  cases o with
  | ins a i v =>
    have ha : anchored (mapSt f s) (a.map f) = anchored s a := by
      cases a with
      | none => rfl
      | some a => simp only [anchored, Option.map_some, hlive]
    simp only [mapOp, apply, ha, hlive, hdead]
    split
    · simp only [Option.map_some, mapSt, Option.some.injEq, St.mk.injEq, and_true]
      exact insAfter_map hf (i, v) a s.live
    · rfl
  | del i =>
    simp only [mapOp, apply, hlive, hdead]
    split
    · simp only [Option.map_some, mapSt, Option.some.injEq, St.mk.injEq, List.map_cons,
        and_true]
      rw [List.filter_map]
      congr 1
      apply List.filter_congr
      intro p _
      simp only [Function.comp_apply]
      by_cases hp : p.1 = i
      · simp [hp]
      · have : ¬ f p.1 = f i := fun e => hp (hf _ _ e)
        rw [Bool.eq_iff_iff]
        simp only [bne_iff_ne, ne_eq, hp, this, not_false_eq_true]
    · split
      · rfl
      · rfl
  | set i v =>
    simp only [mapOp, apply, hlive, hdead]
    split
    · simp only [Option.map_some, mapSt, Option.some.injEq, St.mk.injEq, List.map_map,
        and_true]
      apply List.map_congr_left
      intro p _
      simp only [Function.comp_apply]
      by_cases hp : p.1 = i
      · simp [hp]
      · have : ¬ f p.1 = f i := fun e => hp (hf _ _ e)
        simp [hp, this]
    · split
      · rfl
      · rfl

omit [DecidableEq V] in
theorem run_map {f : Id → Id} (hf : Inj f) (os : List (Op V)) :
    ∀ (s : St V), run (mapSt f s) (os.map (mapOp f)) = (run s os).map (mapSt f) := by
  induction os with
  | nil => intro s; rfl
  | cons o os ih =>
    intro s
    simp only [List.map_cons, run, apply_map hf]
    cases apply s o with
    | none => rfl
    | some s' => exact ih s'

omit [DecidableEq V] in
/-- The device's fold of its records, respelled, is the deployment's: refused alike, and its
render, respelled, is the row the bare hold wrote, so their digests agree. -/
theorem bare_spelled {f : Id → Id} (hf : Inj f) (s : St V) (os : List (Op V)) :
    (run (mapSt f s) (os.map (mapOp f))).map render =
      (run s os).map (fun t => (render t).map (fun p => (f p.1, p.2))) := by
  rw [run_map hf]
  cases run s os <;> rfl

omit [DecidableEq V] in
/-- The device's re-key onto the start of the respelled render pairs each of its items with the
row's of the respelled id: none by value. -/
theorem rekey_spelled (f : Id → Id) (r : List (Id × V)) (i : Id) (h : i ∈ r.map (·.1)) :
    pair (start (r.map (fun p => (f p.1, p.2)))) (f i) = some (f i) := by
  apply rekey_self
  obtain ⟨p, hp, rfl⟩ := List.mem_map.mp h
  exact List.mem_map.mpr ⟨(f p.1, p.2), List.mem_map.mpr ⟨p, hp, rfl⟩, rfl⟩

/-- The two indices swapped: the device's `UNINDEXED` and the judge's. -/
def swap (o b : Nat) (d : Id) : Id :=
  if d.slot = o then ⟨b, d.counter⟩ else if d.slot = b then ⟨o, d.counter⟩ else d

theorem swap_inj (o b : Nat) : Inj (swap o b) := by
  intro x y h
  cases x with
  | mk xs xc =>
    cases y with
    | mk ys yc =>
      simp only [swap] at h
      split at h <;> split at h <;> (try split at h) <;> (try split at h) <;>
        simp only [Id.mk.injEq] at h <;> simp only [Id.mk.injEq] <;> omega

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
