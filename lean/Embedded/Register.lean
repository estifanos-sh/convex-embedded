/-!
# The keyed register of P2P Design S

The executable model of `docs/spec/fields/conflicts.yaml, Framed` under Design S as ruled on
2026-11-25: one principal's framed writes stand in rank order, every other write in commit order,
and only the principal's own framed reset, or count stating a floor above it, moves its floor
(`Rank::moves` in `crates/sequence/src/chunk/rank.rs`): a plain write or another principal's leaves
it standing.

A framed count states the floor its author's view held at its name, and sums only onto that floor
(`counted`; the law over every commit order is `lean/Embedded/Stood.lean`). So a count made without
having seen an unset of its name is erased by that unset (`Stood.stood_limit`).

A keyed container maps names to slots. A slot holds a value, a count or nothing (a tombstone),
the record that wrote it, and an optional floor: the principal and rank of the framed reset that
stands there, or that a count standing there stated. Every name is folded on its own: a strip at a
prefix `k` is a reset of every name under `k`, so the model is the per-name projection of the
container (`State.at_fold`). An object
item's key in a list or a tree (`docs/spec/fields/merge.yaml, Last`, a `Set`) is one more name:
its floor is kept beside the item's id entry, and every theorem below holds of it unchanged.
-/

set_option linter.unusedSimpArgs false

namespace Embedded

/-- A rank `(L, chain, op index)`, compared lexicographically: the frame's place in its room's
order, `L` before `chain` (`docs/spec/sync/peers.yaml, Ranked`), and the op's place in its record.
Both are the frame's own, fixed when it is written, so a writer rotation, which moves a record to a
fresh writer and counter, never moves its rank (`rotated`). -/
structure Rank where
  L : Nat
  chain : Nat
  op : Nat
deriving DecidableEq, Repr

namespace Rank

def lt (a b : Rank) : Prop :=
  a.L < b.L ∨ (a.L = b.L ∧ (a.chain < b.chain ∨ (a.chain = b.chain ∧ a.op < b.op)))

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

/-- The floor an applied reset leaves where `f` stood: its own where none stands or over its own
principal's; every other write leaves `f` standing. -/
def Who.moves : Who → Option (Nat × Rank) → Option (Nat × Rank)
  | .framed p r, none => some (p, r)
  | .framed p r, some (q, f) => if q = p then some (p, r) else some (q, f)
  | .plain, f => f

/-- The floor C3 left: a framed reset's own rank, none for a plain one. Kept for the defect it
shows (`c3_resurrects`). -/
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

/-- A put or take is a `reset` (a take resets to `none`); a sum adds; a count is a record's
difference, stating the floor its author's view held there. -/
inductive Act (V : Type) where
  | reset (c : Content V)
  | sum (d : Int)
  | count (over : Option (Nat × Rank)) (d : Int)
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

/-- A stated floor above the count's own rank, which no view its author held could show. -/
def above : Option (Nat × Rank) → Who → Bool
  | some (q, f), .framed p r => q == p && decide (r < f)
  | _, _ => false

/-- A floor as a principal `p` ranks against it: its own, else none. -/
def mine (p : Nat) (f : Option (Nat × Rank)) : Option (Nat × Rank) := f.filter (·.1 == p)

/-- A count difference over the floor `g` (`docs/spec/fields/conflicts.yaml, Framed`). A plain one
adds. A framed one stating a floor above its own rank, or one below the floor at the name, is
no work; stating that floor, it adds; stating one above it, it sets that floor and starts the sum
again, where no other principal's stands. -/
def counted (s : Slot V) (w : Who) (g : Option (Nat × Rank)) (d : Int) : Slot V :=
  let summed : Slot V := { s with content := s.content.add d, src := none }
  match w with
  | .plain => summed
  | .framed p _ =>
    if above g w then s else
    match mine p s.floor, mine p g with
    | none, none => summed
    | some _, none => s
    | none, some f =>
      if s.floor = none then { content := .count d, floor := some f, src := none } else summed
    | some (_, a), some (q, b) =>
      if a = b then summed
      else if a < b then { content := .count d, floor := some (q, b), src := none }
      else s

/-- One op at one name. An applied reset moves the floor as `Who.moves` says; a count moves it as
`counted` says. -/
def step (s : Slot V) (e : Eff V) : Slot V :=
  match e.act with
  | .count g d => counted s e.who g d
  | .reset c =>
    if blocks s.floor e.who then s else
    { content := c, floor := e.who.moves s.floor, src := some e.src }
  | .sum d => if blocks s.floor e.who then s else { s with content := s.content.add d, src := none }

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

/-- No other principal's floor stands at the slot: `P`'s framed ops there compare ranks. Where
another principal's floor stands, `P`'s resets apply in commit order and leave it (`Who.moves`),
so the theorems over `P`'s ops below each hold over a slot `P` owns or no one does. -/
def Mine (P : Nat) (s : Slot V) : Prop := ∀ q f, s.floor = some (q, f) → q = P

theorem mine_step (P : Nat) (s : Slot V) (e : PEff V) (h : Mine P s) : Mine P (step s (e.eff P)) := by
  intro q f hf
  rcases e with ⟨er, ea, es⟩
  rcases s with ⟨sc, sf, ss⟩
  rcases sf with _ | ⟨q', f'⟩
  · cases ea with
    | count g d =>
      rcases g with _ | ⟨qg, fg⟩
      · simp [step, counted, mine, above, blocks, PEff.eff] at hf
      · simp only [step, counted, mine, above, blocks, PEff.eff, Option.filter] at hf
        grind
    | reset c => simp_all [step, blocks, PEff.eff, Who.moves]
    | sum d => simp_all [step, blocks, PEff.eff]
  · have := h q' f' rfl
    subst this
    cases ea with
    | count g d =>
      rcases g with _ | ⟨qg, fg⟩
      · simp [step, counted, mine, above, blocks, PEff.eff, Option.filter] at hf
        grind
      · simp only [step, counted, mine, above, blocks, PEff.eff, Option.filter] at hf
        grind
    | reset c =>
      simp only [step, blocks, PEff.eff, Who.moves] at hf
      grind
    | sum d =>
      simp only [step, blocks, PEff.eff] at hf
      grind

/-- A keyed container's framed op: a count, or a reset writing no count, for a count's name takes
unsets alone. -/
def PEff.keyed (e : PEff V) : Prop :=
  match e.act with
  | .reset (.count _) | .sum _ => False
  | _ => True

theorem Content.add_comm (c : Content V) (a b : Int) :
    (c.add a).add b = (c.add b).add a := by
  cases c <;> simp [Content.add] <;> omega

theorem mine_none (p : Nat) : mine p none = none := rfl

theorem mine_own (p : Nat) (r : Rank) : mine p (some (p, r)) = some (p, r) := by
  simp [mine, Option.filter]

theorem own (p : Nat) (g : Option (Nat × Rank)) : mine p g = none ∨ ∃ r, mine p g = some (p, r) := by
  rcases g with _ | ⟨q, r⟩
  · exact .inl rfl
  · by_cases h : q = p
    · subst h
      exact .inr ⟨r, mine_own q r⟩
    · exact .inl (by simp [mine, Option.filter, h])

theorem blocks_none (w : Who) : blocks none w = false := by
  cases w <;> rfl

theorem blocks_own (p : Nat) (f r : Rank) : blocks (some (p, f)) (.framed p r) = !decide (f < r) := by
  simp [blocks]

/-- Two counts of one principal commute, whatever their ranks (`Stood.stood_comm`). -/
theorem counted_comm (P : Nat) (t : Slot V) (hm : Mine P t) (r r' : Rank)
    (g g' : Option (Nat × Rank)) (d d' : Int) :
    counted (counted t (.framed P r) g d) (.framed P r') g' d' =
      counted (counted t (.framed P r') g' d') (.framed P r) g d := by
  rcases t with ⟨tc, tf, ts⟩
  have htf : tf = none ∨ ∃ f, tf = some (P, f) := by
    rcases tf with _ | ⟨q, f⟩
    · exact .inl rfl
    · exact .inr ⟨f, by rw [hm q f rfl]⟩
  by_cases h : above g (.framed P r)
  · have still : ∀ u : Slot V, counted u (.framed P r) g d = u := fun u => by simp [counted, h]
    rw [still, still]
  by_cases h' : above g' (.framed P r')
  · have still : ∀ u : Slot V, counted u (.framed P r') g' d' = u := fun u => by simp [counted, h']
    rw [still, still]
  rcases own P g with e | ⟨b, e⟩ <;> rcases own P g' with e' | ⟨b', e'⟩ <;>
    rcases htf with rfl | ⟨f, rfl⟩
  all_goals try (simp [counted, mine_none, mine_own, h, h', e, e', Content.add_comm]; done)
  · rcases Rank.lt_trichotomy f b' with x | x | x
    · have n : f ≠ b' := fun z => Rank.lt_irrefl f (z ▸ x)
      simp [counted, mine_own, h, h', e, e', x, n]
    · subst x
      simp [counted, mine_own, h, h', e, e']
    · have n : f ≠ b' := fun z => Rank.lt_irrefl f (z ▸ x)
      simp [counted, mine_own, h, h', e, e', n, Rank.lt_asymm x]
  · rcases Rank.lt_trichotomy f b with x | x | x
    · have n : f ≠ b := fun z => Rank.lt_irrefl f (z ▸ x)
      simp [counted, mine_own, h, h', e, e', x, n]
    · subst x
      simp [counted, mine_own, h, h', e, e']
    · have n : f ≠ b := fun z => Rank.lt_irrefl f (z ▸ x)
      simp [counted, mine_own, h, h', e, e', n, Rank.lt_asymm x]
  · rcases Rank.lt_trichotomy b b' with x | x | x
    · have n : b ≠ b' := fun z => Rank.lt_irrefl b (z ▸ x)
      simp [counted, mine_none, mine_own, h, h', e, e', x, n, Ne.symm n, Rank.lt_asymm x]
    · subst x
      simp [counted, mine_none, mine_own, h, h', e, e', Content.add, Int.add_comm]
    · have n : b ≠ b' := fun z => Rank.lt_irrefl b' (z ▸ x)
      simp [counted, mine_none, mine_own, h, h', e, e', x, n, Ne.symm n, Rank.lt_asymm x]
  · have ne : ∀ {x y : Rank}, x < y → x ≠ y ∧ y ≠ x ∧ ¬ y < x := fun hxy =>
      ⟨fun z => Rank.lt_irrefl _ (z ▸ hxy), fun z => Rank.lt_irrefl _ (z ▸ hxy), Rank.lt_asymm hxy⟩
    have at_floor : ∀ (c : Content V) (a x : Rank) (src : Option Nat) (w : Rank)
        (k : Option (Nat × Rank)) (n : Int), ¬ above k (.framed P w) = true →
        mine P k = some (P, x) →
        counted ⟨c, some (P, a), src⟩ (.framed P w) k n =
          if a = x then ⟨c.add n, some (P, a), none⟩
          else if a < x then ⟨.count n, some (P, x), none⟩ else ⟨c, some (P, a), src⟩ := by
      intro c a x src w k n hb hk
      simp [counted, hb, hk, mine_own]
    rcases Rank.lt_trichotomy f b with y | y | y <;>
      rcases Rank.lt_trichotomy f b' with z | z | z <;>
      rcases Rank.lt_trichotomy b b' with x | x | x
    all_goals (try exact absurd (Rank.lt_trans (Rank.lt_trans z y) x) (Rank.lt_irrefl _))
    all_goals (try exact absurd (Rank.lt_trans (Rank.lt_trans y z) x) (Rank.lt_irrefl _))
    all_goals
      (try subst y) <;> (try subst z) <;> (try subst x)
    all_goals
      (try have := ne x) <;> (try have := ne y) <;> (try have := ne z)
    all_goals
      simp_all [at_floor _ _ _ _ _ _ _ h e, at_floor _ _ _ _ _ _ _ h' e', Content.add,
        Int.add_comm, Rank.lt_irrefl]
    all_goals exact Content.add_comm tc d d'

/-- Two framed ops of one principal commute when the later-arriving one is outranked. -/
theorem swap (P : Nat) (t : Slot V) (x e : PEff V) (hm : Mine P t) (hr : e.r < x.r)
    (hx : x.keyed) (he : e.keyed) :
    step (step t (x.eff P)) (e.eff P) = step (step t (e.eff P)) (x.eff P) := by
  rcases x with ⟨xr, xa, xs⟩
  rcases e with ⟨er, ea, es⟩
  rcases t with ⟨tc, tf, ts⟩
  simp only at hr
  have hna : ¬ xr < er := Rank.lt_asymm hr
  have htf : tf = none ∨ ∃ f, tf = some (P, f) := by
    rcases tf with _ | ⟨q, f⟩
    · exact .inl rfl
    · exact .inr ⟨f, by rw [hm q f rfl]⟩
  cases xa with
  | sum d => simp [PEff.keyed] at hx
  | reset c =>
    cases ea with
    | sum d => simp [PEff.keyed] at he
    | reset c' =>
      rcases htf with rfl | ⟨f, rfl⟩
      · simp [step, blocks, PEff.eff, Who.moves, hr, hna]
      · by_cases h1 : f < er
        · have h2 : f < xr := Rank.lt_trans h1 hr
          simp [step, blocks, PEff.eff, Who.moves, hr, hna, h1, h2]
        · by_cases h2 : f < xr <;> simp [step, blocks, PEff.eff, Who.moves, hr, hna, h1, h2]
    | count g d =>
      have hc : (c : Content V).add d = .count d := by
        cases c <;> simp_all [PEff.keyed, Content.add]
      rcases g with _ | ⟨q, b⟩ <;> rcases htf with rfl | ⟨f, rfl⟩ <;>
        simp only [step, counted, mine, above, blocks, PEff.eff, Who.moves, Option.filter] <;>
        grind (splits := 40) [Rank.lt_irrefl, Rank.lt_trans, Rank.lt_asymm, Rank.lt_trichotomy]
  | count g d =>
    cases ea with
    | sum d' => simp [PEff.keyed] at he
    | count g' d' => exact counted_comm P _ hm _ _ _ _ _ _
    | reset c =>
      have hc : (c : Content V).add d = .count d := by
        cases c <;> simp_all [PEff.keyed, Content.add]
      rcases g with _ | ⟨q, b⟩ <;> rcases htf with rfl | ⟨f, rfl⟩ <;>
        simp only [step, counted, mine, above, blocks, PEff.eff, Who.moves, Option.filter] <;>
        grind (splits := 40) [Rank.lt_irrefl, Rank.lt_trans, Rank.lt_asymm, Rank.lt_trichotomy]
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

theorem pass (P : Nat) (e : PEff V) (he : e.keyed) :
    ∀ (m : List (PEff V)) (t : Slot V), Mine P t → (∀ x ∈ m, e.r < x.r ∧ x.keyed) →
    step (fold (effs P m) t) (e.eff P) = fold (effs P m) (step t (e.eff P))
  | [], _, _, _ => rfl
  | x :: xs, t, hm, h => by
    have hx := h x (by simp)
    have ih := pass P e he xs (step t (x.eff P)) (mine_step P t x hm)
      (fun y hy => h y (by simp [hy]))
    simp only [effs, List.map_cons, fold_cons] at ih ⊢
    rw [ih, swap P t x e hm hx.1 hx.2 he]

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

theorem step_ins (P : Nat) (e : PEff V) (he : e.keyed) :
    ∀ (m : List (PEff V)) (t : Slot V), Mine P t → Sorted m → (∀ x ∈ m, x.keyed) →
    step (fold (effs P m) t) (e.eff P) = fold (effs P (ins e m)) t
  | [], _, _, _, _ => rfl
  | x :: xs, t, hm, hs, hc => by
    have hs' := hs
    unfold Sorted at hs'
    rw [List.pairwise_cons] at hs'
    unfold ins
    split
    · rename_i hlt
      have hall : ∀ y ∈ x :: xs, e.r < y.r ∧ y.keyed := by
        intro y hy
        have hey : e.r < y.r := by
          simp only [List.mem_cons] at hy
          rcases hy with rfl | hy
          · exact hlt
          · rcases Rank.lt_trichotomy x.r y.r with h | h | h
            · exact Rank.lt_trans hlt h
            · exact h ▸ hlt
            · exact absurd h (hs'.1 y hy)
        exact ⟨hey, hc y hy⟩
      rw [pass P e he (x :: xs) t hm hall]
      rfl
    · have ih := step_ins P e he xs (step t (x.eff P)) (mine_step P t x hm) hs'.2
        (fun y hy => hc y (by simp [hy]))
      simp only [effs, List.map_cons, fold_cons] at ih ⊢
      exact ih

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
arrival order gives what folding them in rank order gives, over any slot no other principal's
floor holds (`Mine`). -/
theorem rank_order (P : Nat) (s : Slot V) (hm : Mine P s) :
    ∀ (l : List (PEff V)), (∀ e ∈ l, e.keyed) → fold (effs P l) s = fold (effs P (rsort l)) s := by
  intro l
  induction l using snoc_induction with
  | nil => intro; rfl
  | snoc l e ih =>
    intro h
    have hl : ∀ x ∈ l, x.keyed := fun x hx => h x (by simp [hx])
    rw [rsort_snoc, ← step_ins P e (h e (by simp)) (rsort l) s hm (sorted_rsort l)
      (fun x hx => hl x (mem_rsort.mp hx))]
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
distinct ranks, fold to the same slot over a slot `P` owns or no one does. -/
theorem arrival_free (P : Nat) (s : Slot V) (hm : Mine P s) (l1 l2 : List (PEff V)) (hp : l1 ~ l2)
    (hd : l1.Pairwise (fun a b => a.r ≠ b.r)) (h1 : ∀ e ∈ l1, e.keyed) :
    fold (effs P l1) s = fold (effs P l2) s := by
  rw [rank_order P s hm l1 h1, rank_order P s hm l2 (fun e he => h1 e (hp.mem_iff.mpr he))]
  have hd2 : l2.Pairwise (fun a b => a.r ≠ b.r) := hp.pairwise hd (fun h => Ne.symm h)
  rw [eq_of_perm_sorted (((perm_rsort l1).trans hp).trans (perm_rsort l2).symm)
    (strict_rsort l1 hd) (strict_rsort l2 hd2)]

def r1 : Rank := ⟨1, 0, 0⟩
def r2 : Rank := ⟨2, 0, 0⟩

/-- A difference that states nothing is not one of them: a reset arriving after a sum that
outranks it erases the sum, where rank order counts it. -/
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
  | sum (n : Name) (d : Int) (over : Option (Nat × Rank))
deriving DecidableEq, Repr

/-- What an op does at one name, if anything. -/
def Op.at : Op V → Name → Option (Act V)
  | .put m v, n => if m = n then some (.reset v) else none
  | .take m, n => if m = n then some (.reset .none) else none
  | .strip k keep, n => if k.isPrefixOf n && !keep.contains n then some (.reset .none) else none
  | .sum m d g, n => if m = n then some (.count g d) else none

/-- The greatest integer a Convex number holds exactly, `Number.MAX_SAFE_INTEGER`. -/
def cap : Nat := 2 ^ 53 - 1

/-- A frame at the cap ranks by commit order: its ops are plain (they move no floor and no floor
skips them). Below the cap it ranks by its stamp. -/
def Who.at (p : Nat) (r : Rank) : Who := if r.L < cap then .framed p r else .plain

/-- A record: framed by a principal at `(L, chain)`, or plain. Its op at index `i` ranks
`(L, chain, i)`. The writer and frame are the ones it was written under; a rotation pushes it
under others (`docs/spec/sync/reclaim.yaml, Rotate`), which no rank reads. -/
structure Record (V : Type) where
  id : Nat
  principal : Option Nat
  L : Nat := 0
  writer : Nat := 0
  frame : Nat := 0
  chain : Nat := 0
  ops : List (Op V)
deriving Repr

def Record.rank (r : Record V) (i : Nat) : Rank :=
  ⟨r.L, r.chain, i⟩

def Record.who (r : Record V) (i : Nat) : Who :=
  match r.principal with
  | some p => Who.at p (r.rank i)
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
floor is `(P, f)`), an op of `P` ranked below `f` leaves the slot exactly as it is. At `f` itself
only a count stating `f` does anything: the one a frame ranks with the unset it was made over. -/
theorem no_loss (s : Slot V) (P : Nat) (f r : Rank) (a : Act V) (i : Nat)
    (hf : s.floor = some (P, f)) (hr : r < f) : step s ⟨.framed P r, a, i⟩ = s := by
  have hn : ¬ f < r := Rank.lt_asymm hr
  cases a with
  | count g d =>
    rcases g with _ | ⟨q, b⟩
    · simp [step, counted, mine, above, hf, Option.filter]
    · by_cases hq : q = P
      · subst hq
        by_cases hb : r < b
        · simp [step, counted, above, hb]
        · have h1 : f ≠ b := fun h => hb (h ▸ hr)
          have h2 : ¬ f < b := fun h => hb (Rank.lt_trans hr h)
          simp [step, counted, mine, above, hf, hb, h1, h2, Option.filter]
      · simp [step, counted, mine, above, hf, hq, Option.filter]
  | reset c => simp [step, blocks, hf, hn]
  | sum d => simp [step, blocks, hf, hn]

/-- **(b) The floor only rises** under the principal's own ops: after any op of `P`, the floor
is still `P`'s, at a rank not below the one before. -/
theorem floor_rises (s : Slot V) (P : Nat) (f r : Rank) (a : Act V) (i : Nat)
    (hf : s.floor = some (P, f)) :
    ∃ g, (step s ⟨.framed P r, a, i⟩).floor = some (P, g) ∧ ¬ g < f := by
  have kept : ∀ t : Slot V, t.floor = some (P, f) → ∃ g, t.floor = some (P, g) ∧ ¬ g < f :=
    fun t ht => ⟨f, ht, Rank.lt_irrefl f⟩
  cases a with
  | reset c =>
    by_cases h : f < r
    · exact ⟨r, by simp [step, blocks, hf, h, Who.moves], Rank.lt_asymm h⟩
    · exact kept _ (by simp [step, blocks, hf, h])
  | sum d => by_cases h : f < r <;> exact kept _ (by simp [step, blocks, hf, h])
  | count g d =>
    rcases g with _ | ⟨q, b⟩
    · exact kept _ (by simp [step, counted, mine, above, hf, Option.filter])
    · by_cases hq : q = P
      · subst hq
        by_cases hb : r < b
        · exact kept _ (by simp [step, counted, above, hf, hb])
        · by_cases he : f = b
          · exact kept _ (by simp [step, counted, mine, above, hf, hb, he, Option.filter])
          · by_cases hl : f < b
            · exact ⟨b, by simp [step, counted, mine, above, hb, hf, he, hl, Option.filter],
                Rank.lt_asymm hl⟩
            · exact kept _ (by simp [step, counted, mine, above, hf, hb, he, hl, Option.filter])
      · exact kept _ (by simp [step, counted, mine, above, hf, hq, Option.filter])

/-- Within one record, a later op outranks an earlier one (C2: the op index is in the rank). -/
theorem record_rank_lt (r : Record V) {i j : Nat} (h : i < j) : r.rank i < r.rank j :=
  Or.inr ⟨rfl, Or.inr ⟨rfl, h⟩⟩

/-- The C2 shapes hold. `[take x, put x 7]` in one record leaves 7, and `[strip k, sum k/c +5]`
leaves the 5. -/
def c2take : Record Nat := { id := 1, principal := some 0, L := 1, ops := [.take [1], .put [1] (.val 7)] }
def c2strip : Record Nat :=
  { id := 1, principal := some 0, L := 1, ops := [.strip [1] [], .sum [1, 2] 5 (some (0, ⟨1, 0, 0⟩))] }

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
- (P3) every op is a keyed container's (`PEff.keyed`);
- (P4) `A` and `T` hold the same ops;
- (P5) the head leaves no other principal's floor at the name (`Mine`). -/
theorem placed (P : Nat) (s0 : Slot V) (H : List (Eff V)) (hm : Mine P (fold H s0))
    (A T : List (PEff V)) (hp : A ~ T)
    (hd : T.Pairwise (fun a b => a.r ≠ b.r)) (hA : ∀ e ∈ A, e.keyed) :
    fold (H ++ effs P A) s0 = fold (H ++ effs P T) s0 := by
  rw [fold_append, fold_append]
  exact arrival_free P _ hm A T hp (hp.symm.pairwise hd (fun h => Ne.symm h)) hA

/-- Drop (P1), a plain write: commit order puts it between two framed puts, the device places
it last. -/
example : fold [(⟨.framed 0 ⟨3, 1, 0⟩, .reset (.val 2), 3⟩ : Eff Nat),
      ⟨.plain, .reset (.val 9), 2⟩, ⟨.framed 0 ⟨10, 0, 0⟩, .reset (.val 1), 1⟩] {} ≠
    fold [⟨.framed 0 ⟨10, 0, 0⟩, .reset (.val 1), 1⟩,
      ⟨.framed 0 ⟨3, 1, 0⟩, .reset (.val 2), 3⟩, ⟨.plain, .reset (.val 9), 2⟩] {} := by
  decide

/-- Drop (P5): another principal's floor at the name, and `P`'s two resets stand in arrival
order under it. -/
example : fold (effs 0 [(⟨r2, .reset (.val 2), 2⟩ : PEff Nat), ⟨r1, .reset (.val 1), 1⟩])
      { floor := some (1, r1) } ≠
    fold (effs 0 [(⟨r1, .reset (.val 1), 1⟩ : PEff Nat), ⟨r2, .reset (.val 2), 2⟩])
      { floor := some (1, r1) } := by
  decide

/-- Drop (P1), a second principal: each principal's floor ignores the other's rank, so the
two puts stand in arrival order. -/
example : fold [(⟨.framed 1 ⟨100, 0, 0⟩, .reset (.val 1), 1⟩ : Eff Nat),
      ⟨.framed 0 ⟨1, 0, 0⟩, .reset (.val 2), 2⟩] {} ≠
    fold [⟨.framed 0 ⟨1, 0, 0⟩, .reset (.val 2), 2⟩,
      ⟨.framed 1 ⟨100, 0, 0⟩, .reset (.val 1), 1⟩] {} := by
  decide

/-- Drop (P2), equal ranks (two copies of one frame and op): the first to arrive stands. -/
example : fold (effs 0 [(⟨r1, .reset (.val 1), 1⟩ : PEff Nat), ⟨r1, .reset (.val 2), 2⟩]) {} ≠
    fold (effs 0 [⟨r1, .reset (.val 2), 2⟩, (⟨r1, .reset (.val 1), 1⟩ : PEff Nat)]) {} := by
  decide

/-- Drop (P3), a difference stating nothing: the commit order has the reset first, the device
placed the sum first. -/
example : fold (effs 0 [(⟨r1, .reset (.count 0), 1⟩ : PEff Nat), ⟨r2, .sum 1, 2⟩]) {} ≠
    fold (effs 0 [(⟨r2, .sum 1, 2⟩ : PEff Nat), ⟨r1, .reset (.count 0), 1⟩]) {} := by
  decide

/-! ## Restated: a run's write of a register stands

One patch writes a plain column and a register of a held field. The column stands in commit order;
the register of a room row stands in the room's order, so a later commit ranked below leaves the
two apart. The deployment therefore writes a run's register again as its own, a plain write, where
the fold left it otherwise (`docs/spec/fields/conflicts.yaml, Framed`). A name holding merged
content (a count, a set, list or tree member) is no register, and `wrote` is `none` there. -/

section Restated

variable [DecidableEq V]

/-- What the deployment writes again at one name: the run's value `wrote`, where the slot holds
another. -/
def restated (wrote : Option (Content V)) (i : Nat) (s : Slot V) : List (Eff V) :=
  match wrote with
  | some c => if s.content = c then [] else [⟨.plain, .reset c, i⟩]
  | none => []

/-- One push at one name: the record's ops, then what the deployment writes again. -/
def push (ops : List (Eff V)) (wrote : Option (Content V)) (i : Nat) (s : Slot V) : Slot V :=
  fold (restated wrote i (fold ops s)) (fold ops s)

omit [DecidableEq V] in
/-- A plain write lands over any floor, at the deployment and at any end that applies it. -/
theorem plain_lands (s : Slot V) (c : Content V) (i : Nat) :
    (step s ⟨.plain, .reset c, i⟩).content = c ∧ (step s ⟨.plain, .reset c, i⟩).floor = s.floor := by
  rcases h : s.floor with _ | ⟨q, f⟩ <;> simp [step, blocks, Who.moves, h]

/-- **The run's write stands**, whatever the room ranked above its record. -/
theorem push_stands (ops : List (Eff V)) (c : Content V) (i : Nat) (s : Slot V) :
    (push ops (some c) i s).content = c := by
  unfold push restated
  by_cases h : (fold ops s).content = c
  · simp [h]
  · simp [h, (plain_lands (fold ops s) c i).1]

/-- The floor stays where the record's ops left it: a later room write still ranks against it. -/
theorem push_floor (ops : List (Eff V)) (w : Option (Content V)) (i : Nat) (s : Slot V) :
    (push ops w i s).floor = (fold ops s).floor := by
  unfold push restated
  cases w with
  | none => rfl
  | some c =>
    by_cases h : (fold ops s).content = c
    · simp [h]
    · simp [h, (plain_lands (fold ops s) c i).2]

/-- Merged content is never written again. -/
theorem push_merged (ops : List (Eff V)) (i : Nat) (s : Slot V) :
    push ops none i s = fold ops s := rfl

/-- What a record brings to the register: its ops, merged, beside what its run wrote; or nothing,
the field having moved from under a record that only wrote its argument back
(`docs/spec/fields/log.yaml, Outrun`). -/
inductive Arrival (V : Type) where
  | merged (ops : List (Eff V)) (wrote : Option (Content V))
  | dropped

/-- The register after one record. -/
def Arrival.lands : Arrival V → Slot V → Slot V
  | .merged ops wrote, s => push ops wrote 0 s
  | .dropped, s => s

/-- A committed mutation at one register and the plain column beside it. -/
structure Commit (V : Type) where
  record : Arrival V
  column : Content V

/-- The register, then the column, after one commit. -/
def commit (p : Slot V × Slot V) (k : Commit V) : Slot V × Slot V :=
  (k.record.lands p.1, step p.2 ⟨.plain, .reset k.column, 0⟩)

/-- **The register and the column agree** after any commit that merged its ops and wrote both
alike, whatever committed before it, a writer outside the room among them. -/
theorem together (h : List (Commit V)) (k : Commit V) (ops : List (Eff V))
    (hk : k.record = .merged ops (some k.column)) (p : Slot V × Slot V) :
    ((h ++ [k]).foldl commit p).1.content = ((h ++ [k]).foldl commit p).2.content := by
  simp only [List.foldl_append, List.foldl_cons, List.foldl_nil, commit, hk, Arrival.lands,
    push_stands, (plain_lands _ _ _).1]

/-- The ops the deployment logs: each merged record's, then what it wrote again. -/
def logged : List (Commit V) → Slot V → List (Eff V)
  | [], _ => []
  | ⟨.dropped, _⟩ :: ks, s => logged ks s
  | ⟨.merged ops wrote, _⟩ :: ks, s =>
    ops ++ restated wrote 0 (fold ops s) ++ logged ks (push ops wrote 0 s)

/-- **Every end agrees after the answer.** The deployment's register is the fold of the ops it
logged, so an end that landed them and holds no unanswered frame holds it, whatever frames it
placed before, in any order. -/
theorem logged_fold : ∀ (ks : List (Commit V)) (s : Slot V),
    fold (logged ks s) s = ks.foldl (fun s k => k.record.lands s) s
  | [], _ => rfl
  | ⟨.dropped, _⟩ :: ks, s => by
    simp only [logged, List.foldl_cons, Arrival.lands]
    exact logged_fold ks _
  | ⟨.merged _ _, _⟩ :: ks, s => by
    simp only [logged, fold_append, List.foldl_cons, Arrival.lands]
    exact logged_fold ks _

end Restated

/-- A record of the room (principal `9`) putting `v` at rank `L`, its run having written `v`. -/
def put9 (L v : Nat) : Commit Nat :=
  ⟨.merged [⟨.framed 9 ⟨L, 0, 0⟩, .reset (.val v), L⟩] (some (.val v)), .val v⟩

/-- A writer outside the room. -/
def outside (v : Nat) : Commit Nat :=
  ⟨.merged [⟨.plain, .reset (.val v), 0⟩] (some (.val v)), .val v⟩

/-- **The split.** Without the write again, the record that commits last and ranks below wins the
column and not the register: beside another record of the room, and with a writer outside the
room between, whose value the register keeps. -/
example :
    let bare := fun k : Commit Nat => match k.record with
      | .merged ops _ => { k with record := .merged ops none }
      | .dropped => k
    let after := fun ks : List (Commit Nat) => (ks.map bare).foldl commit ({}, {})
    ((after [put9 2 10, put9 1 20]).1.content, (after [put9 2 10, put9 1 20]).2.content) =
        (.val 10, .val 20) ∧
      ((after [put9 2 10, outside 7, put9 1 20]).1.content,
        (after [put9 2 10, outside 7, put9 1 20]).2.content) = (.val 7, .val 20) := by
  decide

/-- **Closed.** With it, both hold the last commit's value, and an end landing the log does. -/
example :
    let ks := [put9 2 10, outside 7, put9 1 20]
    ((ks.foldl commit ({}, {})).1.content, (ks.foldl commit ({}, {})).2.content) =
        (.val 20, .val 20) ∧
      (fold (logged ks {}) {}).content = .val 20 := by
  decide

/-- **Dropped ops write nothing again**: a moved record that wrote its argument back leaves what
stands. -/
example :
    let ks : List (Commit Nat) := [outside 7, ⟨.dropped, .val 20⟩]
    (ks.foldl commit ({}, {})).1.content = .val 7 ∧
      (fold (logged ks {}) {}).content = .val 7 := by
  decide

/-! ## R3 Absorb -/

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

/-! ## (e) C4: floors below every replica's admitted front can go -/

/-- Drop a floor of `P` whose stamp is at or below `F`. -/
def collect (P F : Nat) (s : Slot V) : Slot V :=
  match s.floor with
  | some (p, f) => if p = P ∧ f.L ≤ F then { s with floor := none } else s
  | none => s

/-- The ops that can still arrive after the collection: every framed op of `P` stamped above
`F`, and plain ones. A replica's frames reach the deployment in its own order and its stamps
rise, so when `F` is the least admitted stamp over `P`'s replicas, every later frame of `P` is
above it. Another principal's framed op is outside it (`collect_other`): its reset leaves `P`'s
floor standing, where over the collected floor it sets its own. -/
def Above (P F : Nat) (e : Eff V) : Prop :=
  (∀ g d, e.act ≠ .count g d) ∧
  match e.who with
  | .framed p r => p = P ∧ F < r.L
  | .plain => True

theorem collect_step (P F : Nat) (s : Slot V) (e : Eff V) (above : Above P F e) :
    collect P F (step s e) = collect P F (step (collect P F s) e) := by
  obtain ⟨plain, he⟩ := above
  rcases s with ⟨sc, sf, ss⟩
  rcases e with ⟨w, a, i⟩
  rcases sf with _ | ⟨q, f⟩
  · rfl
  · by_cases hc : q = P ∧ f.L ≤ F
    · obtain ⟨hq, hfl⟩ := hc
      subst hq
      rcases w with ⟨p, r⟩ | _
      · simp only [Above] at he
        obtain ⟨hp, hF⟩ := he
        subst hp
        have hlt : f < r := absorb_rank f r (by omega)
        have hnr : ¬ r.L ≤ F := by omega
        cases a <;> simp_all [step, blocks, hlt, collect, hfl, hnr, Who.moves]
      · cases a <;> simp_all [step, blocks, collect, hfl, Who.moves]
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

/-- Outside `Above`: another principal's reset over `P`'s collectable floor. Kept, the floor
stands and is collected after; collected first, the reset leaves its own floor. -/
theorem collect_other : collect 0 1 (step ({ content := .val 5, floor := some (0, r1) } : Slot Nat)
      ⟨.framed 1 r2, .reset (.val 7), 2⟩) ≠
    collect 0 1 (step (collect 0 1 { content := .val 5, floor := some (0, r1) })
      ⟨.framed 1 r2, .reset (.val 7), 2⟩) := by
  decide

theorem collect_content (P F : Nat) (s : Slot V) : (collect P F s).content = s.content := by
  unfold collect; split
  · split <;> rfl
  · rfl

/-- The front must be the least over the replicas: a floor above a slower replica's front still
blocks that replica's older frame, and dropping it lets the older frame overwrite. -/
example : fold [(⟨.framed 0 ⟨2, 1, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
      { content := .val 5, floor := some (0, ⟨3, 0, 0⟩), src := some 1 } ≠
    fold [(⟨.framed 0 ⟨2, 1, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
      { content := .val 5, floor := none, src := some 1 } := by
  decide

/-- One of the principal's replicas as the deployment holds it: the greatest stamp of its frames
admitted (its `admissions` row), and the stamps of its frames still to come. -/
structure Replica where
  admitted : Nat
  later : List Nat

/-- A replica's frames reach the deployment in its own order and its stamps rise (R3), so each
frame still to come is stamped past what it admitted. -/
def Upward (rs : List Replica) : Prop := ∀ x ∈ rs, ∀ L ∈ x.later, x.admitted < L

def lowest (m : Nat) (l : List Replica) : Nat := l.foldl (fun m x => min m x.admitted) m

theorem lowest_le : ∀ (l : List Replica) (m : Nat),
    lowest m l ≤ m ∧ ∀ x ∈ l, lowest m l ≤ x.admitted
  | [], m => ⟨Nat.le_refl m, by simp⟩
  | x :: xs, m => by
    have ih := lowest_le xs (min m x.admitted)
    simp only [lowest, List.foldl_cons] at ih ⊢
    refine ⟨Nat.le_trans ih.1 (Nat.min_le_left _ _), ?_⟩
    intro y hy
    rcases List.mem_cons.mp hy with rfl | hy
    · exact Nat.le_trans ih.1 (Nat.min_le_right _ _)
    · exact ih.2 y hy

/-- **C4 front.** The least admitted stamp over the principal's replicas, 0 for none: no floor is
collected while a replica has admitted nothing framed. -/
def front : List Replica → Nat
  | [] => 0
  | x :: xs => lowest x.admitted xs

theorem front_le : ∀ (rs : List Replica), ∀ x ∈ rs, front rs ≤ x.admitted
  | [], _, h => by simp at h
  | x :: xs, y, hy => by
    rcases List.mem_cons.mp hy with rfl | hy
    · exact (lowest_le xs y.admitted).1
    · exact (lowest_le xs x.admitted).2 y hy

theorem front_below (rs : List Replica) (hr : Upward rs) :
    ∀ x ∈ rs, ∀ L ∈ x.later, front rs < L :=
  fun x hx L hL => Nat.lt_of_le_of_lt (front_le rs x hx) (hr x hx L hL)

/-- An op that can still reach the deployment: a framed op of `P` some replica of it has still to
send, or a plain one. -/
def Later (P : Nat) (rs : List Replica) (e : Eff V) : Prop :=
  (∀ g d, e.act ≠ .count g d) ∧
  match e.who with
  | .framed p r => p = P ∧ ∃ x ∈ rs, r.L ∈ x.later
  | .plain => True

/-- **(e′) The front collects.** Floors of `P` at or below the least admitted stamp of `P`'s
replicas change no later result: every op still to come is above the front (`collect_fold`). A
replica the deployment has not listed is outside `rs`, and its first frames are the stated limit
(a reset that never saw the collected one, ordered by commit). -/
theorem front_collects (P : Nat) (rs : List Replica) (hr : Upward rs) (l : List (Eff V))
    (hl : ∀ e ∈ l, Later P rs e) (s : Slot V) :
    collect P (front rs) (fold l s) = collect P (front rs) (fold l (collect P (front rs) s)) := by
  refine collect_fold P (front rs) l s ?_
  intro e he
  obtain ⟨plain, h⟩ := hl e he
  rcases e with ⟨w, a, i⟩
  rcases w with ⟨p, r⟩ | _
  · simp only at h
    obtain ⟨hp, x, hx, hL⟩ := h
    exact ⟨plain, hp, front_below rs hr x hx r.L hL⟩
  · exact ⟨plain, trivial⟩

/-- **(e″) The front needs every replica.** `front_collects` holds only where every op still to
come is `Later` over all of `P`'s replicas. A front taken over the replicas `[⟨3, [5]⟩]` alone
collects `P`'s floor at stamp 3, and a replica outside them, which admitted 1 and still sends
its frame stamped 2, then overwrites the value that floor kept: collected first, the older frame
applies; kept, it is skipped. So the deployment's front is the least admitted stamp over every
replica of the principal it lists, and a replica it does not list collects nothing below its
first frame. -/
theorem front_needs_every_replica :
    let rs : List Replica := [⟨3, [5]⟩]
    let late : Eff Nat := ⟨.framed 0 ⟨2, 1, 0⟩, .reset (.val 1), 2⟩
    let s : Slot Nat := { content := .val 5, floor := some (0, ⟨3, 0, 0⟩), src := some 1 }
    ¬ Later 0 rs late ∧ Later 0 (rs ++ [⟨1, [2]⟩]) late ∧
      collect 0 (front rs) (fold [late] s) ≠ collect 0 (front rs) (fold [late] (collect 0 (front rs) s)) ∧
      front (rs ++ [⟨1, [2]⟩]) = 1 := by
  refine ⟨?_, ?_, by decide, by decide⟩
  · simp [Later]
  · simp [Later]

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
strip, which leaves the floors under it standing. A framed strip's mark moves a floor as its
reset does (`Who.moves`), the greater of its own principal's. -/
def mark : Option Who → Option (Nat × Rank) → Option (Nat × Rank)
  | none, acc => acc
  | some .plain, acc => acc
  | some (.framed p r), some (q, f) =>
    if q = p then (if r < f then some (q, f) else some (p, r)) else some (q, f)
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

/-- A framed record stamped above the cap is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`
and writes nothing; no device absorbs or places it. -/
def admissible (L : Nat) : Bool := L ≤ cap

/-- A device's next stamp: one past its clock, held at the cap. -/
def stamp (clock : Nat) : Nat := min (clock + 1) cap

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

/-- Below the cap that write moves the bad frame's floor to its own rank. -/
theorem bricked_floor_moves (s : Slot V) (P clock : Nat) (f : Rank)
    (hf : s.floor = some (P, f)) (habs : f.L ≤ clock) (r : Rank) (hr : r.L = stamp clock)
    (hlt : r.L < cap) (c : Content V) (i : Nat) :
    (step s ⟨Who.at P r, .reset c, i⟩).floor = some (P, r) := by
  have hfr : f < r := absorb_rank f r (by simp only [stamp] at hr; omega)
  simp [Who.at, hlt, step, blocks, hf, hfr, Who.moves]

/-- At the cap the write is plain and leaves the bad frame's floor standing, which skips no later
write of `P`: a clock at the cap stamps at the cap, so every later write is plain too. -/
theorem capped_stays (clock : Nat) (h : cap ≤ clock) : stamp clock = cap := by
  unfold stamp; omega

theorem capped_floor (s : Slot V) (P : Nat) (r : Rank) (hr : r.L = cap) (c : Content V)
    (i : Nat) : (step s ⟨Who.at P r, .reset c, i⟩).floor = s.floor := by
  simp [Who.at, hr, step, blocks, Who.moves]

/-- Refusing above the cap alone bricks: a device that absorbed a frame stamped at the cap
needs a stamp past it, which is refused, and every later stamp is past it too. -/
example : admissible (cap + 1) = false := by decide

/-! ## C4: the front reaches every clock -/

/-- **C4 Clock.** A device whose clock absorbed the front `F` its answer carries stamps its next
frame past `F`, below the cap: every frame it sends after is `Above` the front, which is what
`collect_fold` asks of the ops still to come (R3 `Upward` for this replica). -/
theorem clock_absorbs_front (clock F : Nat) (hF : F < cap) : F < stamp (max clock F) := by
  unfold stamp; omega

/-- Without the absorb a device whose clock trails the front stamps at or below it, and its
frame is not `Above` the front: a floor the front collected no longer skips it. -/
example : ¬ (1 < stamp 0) := by decide

/-- **C4 Seen.** Nothing a device has not seen is collected: a floor the front collects is stamped
at or below every listed replica's admitted stamp, each of which sent a frame at or past it, and
at or below the clock of every device whose clock absorbed the front its answer carries. -/
theorem collected_seen (P clock : Nat) (rs : List Replica) (s : Slot V)
    (hc : front rs ≤ clock) (h : collect P (front rs) s ≠ s) :
    ∃ f, s.floor = some (P, f) ∧ f.L ≤ clock ∧ ∀ x ∈ rs, f.L ≤ x.admitted := by
  unfold collect at h
  split at h
  · rename_i p f hf
    split at h
    · rename_i hpf
      obtain ⟨hp, hl⟩ := hpf
      subst hp
      exact ⟨f, hf, Nat.le_trans hl hc, fun x hx => Nat.le_trans hl (front_le rs x hx)⟩
    · exact absurd rfl h
  · exact absurd rfl h

/-- A floor above the front stays, whatever any device's clock. -/
theorem kept_above (P F : Nat) (s : Slot V) (f : Rank) (hf : s.floor = some (P, f)) (hl : F < f.L) :
    collect P F s = s := by
  simp [collect, hf]; omega

/-! ## Defects in the rules as ruled -/

/-- The register as C3 ruled it: an applied reset sets its own floor when framed and clears it
when plain. -/
def stepC3 (s : Slot V) (e : Eff V) : Slot V :=
  if blocks s.floor e.who then s else
  match e.act with
  | .reset c => { content := c, floor := e.who.floor, src := some e.src }
  | .sum d | .count _ d => { s with content := s.content.add d, src := none }

/-- **Defect: C3 resurrects a superseded write.** `b` (rank `L = 1`) happened before `a`
(`L = 2`, its author saw `b`); `a` commits, a plain write `W` commits, then `b`'s own push
lands. Under C3, W clears `a`'s floor, so `b` applies and stands over both `W` and the write `a`
that superseded it: by `s.py`'s causal rule, a loss. `step` leaves `a`'s floor standing under
`W`, so `b` is skipped and `W`, the last write not superseded, stands. -/
theorem c3_resurrects :
    ([(⟨.framed 0 r2, .reset (.val 2), 2⟩ : Eff Nat), ⟨.plain, .reset (.val 9), 9⟩,
      ⟨.framed 0 r1, .reset (.val 1), 1⟩].foldl stepC3 {}).content = .val 1 ∧
    (fold [(⟨.framed 0 r2, .reset (.val 2), 2⟩ : Eff Nat), ⟨.plain, .reset (.val 9), 9⟩,
      ⟨.framed 0 r1, .reset (.val 1), 1⟩] {}).content = .val 9 := by
  decide

/-- The same shape across principals: another principal's reset between `a` and `b` leaves `a`'s
floor too, where a rule that let it set its own would hand `b` the name. -/
example : (fold [(⟨.framed 0 r2, .reset (.val 2), 2⟩ : Eff Nat),
    ⟨.framed 1 r1, .reset (.val 9), 9⟩, ⟨.framed 0 r1, .reset (.val 1), 1⟩] {}).content =
      .val 9 := by
  decide

/-- **Defect of the per-name projection across principals.** `P`'s put at `x` (rank 3) leaves
`P`'s floor; `Q`'s strip of a map above `x` (rank 5) reaches `x` as a reset that leaves `P`'s
floor standing, so nothing at `x` keeps the strip's rank, and `Q`'s own outranked put (rank 4)
stands over it. Main keeps the strip's rank at the map's name and refuses that put (Framed: "or
of an unset at a name above it"). Every theorem above holds one principal a name (`Mine`). -/
example : (fold [(⟨.framed 0 ⟨3, 0, 0⟩, .reset (.val 1), 1⟩ : Eff Nat),
    ⟨.framed 1 ⟨5, 1, 0⟩, .reset .none, 2⟩, ⟨.framed 1 ⟨4, 2, 0⟩, .reset (.val 2), 3⟩]
    {}).content = .val 2 := by
  decide

/-- The register if an applied framed sum set the floor, as "an applied framed op sets the
floor" reads literally. -/
def stepLiteral (s : Slot V) (e : Eff V) : Slot V :=
  if blocks s.floor e.who then s else
  match e.act with
  | .reset c => { content := c, floor := e.who.floor, src := some e.src }
  | .sum d | .count _ d => { content := s.content.add d, floor := e.who.floor, src := none }

/-- **Defect of the literal reading: a sum is lost.** Two concurrent framed sums of one
principal; the outranked one commits second and is skipped behind the first one's floor. The
model's `step` never moves the floor on a sum and counts both. -/
example : ([(⟨.framed 0 r2, .sum 1, 2⟩ : Eff Nat), ⟨.framed 0 r1, .sum 1, 1⟩].foldl stepLiteral
    {}).content = .count 1 ∧
    (fold [(⟨.framed 0 r2, .sum 1, 2⟩ : Eff Nat), ⟨.framed 0 r1, .sum 1, 1⟩] {}).content =
      .count 2 := by
  decide

/-- Two frames at one `L` rank apart by their `chain`, so every member orders them alike
(`docs/spec/sync/peers.yaml, Ranked`). -/
example : (⟨1, 8, 0⟩ : Rank) < ⟨1, 9, 0⟩ := by decide

/-! ## Ties after writer rotation

`docs/spec/sync/reclaim.yaml, Rotate` moves a record to a fresh writer and counter, keeping its
stamp. A member that placed its frame knows it by the writer and counter it was written under,
the deployment by the ones its push states after the rotation. Two records of one principal can
share a stamp (two devices that saw the same past), so a rank that broke the tie by writer and
counter would order them one way on the member and the other on the deployment. The chain is
the frame's: every end orders them alike. -/

/-- A framed record as one end knows it: its frame's stamp and chain, and the writer and counter
it goes under there. -/
structure Known where
  L : Nat
  chain : Nat
  writer : Nat
  counter : Nat
deriving DecidableEq, Repr

def Known.rank (k : Known) (i : Nat) : Rank := ⟨k.L, k.chain, i⟩

/-- The same frame after a rotation: another writer and counter. -/
def Known.rotate (k : Known) (w c : Nat) : Known := { k with writer := w, counter := c }

/-- **Rotated.** A rotation moves no rank. -/
theorem rotated (k : Known) (w c i : Nat) : (k.rotate w c).rank i = k.rank i := rfl

/-- Stamps 1 and 2, chains 0 and 1, writers 0 and 1, so two records tie on the stamp with their
writers in either order against their chains. -/
def knowns : List Known :=
  [1, 2].flatMap fun L => [0, 1].flatMap fun h => [0, 1].map fun w => ⟨L, h, w, 1⟩

/-- **Ties after rotation.** Two framed resets of one principal at one name, of different
frames: a member that placed both as written, in either arrival order, and the deployment that
holds one of them under any rotation, in either commit order, leave one value. -/
theorem rotation_agrees : ∀ a ∈ knowns, ∀ b ∈ knowns, (a.L, a.chain) ≠ (b.L, b.chain) →
    ∀ w ∈ [0, 1, 2], ∀ c ∈ [1, 2],
      let ea : Eff Nat := ⟨.framed 0 (a.rank 0), .reset (.val 1), 1⟩
      let eb : Eff Nat := ⟨.framed 0 (b.rank 0), .reset (.val 2), 2⟩
      let eb' : Eff Nat := ⟨.framed 0 ((b.rotate w c).rank 0), .reset (.val 2), 2⟩
      (fold [ea, eb] {}).content = (fold [eb, ea] {}).content ∧
      (fold [ea, eb] {}).content = (fold [eb', ea] {}).content ∧
      (fold [ea, eb] {}).content = (fold [ea, eb'] {}).content := by
  decide

/-- Main's rank broke a stamp tie by `(writer, counter)`: written under writer 2, `b` outranks
`a` (writer 1) on the member; rotated to writer 0, it ranks below `a` on the deployment, and the
two keep different values. As a `Rank`, the tie position holds the writer. -/
example : let ea : Eff Nat := ⟨.framed 0 ⟨1, 1, 0⟩, .reset (.val 1), 1⟩
    let member : Eff Nat := ⟨.framed 0 ⟨1, 2, 0⟩, .reset (.val 2), 2⟩
    let deployment : Eff Nat := ⟨.framed 0 ⟨1, 0, 0⟩, .reset (.val 2), 2⟩
    (fold [ea, member] {}).content ≠ (fold [ea, deployment] {}).content := by
  decide

/-! ## (f) Waited over a tree's entries

`docs/spec/sync/peers.yaml, Waited`, the case the sum rule missed. A tree's op names the index
entries of the nodes it reads and writes, and the deployment's fold of an op whose node or parent
holds no entry is no work (`crates/sequence/src/chunk/fold/nodes.rs`). An own record that went
out before a placed record it saw put a node, or dropped one, lands an order its author never
saw: a child put under the placed node is lost, and a drop of it is undone when the put commits
after. The rule waits on a placed record that wrote an entry the own record's fold read, or read
one it wrote, each over the index it folds over in the member's view: a fold reads the walks from
the nodes it names to the root and writes the entry of the node it changes, none where it is no
work, as the port's fold traces them. The orders of two records the rule lets go in either order
fold alike. -/

/-- A tree's op: a node put under a parent (none, a root), a node's drop, a node's move under
a parent from the parent its author saw it under, or a change to a node's fields, which writes
its entry (the floor of the field it sets) and moves no node. -/
inductive TOp where
  | put (x : Nat) (p : Option Nat)
  | drop (x : Nat)
  | move (x : Nat) (p was : Option Nat)
  | mark (x : Nat)
deriving DecidableEq, Repr


/-- The node an op names. -/
def TOp.node : TOp → Nat
  | .put x _ | .drop x | .move x _ _ | .mark x => x

/-- The index: each node's parent. -/
abbrev Tree := List (Nat × Option Nat)

/-- Whether the walk from `x` to its root meets an entry at every node, within `n` steps. -/
def climbs (t : Tree) : Nat → Option Nat → Bool
  | _, none => true
  | 0, some _ => false
  | n + 1, some x =>
    match t.lookup x with
    | some p => climbs t n p
    | none => false

def rooted (t : Tree) (x : Option Nat) : Bool := climbs t (t.length + 1) x

/-- The entries the walk from `x` to its root reads, within `n` steps: each node's on the way,
the first that holds none included, where the walk ends. -/
def climbed (t : Tree) : Nat → Option Nat → List Nat
  | _, none => []
  | 0, some _ => []
  | n + 1, some x => x :: match t.lookup x with
    | some p => climbed t n p
    | none => []

/-- The entries an op reads over the index `t` it folds over, as the port's fold does
(`crates/sequence/src/chunk/fold/nodes.rs`): the walk from its parent, then a put's node's once
the parent stands; the walk from its node, then a move's from its new parent once the node
stands. A walk climbs from a node to its parent, so an op reads the entry of every node above the
one it names (`docs/spec/sync/peers.yaml, Waited`: "its parent ... read"). -/
def TOp.reads (t : Tree) : TOp → List Nat
  | .put x p => climbed t (t.length + 1) p ++ if rooted t p then [x] else []
  | .drop x | .mark x => climbed t (t.length + 1) (some x)
  | .move x p _ => climbed t (t.length + 1) (some x) ++
    if rooted t (some x) then climbed t (t.length + 1) p else []

/-- Whether the walk from `y` to its root meets `x`, within `n` steps. -/
def meets (t : Tree) (x : Nat) : Nat → Option Nat → Bool
  | _, none => false
  | 0, some _ => true
  | n + 1, some y => y == x || match t.lookup y with
    | some p => meets t x n p
    | none => false

/-- Whether a move of `x` under `p` moves its node: the node and its new parent stand, and the
parent stands nowhere under the node. -/
def tmoves (t : Tree) (x : Nat) (p : Option Nat) : Bool :=
  rooted t (some x) && rooted t p && !meets t x (t.length + 1) p

/-- The deployment's fold of one op: a put under a parent that does not stand, a drop of a
node that does not, or a move of one that does not, under a parent that does not or that it
would close a cycle with (`docs/spec/fields/conflicts.yaml, Cycle`), is no work. -/
def tstep (t : Tree) : TOp → Tree
  | .put x p => if rooted t p && (t.lookup x).isNone then (x, p) :: t else t
  | .drop x => if rooted t (some x) then t.filter (·.1 != x) else t
  | .move x p _ => if tmoves t x p then t.map fun (y, q) => if y == x then (y, p) else (y, q) else t
  | .mark _ => t

def tfold (l : List TOp) : Tree := l.foldl tstep []

/-- The entry an op writes over the index `t`, none when it is no work there: a put's node under a
parent that stands, a dropped or changed node that stands, a moved node `tmoves` moves. A framed
move or change a floor skips still writes its node's entry, whose floor its fold read. -/
def TOp.writes (t : Tree) : TOp → List Nat
  | .put x p => if rooted t p then [x] else []
  | .drop x | .mark x => if rooted t (some x) then [x] else []
  | .move x p _ => if tmoves t x p then [x] else []

/-- Each item's floor: the principal and rank of the framed move that stands at it. -/
abbrev Floors := List (Nat × (Nat × Rank))

/-- A tree's index beside its items' floors, which `Placed` keeps in one entry
(`crates/sequence/src/chunk/items.rs`). -/
abbrev FTree := Tree × Floors

/-- The floor at `x` set to `f`, none taking it. -/
def Floors.set (fs : Floors) (x : Nat) (f : Option (Nat × Rank)) : Floors :=
  let rest := fs.filter (·.1 != x)
  match f with
  | some f => (x, f) :: rest
  | none => rest

/-- One op of the writer `w` over a tree and its floors (`docs/spec/fields/merge.yaml, Last`):
one principal's framed moves of an item stand in rank order under its floor, as its keyed resets
do under a slot's (`blocks`, `Who.moves`); a move that does not move its item leaves the floor as
it stood, a drop takes it with the entry, and a plain move is commit order and leaves it. -/
def fstep (w : Who) (s : FTree) : TOp → FTree
  | .move x p was =>
    if !blocks (s.2.lookup x) w && tmoves s.1 x p then
      (tstep s.1 (.move x p was), s.2.set x (w.moves (s.2.lookup x)))
    else s
  | .drop x => (tstep s.1 (.drop x), if rooted s.1 (some x) then s.2.set x none else s.2)
  | .put x p => (tstep s.1 (.put x p), s.2)
  | .mark x => (tstep s.1 (.mark x), s.2)

/-- A plain op folds the index as `tstep` does: commit order, as before the floor. -/
theorem fstep_plain (s : FTree) (o : TOp) : (fstep .plain s o).1 = tstep s.1 o := by
  cases o with
  | move x p was =>
    have hb : blocks (s.2.lookup x) .plain = false := by cases s.2.lookup x <;> rfl
    simp only [fstep, hb, Bool.not_false, Bool.true_and, tstep]
    split <;> simp_all
  | drop x => rfl
  | put x p => rfl
  | mark x => rfl

/-- Ops folded in order, each by its writer. -/
def ffold (l : List (Who × TOp)) (s : FTree) : FTree := l.foldl (fun s (w, o) => fstep w s o) s

/-- The nodes `1`, `2` and `3` the fold leaves standing. -/
def shown (t : Tree) : List Nat := [1, 2, 3].filter fun x => rooted t (some x)

/-- The entries ops `l` read, folded in order over the index `t`, each over the index the ops
before it left. -/
def readsOver (t : Tree) (l : List TOp) : List Nat :=
  (l.foldl (fun (r, t) o => (r ++ o.reads t, tstep t o)) ([], t)).1

/-- The entries ops `l` write, folded likewise. -/
def writesOver (t : Tree) (l : List TOp) : List Nat :=
  (l.foldl (fun (w, t) o => (w ++ o.writes t, tstep t o)) ([], t)).1

/-- Waited: own ops `o`, folded over the index `t`, wait on the placed record's ops `p`, folded
over `u`, when one fold reads an entry the other wrote (each fold reads every entry it writes). -/
def rests (t : Tree) (o : List TOp) (u : Tree) (p : List TOp) : Bool :=
  let wo := writesOver t o
  let wp := writesOver u p
  (readsOver t o).any wp.contains || wo.any (readsOver u p).contains

/-- The sum rule alone (R2): a tree's op sums no count, so it never waits. -/
def restsSums (_ _ : List TOp) : Bool := false

/-- Lost: the own record puts `2` under the placed record's `1`; committed first, the put is no
work. The rule waits, the sum rule does not. -/
example : shown (tfold [.put 1 none, .put 2 (some 1)]) = [1, 2] ∧
    shown (tfold [.put 2 (some 1), .put 1 none]) = [1] ∧
    rests [(1, none)] [.put 2 (some 1)] [] [.put 1 none] = true ∧
    restsSums [.put 2 (some 1)] [.put 1 none] = false := by
  decide

/-- Resurrected: the own record drops the placed record's `1`; committed first, the drop is no
work and the put that commits after stands. -/
example : shown (tfold [.put 1 none, .drop 1]) = [] ∧
    shown (tfold [.drop 1, .put 1 none]) = [1] ∧
    rests [(1, none)] [.drop 1] [] [.put 1 none] = true := by
  decide

/-- Every op over nodes `1` and `2`. -/
def tops : List TOp :=
  [.put 1 none, .put 1 (some 2), .put 2 none, .put 2 (some 1), .drop 1, .drop 2]

/-- **The narrow wait is sound over one op each.** Over every placed op `b` and own op `a`, the
two commit orders fold alike unless the rule waits, so only the pairs it holds in order can
differ. -/
theorem waited_sound : ∀ a ∈ tops, ∀ b ∈ tops,
    rests (tstep [] b) [a] [] [b] = false → shown (tfold [a, b]) = shown (tfold [b, a]) := by
  decide

/-- Every op over nodes `1` and `2`, moves among them from where they stood. -/
def mops : List TOp :=
  tops ++ [.move 1 none (some 2), .move 1 (some 2) none, .move 2 none (some 1),
    .move 2 (some 1) none, .mark 1]

/-- Whether a move leaves the parent `t` holds its node under, as its author saw it. -/
def TOp.from (t : Tree) : TOp → Bool
  | .move x _ was => t.lookup x == some was
  | _ => true

/-- Both nodes roots, or one under the other. -/
def mbases : List Tree := [[(2, none), (1, none)], [(2, some 1), (1, none)], [(1, some 2), (2, none)]]

/-- The nodes `1` and `2` the fold leaves standing, each beside its parent. -/
def placedAt (t : Tree) : List (Nat × Option Nat) :=
  [1, 2].filterMap fun x => if rooted t (some x) then (t.lookup x).map (x, ·) else none

/-- **The narrow wait is sound over moves.** Over both nodes standing, as roots or one under the
other, every placed op `b` and own op `a` its author wrote after it, a move among them included,
fold alike in both commit orders, parents and all, unless the rule waits. A move's walk from its
node reads the parent it leaves: an own drop of it, after a placed move lifted its child out,
would otherwise go first and take the child with it. -/
theorem waited_sound_moves : ∀ t ∈ mbases, ∀ a ∈ mops, ∀ b ∈ mops,
    b.from t = true → a.from (tstep t b) = true → rests (tstep t b) [a] t [b] = false →
      placedAt ([a, b].foldl tstep t) = placedAt ([b, a].foldl tstep t) := by
  decide

/-- Without the parent it leaves among a move's reads, the drop goes first and takes the lifted
child; the move's walk from `2`, under `1` where it folds, reads it. -/
example : placedAt ([TOp.drop 1, .move 2 none (some 1)].foldl tstep [(2, some 1), (1, none)]) = [] ∧
    placedAt ([TOp.move 2 none (some 1), .drop 1].foldl tstep [(2, some 1), (1, none)]) =
      [(2, none)] ∧
    rests (tstep [(2, some 1), (1, none)] (.move 2 none (some 1))) [.drop 1] [(2, some 1), (1, none)]
      [.move 2 none (some 1)] = true := by
  decide

/-- The session's principal's framed op at stamp `L`. -/
def framedAt (L : Nat) : Who := .framed 0 ⟨L, 0, 0⟩

/-- Every base of `mbases`, with no floor or a framed move's below every op's at either node. -/
def fbases : List FTree :=
  mbases.flatMap fun t => [(t, []), (t, [(1, (0, ⟨0, 0, 0⟩))]), (t, [(2, (0, ⟨0, 0, 0⟩))])]

/-- The nodes `1` and `2` placed, and the floors of those that stand: a retracted node's floor
stays with its entry, which no op reaches again. -/
def flooredAt (s : FTree) : List (Nat × Option Nat) × List (Option (Nat × Rank)) :=
  (placedAt s.1, [1, 2].map fun x => if rooted s.1 (some x) then s.2.lookup x else none)

/-- **The narrow wait is sound under the floor.** Over every base and floor, a placed op `b` and
an own op `a` its author wrote after it, both the principal's framed ops and `a` ranked above,
fold alike in both commit orders, parents and floors, unless the rule waits. -/
theorem waited_sound_floors : ∀ s ∈ fbases, ∀ a ∈ mops, ∀ b ∈ mops,
    b.from s.1 = true → a.from (tstep s.1 b) = true →
      rests (fstep (framedAt 1) s b).1 [a] s.1 [b] = false →
      flooredAt (ffold [(framedAt 2, a), (framedAt 1, b)] s) =
        flooredAt (ffold [(framedAt 1, b), (framedAt 2, a)] s) := by
  decide

/-- Every move among nodes `1` and `2`. -/
def moveOps : List TOp := mops.filter fun | .move .. => true | _ => false

/-- **One principal's framed moves of one item stand in rank order.** Two of its moves of one node
fold alike in both commit orders under the node's floor, parents and floors: the one ranked
above stands, whichever commits last. -/
theorem moves_rank_order : ∀ s ∈ fbases, ∀ a ∈ moveOps, ∀ b ∈ moveOps, a.node = b.node →
    flooredAt (ffold [(framedAt 2, a), (framedAt 1, b)] s) =
      flooredAt (ffold [(framedAt 1, b), (framedAt 2, a)] s) := by
  decide

/-- Plain, the move committed last stands: node `1` ends under `2` committed last, a root
committed first. -/
example : placedAt (ffold [(.plain, .move 1 none none), (.plain, .move 1 (some 2) none)]
      ([(2, none), (1, none)], [])).1 = [(1, some 2), (2, none)] ∧
    placedAt (ffold [(framedAt 2, .move 1 none none), (framedAt 1, .move 1 (some 2) none)]
      ([(2, none), (1, none)], [])).1 = [(1, none), (2, none)] := by
  decide

/-- **A walk reads every entry above its node.** An own drop of `2`, under `1`, waits on a placed
move of `1`, which its walk from `2` reads: the port's fold climbs to the root before it drops. -/
example : rests [(1, some 3), (2, some 1), (3, none)] [.drop 2] [(2, some 1), (1, none), (3, none)]
      [.move 1 (some 3) none] = true ∧
    readsOver [(1, some 3), (2, some 1), (3, none)] [.drop 2] = [2, 1, 3] := by
  decide

/-- **And it waits for less than every shared read.** Two puts under one placed parent read the
same entry and fold alike in both orders; the rule lets them go. -/
example : rests [(1, none)] [.put 2 (some 1)] [(1, none)] [.put 3 (some 1)] = false ∧
    shown (tfold [.put 1 none, .put 2 (some 1), .put 3 (some 1)]) =
      shown (tfold [.put 1 none, .put 3 (some 1), .put 2 (some 1)]) := by
  decide

end Embedded
