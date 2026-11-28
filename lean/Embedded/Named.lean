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

/-! ## A fold over any key order

`ins`, `fold` and `rename_fold` read the order only through `lt`, so they hold of the key format
the code spells today (`Key`) and of the tie-keyed one below (`Tied`) alike. -/

section Order

variable {α : Type} (lt : α → α → Bool)

/-- An insert into a view in key order; a key held already is no work. -/
def ins (k : α) : List α → List α
  | [] => [k]
  | x :: xs => if lt k x then k :: x :: xs else if lt x k then x :: ins k xs else x :: xs

/-- The view a fold of `ks` over `view` leaves. -/
def fold (ks : List α) (view : List α) : List α := ks.foldl (fun v k => ins lt k v) view

/-- The rename keeps the order of every pair of keys of `s`, either way round: a view renamed
where it stands shows what it showed, in the order it showed it. -/
def Keeps (f : α → α) (s : List α) : Prop :=
  ∀ a ∈ s, ∀ b ∈ s, lt a b = lt (f a) (f b)

variable {lt}

theorem ins_mem {k x : α} {v : List α} (h : x ∈ ins lt k v) : x = k ∨ x ∈ v := by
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

theorem ins_map (f : α → α) (k : α) (v : List α) (h : Keeps lt f (k :: v)) :
    (ins lt k v).map f = ins lt (f k) (v.map f) := by
  induction v with
  | nil => simp [ins]
  | cons x xs ih =>
    have kx := h k (by simp) x (by simp)
    have xk := h x (by simp) k (by simp)
    have rest : Keeps lt f (k :: xs) := fun a ha b hb =>
      h a (by simp at ha ⊢; rcases ha with ha | ha <;> simp [ha]) b
        (by simp at hb ⊢; rcases hb with hb | hb <;> simp [hb])
    simp only [ins, List.map]
    rw [← kx, ← xk]
    split
    · simp
    · split
      · simp [ih rest]
      · simp

theorem fold_mem {x : α} {ks v : List α} (h : x ∈ fold lt ks v) : x ∈ ks ∨ x ∈ v := by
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
theorem rename_fold (f : α → α) (ks v : List α) (h : Keeps lt f (ks ++ v)) :
    (fold lt ks v).map f = fold lt (ks.map f) (v.map f) := by
  induction ks generalizing v with
  | nil => rfl
  | cons k ks ih =>
    simp only [fold, List.foldl, List.map]
    have hv : Keeps lt f (ks ++ ins lt k v) := fun a ha b hb => by
      have m : ∀ x, x ∈ ks ++ ins lt k v → x ∈ k :: ks ++ v := fun x hx => by
        simp at hx ⊢
        rcases hx with hx | hx
        · simp [hx]
        · rcases ins_mem hx with hx | hx <;> simp [hx]
      exact h a (m a ha) b (m b hb)
    have hk : Keeps lt f (k :: v) := fun a ha b hb =>
      h a (by simp at ha ⊢; rcases ha with ha | ha <;> simp [ha])
        b (by simp at hb ⊢; rcases hb with hb | hb <;> simp [hb])
    have := ih (ins lt k v) hv
    simp only [fold] at this
    rw [this, ins_map f k v hk]

end Order

/-! ## The key format spelled today

A key is its position, its author and its offset, compared in that order. -/

/-- A key: position, author, offset. -/
abbrev Key := Nat × Nat × Nat

def lt (a b : Key) : Bool :=
  a.1 < b.1 || (a.1 == b.1 && (a.2.1 < b.2.1 || (a.2.1 == b.2.1 && a.2.2 < b.2.2)))

/-- Author `from` put as `to`. -/
def ren (src dst : Nat) (k : Key) : Key := (k.1, if k.2.1 = src then dst else k.2.1, k.2.2)

/-- What Indexed's landing order leaves the member holding when it names `src` as `dst`: every
other author is below `dst` (indexed before it) or above `src` (unindexed, a member of higher
place or the own unindexed writer), and where `dst`'s landed chars and `src`'s pending ones share
a position they are one run, the landed first. -/
def Landed (src dst : Nat) (s : List Key) : Prop :=
  dst < src ∧
  (∀ a ∈ s, a.2.1 ≠ src → a.2.1 ≠ dst → a.2.1 < dst ∨ src < a.2.1) ∧
  ∀ a ∈ s, ∀ b ∈ s, a.2.1 = dst → b.2.1 = src → a.1 = b.1 → a.2.2 < b.2.2

theorem indexed_keeps (src dst : Nat) (s : List Key) (h : Landed src dst s) :
    Keeps lt (ren src dst) s := by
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

def tied : List Key := fold lt [(5, 101, 0), (5, 102, 0)] []

theorem tie_moves :
    tied = [(5, 101, 0), (5, 102, 0)] ∧
    tied.map (ren 102 3) = [(5, 101, 0), (5, 3, 0)] ∧
    fold lt ([(5, 101, 0), (5, 102, 0)].map (ren 102 3)) [] = [(5, 3, 0), (5, 101, 0)] ∧
    fold lt ([(5, 101, 0), (5, 102, 0)].map (ren 101 4 ∘ ren 102 3)) [] = [(5, 3, 0), (5, 4, 0)] := by
  decide

/-- The view's keys put back in key order. -/
def resort (v : List Key) : List Key := fold lt v []

/-- Renamed where they stand and put back in order, the tied keys are the fold of every record
again with its keys renamed. -/
theorem tie_sorted :
    resort (tied.map (ren 102 3)) = fold lt ([(5, 101, 0), (5, 102, 0)].map (ren 102 3)) [] := by
  decide

/-- Member 1 named first keeps the order: the rename and the fold agree. -/
theorem tie_kept :
    tied.map (ren 101 3) = fold lt ([(5, 101, 0), (5, 102, 0)].map (ren 101 3)) [] := by
  decide

/-- The writer's own landed chars and its pending ones are one run once named: the rename puts
them in one run in offset order, as the fold does. -/
theorem own_run :
    (fold lt [(5, 100, 3)] [(5, 2, 0), (5, 2, 1)]).map (ren 100 2) =
      fold lt ([(5, 100, 3)].map (ren 100 2)) ([(5, 2, 0), (5, 2, 1)].map (ren 100 2)) := by
  decide

/-! ## A tie the naming cannot move

A place breaks a position tie by its writer's tie, bytes of the writer's own 17 (a digest, the
same on every device and the deployment, fixed when the writer is made), then by its minter, and
only then by the name the key holds it under. A naming changes the name alone, so it reaches the
order only where two keys tie at a position, a tie and a minter: one writer, under its index and
its unindexed name. -/

/-- A key of the tie-keyed format: position, tie, minter, the name its writer is held under,
offset. -/
structure Tied where
  pos : Nat
  tie : Nat
  minter : Nat
  who : Nat
  off : Nat
deriving DecidableEq, Repr

namespace Tied

def lt (a b : Tied) : Bool :=
  a.pos < b.pos || (a.pos == b.pos && (a.tie < b.tie || (a.tie == b.tie &&
    (a.minter < b.minter || (a.minter == b.minter &&
      (a.who < b.who || (a.who == b.who && a.off < b.off)))))))

/-- Name `src` put as `dst`. -/
def ren (src dst : Nat) (k : Tied) : Tied := { k with who := if k.who = src then dst else k.who }

/-- The order of two keys at different positions, ties or minters reads neither name: two
devices holding the writers under any names order them alike, whichever names each has
learned and in whatever order it learned them. -/
theorem who_free (a b : Tied) (x y : Nat)
    (h : a.pos ≠ b.pos ∨ a.tie ≠ b.tie ∨ a.minter ≠ b.minter) :
    lt a b = lt { a with who := x } { b with who := y } := by
  obtain ⟨p, t, m, w, o⟩ := a
  obtain ⟨q, u, n, v, r⟩ := b
  simp only at h
  simp only [lt]
  apply Bool.eq_iff_iff.mpr
  simp only [Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
  omega

/-- What a member holds when it names `src` as `dst`: an unindexed name past every index, one
writer to a tie (two names at one tie are the renamed writer's two), and that writer's landed
chars before its pending ones where they share a place, its counter being one. Nothing about any
other writer's name: `Landed`'s clause on them is gone. -/
def One (src dst : Nat) (s : List Tied) : Prop :=
  dst < src ∧
  (∀ a ∈ s, ∀ b ∈ s, a.tie = b.tie → a.who ≠ b.who →
    (a.who = src ∨ a.who = dst) ∧ (b.who = src ∨ b.who = dst)) ∧
  ∀ a ∈ s, ∀ b ∈ s, a.who = dst → b.who = src → a.pos = b.pos → a.tie = b.tie →
    a.minter = b.minter → a.off < b.off

/-- docs/spec/sync/peers.yaml, Indexed: with the tie, every naming keeps the order of every pair
of keys the member holds, so `rename_fold` holds of every naming in any order. -/
theorem tied_keeps (src dst : Nat) (s : List Tied) (h : One src dst s) :
    Keeps lt (ren src dst) s := by
  obtain ⟨lo, one, run⟩ := h
  intro a ha b hb
  have ab := one _ ha _ hb
  have ab' := run _ ha _ hb
  have ba' := run _ hb _ ha
  obtain ⟨p, t, m, w, o⟩ := a
  obtain ⟨q, u, n, v, r⟩ := b
  simp only at ab ab' ba'
  simp only [lt, ren]
  apply Bool.eq_iff_iff.mpr
  simp only [Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
  split <;> split <;> omega

/-- The renamed view is the fold of every record again with its keys renamed: no chunk is put
back in order, none folds again. -/
theorem tied_fold (src dst : Nat) (ks v : List Tied) (h : One src dst (ks ++ v)) :
    (fold lt ks v).map (ren src dst) = fold lt (ks.map (ren src dst)) (v.map (ren src dst)) :=
  rename_fold _ ks v (tied_keeps src dst _ h)

/-- Two writers' namings commute: a device that learns them in either order holds one view. -/
theorem ren_comm (s₁ d₁ s₂ d₂ : Nat) (h₁ : s₁ ≠ s₂) (h₂ : d₁ ≠ s₂) (h₃ : d₂ ≠ s₁) (k : Tied) :
    ren s₁ d₁ (ren s₂ d₂ k) = ren s₂ d₂ (ren s₁ d₁ k) := by
  obtain ⟨p, t, m, w, o⟩ := k
  simp only [ren, mk.injEq, true_and, and_true]
  by_cases a : w = s₂
  · subst a
    have : ¬ w = s₁ := fun e => h₁ e.symm
    simp [this, h₃]
  · by_cases b : w = s₁
    · subst b
      simp [h₁, h₂]
    · simp [a, b]

/-! ### `tie_moves` again, with the tie

Members 1 and 2 (names 101 and 102), ties 7 and 3, both minted at position 5 from one device.
Named in either order, renamed where they stand, the view is the fold of every record again, and
member 2's key stays first throughout: on a device that saw neither named, one that saw member 2
named first, one that saw member 1 first, and the deployment, which indexes them 3 and 4 or 4 and
3 as their records land. -/

def raced : List Tied := [⟨5, 7, 0, 101, 0⟩, ⟨5, 3, 0, 102, 0⟩]

theorem tie_holds :
    fold lt raced [] = [⟨5, 3, 0, 102, 0⟩, ⟨5, 7, 0, 101, 0⟩] ∧
    (fold lt raced []).map (ren 102 3) = fold lt (raced.map (ren 102 3)) [] ∧
    (fold lt raced []).map (ren 101 3) = fold lt (raced.map (ren 101 3)) [] ∧
    ((fold lt raced []).map (ren 102 3)).map (ren 101 4) =
      ((fold lt raced []).map (ren 101 4)).map (ren 102 3) ∧
    ((fold lt raced []).map (ren 102 3)).map (ren 101 4) = [⟨5, 3, 0, 3, 0⟩, ⟨5, 7, 0, 4, 0⟩] ∧
    fold lt (raced.map (ren 101 3 ∘ ren 102 4)) [] = [⟨5, 3, 0, 4, 0⟩, ⟨5, 7, 0, 3, 0⟩] := by
  decide

/-- One writer under two names, its landed chars indexed 2 and a pending one still named 100 at
the same place: the naming joins them in one run, in counter order. -/
theorem own_run_tied :
    (fold lt [⟨5, 9, 0, 100, 3⟩] [⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 0, 2, 1⟩]).map (ren 100 2) =
      fold lt ([⟨5, 9, 0, 100, 3⟩].map (ren 100 2))
        ([⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 0, 2, 1⟩].map (ren 100 2)) := by
  decide

/-- A device's run and the deployment's of one writer at one position (minter 0 and 1): the
minter sorts before the name, so naming the device's pending run does not carry it past the
deployment's, as ordering the name first would. -/
theorem minter_first :
    (fold lt [⟨5, 9, 0, 100, 4⟩] [⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 1, 2, 1⟩]).map (ren 100 2) =
      fold lt ([⟨5, 9, 0, 100, 4⟩].map (ren 100 2))
        ([⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 1, 2, 1⟩].map (ren 100 2)) := by
  decide

end Tied

end Embedded.Named
