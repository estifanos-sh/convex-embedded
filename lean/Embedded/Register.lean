/-!
# The keyed register of P2P Design S

The executable model of `docs/spec/fields/conflicts.yaml, Keyed` under Design S as ruled on
2026-11-25: one principal's framed writes stand in rank order, every other write in commit order.

A keyed container maps names to slots. A slot holds a value, a count or nothing (a tombstone),
the record that wrote it, and an optional floor: the principal and rank of the framed reset that
stands there. Every name is folded on its own: a strip at a prefix `k` is a reset of every name
under `k`, so the model is the per-name projection of the container (`State.at_fold`).
-/

set_option linter.unusedSimpArgs false

namespace Embedded

/-- A rank `(L, writer, frame, chain, op index)`, compared lexicographically. Writer and chain
are interned in their own order by the oracle, so comparing the numbers compares the originals. -/
structure Rank where
  L : Nat
  writer : Nat
  frame : Nat
  chain : Nat
  op : Nat
deriving DecidableEq, Repr

namespace Rank

def lt (a b : Rank) : Prop :=
  a.L < b.L ∨ (a.L = b.L ∧ (a.writer < b.writer ∨ (a.writer = b.writer ∧
    (a.frame < b.frame ∨ (a.frame = b.frame ∧ (a.chain < b.chain ∨
      (a.chain = b.chain ∧ a.op < b.op)))))))

instance : LT Rank := ⟨lt⟩

instance (a b : Rank) : Decidable (a < b) := by
  show Decidable (lt a b); unfold lt; infer_instance

theorem lt_irrefl (a : Rank) : ¬ a < a := by
  show ¬ lt a a; unfold lt; omega

theorem lt_trans {a b c : Rank} : a < b → b < c → a < c := by
  show lt a b → lt b c → lt a c; unfold lt; omega

theorem lt_asymm {a b : Rank} (h : a < b) : ¬ b < a :=
  fun h' => lt_irrefl a (lt_trans h h')

theorem lt_trichotomy (a b : Rank) : a < b ∨ a = b ∨ b < a := by
  cases a; cases b
  show lt _ _ ∨ _ = _ ∨ lt _ _
  simp only [lt, Rank.mk.injEq]; omega

theorem lt_of_not_lt_of_ne {a b : Rank} (h : ¬ a < b) (hne : a ≠ b) : b < a := by
  rcases lt_trichotomy a b with h1 | h1 | h1
  · exact absurd h1 h
  · exact absurd h1 hne
  · exact h1

end Rank

/-- Who wrote an op: a principal's framed write at a rank, or a plain write (unframed, or
another path that keeps commit order). -/
inductive Who where
  | framed (p : Nat) (r : Rank)
  | plain
deriving DecidableEq, Repr

/-- The floor an applied reset leaves: its own rank when framed, none when plain (C3). -/
def Who.floor : Who → Option (Nat × Rank)
  | .framed p r => some (p, r)
  | .plain => none

inductive Content (V : Type) where
  | none
  | val (v : V)
  | count (c : Int)
deriving DecidableEq, Repr

def Content.add {V : Type} : Content V → Int → Content V
  | .count c, d => .count (c + d)
  | _, d => .count d

/-- A put or take is a `reset` (a take resets to `none`); a sum adds. -/
inductive Act (V : Type) where
  | reset (c : Content V)
  | sum (d : Int)
deriving DecidableEq, Repr

/-- One op as it reaches one name: who wrote it, what it does there, and its record. -/
structure Eff (V : Type) where
  who : Who
  act : Act V
  src : Nat
deriving DecidableEq, Repr

structure Slot (V : Type) where
  content : Content V := .none
  floor : Option (Nat × Rank) := none
  src : Option Nat := none
deriving DecidableEq, Repr

variable {V : Type}

/-- R1: a framed op is skipped when the floor at its name is its own principal's at a rank not
below its own. A plain op is never skipped. -/
def blocks : Option (Nat × Rank) → Who → Bool
  | some (q, f), .framed p r => q == p && !decide (f < r)
  | _, _ => false

/-- One op at one name. An applied reset sets the floor when framed and clears it when plain
(C3); a sum never moves the floor (sums commute, the floor orders resets). -/
def step (s : Slot V) (e : Eff V) : Slot V :=
  if blocks s.floor e.who then s else
  match e.act with
  | .reset c => { content := c, floor := e.who.floor, src := some e.src }
  | .sum d => { s with content := s.content.add d, src := none }

def fold (l : List (Eff V)) (s : Slot V) : Slot V := l.foldl step s

@[simp] theorem fold_nil (s : Slot V) : fold [] s = s := rfl
@[simp] theorem fold_cons (e : Eff V) (l : List (Eff V)) (s : Slot V) :
    fold (e :: l) s = fold l (step s e) := rfl
theorem fold_append (l m : List (Eff V)) (s : Slot V) :
    fold (l ++ m) s = fold m (fold l s) := by
  simp [fold, List.foldl_append]

/-! ## One principal's framed ops -/

/-- A framed op of the principal under study: its rank, its act and its record. -/
structure PEff (V : Type) where
  r : Rank
  act : Act V
  src : Nat
deriving DecidableEq, Repr

def PEff.eff (P : Nat) (e : PEff V) : Eff V := ⟨.framed P e.r, e.act, e.src⟩

def PEff.isSum (e : PEff V) : Bool :=
  match e.act with
  | .sum _ => true
  | .reset _ => false

/-- The pair a register cannot reorder: a reset arriving after a sum that outranks it. -/
def PEff.clash (x e : PEff V) : Prop := x.isSum = true ∧ e.isSum = false

/-- RBS, reset before sum: no reset arrives after a sum of the same principal that outranks it.
The narrow wait gives it for every reset a sum saw (`absorb_rank`); only a reset and a sum that
never saw each other can break it (the stated count limit). -/
def RBS : List (PEff V) → Prop
  | [] => True
  | x :: xs => (∀ e ∈ xs, ¬ (e.r < x.r ∧ x.clash e)) ∧ RBS xs

/-- Two framed ops of one principal commute when the later-arriving one is outranked and is not
a reset outranked by a sum. -/
theorem Content.add_comm (c : Content V) (a b : Int) :
    (c.add a).add b = (c.add b).add a := by
  cases c <;> simp [Content.add] <;> omega

theorem swap (P : Nat) (t : Slot V) (x e : PEff V) (hr : e.r < x.r) (hc : ¬ x.clash e) :
    step (step t (x.eff P)) (e.eff P) = step (step t (e.eff P)) (x.eff P) := by
  have hna : ¬ x.r < e.r := Rank.lt_asymm hr
  rcases x with ⟨xr, xa, xs⟩
  rcases e with ⟨er, ea, es⟩
  simp only [PEff.clash, PEff.isSum] at hc
  simp only at hr hna
  rcases t with ⟨tc, tf, ts⟩
  rcases tf with _ | ⟨q, f⟩
  · cases xa <;> cases ea <;> simp_all [step, blocks, PEff.eff, Who.floor, Content.add_comm]
  · by_cases hq : q = P
    · subst hq
      by_cases h1 : f < er
      · have h2 : f < xr := Rank.lt_trans h1 hr
        cases xa <;> cases ea <;> simp_all [step, blocks, PEff.eff, Who.floor, Content.add_comm]
      · by_cases h2 : f < xr
        · cases xa <;> cases ea <;> simp_all [step, blocks, PEff.eff, Who.floor, Content.add_comm]
        · cases xa <;> cases ea <;> simp_all [step, blocks, PEff.eff, Who.floor, Content.add_comm]
    · cases xa <;> cases ea <;> simp_all [step, blocks, PEff.eff, Who.floor, Content.add_comm]

/-! ## (a) One principal's framed ops fold in rank order -/

local infixl:50 " ~ " => List.Perm

@[elab_as_elim] theorem snoc_induction {α : Type} {motive : List α → Prop} (nil : motive [])
    (snoc : ∀ l a, motive l → motive (l ++ [a])) : ∀ l, motive l := by
  intro l
  rw [← List.reverse_reverse l]
  induction l.reverse with
  | nil => exact nil
  | cons a t ih => rw [List.reverse_cons]; exact snoc _ a ih

/-- Insert into rank order, after every op it does not outrank. -/
def ins (e : PEff V) : List (PEff V) → List (PEff V)
  | [] => [e]
  | x :: xs => if e.r < x.r then e :: x :: xs else x :: ins e xs

/-- The rank order of an arrival order (stable for equal ranks). -/
def rsort (l : List (PEff V)) : List (PEff V) := l.foldl (fun acc e => ins e acc) []

def effs (P : Nat) (l : List (PEff V)) : List (Eff V) := l.map (PEff.eff P)

def Sorted (l : List (PEff V)) : Prop := l.Pairwise (fun a b => ¬ b.r < a.r)

theorem pass (P : Nat) (e : PEff V) : ∀ (m : List (PEff V)) (t : Slot V),
    (∀ x ∈ m, e.r < x.r ∧ ¬ x.clash e) →
    step (fold (effs P m) t) (e.eff P) = fold (effs P m) (step t (e.eff P))
  | [], _, _ => rfl
  | x :: xs, t, h => by
    have hx := h x (by simp)
    have ih := pass P e xs (step t (x.eff P)) (fun y hy => h y (by simp [hy]))
    simp only [effs, List.map_cons, fold_cons] at ih ⊢
    rw [ih, swap P t x e hx.1 hx.2]

theorem mem_ins {e y : PEff V} : ∀ {m : List (PEff V)}, y ∈ ins e m ↔ y = e ∨ y ∈ m
  | [] => by simp [ins]
  | x :: xs => by
    unfold ins
    split
    · simp
    · simp only [List.mem_cons, mem_ins (m := xs)]
      constructor
      · rintro (h | h | h) <;> simp_all
      · rintro (h | h | h) <;> simp_all

theorem sorted_ins (e : PEff V) : ∀ {m : List (PEff V)}, Sorted m → Sorted (ins e m)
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
      · exact Rank.lt_asymm hlt
      · intro hye
        exact hs.1 y hy (Rank.lt_trans hye hlt)
    · rename_i hnlt
      unfold Sorted
      rw [List.pairwise_cons]
      refine ⟨?_, sorted_ins e hs.2⟩
      intro y hy
      rcases mem_ins.mp hy with rfl | hy
      · exact hnlt
      · exact hs.1 y hy

theorem step_ins (P : Nat) (e : PEff V) : ∀ (m : List (PEff V)) (t : Slot V),
    Sorted m → (∀ x ∈ m, ¬ (e.r < x.r ∧ x.clash e)) →
    step (fold (effs P m) t) (e.eff P) = fold (effs P (ins e m)) t
  | [], _, _, _ => rfl
  | x :: xs, t, hs, hc => by
    have hs' := hs
    unfold Sorted at hs'
    rw [List.pairwise_cons] at hs'
    unfold ins
    split
    · rename_i hlt
      have hall : ∀ y ∈ x :: xs, e.r < y.r ∧ ¬ y.clash e := by
        intro y hy
        have hey : e.r < y.r := by
          simp only [List.mem_cons] at hy
          rcases hy with rfl | hy
          · exact hlt
          · rcases Rank.lt_trichotomy x.r y.r with h | h | h
            · exact Rank.lt_trans hlt h
            · exact h ▸ hlt
            · exact absurd h (hs'.1 y hy)
        exact ⟨hey, fun hcl => hc y hy ⟨hey, hcl⟩⟩
      rw [pass P e (x :: xs) t hall]
      rfl
    · have ih := step_ins P e xs (step t (x.eff P)) hs'.2 (fun y hy => hc y (by simp [hy]))
      simp only [effs, List.map_cons, fold_cons] at ih ⊢
      exact ih

theorem rbs_snoc {e : PEff V} : ∀ {l : List (PEff V)}, RBS (l ++ [e]) →
    RBS l ∧ ∀ x ∈ l, ¬ (e.r < x.r ∧ x.clash e)
  | [], _ => ⟨trivial, by simp⟩
  | x :: xs, h => by
    simp only [List.cons_append, RBS] at h
    have ih := rbs_snoc h.2
    refine ⟨⟨fun y hy => h.1 y (by simp [hy]), ih.1⟩, ?_⟩
    intro y hy
    simp only [List.mem_cons] at hy
    rcases hy with rfl | hy
    · exact h.1 e (by simp)
    · exact ih.2 y hy

theorem rsort_snoc (l : List (PEff V)) (e : PEff V) : rsort (l ++ [e]) = ins e (rsort l) := by
  simp [rsort, List.foldl_append]

theorem mem_rsort {y : PEff V} : ∀ {l : List (PEff V)}, y ∈ rsort l ↔ y ∈ l := by
  intro l
  induction l using snoc_induction with
  | nil => simp [rsort]
  | snoc l e ih => rw [rsort_snoc, mem_ins, ih]; simp [or_comm]

theorem sorted_rsort : ∀ (l : List (PEff V)), Sorted (rsort l) := by
  intro l
  induction l using snoc_induction with
  | nil => simp [rsort, Sorted]
  | snoc l e ih => rw [rsort_snoc]; exact sorted_ins e ih

/-- **(a) Rank order.** For one principal's framed ops at one name, folding them in their
arrival order gives what folding them in rank order gives, over any slot, provided no reset
arrives after a sum of the same principal that outranks it (`RBS`). -/
theorem rank_order (P : Nat) (s : Slot V) :
    ∀ (l : List (PEff V)), RBS l → fold (effs P l) s = fold (effs P (rsort l)) s := by
  intro l
  induction l using snoc_induction with
  | nil => intro; rfl
  | snoc l e ih =>
    intro h
    have ⟨hl, he⟩ := rbs_snoc h
    rw [rsort_snoc, ← step_ins P e (rsort l) s (sorted_rsort l)
      (fun x hx => he x (mem_rsort.mp hx))]
    simp only [effs, List.map_append, List.map_cons, List.map_nil, fold_append, fold_cons,
      fold_nil]
    have := ih hl
    simp only [effs] at this
    rw [this]

theorem perm_rsort : ∀ (l : List (PEff V)), rsort l ~ l := by
  intro l
  induction l using snoc_induction with
  | nil => simp [rsort]
  | snoc l e ih =>
    rw [rsort_snoc]
    have hins : ∀ (m : List (PEff V)), ins e m ~ e :: m := by
      intro m
      induction m with
      | nil => simp [ins]
      | cons x xs ihm =>
        unfold ins
        split
        · exact List.Perm.refl _
        · exact (ihm.cons x).trans (List.Perm.swap e x xs)
    exact (hins _).trans ((ih.cons e).trans (List.perm_append_singleton e l).symm)

theorem eq_of_perm_sorted : ∀ {l1 l2 : List (PEff V)}, l1 ~ l2 →
    l1.Pairwise (fun a b => a.r < b.r) → l2.Pairwise (fun a b => a.r < b.r) → l1 = l2
  | [], _, h, _, _ => h.nil_eq
  | _ :: _, [], h, _, _ => absurd h.length_eq (by simp)
  | a :: l1, b :: l2, h, h1, h2 => by
    rw [List.pairwise_cons] at h1 h2
    have hab : a = b := by
      by_cases hne : a = b
      · exact hne
      · have ha : a ∈ l2 := by
          have : a ∈ b :: l2 := h.mem_iff.mp (by simp)
          simp only [List.mem_cons] at this
          exact this.resolve_left hne
        have hb : b ∈ l1 := by
          have : b ∈ a :: l1 := h.mem_iff.mpr (by simp)
          simp only [List.mem_cons] at this
          exact this.resolve_left (Ne.symm hne)
        exact absurd (h2.1 a ha) (Rank.lt_asymm (h1.1 b hb))
    subst hab
    rw [eq_of_perm_sorted (List.Perm.cons_inv h) h1.2 h2.2]

theorem strict_rsort (l : List (PEff V)) (hd : l.Pairwise (fun a b => a.r ≠ b.r)) :
    (rsort l).Pairwise (fun a b => a.r < b.r) := by
  have hd' : (rsort l).Pairwise (fun a b => a.r ≠ b.r) :=
    (perm_rsort l).symm.pairwise hd (fun h => Ne.symm h)
  exact ((sorted_rsort l).and hd').imp fun ⟨h1, h2⟩ => Rank.lt_of_not_lt_of_ne h1 (Ne.symm h2)

/-- **(a) Arrival order.** Two arrival orders of the same framed ops of one principal, with
distinct ranks and each `RBS`, fold to the same slot. -/
theorem arrival_free (P : Nat) (s : Slot V) (l1 l2 : List (PEff V)) (hp : l1 ~ l2)
    (hd : l1.Pairwise (fun a b => a.r ≠ b.r)) (h1 : RBS l1) (h2 : RBS l2) :
    fold (effs P l1) s = fold (effs P l2) s := by
  rw [rank_order P s l1 h1, rank_order P s l2 h2]
  have hd2 : l2.Pairwise (fun a b => a.r ≠ b.r) := hp.pairwise hd (fun h => Ne.symm h)
  rw [eq_of_perm_sorted (((perm_rsort l1).trans hp).trans (perm_rsort l2).symm)
    (strict_rsort l1 hd) (strict_rsort l2 hd2)]

/-- Without `RBS` the theorem is false: a reset arriving after a sum that outranks it erases
the sum, where rank order counts it. The smallest case, one reset and one sum. -/
def r1 : Rank := ⟨1, 0, 0, 0, 0⟩
def r2 : Rank := ⟨2, 0, 0, 0, 0⟩

example : fold (effs 0 [(⟨r2, .sum 1, 2⟩ : PEff Nat), ⟨r1, .reset (.count 0), 1⟩]) {} ≠
    fold (effs 0 (rsort [(⟨r2, .sum 1, 2⟩ : PEff Nat), ⟨r1, .reset (.count 0), 1⟩])) {} := by
  decide

/-! ## The container: names, ops, records -/

abbrev Name := List Nat

/-- A keyed op. A strip at `k` resets every name under `k` except those it keeps. -/
inductive Op (V : Type) where
  | put (n : Name) (v : Content V)
  | take (n : Name)
  | strip (k : Name) (keep : List Name)
  | sum (n : Name) (d : Int)
deriving DecidableEq, Repr

/-- What an op does at one name, if anything. -/
def Op.at : Op V → Name → Option (Act V)
  | .put m v, n => if m = n then some (.reset v) else none
  | .take m, n => if m = n then some (.reset .none) else none
  | .strip k keep, n => if k.isPrefixOf n && !keep.contains n then some (.reset .none) else none
  | .sum m d, n => if m = n then some (.sum d) else none

/-- A record: framed by a principal at `(L, writer, frame, chain)`, or plain. Its op at index
`i` ranks `(L, writer, frame, chain, i)`. -/
structure Record (V : Type) where
  id : Nat
  principal : Option Nat
  L : Nat := 0
  writer : Nat := 0
  frame : Nat := 0
  chain : Nat := 0
  ops : List (Op V)
deriving Repr

def Record.rank (r : Record V) (i : Nat) : Rank := ⟨r.L, r.writer, r.frame, r.chain, i⟩

def Record.who (r : Record V) (i : Nat) : Who :=
  match r.principal with
  | some p => .framed p (r.rank i)
  | none => .plain

def Record.from (r : Record V) (n : Name) : Nat → List (Op V) → List (Eff V)
  | _, [] => []
  | i, o :: os =>
    match o.at n with
    | some a => ⟨r.who i, a, r.id⟩ :: r.from n (i + 1) os
    | none => r.from n (i + 1) os

/-- The record's ops at one name, in op order. -/
def Record.at (r : Record V) (n : Name) : List (Eff V) := r.from n 0 r.ops

def State (V : Type) := Name → Slot V

def State.empty : State V := fun _ => {}

/-- The deployment's fold: records in commit order, each op in op order. A device places the
frames it holds over its head with the same function (R4: no wait, no take-back). -/
def run (rs : List (Record V)) (s : State V) : State V :=
  rs.foldl (fun s r => fun n => fold (r.at n) (s n)) s

/-- The container is its names folded one by one. -/
theorem State.at_fold : ∀ (rs : List (Record V)) (s : State V) (n : Name),
    run rs s n = fold (rs.flatMap (·.at n)) (s n)
  | [], _, _ => rfl
  | r :: rs, s, n => by
    simp only [run, List.foldl_cons, List.flatMap_cons, fold_append]
    exact State.at_fold rs _ n

/-! ## (b) No loss: an op never overwrites a standing write of its own principal that outranks it -/

/-- **(b) No loss.** While a framed write of principal `P` at rank `f` stands at a name (the
floor is `(P, f)`), an op of `P` ranked at or below `f` leaves the slot exactly as it is. -/
theorem no_loss (s : Slot V) (P : Nat) (f r : Rank) (a : Act V) (i : Nat)
    (hf : s.floor = some (P, f)) (hr : ¬ f < r) : step s ⟨.framed P r, a, i⟩ = s := by
  simp [step, blocks, hf, hr]

/-- **(b) The floor only rises** under the principal's own ops: after any op of `P`, the floor
is still `P`'s, at a rank not below the one before. -/
theorem floor_rises (s : Slot V) (P : Nat) (f r : Rank) (a : Act V) (i : Nat)
    (hf : s.floor = some (P, f)) :
    ∃ g, (step s ⟨.framed P r, a, i⟩).floor = some (P, g) ∧ ¬ g < f := by
  by_cases h : f < r
  · cases a with
    | reset c => exact ⟨r, by simp [step, blocks, hf, h, Who.floor], Rank.lt_asymm h⟩
    | sum d => exact ⟨f, by simp [step, blocks, hf, h], Rank.lt_irrefl f⟩
  · exact ⟨f, by rw [no_loss s P f r a i hf h]; exact hf, Rank.lt_irrefl f⟩

/-- Within one record, a later op outranks an earlier one (C2: the op index is in the rank). -/
theorem record_rank_lt (r : Record V) {i j : Nat} (h : i < j) : r.rank i < r.rank j := by
  exact Or.inr ⟨rfl, Or.inr ⟨rfl, Or.inr ⟨rfl, Or.inr ⟨rfl, h⟩⟩⟩⟩

/-- The C2 shapes hold. `[take x, put x 7]` in one record leaves 7, and `[strip k, sum k/c +5]`
leaves the 5. -/
def c2take : Record Nat := { id := 1, principal := some 0, L := 1, ops := [.take [1], .put [1] (.val 7)] }
def c2strip : Record Nat := { id := 1, principal := some 0, L := 1, ops := [.strip [1] [], .sum [1, 2] 5] }

example : (run [c2take] State.empty [1]).content = .val 7 := by
  decide

example : (run [c2strip] State.empty [1, 2]).content = .count 5 := by
  decide

/-- Without the op index the C2 shapes lose the record's own second op: both ops would share
one rank, and the second is skipped behind the floor the first set. -/
example : fold [(⟨.framed 0 r1, .reset .none, 1⟩ : Eff Nat), ⟨.framed 0 r1, .reset (.val 7), 1⟩]
    {} = { content := .none, floor := some (0, r1), src := some 1 } := by
  decide

example : fold [(⟨.framed 0 r1, .reset .none, 1⟩ : Eff Nat), ⟨.framed 0 r1, .sum 5, 1⟩]
    {} = { content := .none, floor := some (0, r1), src := some 1 } := by
  decide

/-! ## (c) A device's placement agrees with the deployment's fold (P4) -/

/-- **(c) Placement.** A device holds the head `H` (a prefix of commit order) and places the
frames it holds over it in its arrival order `A`; the deployment folds `H` and then the same
frames in commit order `T`. The two agree when:
- (P1) every op after the head is a framed op of one principal `P`;
- (P2) the ops' ranks are distinct;
- (P3) both orders are `RBS` (no reset after a sum of `P` that outranks it);
- (P4) `A` and `T` hold the same ops. -/
theorem placed (P : Nat) (s0 : Slot V) (H : List (Eff V)) (A T : List (PEff V)) (hp : A ~ T)
    (hd : T.Pairwise (fun a b => a.r ≠ b.r)) (hA : RBS A) (hT : RBS T) :
    fold (H ++ effs P A) s0 = fold (H ++ effs P T) s0 := by
  rw [fold_append, fold_append]
  exact arrival_free P _ A T hp (hp.symm.pairwise hd (fun h => Ne.symm h)) hA hT

/-- Drop (P1), a plain write: commit order puts it between two framed puts, the device places
it last. -/
example : fold [(⟨.framed 0 ⟨10, 0, 0, 0, 0⟩, .reset (.val 1), 1⟩ : Eff Nat),
      ⟨.plain, .reset (.val 9), 2⟩, ⟨.framed 0 ⟨3, 1, 0, 0, 0⟩, .reset (.val 2), 3⟩] {} ≠
    fold [⟨.framed 0 ⟨3, 1, 0, 0, 0⟩, .reset (.val 2), 3⟩,
      ⟨.framed 0 ⟨10, 0, 0, 0, 0⟩, .reset (.val 1), 1⟩, ⟨.plain, .reset (.val 9), 2⟩] {} := by
  decide

/-- Drop (P1), a second principal: each principal's floor ignores the other's rank, so the
two puts stand in arrival order. -/
example : fold [(⟨.framed 1 ⟨100, 0, 0, 0, 0⟩, .reset (.val 1), 1⟩ : Eff Nat),
      ⟨.framed 0 ⟨1, 0, 0, 0, 0⟩, .reset (.val 2), 2⟩] {} ≠
    fold [⟨.framed 0 ⟨1, 0, 0, 0, 0⟩, .reset (.val 2), 2⟩,
      ⟨.framed 1 ⟨100, 0, 0, 0, 0⟩, .reset (.val 1), 1⟩] {} := by
  decide

/-- Drop (P2), equal ranks (two copies of one frame and op): the first to arrive stands. -/
example : fold (effs 0 [(⟨r1, .reset (.val 1), 1⟩ : PEff Nat), ⟨r1, .reset (.val 2), 2⟩]) {} ≠
    fold (effs 0 [⟨r1, .reset (.val 2), 2⟩, (⟨r1, .reset (.val 1), 1⟩ : PEff Nat)]) {} := by
  decide

/-- Drop (P3): the commit order has the reset first, the device placed the sum first. -/
example : fold (effs 0 [(⟨r1, .reset (.count 0), 1⟩ : PEff Nat), ⟨r2, .sum 1, 2⟩]) {} ≠
    fold (effs 0 [(⟨r2, .sum 1, 2⟩ : PEff Nat), ⟨r1, .reset (.count 0), 1⟩]) {} := by
  decide

/-! ## R3 and the narrow wait -/

/-- **R3 Absorb.** A device stamps its next frame one past every stamp it placed or landed, so
each of its ops outranks every op it saw, whatever the rest of the rank. -/
def absorb (clock : Nat) (seen : List Nat) : Nat := seen.foldl max clock + 1

theorem absorb_gt (clock : Nat) : ∀ (seen : List Nat), ∀ L ∈ seen, L < absorb clock seen := by
  intro seen
  suffices h : ∀ c, (∀ L ∈ seen, L ≤ seen.foldl max c) ∧ c ≤ seen.foldl max c by
    intro L hL; have := (h clock).1 L hL; simp only [absorb]; omega
  induction seen with
  | nil => intro c; simp
  | cons x xs ih =>
    intro c
    simp only [List.foldl_cons, List.mem_cons]
    have := ih (max c x)
    refine ⟨fun L hL => ?_, by omega⟩
    rcases hL with rfl | hL
    · omega
    · exact this.1 L hL

theorem absorb_rank (a b : Rank) (h : a.L < b.L) : a < b := Or.inl h

def Content.addAll (c : Content V) (ds : List Int) : Content V := ds.foldl Content.add c

theorem sums_fold (P : Nat) (ar : Rank) : ∀ (bs : List (PEff V)) (ds : List Int)
    (c : Content V) (src0 : Option Nat), bs.map (·.act) = ds.map .sum → (∀ b ∈ bs, ar < b.r) →
    (fold (effs P bs) { content := c, floor := some (P, ar), src := src0 }).content =
      c.addAll ds ∧
    (fold (effs P bs) { content := c, floor := some (P, ar), src := src0 }).floor = some (P, ar)
  | [], [], _, _, _, _ => ⟨rfl, rfl⟩
  | [], _ :: _, _, _, hd, _ => by simp at hd
  | _ :: _, [], _, _, hd, _ => by simp at hd
  | b :: bs, d :: ds, c, src0, hd, hb => by
    simp only [List.map_cons, List.cons.injEq] at hd
    have hbr : ar < b.r := hb b (by simp)
    have hstep : step ({ content := c, floor := some (P, ar), src := src0 } : Slot V)
        (b.eff P) = { content := c.add d, floor := some (P, ar), src := none } := by
      rcases b with ⟨br, ba, bsrc⟩
      simp only at hd hbr
      rw [hd.1]
      simp [step, blocks, PEff.eff, hbr]
    simp only [effs, List.map_cons, fold_cons, hstep]
    exact sums_fold P ar bs ds (c.add d) none hd.2 (fun b' hb' => hb b' (by simp [hb']))

/-- **(d) The narrow wait loses no increment.** A record's sums over a reset they saw: the reset
`a` (count to `c`) commits first (R2 as ruled, the sum's push waits for `a`'s admission) and
every sum outranks it (R3). In that order each increment lands on the reset, once, and the
reset's floor stands. -/
theorem wait_counts (P : Nat) (s : Slot V) (a : PEff V) (c : Content V) (ha : a.act = .reset c)
    (hs : blocks s.floor (.framed P a.r) = false) (bs : List (PEff V)) (ds : List Int)
    (hd : bs.map (·.act) = ds.map .sum) (hb : ∀ b ∈ bs, a.r < b.r) :
    (fold (effs P (a :: bs)) s).content = c.addAll ds ∧
      (fold (effs P (a :: bs)) s).floor = some (P, a.r) := by
  have h0 : step s (a.eff P) = { content := c, floor := some (P, a.r), src := some a.src } := by
    rcases a with ⟨ar, aa, asrc⟩
    simp only at ha; subst ha
    simp [step, PEff.eff, hs, Who.floor]
  have := sums_fold P a.r bs ds c (some a.src) hd hb
  simp only [effs, List.map_cons, fold_cons, h0] at this ⊢
  exact this

/-- Without the wait the sum may commit before the reset it saw, and the reset erases it
(the count-reset shape: Python's NOREASSERT). -/
example : (fold (effs 0 [(⟨r2, .sum 1, 2⟩ : PEff Nat), ⟨r1, .reset (.count 0), 1⟩]) {}).content =
    .count 0 := by
  decide

/-! ## (e) C4: floors below every replica's admitted front can go -/

/-- Drop a floor of `P` whose stamp is at or below `F`. -/
def collect (P F : Nat) (s : Slot V) : Slot V :=
  match s.floor with
  | some (p, f) => if p = P ∧ f.L ≤ F then { s with floor := none } else s
  | none => s

/-- The ops that can still arrive after the collection: every framed op of `P` stamped above
`F`. A replica's frames reach the deployment in its own order and its stamps rise, so when `F`
is the least admitted stamp over `P`'s replicas, every later frame of `P` is above it. -/
def Above (P F : Nat) (e : Eff V) : Prop :=
  match e.who with
  | .framed p r => p = P → F < r.L
  | .plain => True

theorem collect_step (P F : Nat) (s : Slot V) (e : Eff V) (he : Above P F e) :
    collect P F (step s e) = collect P F (step (collect P F s) e) := by
  rcases s with ⟨sc, sf, ss⟩
  rcases e with ⟨w, a, i⟩
  rcases sf with _ | ⟨q, f⟩
  · rfl
  · by_cases hc : q = P ∧ f.L ≤ F
    · obtain ⟨hq, hfl⟩ := hc
      subst hq
      rcases w with ⟨p, r⟩ | _
      · simp only [Above] at he
        by_cases hp : q = p
        · have hlt : f < r := absorb_rank f r (by have := he hp.symm; omega)
          subst hp
          cases a <;> simp [step, blocks, hlt, collect, hfl, Who.floor]
        · have hp' : p ≠ q := fun h => hp h.symm
          cases a <;> simp [step, blocks, hp, hp', collect, hfl, Who.floor]
      · cases a <;> simp [step, blocks, collect, hfl, Who.floor]
    · have hcol : collect P F ({ content := sc, floor := some (q, f), src := ss } : Slot V) =
          { content := sc, floor := some (q, f), src := ss } := by simp [collect, hc]
      rw [hcol]

/-- **(e) Collection changes no later result.** Over any later ops that the front allows,
the slot folded from the collected floor equals the slot folded from the kept floor, once its
own collectable floor is dropped too; its value is the same at every step. -/
theorem collect_fold (P F : Nat) : ∀ (l : List (Eff V)) (s : Slot V), (∀ e ∈ l, Above P F e) →
    collect P F (fold l s) = collect P F (fold l (collect P F s))
  | [], s, _ => by
    simp only [fold_nil]
    rcases s with ⟨sc, sf, ss⟩
    rcases sf with _ | ⟨q, f⟩
    · rfl
    · by_cases hc : q = P ∧ f.L ≤ F <;> simp [collect, hc]
  | e :: l, s, h => by
    simp only [fold_cons]
    rw [collect_fold P F l (step s e) (fun x hx => h x (by simp [hx])),
      collect_step P F s e (h e (by simp)),
      ← collect_fold P F l (step (collect P F s) e) (fun x hx => h x (by simp [hx]))]

theorem collect_content (P F : Nat) (s : Slot V) : (collect P F s).content = s.content := by
  unfold collect; split
  · split <;> rfl
  · rfl

/-- The front must be the least over the replicas: a floor above a slower replica's front still
blocks that replica's older frame, and dropping it lets the older frame overwrite. -/
example : fold [(⟨.framed 0 ⟨2, 1, 0, 0, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
      { content := .val 5, floor := some (0, ⟨3, 0, 0, 0, 0⟩), src := some 1 } ≠
    fold [(⟨.framed 0 ⟨2, 1, 0, 0, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
      { content := .val 5, floor := none, src := some 1 } := by
  decide

/-! ## (f) Cost: register compares per op -/

/-- A value with the steps counted to reach it. -/
structure Counted (α : Type) where
  val : α
  steps : Nat

instance : Monad Counted where
  pure a := ⟨a, 0⟩
  bind m f := let r := f m.val; ⟨r.val, m.steps + r.steps⟩

def Counted.tick (a : α) : Counted α := ⟨a, 1⟩

/-- A container header on the path to a name: no strip, a framed strip's mark, or a plain
strip (which clears the floors under it, C3). -/
def mark : Option Who → Option (Nat × Rank) → Option (Nat × Rank)
  | none, acc => acc
  | some .plain, _ => none
  | some (.framed p r), some (q, f) => if q = p ∧ r < f then some (q, f) else some (p, r)
  | some (.framed p r), none => some (p, r)

/-- The floor an op meets at a name: one compare per header from the root down, then one at the
slot, whose own floor stands when the slot exists. -/
def walk : List (Option Who) → Option (Nat × Rank) → Counted (Option (Nat × Rank))
  | [], acc => pure acc
  | h :: hs, acc => do let a ← Counted.tick (mark h acc); walk hs a

def floorAt (path : List (Option Who)) (slot : Option (Option (Nat × Rank))) :
    Counted (Option (Nat × Rank)) := do
  let acc ← walk path none
  match slot with
  | some f => Counted.tick f
  | none => Counted.tick acc

theorem walk_steps : ∀ (hs : List (Option Who)) (acc : Option (Nat × Rank)),
    (walk hs acc).steps = hs.length
  | [], _ => rfl
  | h :: hs, acc => by
    simp only [walk, bind, Counted.tick, List.length_cons]
    rw [walk_steps hs]; omega

/-- **(f) Upper bound.** An op at a name of depth `d` (its path holds `d` headers) costs exactly
`d + 1` register compares, whatever the headers hold. -/
theorem floorAt_steps (path : List (Option Who)) (slot : Option (Option (Nat × Rank))) :
    (floorAt path slot).steps = path.length + 1 := by
  unfold floorAt
  cases slot <;> simp [bind, Counted.tick, walk_steps]

theorem walk_none : ∀ (k : Nat) (acc : Option (Nat × Rank)),
    (walk (List.replicate k none) acc).val = acc
  | 0, _ => rfl
  | k + 1, acc => by
    simp only [List.replicate_succ, walk, bind, Counted.tick, mark]
    exact walk_none k acc

/-- **(f) Lower bound.** Every header on the path can decide the floor: with all others empty,
a mark at position `j` (of any `j + 1 + k` headers) gives a floor and its absence gives none, so
an algorithm that skips any one of the `d` headers, or the slot, answers one of the two wrong. -/
theorem floorAt_needs_header (j k : Nat) (p : Nat) (r : Rank) :
    (floorAt (List.replicate j none ++ some (.framed p r) :: List.replicate k none) none).val =
      some (p, r) ∧
    (floorAt (List.replicate j none ++ none :: List.replicate k none) none).val = none := by
  have hw : ∀ (j : Nat) (hs : List (Option Who)) (acc : Option (Nat × Rank)),
      (walk (List.replicate j none ++ hs) acc).val = (walk hs acc).val := by
    intro j; induction j with
    | zero => intro hs acc; rfl
    | succ j ih =>
      intro hs acc
      simp only [List.replicate_succ, List.cons_append, walk, bind, Counted.tick, mark]
      exact ih hs acc
  constructor
  · simp only [floorAt, bind, Counted.tick]
    rw [hw]; simp only [walk, bind, Counted.tick, mark]; rw [walk_none]
  · simp only [floorAt, bind, Counted.tick]
    rw [hw]; simp only [walk, bind, Counted.tick, mark]; rw [walk_none]

theorem floorAt_needs_slot (path : List (Option Who)) (p : Nat) (r : Rank) :
    (floorAt path (some (some (p, r)))).val = some (p, r) ∧
    (floorAt path (some none)).val = none := by
  simp [floorAt, bind, Counted.tick]

/-! ## C6: the stamp cap -/

/-- The greatest integer a Convex number holds exactly, `Number.MAX_SAFE_INTEGER`. -/
def cap : Nat := 2 ^ 53 - 1

/-- A framed record stamped above the cap is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`
and writes nothing; no device absorbs or places it. -/
def admissible (L : Nat) : Bool := L ≤ cap

/-- A device's next stamp: one past its clock, held at the cap. -/
def stamp (clock : Nat) : Nat := min (clock + 1) cap

/-- A frame at the cap ranks by commit order: its ops are plain (they clear floors and no floor
skips them). Below the cap it ranks by its stamp. -/
def Who.at (p : Nat) (r : Rank) : Who := if r.L < cap then .framed p r else .plain

/-- **C6 Admissible.** Every stamp a device makes is admitted. -/
theorem stamp_admissible (clock : Nat) : admissible (stamp clock) = true := by
  unfold admissible stamp; simp only [decide_eq_true_eq]; exact Nat.min_le_right _ _

/-- **C6 Never bricked.** After a device absorbs any frame of its principal (clock at or past
the frame's stamp, the frame admissible), its next write at that name applies: the bad frame's
floor never skips it, so one bad frame never stops the principal's writes, at any clock. -/
theorem never_bricked (s : Slot V) (P clock : Nat) (f : Rank) (hf : s.floor = some (P, f))
    (habs : f.L ≤ clock) (r : Rank) (hr : r.L = stamp clock) (c : Content V) (i : Nat) :
    (step s ⟨Who.at P r, .reset c, i⟩).content = c := by
  unfold Who.at
  split
  · rename_i hlt
    have : f < r := absorb_rank f r (by simp only [stamp] at hr; omega)
    simp [step, blocks, hf, this]
  · simp [step, blocks]

/-- The bad frame's floor is gone after that write: a stamp below the cap leaves its own floor,
one at the cap leaves none. -/
theorem bricked_floor_cleared (s : Slot V) (P clock : Nat) (f : Rank)
    (hf : s.floor = some (P, f)) (habs : f.L ≤ clock) (r : Rank) (hr : r.L = stamp clock)
    (c : Content V) (i : Nat) :
    (step s ⟨Who.at P r, .reset c, i⟩).floor ≠ some (P, f) := by
  unfold Who.at
  split
  · rename_i hlt
    have hfr : f < r := absorb_rank f r (by simp only [stamp] at hr; omega)
    have hne : r ≠ f := fun h => by rw [h] at hfr; exact Rank.lt_irrefl f hfr
    simp [step, blocks, hf, hfr, Who.floor, hne]
  · simp [step, blocks, Who.floor]

/-- Refusing above the cap alone bricks: a device that absorbed a frame stamped at the cap
needs a stamp past it, which is refused, and every later stamp is past it too. -/
example : admissible (cap + 1) = false := by decide

/-! ## Defects in the rules as ruled -/

/-- **Defect: C3 resurrects a superseded write.** `b` (rank `L = 1`) happened before `a`
(`L = 2`, its author saw `b`); `a` commits, a plain write `W` commits, then `b`'s own push
lands. W clears `a`'s floor, so `b` applies and stands over both `W` and the write `a` that
superseded it: by `s.py`'s causal rule, a loss. No sequence of the fixtures has a plain write
after the head, so the 65 and the random sessions cannot show it. -/
example : (fold [(⟨.framed 0 r2, .reset (.val 2), 2⟩ : Eff Nat), ⟨.plain, .reset (.val 9), 9⟩,
    ⟨.framed 0 r1, .reset (.val 1), 1⟩] {}).content = .val 1 := by
  decide

/-- The register if a plain write left the floor in place (the alternative to C3). -/
def stepKeep (s : Slot V) (e : Eff V) : Slot V :=
  if blocks s.floor e.who then s else
  match e.act, e.who with
  | .reset c, .plain => { content := c, floor := s.floor, src := some e.src }
  | .reset c, w => { content := c, floor := w.floor, src := some e.src }
  | .sum d, _ => { s with content := s.content.add d, src := none }

/-- Under it the same trace leaves `W`, the last write not superseded. -/
example : ([(⟨.framed 0 r2, .reset (.val 2), 2⟩ : Eff Nat), ⟨.plain, .reset (.val 9), 9⟩,
    ⟨.framed 0 r1, .reset (.val 1), 1⟩].foldl stepKeep {}).content = .val 9 := by
  decide

/-- The register if an applied framed sum set the floor, as "an applied framed op sets the
floor" reads literally. -/
def stepLiteral (s : Slot V) (e : Eff V) : Slot V :=
  if blocks s.floor e.who then s else
  match e.act with
  | .reset c => { content := c, floor := e.who.floor, src := some e.src }
  | .sum d => { content := s.content.add d, floor := e.who.floor, src := none }

/-- **Defect of the literal reading: a sum is lost.** Two concurrent framed sums of one
principal; the outranked one commits second and is skipped behind the first one's floor. The
model's `step` never moves the floor on a sum and counts both. -/
example : ([(⟨.framed 0 r2, .sum 1, 2⟩ : Eff Nat), ⟨.framed 0 r1, .sum 1, 1⟩].foldl stepLiteral
    {}).content = .count 1 ∧
    (fold [(⟨.framed 0 r2, .sum 1, 2⟩ : Eff Nat), ⟨.framed 0 r1, .sum 1, 1⟩] {}).content =
      .count 2 := by
  decide

/-- **Defect of the brief's rank `(L, writer, frame, op)`: copies tie.** Two copies of one frame
(same writer and frame, different chains) rank equal without the chain, and the first to
arrive stands (the (P2) counterexample above); the chain in the rank orders them. -/
example : (⟨1, 0, 1, 7, 0⟩ : Rank) < ⟨1, 0, 1, 8, 0⟩ := by decide

end Embedded
