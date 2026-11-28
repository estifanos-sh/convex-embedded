/-!
# A naming renamed in place (`docs/spec/sync/peers.yaml, Indexed`; `docs/spec/fields/ids.yaml, Named`)

A member's writer the field's dictionary has not indexed is held under one index past every index
the dictionary gives, `2^31 + m`. The answer that names it puts every key and id the member holds
under that index as the dictionary's index `r`. This model asks when renaming the view's keys
where they stand equals folding every pending record again with its keys renamed.

A key is its position, its author and its offset, compared in that order (`El::At` breaks a
position tie by author; the offset orders one run's chars). The view is the sorted list a fold of
the keys builds by insertion, an insert of a key already held being no work (`chunk/text.rs`).
`rename_fold` proves the rename and the fold commute whenever the rename keeps the order of every
pair of keys held (`Keeps`). `indexed_keeps` gives the case Indexed's landing order makes: every
indexed author the member holds is below `r` (a head carrying a writer the deployment admitted
after this one names this one in the same answer), the writer's own landed chars precede its
pending ones in each run, and every other unindexed author sorts above the renamed one. What is
left is `tie_moves`: two writers whose keys tie at one position and whose order the naming turns
(on a member, two members still unindexed, the one of the higher place named first), where the
renamed view is out of key order; put back in order (`resort`, a fold of the view's own keys) it
is the fold of every record again (`tie_sorted`), which shows the same move: the order the
deployment's fold gives once it indexes both.
-/

namespace Embedded.Named

/-- A key: position, author, offset. -/
abbrev Key := Nat × Nat × Nat

def lt (a b : Key) : Bool :=
  a.1 < b.1 || (a.1 == b.1 && (a.2.1 < b.2.1 || (a.2.1 == b.2.1 && a.2.2 < b.2.2)))

/-- An insert into a view in key order; a key held already is no work. -/
def ins (k : Key) : List Key → List Key
  | [] => [k]
  | x :: xs => if lt k x then k :: x :: xs else if lt x k then x :: ins k xs else x :: xs

/-- The view a fold of `ks` over `view` leaves. -/
def fold (ks : List Key) (view : List Key) : List Key := ks.foldl (fun v k => ins k v) view

/-- Author `from` put as `to`. -/
def ren (src dst : Nat) (k : Key) : Key := (k.1, if k.2.1 = src then dst else k.2.1, k.2.2)

/-- The rename keeps the order of every pair of keys of `s`, either way round. -/
def Keeps (f : Key → Key) (s : List Key) : Prop :=
  ∀ a ∈ s, ∀ b ∈ s, lt a b = lt (f a) (f b)

theorem ins_mem {k x : Key} {v : List Key} (h : x ∈ ins k v) : x = k ∨ x ∈ v := by
  induction v with
  | nil => simp [ins] at h; exact .inl h
  | cons y ys ih =>
    simp only [ins] at h
    split at h
    · simp at h; rcases h with h | h | h <;> simp [h]
    · split at h
      · simp at h
        rcases h with h | h
        · exact .inr (by simp [h])
        · rcases ih h with h | h
          · exact .inl h
          · exact .inr (by simp [h])
      · exact .inr h

theorem ins_map (f : Key → Key) (k : Key) (v : List Key) (h : Keeps f (k :: v)) :
    (ins k v).map f = ins (f k) (v.map f) := by
  induction v with
  | nil => simp [ins]
  | cons x xs ih =>
    have kx := h k (by simp) x (by simp)
    have xk := h x (by simp) k (by simp)
    have rest : Keeps f (k :: xs) := fun a ha b hb =>
      h a (by simp at ha ⊢; rcases ha with ha | ha <;> simp [ha]) b
        (by simp at hb ⊢; rcases hb with hb | hb <;> simp [hb])
    simp only [ins, List.map]
    rw [← kx, ← xk]
    split
    · simp
    · split
      · simp [ih rest]
      · simp

theorem fold_mem {x : Key} {ks v : List Key} (h : x ∈ fold ks v) : x ∈ ks ∨ x ∈ v := by
  induction ks generalizing v with
  | nil => exact .inr h
  | cons k ks ih =>
    simp only [fold, List.foldl] at h
    rcases ih h with h | h
    · exact .inl (by simp [h])
    · rcases ins_mem h with h | h
      · exact .inl (by simp [h])
      · exact .inr h

/-- docs/spec/sync/peers.yaml, Indexed: renamed where it stands, the view equals the fold of
every record again with its keys renamed, whenever the rename keeps the order of the keys held. -/
theorem rename_fold (f : Key → Key) (ks v : List Key) (h : Keeps f (ks ++ v)) :
    (fold ks v).map f = fold (ks.map f) (v.map f) := by
  induction ks generalizing v with
  | nil => rfl
  | cons k ks ih =>
    simp only [fold, List.foldl, List.map]
    have hv : Keeps f (ks ++ ins k v) := fun a ha b hb => by
      have m : ∀ x, x ∈ ks ++ ins k v → x ∈ k :: ks ++ v := fun x hx => by
        simp at hx ⊢
        rcases hx with hx | hx
        · simp [hx]
        · rcases ins_mem hx with hx | hx <;> simp [hx]
      exact h a (m a ha) b (m b hb)
    have hk : Keeps f (k :: v) := fun a ha b hb =>
      h a (by simp at ha ⊢; rcases ha with ha | ha <;> simp [ha])
        b (by simp at hb ⊢; rcases hb with hb | hb <;> simp [hb])
    have := ih (ins k v) hv
    simp only [fold] at this
    rw [this, ins_map f k v hk]

/-- What Indexed's landing order leaves the member holding when it names `src` as `dst`: every
other author is below `dst` (indexed before it) or above `src` (unindexed, a member of higher
place or the own unindexed writer), and where `dst`'s landed chars and `src`'s pending ones share
a position they are one run, the landed first. -/
def Landed (src dst : Nat) (s : List Key) : Prop :=
  dst < src ∧
  (∀ a ∈ s, a.2.1 ≠ src → a.2.1 ≠ dst → a.2.1 < dst ∨ src < a.2.1) ∧
  ∀ a ∈ s, ∀ b ∈ s, a.2.1 = dst → b.2.1 = src → a.1 = b.1 → a.2.2 < b.2.2

theorem indexed_keeps (src dst : Nat) (s : List Key) (h : Landed src dst s) :
    Keeps (ren src dst) s := by
  obtain ⟨lo, apart, run⟩ := h
  intro a ha b hb
  obtain ⟨p, x, o⟩ := a
  obtain ⟨q, y, u⟩ := b
  have ax := apart _ ha
  have by_ := apart _ hb
  have ab := run _ ha _ hb
  have ba := run _ hb _ ha
  dsimp only at ax by_ ab ba
  simp only [lt, ren]
  apply Bool.eq_iff_iff.mpr
  simp only [Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
  split <;> split <;> omega

/-! ## What the rename moves: two unindexed members tied at one position

Indexes below 100 are the dictionary's, `100 + m` member `m` unindexed. Members 1 and 2 minted
at position 5, unindexed both; the dictionary names member 2 first, as 3. Renamed where they
stand, the keys are out of order; the fold of every record again puts member 2's first, and so
does the deployment's fold once it indexes member 1 past 3. -/

def tied : List Key := fold [(5, 101, 0), (5, 102, 0)] []

theorem tie_moves :
    tied = [(5, 101, 0), (5, 102, 0)] ∧
    tied.map (ren 102 3) = [(5, 101, 0), (5, 3, 0)] ∧
    fold ([(5, 101, 0), (5, 102, 0)].map (ren 102 3)) [] = [(5, 3, 0), (5, 101, 0)] ∧
    fold ([(5, 101, 0), (5, 102, 0)].map (ren 101 4 ∘ ren 102 3)) [] = [(5, 3, 0), (5, 4, 0)] := by
  decide

/-- The view's keys put back in key order. -/
def resort (v : List Key) : List Key := fold v []

/-- Renamed where they stand and put back in order, the tied keys are the fold of every record
again with its keys renamed. -/
theorem tie_sorted :
    resort (tied.map (ren 102 3)) = fold ([(5, 101, 0), (5, 102, 0)].map (ren 102 3)) [] := by
  decide

/-- Member 1 named first keeps the order: the rename and the fold agree. -/
theorem tie_kept :
    tied.map (ren 101 3) = fold ([(5, 101, 0), (5, 102, 0)].map (ren 101 3)) [] := by
  decide

/-- The writer's own landed chars and its pending ones are one run once named: the rename puts
them in one run in offset order, as the fold does. -/
theorem own_run :
    (fold [(5, 100, 3)] [(5, 2, 0), (5, 2, 1)]).map (ren 100 2) =
      fold ([(5, 100, 3)].map (ren 100 2)) ([(5, 2, 0), (5, 2, 1)].map (ren 100 2)) := by
  decide

end Embedded.Named
