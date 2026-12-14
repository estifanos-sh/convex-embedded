/-!
# A store names a row by the first id it met it under

The model of `docs/spec/storage/ids.md, First`. A row inserted where the deployment is not has two
ids for good: the one its device minted and the one the deployment's insert gave it (Convex picks a
row's id inside `insert` and takes none from the caller). A store meets a row in one of four ways
(`Event`): its own insert files it under the id it minted; a page brings it under its hosted id; a
room frame or a collaborative value brings it under its author's minted id; and a settlement, a
resolve answering an id the device minted, a page's unit landing naming the frame that placed the
row, or a feed answer files the pair. A store files the row under the first id it met it by
(`file`), and the pair refiles nothing (`step`): the one row a page and a frame both brought before
it stays under the id that came first, the placed copy folding into the landed row where the page
came first (`docs/spec/sync/peers.yaml, Placed`).

- A row filed under an id stays there, whatever arrives after (`name_stable`, `run_stable`), so
  `_id` is no stand-in that later swaps (`principles.yaml`, Deterministic).
- The inserting device reads the id it minted (`inserted_minted`), a device a page brought the row
  to first reads the hosted one (`landed_hosted`), and one a frame brought it to first reads its
  author's minted id (`placed_minted`); whichever of the two came after, and whenever the pair,
  changes neither (`first_kept`).
- Once the pair is filed, either id reaches the row (`paired_reaches`), and before it the id the
  row is filed under does (`filed_reaches`).
- The rule before, which refiled a row under its hosted id at its insert's settlement (`refile`),
  changed the inserting device's `_id` (`refiled_changes`).
-/

namespace Embedded.First

/-- A row's two ids: the one its inserting device minted, and the deployment's. -/
inductive Id where
  | minted (row : Nat)
  | hosted (row : Nat)
deriving DecidableEq, Repr

def Id.row : Id → Nat
  | .minted r => r
  | .hosted r => r

structure Store where
  /-- Each row the store holds, and the id it files the row under: the first entry for a row. -/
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
  /-- A page brings the row, under its hosted id. -/
  | land (row : Nat)
  /-- A room frame or a collaborative value brings the row, under its author's minted id. -/
  | place (row : Nat)
  /-- The row's pair arrives: its insert's settlement, a resolve's answer, a page's unit landing
  naming the frame that placed the row, or a feed's pair. -/
  | pair (row : Nat)
deriving DecidableEq, Repr

/-- Files row `r` under `i` unless the store files it already. -/
def file (s : Store) (r : Nat) (i : Id) : Store :=
  if (s.name r).isSome then s else { s with filed := (r, i) :: s.filed }

def paired (s : Store) (r : Nat) : Store :=
  if s.paired.contains r then s else { s with paired := r :: s.paired }

/-- First: a row is filed under the id it was met by, and the pair files the pair alone. -/
def step (s : Store) : Event → Store
  | .insert r => file s r (.minted r)
  | .land r => file s r (.hosted r)
  | .place r => file s r (.minted r)
  | .pair r => paired s r

def run (s : Store) (es : List Event) : Store := es.foldl step s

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
theorem name_stable (s : Store) (e : Event) (r : Nat) (i : Id) (h : s.name r = some i) :
    (step s e).name r = some i := by
  cases e with
  | insert r' => exact file_name s r r' _ _ h
  | land r' => exact file_name s r r' _ _ h
  | place r' => exact file_name s r r' _ _ h
  | pair r' =>
    show (paired s r').name r = some i
    rw [paired_name]
    exact h

/-- Whatever arrives after, a row filed under an id stays there. -/
theorem run_stable (es : List Event) (s : Store) (r : Nat) (i : Id) (h : s.name r = some i) :
    (run s es).name r = some i := by
  induction es generalizing s with
  | nil => exact h
  | cons e es ih => exact ih (step s e) (name_stable s e r i h)

theorem met (s : Store) (r : Nat) (i : Id) (h : s.name r = none) :
    (file s r i).name r = some i := by
  simp only [file, h, Option.isSome_none, Bool.false_eq_true, ite_false]
  simp [Store.name, List.lookup]

/-- The device that inserted a row reads the id it minted, for the store's life. -/
theorem inserted_minted (es : List Event) (r : Nat) :
    (run empty (.insert r :: es)).name r = some (.minted r) :=
  run_stable es _ r _ (met empty r _ rfl)

/-- A device a page brought the row to first reads its hosted id for the store's life. -/
theorem landed_hosted (es : List Event) (r : Nat) :
    (run empty (.land r :: es)).name r = some (.hosted r) :=
  run_stable es _ r _ (met empty r _ rfl)

/-- A device a room frame or a collaborative value brought the row to first reads its author's
minted id, for the store's life. -/
theorem placed_minted (es : List Event) (r : Nat) :
    (run empty (.place r :: es)).name r = some (.minted r) :=
  run_stable es _ r _ (met empty r _ rfl)

/-- A device a page and a frame both brought the row to reads the id that came first, the pair
refiling neither: the hosted id where the page came first, the minted id where the frame did. -/
theorem first_kept (es : List Event) :
    (run empty (.land 0 :: .place 0 :: .pair 0 :: es)).name 0 = some (.hosted 0) ∧
      (run empty (.place 0 :: .land 0 :: .pair 0 :: es)).name 0 = some (.minted 0) :=
  ⟨landed_hosted (.place 0 :: .pair 0 :: es) 0, placed_minted (.land 0 :: .pair 0 :: es) 0⟩

theorem paired_kept (s : Store) (e : Event) (r : Nat) (h : s.paired.contains r = true) :
    (step s e).paired.contains r = true := by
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

/-- The settlement of this device's insert: the row keeps its minted id, and its hosted id reaches
it as well. -/
theorem settled_both (es : List Event) (r : Nat) :
    let s := run empty (.insert r :: .pair r :: es)
    s.name r = some (.minted r) ∧ s.reach (.minted r) = true ∧ s.reach (.hosted r) = true := by
  have hn := inserted_minted (.pair r :: es) r
  have hp : (run empty (.insert r :: .pair r :: es)).paired.contains r = true := by
    have h0 : (step (step empty (.insert r)) (.pair r)).paired.contains r = true := by
      simp [step, paired, file, empty, Store.name]
    show (run (step (step empty (.insert r)) (.pair r)) es).paired.contains r = true
    clear hn
    generalize step (step empty (.insert r)) (.pair r) = s at h0
    induction es generalizing s with
    | nil => exact h0
    | cons e es ih => exact ih (step s e) (paired_kept s e r h0)
  exact ⟨hn, (paired_reaches _ r _ hn hp).1, (paired_reaches _ r _ hn hp).2⟩

/-- The rule before: an insert's settlement refiled its row under the hosted id. -/
def refile (s : Store) : Event → Store
  | .pair r =>
    match s.name r with
    | some (.minted _) =>
      { s with filed := (r, .hosted r) :: s.filed.filter (·.1 != r), paired := r :: s.paired }
    | _ => paired s r
  | e => step s e

/-- Under it, the inserting device's `_id` changed at the settlement. -/
theorem refiled_changes :
    (([.insert 0] : List Event).foldl refile empty).name 0 = some (.minted 0) ∧
      (([.insert 0, .pair 0] : List Event).foldl refile empty).name 0 = some (.hosted 0) := by
  decide

end Embedded.First
