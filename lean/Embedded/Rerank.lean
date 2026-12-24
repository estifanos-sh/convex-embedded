import Embedded.Register

/-!
# A record re-ranked over a keyed view

The executable model of what the held view does when an own record's rank moves
(`docs/spec/sync/peers.yaml, Folded`): its room frame places it in the room's order, and the view
must again be the fold of every pending record in rank order over the
head (`docs/spec/sync/peers.yaml, Placed`). Every name of a keyed container folds on its own
(`State.at_fold`), so two narrowings hold:

- `rerank_names`: the names the moved record touched put back to the head's, with every name the
  records touching them touch, and only those records folded again over the view in rank order,
  give the fold of every record again: a record that touches none of those names folds nothing
  again;
- `depart_names`: a record leaving pending, folded into the head or refused, leaves the view the
  same way: its names put back to the head's, with the names the records touching them touch,
  and only those records folded again;
- `rerank_sums`: at a name every pending op only adds to, the moved record's sums leave the name
  as it stood wherever the floor there admits them at both ranks alike: sums never move a floor,
  and two sums commute;
- `top_decides`: at a name one principal only resets, the reset ranked above the rest leaves the
  name as it alone would, so a name only reset folds again from its top reset and the moved
  record, not from every record that reset it.

`crates/storage/src/held/containers/rerank.rs` is the port.
-/

set_option linter.unusedSimpArgs false

namespace Embedded

variable {V : Type}

/-- The view `v` with the names `N` holds put back to the head `h`'s. -/
def State.restore (v h : State V) (N : Name → Bool) : State V :=
  fun n => if N n then h n else v n

/-- Folding `R` over the view with the names `N` put back to the head's is folding `rs` over the
head, where `R` folds each name of `N` as `rs` does, touches no other, and `rs` leaves every other
name as the view holds it. -/
theorem refold_names (rs R : List (Record V)) (h v : State V) (N : Name → Bool)
    (hout : ∀ n, N n = false → run rs h n = v n)
    (hin : ∀ n, N n = true → R.flatMap (·.at n) = rs.flatMap (·.at n))
    (hclosed : ∀ r ∈ R, ∀ n, N n = false → r.at n = []) :
    run R (State.restore v h N) = run rs h := by
  funext n
  rw [State.at_fold, State.at_fold]
  cases hN : N n
  · have hnil : R.flatMap (·.at n) = [] :=
      List.flatMap_eq_nil_iff.mpr fun r hr => hclosed r hr n hN
    rw [hnil, ← State.at_fold]
    simpa [State.restore, hN, fold] using (hout n hN).symm
  · rw [hin n hN]
    simp [State.restore, hN]

/-- The records a predicate keeps fold a name as all of them do, where every record it drops
touches nothing there. -/
theorem flatMap_filter (rs : List (Record V)) (touch : Record V → Bool) (n : Name)
    (h : ∀ r ∈ rs, touch r = false → r.at n = []) :
    (rs.filter touch).flatMap (·.at n) = rs.flatMap (·.at n) := by
  induction rs with
  | nil => rfl
  | cons r rs ih =>
    have ih := ih fun r' hr' => h r' (List.mem_cons_of_mem _ hr')
    by_cases ht : touch r = true
    · simp [List.filter_cons, ht, ih]
    · have hr := h r (by simp) (by simpa using ht)
      simp [List.filter_cons, ht, ih, hr]

/-- **Re-ranked by names.** Pending records `a ++ x :: b ++ c` in rank order over head `h` leave
the view `v`; `x` moves past `b` as `x'` (its ops the same, its rank new). Put back to the head's
every name `N` holds, where `N` holds every name `x` touches, and fold again only the records of
the new order `touch` keeps, where `touch` keeps every record that touches a name of `N` and
each one it keeps touches only names of `N`: the view is the fold of every record in the new
order over the head. -/
theorem rerank_names (h : State V) (a b c : List (Record V)) (x x' : Record V)
    (N : Name → Bool) (touch : Record V → Bool)
    (hx : ∀ n, N n = false → x.at n = [] ∧ x'.at n = [])
    (hdrop : ∀ r ∈ a ++ b ++ x' :: c, ∀ n, N n = true → touch r = false → r.at n = [])
    (hkept : ∀ r ∈ a ++ b ++ x' :: c, touch r = true → ∀ n, N n = false → r.at n = []) :
    run ((a ++ b ++ x' :: c).filter touch) (State.restore (run (a ++ x :: b ++ c) h) h N) =
      run (a ++ b ++ x' :: c) h := by
  apply refold_names
  · intro n hN
    rw [State.at_fold, State.at_fold]
    obtain ⟨h1, h2⟩ := hx n hN
    simp [List.flatMap_append, h1, h2]
  · intro n hN
    exact flatMap_filter _ _ n fun r hr ht => hdrop r hr n hN ht
  · intro r hr n hN
    rw [List.mem_filter] at hr
    exact hkept r hr.1 hr.2 n hN

/-- **Departed by names.** Pending records `a ++ x :: c` in rank order over head `h` leave the
view `v`; `x` leaves pending, folded into the head or refused. Put back to the head's every name
`N` holds, where `N` holds every name `x` touches, and fold again only the records `touch` keeps,
where `touch` keeps every record that touches a name of `N` and each one it keeps touches only
names of `N`: the view is the fold of the records left over the head. -/
theorem depart_names (h : State V) (a c : List (Record V)) (x : Record V)
    (N : Name → Bool) (touch : Record V → Bool)
    (hx : ∀ n, N n = false → x.at n = [])
    (hdrop : ∀ r ∈ a ++ c, ∀ n, N n = true → touch r = false → r.at n = [])
    (hkept : ∀ r ∈ a ++ c, touch r = true → ∀ n, N n = false → r.at n = []) :
    run ((a ++ c).filter touch) (State.restore (run (a ++ x :: c) h) h N) = run (a ++ c) h := by
  apply refold_names
  · intro n hN
    rw [State.at_fold, State.at_fold]
    simp [List.flatMap_append, hx n hN]
  · intro n hN
    exact flatMap_filter _ _ n fun r hr ht => hdrop r hr n hN ht
  · intro r hr n hN
    rw [List.mem_filter] at hr
    exact hkept r hr.1 hr.2 n hN

/-! ## Sums -/

def Eff.isSum (e : Eff V) : Bool :=
  match e.act with
  | .sum _ => true
  | .reset _ => false

theorem step_sum_floor (s : Slot V) (e : Eff V) (he : e.isSum = true) :
    (step s e).floor = s.floor := by
  rcases e with ⟨w, a, i⟩
  cases a <;> simp_all [Eff.isSum, step] <;> split <;> simp_all

theorem fold_sums_floor : ∀ (l : List (Eff V)) (s : Slot V), (∀ e ∈ l, e.isSum = true) →
    (fold l s).floor = s.floor
  | [], _, _ => rfl
  | e :: l, s, h => by
    rw [fold_cons, fold_sums_floor l _ fun e' he' => h e' (by simp [he']),
      step_sum_floor s e (h e (by simp))]

theorem sums_comm (s : Slot V) (e f : Eff V) (he : e.isSum = true) (hf : f.isSum = true) :
    step (step s e) f = step (step s f) e := by
  rcases e with ⟨we, ae, ie⟩
  rcases f with ⟨wf, af, i_f⟩
  cases ae with
  | reset _ => simp [Eff.isSum] at he
  | sum d =>
    cases af with
    | reset _ => simp [Eff.isSum] at hf
    | sum d' =>
      rcases s with ⟨sc, sf, ss⟩
      by_cases b1 : blocks sf we = true <;> by_cases b2 : blocks sf wf = true <;>
        simp_all [step, Content.add_comm]

theorem step_fold_comm (e : Eff V) (he : e.isSum = true) :
    ∀ (l : List (Eff V)) (s : Slot V), (∀ f ∈ l, f.isSum = true) →
      step (fold l s) e = fold l (step s e)
  | [], _, _ => rfl
  | f :: l, s, h => by
    rw [fold_cons, fold_cons, step_fold_comm e he l _ fun g hg => h g (by simp [hg]),
      sums_comm s f e (h f (by simp)) he]

/-- Two runs of sums fold alike in either order. -/
theorem fold_sums_swap : ∀ (p q : List (Eff V)) (s : Slot V), (∀ e ∈ p, e.isSum = true) →
    (∀ e ∈ q, e.isSum = true) → fold (p ++ q) s = fold (q ++ p) s
  | [], q, s, _, _ => by simp
  | e :: p, q, s, hp, hq => by
    have he : e.isSum = true := hp e (by simp)
    rw [List.cons_append, fold_cons, fold_sums_swap p q _ (fun f hf => hp f (by simp [hf])) hq,
      fold_append, fold_append, ← step_fold_comm e he q s hq, fold_cons]

/-- A sum moved to a rank its slot's floor `F` admits as it did, the same act, folds alike. -/
def Moved (F : Option (Nat × Rank)) (e e' : Eff V) : Prop :=
  e.act = e'.act ∧ e.isSum = true ∧ blocks F e.who = blocks F e'.who

/-- Each op of one list moved as the op at its place in the other ([`Moved`]). -/
inductive Moves (F : Option (Nat × Rank)) : List (Eff V) → List (Eff V) → Prop
  | nil : Moves F [] []
  | cons {e e' : Eff V} {l l' : List (Eff V)} : Moved F e e' → Moves F l l' →
      Moves F (e :: l) (e' :: l')

theorem fold_moved (F : Option (Nat × Rank)) :
    ∀ (l l' : List (Eff V)) (s : Slot V), s.floor = F → Moves F l l' → fold l s = fold l' s
  | [], [], _, _, _ => rfl
  | e :: l, e' :: l', s, hs, .cons ⟨hact, hsum, hb⟩ rest => by
    have hstep : step s e = step s e' := by
      rcases e with ⟨w, a, i⟩
      rcases e' with ⟨w', a', i'⟩
      simp only at hact hb
      subst hact
      cases a with
      | reset _ => simp [Eff.isSum] at hsum
      | sum d => subst hs; simp [step, hb]
    have hf : (step s e).floor = F := by rw [step_sum_floor s e hsum, hs]
    rw [fold_cons, fold_cons, hstep, fold_moved F l l' (step s e') (hstep ▸ hf) rest]

/-- **Re-ranked sums.** At a name where the pending records' ops are sums (`A`, `B`, `C`, the
moved record's `xs`), the moved record's sums `xs'` past `B` at its new rank, each one admitted by
the head's floor there exactly when its old one was, fold the name as before: a record whose
every op only adds to names only added to folds nothing again. -/
theorem rerank_sums (s : Slot V) (A B C xs xs' : List (Eff V))
    (hA : ∀ e ∈ A, e.isSum = true) (hB : ∀ e ∈ B, e.isSum = true)
    (hx : ∀ e ∈ xs, e.isSum = true) (hm : Moves s.floor xs xs') :
    fold (A ++ xs ++ B ++ C) s = fold (A ++ B ++ xs' ++ C) s := by
  have hfloor : (fold B (fold A s)).floor = s.floor := by
    rw [fold_sums_floor B _ hB, fold_sums_floor A _ hA]
  have key : fold (xs ++ B) (fold A s) = fold xs' (fold B (fold A s)) := by
    rw [fold_sums_swap xs B _ hx hB, fold_append, fold_moved s.floor xs xs' _ hfloor hm]
  calc fold (A ++ xs ++ B ++ C) s = fold C (fold (xs ++ B) (fold A s)) := by
        simp only [List.append_assoc, fold_append]
    _ = fold (A ++ B ++ xs' ++ C) s := by
        rw [key]
        simp only [List.append_assoc, fold_append]

/-! ## Resets -/

/-- Every floor `s` holds is `P`'s, below `r`. -/
def Below (P : Nat) (r : Rank) (s : Slot V) : Prop := ∀ q f, s.floor = some (q, f) → q = P ∧ f < r

theorem step_below (P : Nat) (r : Rank) (s : Slot V) (e : PEff V) (he : e.r < r)
    (hs : Below P r s) : Below P r (step s (e.eff P)) := by
  intro q f hf
  unfold step at hf
  split at hf
  · exact hs q f hf
  · rcases e with ⟨er, ea, es⟩
    cases ea with
    | sum d => exact hs q f hf
    | reset c =>
      simp only [PEff.eff] at hf
      rcases hsf : s.floor with _ | ⟨q', f'⟩
      · rw [hsf] at hf
        simp only [Who.moves, Option.some.injEq, Prod.mk.injEq] at hf
        obtain ⟨rfl, rfl⟩ := hf
        exact ⟨rfl, he⟩
      · rw [hsf] at hf
        obtain ⟨hq, _⟩ := hs q' f' hsf
        subst hq
        simp only [Who.moves, ↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hf
        obtain ⟨rfl, rfl⟩ := hf
        exact ⟨rfl, he⟩

theorem fold_below (P : Nat) (r : Rank) :
    ∀ (l : List (PEff V)) (s : Slot V), (∀ e ∈ l, e.r < r) → Below P r s →
      Below P r (fold (effs P l) s)
  | [], _, _, hs => hs
  | e :: l, s, h, hs => by
    simp only [effs, List.map_cons, fold_cons]
    exact fold_below P r l _ (fun x hx => h x (by simp [hx]))
      (step_below P r s e (h e (by simp)) hs)

theorem step_stuck (P : Nat) (f : Rank) (s : Slot V) (e : PEff V) (hf : s.floor = some (P, f))
    (he : ¬ f < e.r) : step s (e.eff P) = s := by
  simp [step, blocks, hf, PEff.eff, he]

theorem fold_stuck (P : Nat) (f : Rank) :
    ∀ (l : List (PEff V)) (s : Slot V), s.floor = some (P, f) → (∀ e ∈ l, ¬ f < e.r) →
      fold (effs P l) s = s
  | [], _, _, _ => rfl
  | e :: l, s, hf, h => by
    simp only [effs, List.map_cons, fold_cons]
    rw [step_stuck P f s e hf (h e (by simp))]
    exact fold_stuck P f l s hf fun x hx => h x (by simp [hx])

/-- The reset `w`, admitted over a slot whose every floor is `P`'s below it, leaves the slot as
its own: its content, its record and its floor. -/
theorem step_reset (P : Nat) (s : Slot V) (w : PEff V) (c : Content V) (hw : w.act = .reset c)
    (hs : Below P w.r s) :
    step s (w.eff P) = { content := c, floor := some (P, w.r), src := some w.src } := by
  rcases w with ⟨wr, wa, ws⟩
  simp only at hw
  subst hw
  rcases hsf : s.floor with _ | ⟨q, f⟩
  · simp [step, blocks, hsf, PEff.eff, Who.moves]
  · obtain ⟨hq, hlt⟩ := hs q f hsf
    subst hq
    simp [step, blocks, hsf, PEff.eff, Who.moves, hlt]

/-- **The top reset decides.** At a name where one principal's framed ops are resets, the one
ranked above every other folded last leaves the name as it alone would over the slot, the floor
there being that principal's or none: every reset below it either is skipped where it is skipped
or is overwritten by it. So a name only reset folds again from its top reset and the moved
record alone, in any order (`arrival_free`). -/
theorem top_decides (P : Nat) (s : Slot V) (hm : Mine P s) (l : List (PEff V)) (w : PEff V)
    (c : Content V) (hw : w.act = .reset c) (hl : ∀ e ∈ l, e.r < w.r) :
    fold (effs P l ++ [w.eff P]) s = fold [w.eff P] s := by
  rw [fold_append]
  rcases hsf : s.floor with _ | ⟨q, f⟩
  · have hs : Below P w.r s := fun q f h => by rw [hsf] at h; cases h
    simp only [fold_cons, fold_nil]
    rw [step_reset P _ w c hw (fold_below P w.r l s hl hs), step_reset P s w c hw hs]
  · have hq : q = P := hm q f hsf
    subst hq
    by_cases hlt : f < w.r
    · have hs : Below q w.r s := fun q' f' h => by
        rw [hsf] at h
        cases h
        exact ⟨rfl, hlt⟩
      simp only [fold_cons, fold_nil]
      rw [step_reset q _ w c hw (fold_below q w.r l s hl hs), step_reset q s w c hw hs]
    · have hstuck : ∀ e ∈ l, ¬ f < e.r := fun e he hfe =>
        hlt (Rank.lt_trans hfe (hl e he))
      rw [fold_stuck q f l s hsf hstuck]

/-- A count's re-ranked sum that its name's floor admits at both ranks: `rerank_sums` over one
record moved past two others. -/
example :
    let F : Option (Nat × Rank) := some (0, ⟨1, 0, 0⟩)
    let s : Slot Nat := { content := .count 3, floor := F }
    let at' (L : Nat) (d : Int) : Eff Nat := ⟨.framed 0 ⟨L, 0, 0⟩, .sum d, L⟩
    fold [at' 2 1, at' 3 2, at' 4 5] s = fold [at' 3 2, at' 4 5, at' 9 1] s := by
  decide

/-- A sum the floor blocked at its old rank and admits at its new one folds the name otherwise,
so the port folds such a record again. -/
example :
    let F : Option (Nat × Rank) := some (0, ⟨2, 0, 0⟩)
    let s : Slot Nat := { content := .count 3, floor := F }
    let at' (L : Nat) (d : Int) : Eff Nat := ⟨.framed 0 ⟨L, 0, 0⟩, .sum d, L⟩
    fold [at' 1 1] s ≠ fold [at' 9 1] s := by
  decide

/-! ## Unpassed -/

section Unpassed

variable {R K σ : Type}

/-- The pending records `rs` with `x` placed among them by `k`, its key: those keyed below it,
then `x`, then the rest, in their order. -/
def place (lt : K → K → Bool) (key : R → K) (k : K) (x : R) (rs : List R) : List R :=
  rs.filter (fun y => lt (key y) k) ++ x :: rs.filter (fun y => !lt (key y) k)

/-- A record re-keyed from `k` to `k'` that passes no pending record, each of them below `k`
exactly when below `k'`, stands at the same place in the order. -/
theorem place_unpassed (lt : K → K → Bool) (key : R → K) (k k' : K) (rs : List R)
    (hpass : ∀ y ∈ rs, lt (key y) k = lt (key y) k') :
    rs.filter (fun y => lt (key y) k) = rs.filter (fun y => lt (key y) k') ∧
      rs.filter (fun y => !lt (key y) k) = rs.filter (fun y => !lt (key y) k') := by
  constructor
  · exact List.filter_congr fun y hy => hpass y hy
  · exact List.filter_congr fun y hy => by rw [hpass y hy]

/-- The port's check gives `place_unpassed`'s: keys in a strict total order (a record's rank,
then its dot, so no two pending records share one), and no pending record's key strictly
between the old key `k` and the new `k'`, so each is below `k` exactly when below `k'`. -/
theorem unpassed_between [LT K] [DecidableRel (α := K) (· < ·)] (key : R → K) (k k' : K)
    (rs : List R)
    (htrans : ∀ a b c : K, a < b → b < c → a < c)
    (htri : ∀ a b : K, a < b ∨ a = b ∨ b < a)
    (hne : ∀ y ∈ rs, key y ≠ k ∧ key y ≠ k')
    (hbetween : ∀ y ∈ rs, ¬ (k < key y ∧ key y < k') ∧ ¬ (k' < key y ∧ key y < k)) :
    ∀ y ∈ rs, decide (key y < k) = decide (key y < k') := by
  intro y hy
  obtain ⟨h1, h2⟩ := hne y hy
  obtain ⟨hb1, hb2⟩ := hbetween y hy
  by_cases hy1 : key y < k <;> by_cases hy2 : key y < k' <;> simp only [hy1, hy2, decide_true,
    decide_false]
  · rcases htri k k' with h | h | h
    · exact absurd (htrans _ _ _ hy1 h) hy2
    · exact absurd (h ▸ hy1) hy2
    · rcases htri (key y) k' with h' | h' | h'
      · exact absurd h' hy2
      · exact absurd h' h2
      · exact absurd ⟨h', hy1⟩ hb2
  · rcases htri k k' with h | h | h
    · rcases htri (key y) k with h' | h' | h'
      · exact absurd h' hy1
      · exact absurd h' h1
      · exact absurd ⟨h', hy2⟩ hb1
    · exact absurd (h ▸ hy2) hy1
    · exact absurd (htrans _ _ _ hy2 h) hy1

/-- **Re-ranked unpassed.** Whatever the view `σ` and however a record folds into it (`g`, a
text's insert, delete or mark, a list's or a tree's put, drop or nest), a pending record
re-keyed from `k` to `k'` as `x'`, passing no other pending record, and folding as it folded
(`g x' = g x`: its ops read no rank) leaves the fold of every record in key order as it stood,
so nothing folds again. The view is that fold only where every record placed into it folded
in key order, which `enter` keeps (`docs/spec/fields/held.yaml, Reranked`). -/
theorem rerank_unpassed (g : R → σ → σ) (lt : K → K → Bool) (key : R → K) (k k' : K)
    (x x' : R) (rs : List R) (s : σ)
    (hpass : ∀ y ∈ rs, lt (key y) k = lt (key y) k') (hread : g x' = g x) :
    (place lt key k' x' rs).foldl (fun v r => g r v) s =
      (place lt key k x rs).foldl (fun v r => g r v) s := by
  obtain ⟨hb, ha⟩ := place_unpassed lt key k k' rs hpass
  simp [place, hb, ha, hread]

end Unpassed

/-! ## Reframed -/

theorem step_plain_floor (s : Slot V) (a : Act V) (src : Nat) :
    (step s ⟨.plain, a, src⟩).floor = s.floor := by
  cases a <;> simp [step, blocks, Who.moves]

/-- Plain ops never move the floor. -/
theorem fold_plain_floor : ∀ (l : List (Eff V)) (s : Slot V), (∀ e ∈ l, e.who = .plain) →
    (fold l s).floor = s.floor
  | [], _, _ => rfl
  | ⟨w, a, src⟩ :: l, s, h => by
    have hw : w = .plain := h ⟨w, a, src⟩ (by simp)
    subst hw
    simp only [fold_cons]
    rw [fold_plain_floor l _ (fun x hx => h x (by simp [hx])), step_plain_floor]

/-- A reset its floor admits leaves the slot its floor alone decides. -/
theorem step_reset_floor (s t : Slot V) (e : Eff V) (c : Content V) (hc : e.act = .reset c)
    (hf : s.floor = t.floor) (hb : blocks s.floor e.who = false) : step s e = step t e := by
  rcases e with ⟨w, a, src⟩
  simp only at hc
  subst hc
  have hb' : blocks t.floor w = false := by rw [← hf]; exact hb
  simp [step, hb, hb', hf]

/-- **Reframed at the top.** A record that held no frame folded its ops plain at a name, above
every other pending record (`below`). Framed now and still above them, its ops leave the name as
they alone leave the slot it folded over, when the first is a reset the floor there admits:
plain, they moved no floor, and the admitted reset overwrites what they left. So the record
folds again alone over the view at its new rank. A name is any slot a floor orders: a keyed
name, or an item's key a set writes (`Op::Set`, its floor the item's `assigned`). Names fold
apart (`State.at_fold`), so a record of several ops or names holds this at each. A head a
nested put reaches on its way is no reset; where its floor skips the put, the port counts it
blocked and folds every record again. -/
theorem reframe_top (s : Slot V) (below plain : List (Eff V)) (e : Eff V) (l : List (Eff V))
    (c : Content V) (hp : ∀ x ∈ plain, x.who = .plain) (hc : e.act = .reset c)
    (hb : blocks (fold below s).floor e.who = false) :
    fold (e :: l) (fold (below ++ plain) s) = fold (below ++ e :: l) s := by
  rw [fold_append, fold_append]
  have hf := fold_plain_floor plain (fold below s) hp
  simp only [fold_cons]
  rw [step_reset_floor _ _ e c hc hf (by rw [hf]; exact hb)]

/-- A reset the floor skips at its new rank leaves what it wrote plain, so the port folds every
record again. -/
example :
    let s : Slot Nat := { floor := some (0, ⟨2, 0, 0⟩) }
    let plain : Eff Nat := ⟨.plain, .reset (.val 1), 7⟩
    let framed : Eff Nat := ⟨.framed 0 ⟨1, 0, 0⟩, .reset (.val 1), 7⟩
    fold [framed] (fold [plain] s) ≠ fold [framed] s := by
  decide

/-! ## Repainted -/

/-- A text's mark: the places it covers, a position under one key, take its value. Marks move
no text, so where a run of marks folds, the places each covers stand alike. -/
structure Paint (P W : Type) where
  covers : P → Bool
  value : W

def Paint.apply {P W : Type} (q : Paint P W) (s : P → W) : P → W :=
  fun a => if q.covers a then q.value else s a

def paints {P W : Type} : List (Paint P W) → (P → W) → P → W
  | [], s => s
  | q :: l, s => paints l (q.apply s)

theorem paints_uncovered {P W : Type} (a : P) : ∀ (l : List (Paint P W)) (s : P → W),
    (∀ q ∈ l, q.covers a = false) → paints l s a = s a
  | [], _, _ => rfl
  | q :: l, s, h => by
    simp only [paints]
    rw [paints_uncovered a l _ fun r hr => h r (by simp [hr])]
    simp [Paint.apply, h q (by simp)]

theorem uncovered_of {P W : Type} (a : P) (l : List (Paint P W))
    (h : ¬ ∃ q ∈ l, q.covers a = true) : ∀ q ∈ l, q.covers a = false := by
  intro q hq
  cases hc : q.covers a
  · rfl
  · exact absurd ⟨q, hq, hc⟩ h

theorem paints_covered {P W : Type} (a : P) : ∀ (l : List (Paint P W)) (s t : P → W),
    (∃ q ∈ l, q.covers a = true) → paints l s a = paints l t a
  | [], _, _, h => by simp at h
  | q :: l, s, t, h => by
    simp only [paints]
    by_cases hl : ∃ r ∈ l, r.covers a = true
    · exact paints_covered a l _ _ hl
    · have hl' := uncovered_of a l hl
      have hq : q.covers a = true := by
        rcases h with ⟨r, hr, hc⟩
        rcases List.mem_cons.mp hr with rfl | hr
        · exact hc
        · simp [hl' r hr] at hc
      rw [paints_uncovered a l _ hl', paints_uncovered a l _ hl']
      simp [Paint.apply, hq]

/-- **Repainted above.** A placed record of marks `placed` folds over the view, the fold of the
marks `above` ranked over it on `s`. Those marks alone painted again over that give the fold in
rank order: a place a mark above covers takes the last such mark's value either way, and any
other the placed record's paint or what stood below. -/
theorem repaint_above {P W : Type} (placed above : List (Paint P W)) (s : P → W) :
    paints above (paints placed (paints above s)) = paints above (paints placed s) := by
  funext a
  by_cases h : ∃ q ∈ above, q.covers a = true
  · exact paints_covered a above _ _ h
  · have h' := uncovered_of a above h
    rw [paints_uncovered a above _ h', paints_uncovered a above _ h']
    by_cases hp : ∃ q ∈ placed, q.covers a = true
    · exact paints_covered a placed _ _ hp
    · have hp' := uncovered_of a placed hp
      rw [paints_uncovered a placed _ hp', paints_uncovered a placed _ hp',
        paints_uncovered a above _ h']

end Embedded
