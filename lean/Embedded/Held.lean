import Embedded.Register

/-!
# A member's held view of a list or a tree

The executable model of `docs/spec/sync/peers.yaml, Placed`, `Released` and `Waited` over a
list's or a tree's items, on Register's tree fold (`tstep`, section (f)). A list's item is a node
put at the root, so one fold serves both. A member holds the head the deployment last answered
and its pending records, its own and those placed from other members' frames, in rank order
`(stamp, author, counter)`; its view is kept step by step:

- an own write folds over the view (its stamp absorbs every one the member holds, `Stamp`);
- a placed frame folds in at its rank, the records it ranks below folded again after it;
- a landing (`Released`) takes the deployment's new head, and the records it admitted or refused
  leave the pending list.

`view_sound` proves the view after every step equals a fold of the pending records in rank order
over the head, the comparison `chunk held session` counts as `diverged`. Which own records a
landing takes is `Waited`: an own record goes only once no placed record it saw and still holds
`rests` with it (`Embedded.rests`, which `waited_sound` proves enough over one op each).
-/

namespace Embedded.Held

/-- A held record of one field: its frame's stamp, its author's place, its counter among its
author's records, and its ops. -/
structure Rec where
  stamp : Nat
  author : Nat
  counter : Nat
  ops : List TOp
deriving DecidableEq, Repr

/-- Rank order: by stamp, then author, then counter. -/
def Rec.below (a b : Rec) : Bool :=
  decide (a.stamp < b.stamp ∨ (a.stamp = b.stamp ∧
    (a.author < b.author ∨ (a.author = b.author ∧ a.counter < b.counter))))

theorem Rec.below_asymm {a b : Rec} (h : a.below b = true) : b.below a = false := by
  simp only [Rec.below, decide_eq_true_eq, decide_eq_false_iff_not] at h ⊢; omega

theorem Rec.below_trans {a b c : Rec} (h1 : a.below b = true) (h2 : b.below c = true) :
    a.below c = true := by
  simp only [Rec.below, decide_eq_true_eq] at h1 h2 ⊢; omega

def apply (t : Tree) (r : Rec) : Tree := r.ops.foldl tstep t

/-- The pending records folded in the order given over a head. -/
def refold (t : Tree) (l : List Rec) : Tree := l.foldl apply t

theorem refold_append (t : Tree) (l m : List Rec) :
    refold t (l ++ m) = refold (refold t l) m := by
  simp [refold, List.foldl_append]

/-- Insert into rank order, after every record it does not rank below. -/
def ins (e : Rec) : List Rec → List Rec
  | [] => [e]
  | x :: xs => if e.below x then e :: x :: xs else x :: ins e xs

/-- The records an insertion of `e` passes, and those it lands before. -/
def front (e : Rec) : List Rec → List Rec
  | [] => []
  | x :: xs => if e.below x then [] else x :: front e xs

def back (e : Rec) : List Rec → List Rec
  | [] => []
  | x :: xs => if e.below x then x :: xs else back e xs

theorem ins_split (e : Rec) : ∀ l, ins e l = front e l ++ e :: back e l
  | [] => rfl
  | x :: xs => by
    unfold ins front back
    split
    · rfl
    · simp [ins_split e xs]

def Sorted (l : List Rec) : Prop := l.Pairwise (fun a b => b.below a = false)

theorem sorted_ins (e : Rec) : ∀ {l : List Rec}, Sorted l → Sorted (ins e l)
  | [], _ => by simp [ins, Sorted]
  | x :: xs, hs => by
    unfold Sorted at hs
    rw [List.pairwise_cons] at hs
    unfold ins
    split
    · rename_i hlt
      unfold Sorted
      rw [List.pairwise_cons, List.pairwise_cons]
      refine ⟨?_, hs.1, hs.2⟩
      intro y hy
      simp only [List.mem_cons] at hy
      rcases hy with rfl | hy
      · exact Rec.below_asymm hlt
      · cases hye : y.below e with
        | false => rfl
        | true => exact absurd (hs.1 y hy) (by simp [Rec.below_trans hye hlt])
    · rename_i hnlt
      have ih := sorted_ins e hs.2
      unfold Sorted
      rw [List.pairwise_cons]
      refine ⟨?_, ih⟩
      intro y hy
      have hy' : y = e ∨ y ∈ xs := by
        rw [ins_split] at hy
        simp only [List.mem_append, List.mem_cons] at hy
        rcases hy with hy | rfl | hy
        · exact Or.inr (front_mem hy)
        · exact Or.inl rfl
        · exact Or.inr (back_mem hy)
      rcases hy' with rfl | hy
      · simpa using hnlt
      · exact hs.1 y hy
where
  front_mem {e y : Rec} : ∀ {l : List Rec}, y ∈ front e l → y ∈ l
    | [], h => by simp [front] at h
    | x :: xs, h => by
      unfold front at h
      split at h
      · simp at h
      · simp only [List.mem_cons] at h ⊢
        rcases h with h | h
        · exact Or.inl h
        · exact Or.inr (front_mem h)
  back_mem {e y : Rec} : ∀ {l : List Rec}, y ∈ back e l → y ∈ l
    | [], h => by simp [back] at h
    | x :: xs, h => by
      unfold back at h
      split at h
      · exact h
      · exact List.mem_cons_of_mem x (back_mem h)

/-- One member's state of one field: the head it last landed, its pending records, and the view
it shows. -/
structure Field where
  head : Tree := []
  pending : List Rec := []
  view : Tree := []

/-- What reaches a member's field. -/
inductive Step where
  /-- The member's own write, folded over its view. -/
  | write (r : Rec)
  /-- Another member's frame, placed at its rank. -/
  | place (r : Rec)
  /-- A landing: the deployment's head, and the records `(author, counter)` it admitted or
  refused, which leave the pending list. -/
  | land (head : Tree) (gone : List (Nat × Nat))

def Field.step (f : Field) : Step → Field
  | .write r => { f with pending := f.pending ++ [r], view := apply f.view r }
  | .place r =>
    { f with pending := ins r f.pending,
             view := refold (refold f.head (front r f.pending)) (r :: back r f.pending) }
  | .land h gone =>
    let p := f.pending.filter fun r => !gone.contains (r.author, r.counter)
    { head := h, pending := p, view := refold h p }

/-- An own write outranks every record the member holds: its stamp is one past every stamp it
placed or wrote (`docs/spec/sync/peers.yaml, Stamp`). -/
def Absorbed (f : Field) : Step → Prop
  | .write r => ∀ p ∈ f.pending, p.below r = true
  | _ => True

/-- The view is the pending records folded in rank order over the head. -/
def Field.Sound (f : Field) : Prop := f.view = refold f.head f.pending ∧ Sorted f.pending

theorem step_sound (f : Field) (s : Step) (h : f.Sound) (ha : Absorbed f s) :
    (f.step s).Sound := by
  obtain ⟨hv, hs⟩ := h
  cases s with
  | write r =>
    refine ⟨?_, ?_⟩
    · simp only [Field.step, hv, refold_append]; rfl
    · show Sorted (f.pending ++ [r])
      unfold Sorted
      rw [List.pairwise_append]
      refine ⟨hs, by simp, ?_⟩
      intro a ha' b hb
      simp only [List.mem_singleton] at hb
      subst hb
      exact Rec.below_asymm (ha a ha')
  | place r =>
    refine ⟨?_, sorted_ins r hs⟩
    simp only [Field.step]
    rw [ins_split, refold_append]
  | land h gone =>
    refine ⟨rfl, ?_⟩
    exact List.Pairwise.sublist List.filter_sublist hs

/-- Every step absorbed in turn, from the empty field. -/
def Absorbs : Field → List Step → Prop
  | _, [] => True
  | f, s :: ss => Absorbed f s ∧ Absorbs (f.step s) ss

def Field.run (f : Field) (ss : List Step) : Field := ss.foldl Field.step f

/-- **The view is sound after every step.** A member's view, kept step by step through its
writes, placements and landings, equals its pending records folded in rank order over its head. -/
theorem view_sound : ∀ (ss : List Step) (f : Field), f.Sound → Absorbs f ss → (f.run ss).Sound
  | [], _, h, _ => h
  | s :: ss, f, h, ⟨ha, hs⟩ => view_sound ss (f.step s) (step_sound f s h ha) hs

theorem empty_sound : ({} : Field).Sound := ⟨rfl, List.Pairwise.nil⟩

/-- Waited: an own record waits while a placed record it saw, still pending, holds `rests` with
it. -/
def waits (f : Field) (saw : List (Nat × Nat)) (r : Rec) : Bool :=
  f.pending.any fun p => saw.contains (p.author, p.counter) && rests r.ops p.ops

/-- A placed put under which an own write hangs a node makes the write wait; one that only shares
a parent read does not (Register's two Waited examples, over a member's field). -/
example :
    let p : Rec := ⟨1, 0, 1, [.put 1 none]⟩
    let f : Field := ({} : Field).step (.place p)
    waits f [(0, 1)] ⟨2, 1, 1, [.put 2 (some 1)]⟩ = true ∧
    waits (f.step (.place ⟨2, 0, 2, [.put 3 (some 1)]⟩)) [(0, 2)] ⟨3, 1, 1, [.put 4 (some 1)]⟩ =
      false := by
  decide

end Embedded.Held
