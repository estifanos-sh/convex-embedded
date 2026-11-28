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
a position they are one run, the landed first. That last clause fails on a prepend: text typed
before the writer's own char takes a negative offset (`chunk/mint.rs`), below its landed ones,
which is why the tie-keyed order reads the name last. -/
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

/-! ## A tie the naming cannot move (`docs/spec/sync/peers.yaml, Indexed`)

A place breaks a position tie by its writer's tie, bytes of the writer's own 17 (a digest, the
same on every device and the deployment, fixed when the writer is made), then by its minter and
its offset, and only then by the name the key holds it under. A naming changes the name alone, so
it reaches the order only where two keys are equal in all of position, tie, minter and offset: one
char held under two names, which a fold never holds. The model is one level, but a real key is
`inc (off place)*`; reading the name only once the whole name-free key is equal is the premise
that covers every level. -/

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

/-- Name `src` put as `dst`. -/
def ren (src dst : Nat) (k : Tied) : Tied := { k with who := if k.who = src then dst else k.who }

/-! ### The name before the offset

The order this format first read: position, tie, minter, name, offset. It is kept only as the
reason the name is read last. -/

def whoFirst (a b : Tied) : Bool :=
  a.pos < b.pos || (a.pos == b.pos && (a.tie < b.tie || (a.tie == b.tie &&
    (a.minter < b.minter || (a.minter == b.minter &&
      (a.who < b.who || (a.who == b.who && a.off < b.off)))))))

/-- A pending prepend to the writer's own landed run: text typed before the writer's own char
takes a negative offset (`chunk/mint.rs`, `-(n + len - 1)`; shifted into `Nat` here), below the
landed ones. Read before the offset, the name puts it after them until the naming, and the rename
in place is not the fold again. -/
theorem prepend_breaks :
    (fold whoFirst [⟨5, 9, 0, 100, 1⟩] [⟨5, 9, 0, 2, 5⟩, ⟨5, 9, 0, 2, 6⟩]).map (ren 100 2) ≠
      fold whoFirst ([⟨5, 9, 0, 100, 1⟩].map (ren 100 2))
        ([⟨5, 9, 0, 2, 5⟩, ⟨5, 9, 0, 2, 6⟩].map (ren 100 2)) := by
  decide

/-- A device's run and the deployment's of one writer at one position (minter 0 and 1): what the
first order had right, the minter before the name, so naming the device's pending run does not
carry it past the deployment's. -/
theorem minter_first :
    (fold whoFirst [⟨5, 9, 0, 100, 4⟩] [⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 1, 2, 1⟩]).map (ren 100 2) =
      fold whoFirst ([⟨5, 9, 0, 100, 4⟩].map (ren 100 2))
        ([⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 1, 2, 1⟩].map (ren 100 2)) := by
  decide

/-! ### The name last -/

def lt (a b : Tied) : Bool :=
  a.pos < b.pos || (a.pos == b.pos && (a.tie < b.tie || (a.tie == b.tie &&
    (a.minter < b.minter || (a.minter == b.minter &&
      (a.off < b.off || (a.off == b.off && a.who < b.who)))))))

/-- docs/spec/sync/peers.yaml, Indexed: the order of two keys at different positions, ties,
minters or offsets reads neither name: two devices holding the writers under any names order them
alike, whichever names each has learned and in whatever order it learned them. -/
theorem who_free (a b : Tied) (x y : Nat)
    (h : a.pos ≠ b.pos ∨ a.tie ≠ b.tie ∨ a.minter ≠ b.minter ∨ a.off ≠ b.off) :
    lt a b = lt { a with who := x } { b with who := y } := by
  obtain ⟨p, t, m, w, o⟩ := a
  obtain ⟨q, u, n, v, r⟩ := b
  simp only at h
  simp only [lt]
  apply Bool.eq_iff_iff.mpr
  simp only [Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
  omega

/-- A char held once: two keys held equal in all but the name hold it under one name. No premise
on the names' order, nor on which writers share a tie. -/
def Once (s : List Tied) : Prop :=
  ∀ a ∈ s, ∀ b ∈ s, a.pos = b.pos → a.tie = b.tie → a.minter = b.minter → a.off = b.off →
    a.who = b.who

/-- docs/spec/sync/peers.yaml, Indexed: with the name last, every naming keeps the order of every
pair of keys the member holds, so `rename_fold` holds of every naming in any order. -/
theorem last_keeps (src dst : Nat) (s : List Tied) (h : Once s) :
    Keeps lt (ren src dst) s := by
  intro a ha b hb
  have eq := h _ ha _ hb
  obtain ⟨p, t, m, w, o⟩ := a
  obtain ⟨q, u, n, v, r⟩ := b
  simp only at eq
  simp only [lt, ren]
  apply Bool.eq_iff_iff.mpr
  simp only [Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
  split <;> split <;> omega

/-- The renamed view is the fold of every record again with its keys renamed: no chunk is put
back in order, none folds again. -/
theorem tied_fold (src dst : Nat) (ks v : List Tied) (h : Once (ks ++ v)) :
    (fold lt ks v).map (ren src dst) = fold lt (ks.map (ren src dst)) (v.map (ren src dst)) :=
  rename_fold _ ks v (last_keeps src dst _ h)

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

/-- The prepend of `prepend_breaks`, with the name last: the rename in place is the fold again. -/
theorem prepend_kept :
    (fold lt [⟨5, 9, 0, 100, 1⟩] [⟨5, 9, 0, 2, 5⟩, ⟨5, 9, 0, 2, 6⟩]).map (ren 100 2) =
      fold lt ([⟨5, 9, 0, 100, 1⟩].map (ren 100 2))
        ([⟨5, 9, 0, 2, 5⟩, ⟨5, 9, 0, 2, 6⟩].map (ren 100 2)) := by
  decide

/-- The runs of `minter_first`, with the name last: the minter still sorts before the name. -/
theorem minter_last :
    (fold lt [⟨5, 9, 0, 100, 4⟩] [⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 1, 2, 1⟩]).map (ren 100 2) =
      fold lt ([⟨5, 9, 0, 100, 4⟩].map (ren 100 2))
        ([⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 1, 2, 1⟩].map (ren 100 2)) := by
  decide

/-- One writer under two names, its landed chars indexed 2 and a pending one still named 100 at
the same place: the naming joins them in one run, in offset order. -/
theorem own_run_tied :
    (fold lt [⟨5, 9, 0, 100, 3⟩] [⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 0, 2, 1⟩]).map (ren 100 2) =
      fold lt ([⟨5, 9, 0, 100, 3⟩].map (ren 100 2))
        ([⟨5, 9, 0, 2, 0⟩, ⟨5, 9, 0, 2, 1⟩].map (ren 100 2)) := by
  decide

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

end Tied

end Embedded.Named
