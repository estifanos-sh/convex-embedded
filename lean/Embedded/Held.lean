import Embedded.Register

/-!
# A member's held view of a field

The executable model of `docs/spec/sync/peers.yaml, Placed`, `Released` and `Waited` over any
kind whose records fold over a state, instantiated below for every kind a session holds: a list's,
a set's and a tree's items on Register's tree fold (`fstep`, section (f); a list's item and a
set's member are nodes put at the root), its item floors ranking one principal's framed moves
(`docs/spec/fields/merge.yaml, Last`), a count's and a map's names on Register's keyed fold
(`run`, its floors ranking one principal's framed puts), and a text's chars by key (`xstep`: an
insert puts its char, a delete strikes the char its key names, and a strike of a char not yet
inserted keeps nothing, so a delete folded before the insert it saw leaves the char standing).
Every member frames under the session's
one principal, so both folds rank every record. A member holds the head the deployment
last answered and its pending records, its own and those placed from other members' frames, in
rank order `(stamp, author, counter)`; its view is kept step by step:

- an own write folds over the view (its stamp absorbs every one the member holds, `Stamp`);
- a placed frame folds in at its rank, the records it ranks below folded again after it, once
  its author's status has answered here; until then it is held out of the view (`Released`);
- a status answered (`decide`): every record of its author held out enters at its rank;
- a landing (`Released`) takes the deployment's new head, and the records it admitted or refused
  leave the pending list.

`view_sound` proves the view after every step equals a fold of the pending records in rank order
over the head, for every kind, the comparison `chunk held session` counts as `diverged`. Which
own records a landing takes is `Waited`: an own record goes only once no placed record it saw and
still holds `rests` with it (Register's `rests` over a tree's entries, each record's read and
written over the state the records it ranks above leave, a list item's change writing its entry,
and `krests` over a keyed container's sums, which `waited_sound`, `waited_sound_moves` and
`waited_keyed` prove enough over one op each).
-/

namespace Embedded.Held

variable {S O : Type}

/-- A held record of one field: its frame's stamp, its author's place, its counter among its
author's records, and its ops. -/
structure Rec (O : Type) where
  stamp : Nat
  author : Nat
  counter : Nat
  ops : List O
deriving DecidableEq, Repr

/-- Rank order: by stamp, then author, then counter. -/
def Rec.below (a b : Rec O) : Bool :=
  decide (a.stamp < b.stamp ∨ (a.stamp = b.stamp ∧
    (a.author < b.author ∨ (a.author = b.author ∧ a.counter < b.counter))))

theorem Rec.below_asymm {a b : Rec O} (h : a.below b = true) : b.below a = false := by
  simp only [Rec.below, decide_eq_true_eq, decide_eq_false_iff_not] at h ⊢; omega

theorem Rec.below_trans {a b c : Rec O} (h1 : a.below b = true) (h2 : b.below c = true) :
    a.below c = true := by
  simp only [Rec.below, decide_eq_true_eq] at h1 h2 ⊢; omega

/-- The pending records folded in the order given over a head, `ap` folding one record. -/
def refold (ap : S → Rec O → S) (t : S) (l : List (Rec O)) : S := l.foldl ap t

theorem refold_append (ap : S → Rec O → S) (t : S) (l m : List (Rec O)) :
    refold ap t (l ++ m) = refold ap (refold ap t l) m := by
  simp [refold, List.foldl_append]

/-- Insert into rank order, after every record it does not rank below. -/
def ins (e : Rec O) : List (Rec O) → List (Rec O)
  | [] => [e]
  | x :: xs => if e.below x then e :: x :: xs else x :: ins e xs

/-- The records an insertion of `e` passes, and those it lands before. -/
def front (e : Rec O) : List (Rec O) → List (Rec O)
  | [] => []
  | x :: xs => if e.below x then [] else x :: front e xs

def back (e : Rec O) : List (Rec O) → List (Rec O)
  | [] => []
  | x :: xs => if e.below x then x :: xs else back e xs

theorem ins_split (e : Rec O) : ∀ l, ins e l = front e l ++ e :: back e l
  | [] => rfl
  | x :: xs => by
    unfold ins front back
    split
    · rfl
    · simp [ins_split e xs]

def Sorted (l : List (Rec O)) : Prop := l.Pairwise (fun a b => b.below a = false)

theorem front_mem {e y : Rec O} : ∀ {l : List (Rec O)}, y ∈ front e l → y ∈ l
  | [], h => by simp [front] at h
  | x :: xs, h => by
    unfold front at h
    split at h
    · simp at h
    · simp only [List.mem_cons] at h ⊢
      rcases h with h | h
      · exact Or.inl h
      · exact Or.inr (front_mem h)

theorem back_mem {e y : Rec O} : ∀ {l : List (Rec O)}, y ∈ back e l → y ∈ l
  | [], h => by simp [back] at h
  | x :: xs, h => by
    unfold back at h
    split at h
    · exact h
    · exact List.mem_cons_of_mem x (back_mem h)

theorem sorted_ins (e : Rec O) : ∀ {l : List (Rec O)}, Sorted l → Sorted (ins e l)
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

/-- One member's state of one field: the head it last landed, its pending records, and the view
it shows. -/
structure Field (S O : Type) where
  head : S
  pending : List (Rec O) := []
  view : S
  /-- Placed records held out of the view, their authors' statuses unanswered here. -/
  out : List (Rec O) := []
  /-- The authors whose statuses have answered here. -/
  decided : List Nat := []

/-- A field no record has reached, over the kind's empty state. -/
def Field.init (s : S) : Field S O := { head := s, view := s }

/-- What reaches a member's field. -/
inductive Step (S O : Type) where
  /-- The member's own write, folded over its view. -/
  | write (r : Rec O)
  /-- Another member's frame, placed at its rank, or held out while its author's status has not
  answered. -/
  | place (r : Rec O)
  /-- Author `a`'s status answered: each of its records held out enters at its rank. -/
  | decide (a : Nat)
  /-- A landing: the deployment's head, and the records `(author, counter)` it admitted or
  refused, which leave the pending list. -/
  | land (head : S) (gone : List (Nat × Nat))

def Field.step (ap : S → Rec O → S) (f : Field S O) : Step S O → Field S O
  | .write r => { f with pending := f.pending ++ [r], view := ap f.view r }
  | .place r =>
    if f.decided.contains r.author then
      { f with pending := ins r f.pending,
               view := refold ap (refold ap f.head (front r f.pending)) (r :: back r f.pending) }
    else { f with out := f.out ++ [r] }
  | .decide a =>
    let p := (f.out.filter (·.author == a)).foldl (fun p r => ins r p) f.pending
    { f with pending := p, view := refold ap f.head p, out := f.out.filter (·.author != a),
             decided := a :: f.decided }
  | .land h gone =>
    let kept (r : Rec O) := !gone.contains (r.author, r.counter)
    let p := f.pending.filter kept
    { f with head := h, pending := p, view := refold ap h p, out := f.out.filter kept }

/-- An own write outranks every record the member holds: its stamp is one past every stamp it
placed or wrote (`docs/spec/sync/peers.yaml, Stamp`). -/
def Absorbed (f : Field S O) : Step S O → Prop
  | .write r => ∀ p ∈ f.pending, p.below r = true
  | _ => True

/-- The view is the pending records folded in rank order over the head. -/
def Field.Sound (ap : S → Rec O → S) (f : Field S O) : Prop :=
  f.view = refold ap f.head f.pending ∧ Sorted f.pending

theorem sorted_ins_all : ∀ (rs : List (Rec O)) {l : List (Rec O)}, Sorted l →
    Sorted (rs.foldl (fun p r => ins r p) l)
  | [], _, h => h
  | r :: rs, _, h => sorted_ins_all rs (sorted_ins r h)

theorem step_sound (ap : S → Rec O → S) (f : Field S O) (s : Step S O) (h : f.Sound ap)
    (ha : Absorbed f s) : (f.step ap s).Sound ap := by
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
    simp only [Field.step]
    split
    · refine ⟨?_, sorted_ins r hs⟩
      rw [ins_split, refold_append]
    · exact ⟨hv, hs⟩
  | decide a => exact ⟨rfl, sorted_ins_all _ hs⟩
  | land h gone =>
    refine ⟨rfl, ?_⟩
    exact List.Pairwise.sublist List.filter_sublist hs

/-- Every step absorbed in turn. -/
def Absorbs (ap : S → Rec O → S) : Field S O → List (Step S O) → Prop
  | _, [] => True
  | f, s :: ss => Absorbed f s ∧ Absorbs ap (f.step ap s) ss

def Field.run (ap : S → Rec O → S) (f : Field S O) (ss : List (Step S O)) : Field S O :=
  ss.foldl (Field.step ap) f

/-- **The view is sound after every step, for every kind.** A member's view, kept step by step
through its writes, placements, released records and landings, equals its pending records folded in rank order
over its head. -/
theorem view_sound (ap : S → Rec O → S) :
    ∀ (ss : List (Step S O)) (f : Field S O), f.Sound ap → Absorbs ap f ss → (f.run ap ss).Sound ap
  | [], _, h, _ => h
  | s :: ss, f, h, ⟨ha, hs⟩ => view_sound ap ss (f.step ap s) (step_sound ap f s h ha) hs

theorem init_sound (ap : S → Rec O → S) (s : S) : (Field.init s : Field S O).Sound ap :=
  ⟨rfl, List.Pairwise.nil⟩

/-- Each pending record beside the state its fold folds over: the head, and every record it ranks
above folded in order. -/
def Field.under (ap : S → Rec O → S) (f : Field S O) : List (Rec O × S) :=
  (f.pending.foldl (fun (l, s) r => ((r, s) :: l, ap s r)) ([], f.head)).1

/-- Waited: an own record waits while a placed record it saw, still pending, holds `rests` with
it, each beside the state its fold folds over in `under` (`Field.under`), which its reads climb
(`docs/spec/sync/peers.yaml, Waited`); an own record not pending folds over the view. -/
def waits (rests : S → List O → S → List O → Bool) (under : List (Rec O × S)) (view : S)
    (saw : List (Nat × Nat)) (r : Rec O) : Bool :=
  let own := ((under.find? fun (p, _) => p.author == r.author && p.counter == r.counter).map
    (·.2)).getD view
  under.any fun (p, s) => saw.contains (p.author, p.counter) && rests own r.ops s p.ops

/-! ## The kinds a session holds -/

/-- A text's op: a char put at its key, or the char a key names struck. -/
inductive XOp where
  | ins (x : Nat)
  | del (x : Nat)
deriving DecidableEq, Repr

/-- A text's standing chars folded over one op: a strike of a char not held keeps nothing, so
the insert it saw, folded after it, stands. The model keeps no order among the chars. -/
def xstep (s : List Nat) : XOp → List Nat
  | .ins x => if s.contains x then s else x :: s
  | .del x => s.erase x

/-- A session's op: a tree's (a list's item, a set's member, a tree's node), a keyed
container's (a count's sum at `[]`, a map's put at `[key]`) or a text's. -/
abbrev HOp := TOp ⊕ Op Nat ⊕ XOp

/-- A session field's state: its tree's index with its items' floors, its keyed container, and
its text's standing chars. -/
abbrev HState := FTree × State Nat × List Nat

def HState.empty : HState := (([], []), State.empty, [])

/-- A record as Register's keyed fold takes it: framed by the session's one principal at
`(stamp, chain)`, its chain the one the ports give a frame of `(author, counter)`, the author's
place over the counter's low 32 bits, so a stamp tie breaks by author, then counter, as
`Rec.below` does. -/
def Rec.keyed (r : Rec HOp) : Record Nat :=
  { id := r.author, principal := some 0, L := r.stamp, writer := r.author, frame := r.counter,
    chain := r.author * 4294967296 + r.counter,
    ops := r.ops.filterMap fun | .inr (.inl o) => some o | _ => none }

/-- One record folded over a session field: its tree ops over the tree, each framed at its rank
as the keyed fold frames the record's keyed ops (`docs/spec/fields/merge.yaml, Last`), its keyed
ops over the container, its text ops over the chars, which read no rank. -/
def hap (s : HState) (r : Rec HOp) : HState :=
  let trees := r.ops.filterMap fun | .inl o => some o | .inr _ => none
  let chars := r.ops.filterMap fun | .inr (.inr o) => some o | _ => none
  (trees.zipIdx.foldl (fun t (o, i) => fstep (r.keyed.who i) t o) s.1, run [r.keyed] s.2.1,
    chars.foldl xstep s.2.2)

/-- Whether a keyed op resets the name `n`. -/
def resets : Op Nat → Name → Bool
  | .put m _, n => m == n
  | .take m, n => m == n
  | .strip k keep, n => k.isPrefixOf n && !keep.contains n
  | .sum _ _, _ => false

/-- Waited over a keyed container (Register's R2): an own sum waits on a placed record that
resets its name. -/
def krests (o p : List (Op Nat)) : Bool :=
  o.any fun | .sum n _ => p.any (resets · n) | _ => false

/-- Waited over a session field: its tree ops by `Embedded.rests`, its keyed ops by `krests`; a
text's never wait. -/
def hrests (s : HState) (o : List HOp) (u : HState) (p : List HOp) : Bool :=
  let trees (l : List HOp) := l.filterMap fun | .inl x => some x | .inr _ => none
  let keys (l : List HOp) := l.filterMap fun | .inr (.inl x) => some x | _ => none
  rests s.1.1 (trees o) u.1.1 (trees p) || krests (keys o) (keys p)

/-- Every keyed op at one name. -/
def kops : List (Op Nat) := [.put [] (.val 1), .put [] (.count 3), .take [], .sum [] 2, .sum [] 5]

/-- **The keyed wait is sound over one op each.** An own op ranked above a placed one folds alike
in both commit orders under the floors unless `krests` waits: a sum committed before the reset
under it is lost, the one case the rule holds in order. -/
theorem waited_keyed : ∀ a ∈ kops, ∀ b ∈ kops,
    krests [a] [b] = false →
      (run [⟨1, some 0, 2, 1, 1, 0, [a]⟩, ⟨0, some 0, 1, 0, 1, 0, [b]⟩] State.empty []).content =
        (run [⟨0, some 0, 1, 0, 1, 0, [b]⟩, ⟨1, some 0, 2, 1, 1, 0, [a]⟩] State.empty []).content := by
  decide

/-- The case it waits on: the own sum committed first is reset away. -/
example : krests [.sum [] 2] [.put [] (.count 3)] = true ∧
    (run [⟨1, some 0, 2, 1, 1, 0, [.sum [] 2]⟩, ⟨0, some 0, 1, 0, 1, 0, [.put [] (.count 3)]⟩]
      State.empty []).content = (.count 3 : Content Nat) ∧
    (run [⟨0, some 0, 1, 0, 1, 0, [.put [] (.count 3)]⟩, ⟨1, some 0, 2, 1, 1, 0, [.sum [] 2]⟩]
      State.empty []).content = (.count 5 : Content Nat) := by
  decide

/-- A placed put under which an own write hangs a node makes the write wait; one that only shares
a parent read does not (Register's two Waited examples, over a member's field). -/
example :
    let p : Rec HOp := ⟨1, 0, 1, [.inl (.put 1 none)]⟩
    let f : Field HState HOp := { Field.init HState.empty with decided := [0] }.step hap (.place p)
    let g := f.step hap (.place ⟨2, 0, 2, [.inl (.put 3 (some 1))]⟩)
    waits hrests (f.under hap) f.view [(0, 1)] ⟨2, 1, 1, [.inl (.put 2 (some 1))]⟩ = true ∧
    waits hrests (g.under hap) g.view [(0, 2)] ⟨3, 1, 1, [.inl (.put 4 (some 1))]⟩ = false := by
  decide

/-- Released over a text: a member holds member 0's insert out, its status unanswered, and places
member 2's strike of the char, which member 2 saw: the strike meets a view without the char and
strikes nothing. Once member 0's status answers, the insert enters below the strike and the fold
in rank order strikes it, where the insert folded over the view the strike left would stand. -/
example :
    let ins : Rec HOp := ⟨1, 0, 1, [.inr (.inr (.ins 7))]⟩
    let del : Rec HOp := ⟨2, 2, 1, [.inr (.inr (.del 7))]⟩
    let f : Field HState HOp := { Field.init HState.empty with decided := [2] }
    let held := (f.step hap (.place ins)).step hap (.place del)
    held.view.2.2 = [] ∧ held.out.length = 1 ∧ (held.step hap (.decide 0)).view.2.2 = [] ∧
      (hap (hap HState.empty del) ins).2.2 = [7] := by
  decide

end Embedded.Held
