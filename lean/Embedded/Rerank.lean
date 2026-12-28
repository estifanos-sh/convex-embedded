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
- `Stood.stood_rank_free`: at a name every pending record only adds to, each stating the floor
  the view holds there, the moved record's counts leave the name as it stood: such counts move no
  floor and commute;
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

/-! ## Resets -/

/-- Every floor `s` holds is `P`'s, below `r`. -/
def Below (P : Nat) (r : Rank) (s : Slot V) : Prop := ∀ q f, s.floor = some (q, f) → q = P ∧ f < r

theorem step_below (P : Nat) (r : Rank) (s : Slot V) (e : PEff V) (he : e.r < r)
    (hs : Below P r s) : Below P r (step s (e.eff P)) := by
  intro q f hf
  rcases e with ⟨er, ea, es⟩
  cases ea with
  | sum d =>
    by_cases hb : blocks s.floor (.framed P er) = true <;>
      simp [step, PEff.eff, hb] at hf <;> exact hs q f hf
  | count g d =>
    by_cases hb : above g (.framed P er) = true
    · simp [step, PEff.eff, counted, hb] at hf
      exact hs q f hf
    rcases own P g with hg | ⟨b, hg⟩
    · cases hm : mine P s.floor <;> simp [step, PEff.eff, counted, hb, hg, hm] at hf <;>
        exact hs q f hf
    have stated : g = some (P, b) := (Option.filter_eq_some_iff.mp hg).1
    have below : b < r := by
      have atMost : ¬ er < b := by simpa [stated, above] using hb
      rcases Rank.lt_trichotomy b er with h | h | h
      · exact Rank.lt_trans h he
      · exact h ▸ he
      · exact absurd h atMost
    have restarted : (some (P, b) : Option (Nat × Rank)) = some (q, f) → q = P ∧ f < r := by
      intro h
      cases h
      exact ⟨rfl, below⟩
    rcases hsf : s.floor with _ | ⟨q', a⟩
    · simp [step, PEff.eff, counted, hb, hg, hsf, mine_none] at hf
      obtain ⟨rfl, rfl⟩ := hf
      exact restarted rfl
    · obtain ⟨rfl, _⟩ := hs q' a hsf
      by_cases h1 : a = b
      · simp [step, PEff.eff, counted, hb, hg, hsf, mine_own, h1] at hf
        exact hs q f (by rw [hsf, h1]; simp [hf.1, hf.2])
      by_cases h2 : a < b
      · simp [step, PEff.eff, counted, hb, hg, hsf, mine_own, h1, h2] at hf
        obtain ⟨rfl, rfl⟩ := hf
        exact restarted rfl
      · simp [step, PEff.eff, counted, hb, hg, hsf, mine_own, h1, h2] at hf
        exact hs q f (by rw [hsf]; simp [hf.1, hf.2])
  | reset c =>
    by_cases hb : blocks s.floor (.framed P er) = true
    · simp [step, PEff.eff, hb] at hf
      exact hs q f hf
    · simp only [step, PEff.eff, hb, Bool.false_eq_true, ite_false] at hf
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
    (he : e.r < f) : step s (e.eff P) = s := by
  exact no_loss s P f e.r e.act e.src hf he

theorem fold_stuck (P : Nat) (f : Rank) :
    ∀ (l : List (PEff V)) (s : Slot V), s.floor = some (P, f) → (∀ e ∈ l, e.r < f) →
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
    · have hstuck : ∀ e ∈ l, e.r < f := fun e he => by
        rcases Rank.lt_trichotomy e.r f with h | h | h
        · exact h
        · exact absurd (h ▸ hl e he) hlt
        · exact absurd (Rank.lt_trans h (hl e he)) hlt
      rw [fold_stuck q f l s hsf hstuck]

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
  cases a <;> simp [step, counted, blocks, Who.moves]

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
