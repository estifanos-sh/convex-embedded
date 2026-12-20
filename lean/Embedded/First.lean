/-!
# Every store names a row by its lineage

The model of `docs/spec/storage/ids.md, First`. A row inserted where the deployment is not has two
ids for good: the one its device minted and the one the deployment's insert gave it (Convex picks a
row's id inside `insert` and takes none from the caller). Its lineage is the minted one; a row the
deployment inserted has only its hosted id, which is its lineage (`docs/spec/fields/lineage.yaml`).
A row carries its lineage, so whichever way a store meets it (`Event`), its own insert, a page, a
room frame or a collaborative value, the store files it under that lineage (`step`), and a pair only
lets the other id reach it.

- The id a store files a row under never changes, whatever arrives after (`name_stable`,
  `run_stable`), so `_id` is no stand-in that later swaps (`principles.yaml`, Deterministic).
- Every store that holds a row files it under one id, its lineage, whatever events brought it and
  in whatever order (`agree`): the inserting device, a device a page brought it to and one a frame
  brought it to read the same `_id` (`inserted_lineage`, `landed_lineage`, `placed_lineage`).
- Once the pair is filed, either id reaches the row (`paired_reaches`), and before it the id the
  row is filed under does (`filed_reaches`).
- The rule before, which filed a row under the first id a store met it by (`firstStep`), let two
  stores file one row under two ids (`first_disagrees`); the one before that, which refiled a row
  under its hosted id at its insert's settlement (`refile`), changed the inserting device's `_id`
  (`refiled_changes`).
-/

namespace Embedded.First

/-- A row's ids: the one its inserting device minted, and the deployment's. -/
inductive Id where
  | minted (row : Nat)
  | hosted (row : Nat)
deriving DecidableEq, Repr

def Id.row : Id → Nat
  | .minted r => r
  | .hosted r => r

/-- Each row's lineage: its minted id where a replica inserted it, its hosted id where the
deployment did. A row carries it on every way it travels. -/
abbrev Lineage := (row : Nat) → { i : Id // i.row = row }

structure Store where
  /-- Each row the store holds, and the id it files the row under. -/
  filed : List (Nat × Id)
  /-- The rows whose pair the store holds. -/
  paired : List Nat
deriving DecidableEq, Repr

def empty : Store := ⟨[], []⟩

/-- The id the store files row `r` under, the row's `_id` on this device. -/
def Store.name (s : Store) (r : Nat) : Option Id := s.filed.lookup r

inductive Event where
  /-- This device inserts the row. -/
  | insert (row : Nat)
  /-- A page brings the row, with its lineage. -/
  | land (row : Nat)
  /-- A room frame or a collaborative value brings the row, under its lineage. -/
  | place (row : Nat)
  /-- The row's pair arrives: its insert's settlement, or a feed's or snapshot's pair. -/
  | pair (row : Nat)
deriving DecidableEq, Repr

/-- Files row `r` under `i` unless the store files it already. -/
def file (s : Store) (r : Nat) (i : Id) : Store :=
  if (s.name r).isSome then s else { s with filed := (r, i) :: s.filed }

def paired (s : Store) (r : Nat) : Store :=
  if s.paired.contains r then s else { s with paired := r :: s.paired }

/-- First: a row is filed under its lineage, and the pair files the pair alone. -/
def step (l : Lineage) (s : Store) : Event → Store
  | .insert r => file s r (l r).1
  | .land r => file s r (l r).1
  | .place r => file s r (l r).1
  | .pair r => paired s r

def run (l : Lineage) (s : Store) (es : List Event) : Store := es.foldl (step l) s

/-- An id reaches the row it names when the store files the row under it, or under the other id
of a pair the store holds. -/
def Store.reach (s : Store) (i : Id) : Bool :=
  match s.name i.row with
  | some j => j == i || s.paired.contains i.row
  | none => false

theorem file_name (s : Store) (r r' : Nat) (i j : Id) (h : s.name r = some i) :
    (file s r' j).name r = some i := by
  unfold file
  split
  · exact h
  · rename_i hn
    simp only [Store.name, List.lookup] at h ⊢
    by_cases hr : r = r'
    · subst hr
      simp [Store.name, h] at hn
    · have hb : (r == r') = false := beq_false_of_ne hr
      simp [hb, h]

theorem file_paired (s : Store) (r' : Nat) (j : Id) : (file s r' j).paired = s.paired := by
  unfold file
  split <;> rfl

theorem paired_name (s : Store) (r' r : Nat) : (paired s r').name r = s.name r := by
  unfold paired
  split <;> rfl

/-- A row filed under an id stays there. -/
theorem name_stable (l : Lineage) (s : Store) (e : Event) (r : Nat) (i : Id)
    (h : s.name r = some i) : (step l s e).name r = some i := by
  cases e with
  | insert r' => exact file_name s r r' _ _ h
  | land r' => exact file_name s r r' _ _ h
  | place r' => exact file_name s r r' _ _ h
  | pair r' =>
    show (paired s r').name r = some i
    rw [paired_name]
    exact h

/-- Whatever arrives after, a row filed under an id stays there. -/
theorem run_stable (l : Lineage) (es : List Event) (s : Store) (r : Nat) (i : Id)
    (h : s.name r = some i) : (run l s es).name r = some i := by
  induction es generalizing s with
  | nil => exact h
  | cons e es ih => exact ih (step l s e) (name_stable l s e r i h)

theorem met (s : Store) (r : Nat) (i : Id) (h : s.name r = none) :
    (file s r i).name r = some i := by
  simp only [file, h, Option.isSome_none, Bool.false_eq_true, ite_false]
  simp [Store.name, List.lookup]

/-- Every id a store files is the lineage of the row it files: the invariant `agree` rests on. -/
def Store.lineaged (l : Lineage) (s : Store) : Prop :=
  ∀ r i, s.name r = some i → i = (l r).1

theorem file_lineaged (l : Lineage) (s : Store) (r : Nat) (h : s.lineaged l) :
    (file s r (l r).1).lineaged l := by
  intro r' i hi
  unfold file at hi
  split at hi
  · exact h r' i hi
  · simp only [Store.name, List.lookup] at hi
    by_cases hr : r' = r
    · subst hr
      simp at hi
      exact hi.symm
    · have hb : (r' == r) = false := beq_false_of_ne hr
      simp only [hb] at hi
      exact h r' i hi

theorem step_lineaged (l : Lineage) (s : Store) (e : Event) (h : s.lineaged l) :
    (step l s e).lineaged l := by
  cases e with
  | insert r | land r | place r => exact file_lineaged l s r h
  | pair r =>
    intro r' i hi
    exact h r' i (by rw [← paired_name s r r']; exact hi)

theorem run_lineaged (l : Lineage) (es : List Event) (s : Store) (h : s.lineaged l) :
    (run l s es).lineaged l := by
  induction es generalizing s with
  | nil => exact h
  | cons e es ih => exact ih (step l s e) (step_lineaged l s e h)

theorem empty_lineaged (l : Lineage) : empty.lineaged l := by
  intro r i hi
  simp [empty, Store.name] at hi

/-- Any two stores that hold a row file it under one id, its lineage, whatever events brought it
to each and in whatever order. -/
theorem agree (l : Lineage) (es fs : List Event) (r : Nat) (i j : Id)
    (hi : (run l empty es).name r = some i) (hj : (run l empty fs).name r = some j) : i = j := by
  rw [run_lineaged l es empty (empty_lineaged l) r i hi,
    run_lineaged l fs empty (empty_lineaged l) r j hj]

/-- The device that inserted a row reads its lineage, the id it minted, for the store's life. -/
theorem inserted_lineage (l : Lineage) (es : List Event) (r : Nat) :
    (run l empty (.insert r :: es)).name r = some (l r).1 :=
  run_stable l es _ r _ (met empty r _ rfl)

/-- A device a page brought the row to first reads its lineage, for the store's life. -/
theorem landed_lineage (l : Lineage) (es : List Event) (r : Nat) :
    (run l empty (.land r :: es)).name r = some (l r).1 :=
  run_stable l es _ r _ (met empty r _ rfl)

/-- A device a room frame or a collaborative value brought the row to first reads its lineage,
for the store's life. -/
theorem placed_lineage (l : Lineage) (es : List Event) (r : Nat) :
    (run l empty (.place r :: es)).name r = some (l r).1 :=
  run_stable l es _ r _ (met empty r _ rfl)

theorem paired_kept (l : Lineage) (s : Store) (e : Event) (r : Nat)
    (h : s.paired.contains r = true) : (step l s e).paired.contains r = true := by
  cases e with
  | insert r' | land r' | place r' =>
    show (file s r' _).paired.contains r = true
    rw [file_paired]
    exact h
  | pair r' =>
    show (paired s r').paired.contains r = true
    unfold paired
    have hm : r ∈ s.paired := by simpa using h
    split
    · exact h
    · simp [hm]

/-- The row's own id reaches it, paired or not. -/
theorem filed_reaches (s : Store) (r : Nat) (i : Id) (hr : i.row = r) (h : s.name r = some i) :
    s.reach i = true := by
  subst hr
  simp [Store.reach, h]

/-- Once the pair is filed, both ids reach the row, whichever it is filed under. -/
theorem paired_reaches (s : Store) (r : Nat) (i : Id) (h : s.name r = some i)
    (hp : s.paired.contains r = true) :
    s.reach (.minted r) = true ∧ s.reach (.hosted r) = true := by
  have hm : r ∈ s.paired := by simpa using hp
  simp [Store.reach, Id.row, h, hm]

/-- The rule before: a store filed a row under the first id it met it by, a page bringing the
hosted id and a frame its author's minted id. -/
def firstStep (s : Store) : Event → Store
  | .insert r => file s r (.minted r)
  | .land r => file s r (.hosted r)
  | .place r => file s r (.minted r)
  | .pair r => paired s r

/-- Under it, a device a page brought the row to first and one a frame brought it to first file
one replica-inserted row under two ids. -/
theorem first_disagrees :
    (([.land 0, .place 0, .pair 0] : List Event).foldl firstStep empty).name 0 = some (.hosted 0) ∧
      (([.place 0, .land 0, .pair 0] : List Event).foldl firstStep empty).name 0 =
        some (.minted 0) := by
  decide

/-- The rule before that: an insert's settlement refiled its row under the hosted id. -/
def refile (s : Store) : Event → Store
  | .pair r =>
    match s.name r with
    | some (.minted _) =>
      { s with filed := (r, .hosted r) :: s.filed.filter (·.1 != r), paired := r :: s.paired }
    | _ => paired s r
  | e => firstStep s e

/-- Under it, the inserting device's `_id` changed at the settlement. -/
theorem refiled_changes :
    (([.insert 0] : List Event).foldl refile empty).name 0 = some (.minted 0) ∧
      (([.insert 0, .pair 0] : List Event).foldl refile empty).name 0 = some (.hosted 0) := by
  decide

end Embedded.First
