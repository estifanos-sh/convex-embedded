import Embedded.Copies.Released

namespace Embedded.Copies

variable {R : Type}

/-! ## Settling before and after the transition -/

/-- A copy without its stamp and without what a `gone` row last held. -/
inductive Content (R : Type) where
  | row (r : R)
  | gone
  | unmade
  deriving DecidableEq, Repr

def Copy.content : Copy R → Content R
  | .row _ r => .row r
  | .gone _ _ => .gone
  | .unmade => .unmade

/-- Equal in everything but a copy's stamp and a `gone` copy's last row. -/
structure Same (a b : World R) : Prop where
  rest : a = { b with copy := a.copy }
  copy : a.copy.map Copy.content = b.copy.map Copy.content

theorem Same.refl (a : World R) : Same a a := ⟨rfl, rfl⟩

/-- `Copy.row?` sees only the content. -/
theorem row_content {c d : Copy R} (h : c.content = d.content) : c.row? = d.row? := by
  cases c <;> cases d <;> simp [Copy.content, Copy.row?] at h ⊢ <;> exact h

theorem advance_row (c : Copy R) (es : List (Entry R)) (h : c.row? = none) :
    (es.foldl advance c).row? = none := by
  induction es generalizing c with
  | nil => exact h
  | cons e es ih =>
    refine ih _ ?_
    unfold advance
    split
    · split
      · exact h
      · exact row_onCopy h _ _
    · exact h

/-! ### Release -/

def ripe (t : Nat) (e : Entry R) : Bool :=
  match e.phase with
  | .applied v => decide (v ≤ t)
  | _ => false

theorem release_unripe {x : World R} {e : Entry R} {l : List (Entry R)}
    (h : ripe x.through e = false) :
    releaseFrom .design (e :: l) x = { x with es := e :: l } := by
  unfold releaseFrom
  split
  · rename_i v p
    simp only [ripe, p, decide_eq_false_iff_not] at h
    rw [ite_eq_right h]
  · rfl

/-- What letting the ripe record `e` go does, `rest` behind it. -/
def give (x : World R) (e : Entry R) (rest : List (Entry R)) : World R :=
  match e.phase, e.eff with
  | .applied v, some f => letGo .design x f v rest
  | _, _ => x

theorem release_ripe {x : World R} {e : Entry R} {l : List (Entry R)}
    (h : ripe x.through e = true) :
    releaseFrom .design (e :: l) x = releaseFrom .design l (give x e l) := by
  cases p : e.phase with
  | applied v =>
    simp only [ripe, p, decide_eq_true_eq] at h
    simp only [releaseFrom, p, ite_eq_left h, give]
    cases e.eff <;> rfl
  | queued => simp [ripe, p] at h
  | refused => simp [ripe, p] at h
  | cut => simp [ripe, p] at h

theorem give_through (x : World R) (e : Entry R) (l : List (Entry R)) :
    (give x e l).through = x.through := by
  unfold give
  split
  · simp only [letGo]; split <;> rfl
  · rfl

/-- `releaseFrom` overwrites the queue, so it reads none from the world. -/
theorem release_es (es q : List (Entry R)) (x : World R) :
    releaseFrom .design es { x with es := q } = releaseFrom .design es x := by
  induction es generalizing x q with
  | nil => rfl
  | cons e l ih =>
    by_cases h : ripe x.through e = true
    · rw [release_ripe h, release_ripe (x := { x with es := q }) h]
      have : give { x with es := q } e l = { give x e l with es := q } := by
        unfold give
        split
        · simp only [letGo]; split <;> rfl
        · rfl
      rw [this, ih]
    · simp only [Bool.not_eq_true] at h
      rw [release_unripe h, release_unripe (x := { x with es := q }) h]

/-! ### The answer that applies, and the transition -/

/-- The answer's mark on the record and the copy, `front` ahead of it. -/
def mark_applied (front later : List (Entry R)) (e : Entry R) (v : Nat) (x : World R) : World R :=
  { x with
    es := front ++ { e with phase := .applied v } :: later,
    copy := if (e.inserts && stands later && x.copy.isNone) = true
      then e.image.map (Copy.row .none) else x.copy }

/-- Releasing, then marking a record behind what was released, then releasing again is marking and
releasing once. -/
theorem release_mark (front later : List (Entry R)) (e : Entry R) (v : Nat) (x : World R)
    (held : e.settled = false) (nc : e.phase ≠ .cut) (es : x.es = front ++ e :: later)
    (first : e.inserts = true → ∀ a ∈ front, a.eff = none) :
    let y := releaseFrom .design (front ++ e :: later) x
    let front' := front.dropWhile (ripe x.through)
    y.es = front' ++ e :: later ∧
      releaseFrom .design (mark_applied front' later e v y).es (mark_applied front' later e v y) =
        releaseFrom .design (mark_applied front later e v x).es (mark_applied front later e v x) :=
            by
  intro y front'
  have unripe : ∀ t, ripe t e = false := fun t => by
    cases p : e.phase <;> simp [ripe, Entry.settled, p] at held ⊢
  subst y front'
  induction front generalizing x with
  | nil =>
    simp only [List.nil_append, List.dropWhile_nil]
    rw [release_unripe (unripe _)]
    exact ⟨rfl, rfl⟩
  | cons a f ih =>
    by_cases h : ripe x.through a = true
    case neg =>
      simp only [Bool.not_eq_true] at h
      simp only [List.cons_append, List.dropWhile_cons, h, Bool.false_eq_true, ↓reduceIte]
      rw [release_unripe h]
      exact ⟨rfl, rfl⟩
    have first' : e.inserts = true → ∀ b ∈ f, b.eff = none :=
      fun i b m => first i b (List.mem_cons_of_mem _ m)
    simp only [List.cons_append, List.dropWhile_cons, h, ↓reduceIte]
    rw [release_ripe h]
    have step := ih { give x a (f ++ e :: later) with es := f ++ e :: later } rfl first'
    have same : ({ give x a (f ++ e :: later) with es := f ++ e :: later } : World R).through =
        x.through := give_through _ _ _
    rw [same, release_es] at step
    refine ⟨step.1, step.2.trans ?_⟩
    change releaseFrom .design (f ++ { e with phase := .applied v } :: later) _ =
      releaseFrom .design (a :: (f ++ { e with phase := .applied v } :: later))
        (mark_applied (a :: f) later e v x)
    have h' : ripe (mark_applied (a :: f) later e v x).through a = true := h
    rw [release_ripe h']
    have touches : ({ e with phase := .applied v } : Entry R).touches = e.touches := by
      have : (e.phase != .cut) = true := by simpa using nc
      simp only [Entry.touches, this]
      rfl
    have st : stands (f ++ { e with phase := .applied v } :: later) = stands (f ++ e :: later) := by
      simp [stands, touches]
    have marked : ∃ q, give (mark_applied (a :: f) later e v x) a
          (f ++ { e with phase := .applied v } :: later) =
        { mark_applied f later e v
            { give x a (f ++ e :: later) with es := f ++ e :: later } with es := q } := by
      cases ins : e.inserts
      · unfold give
        split
        · simp only [letGo, mark_applied, st, ins, Bool.false_and, Bool.false_eq_true, ↓reduceIte]
          split <;> exact ⟨_, rfl⟩
        · simp only [mark_applied, ins, Bool.false_and, Bool.false_eq_true, ↓reduceIte]
          exact ⟨_, rfl⟩
      · have idle : ∀ (w : World R) (l : List (Entry R)), give w a l = w := fun w l => by
          unfold give
          rw [first ins a List.mem_cons_self]
          split
          · rename_i h; cases h
          · rfl
        simp only [idle]
        exact ⟨_, rfl⟩
    obtain ⟨q, marked⟩ := marked
    rw [marked]
    exact (release_es _ q _).symm

/-! ### The queue around a release -/

def Unripe (t : Nat) (l : List (Entry R)) : Prop := ∀ a r, l = a :: r → ripe t a = false

theorem unripe_unsettled {l : List (Entry R)} (h : ∀ a ∈ l, a.settled = false) (t : Nat) :
    Unripe t l := fun a r q => by
  have := h a (q ▸ List.mem_cons_self)
  cases p : a.phase <;> simp [ripe, Entry.settled, p] at this ⊢

theorem release_stop {x : World R} {l : List (Entry R)} (h : Unripe x.through l) :
    releaseFrom .design l x = { x with es := l } := by
  cases l with
  | nil => rfl
  | cons a r => exact release_unripe (h a r rfl)

theorem give_wire (x : World R) (e : Entry R) (l : List (Entry R)) (q : Option Reply) :
    give { x with wire := q } e l = { give x e l with wire := q } := by
  unfold give
  split
  · simp only [letGo]; split <;> rfl
  · rfl

theorem release_wire (es : List (Entry R)) (x : World R) (q : Option Reply) :
    releaseFrom .design es { x with wire := q } =
      { releaseFrom .design es x with wire := q } := by
  induction es generalizing x with
  | nil => rfl
  | cons e l ih =>
    by_cases h : ripe x.through e = true
    · rw [release_ripe h, release_ripe (x := { x with wire := q }) h, give_wire, ih]
    · simp only [Bool.not_eq_true] at h
      rw [release_unripe h, release_unripe (x := { x with wire := q }) h]

/-- A release changes the queue, the copy and the shown row alone. -/
theorem release_frame (es : List (Entry R)) (x : World R) : ∃ c s,
    releaseFrom .design es x =
      { x with es := es.dropWhile (ripe x.through), copy := c, shown := s } := by
  induction es generalizing x with
  | nil => exact ⟨x.copy, x.shown, rfl⟩
  | cons e l ih =>
    by_cases h : ripe x.through e = true
    · rw [release_ripe h, List.dropWhile_cons, ite_eq_left h]
      have g : ∃ c s, give x e l = { x with copy := c, shown := s } := by
        unfold give
        split
        · simp only [letGo]; split <;> exact ⟨_, _, rfl⟩
        · exact ⟨x.copy, x.shown, rfl⟩
      obtain ⟨c, s, g⟩ := g
      obtain ⟨c', s', q⟩ := ih { x with copy := c, shown := s }
      exact ⟨c', s', by rw [g, q]⟩
    · rw [List.dropWhile_cons, ite_eq_right h]
      simp only [Bool.not_eq_true] at h
      exact ⟨x.copy, x.shown, by rw [release_unripe h]⟩

theorem release_effectless (front t : List (Entry R)) (x : World R)
    (no : ∀ a ∈ front, a.eff = none) (u : Unripe x.through t) :
    releaseFrom .design (front ++ t) x =
      { x with es := front.dropWhile (ripe x.through) ++ t } := by
  induction front with
  | nil => exact release_stop u
  | cons a f ih =>
    by_cases h : ripe x.through a = true
    · have g : give x a (f ++ t) = x := by
        unfold give
        rw [no a List.mem_cons_self]
        split
        · rename_i q; cases q
        · rfl
      rw [List.cons_append, release_ripe h, g, ih (fun b m => no b (List.mem_cons_of_mem _ m)),
        List.dropWhile_cons, ite_eq_left h]
    · rw [List.dropWhile_cons, ite_eq_right h]
      simp only [Bool.not_eq_true] at h
      rw [List.cons_append, release_unripe h]

/-- A release reads of the queue behind what it lets go only whether a record stands there. -/
theorem release_tail (front t u : List (Entry R)) (x : World R) (ht : Unripe x.through t)
    (hu : Unripe x.through u) (same : stands u = stands t) :
    releaseFrom .design (front ++ u) x =
      { releaseFrom .design (front ++ t) x with es := front.dropWhile (ripe x.through) ++ u } := by
  induction front generalizing x with
  | nil =>
    rw [List.nil_append, List.nil_append, release_stop hu, release_stop ht]
    rfl
  | cons a f ih =>
    by_cases h : ripe x.through a = true
    · have st : stands (f ++ u) = stands (f ++ t) := by
        unfold stands at same ⊢
        rw [List.any_append, List.any_append, same]
      have g : give x a (f ++ u) = give x a (f ++ t) := by
        unfold give
        split
        · simp only [letGo, st]
        · rfl
      rw [List.cons_append, List.cons_append, release_ripe h, release_ripe h, g,
        List.dropWhile_cons, ite_eq_left h]
      have th := give_through x a (f ++ t)
      rw [ih (give x a (f ++ t)) (th ▸ ht) (th ▸ hu), th]
    · rw [List.dropWhile_cons, ite_eq_right h]
      simp only [Bool.not_eq_true] at h
      rw [List.cons_append, List.cons_append, release_unripe h, release_unripe h]

/-- While a record stands behind them, releases write no shown row. -/
theorem release_shown_held (front t : List (Entry R)) (x : World R) (s : Option R)
    (ht : Unripe x.through t) (st : stands t = true) :
    releaseFrom .design (front ++ t) { x with shown := s } =
      { releaseFrom .design (front ++ t) x with shown := s } := by
  induction front generalizing x with
  | nil =>
    rw [List.nil_append, release_stop ht, release_stop (x := { x with shown := s }) ht]
  | cons a f ih =>
    by_cases h : ripe x.through a = true
    · have st' : stands (f ++ t) = true := by
        unfold stands at st ⊢
        rw [List.any_append, st, Bool.or_true]
      have g : give { x with shown := s } a (f ++ t) =
          { give x a (f ++ t) with shown := s } := by
        unfold give
        split
        · simp only [letGo, st', ↓reduceIte]
        · rfl
      rw [List.cons_append, release_ripe h, release_ripe (x := { x with shown := s }) h, g]
      exact ih _ (give_through x a (f ++ t) ▸ ht)
    · simp only [Bool.not_eq_true] at h
      rw [List.cons_append, release_unripe h, release_unripe (x := { x with shown := s }) h]

/-- Releasing without the record a refusal takes back, where nothing later stands, is releasing
with it and then taking it back. -/
theorem release_take (front later : List (Entry R)) (e : Entry R) (x : World R)
    (settled : ∀ a ∈ front, a.settled = true) (te : e.touches = true) (ue : ripe x.through e =
        false)
    (ul : Unripe x.through later) (quiet : stands later = false) (k : x.copy.isSome = true)
    (st : stands front = true) :
    let y := releaseFrom .design (front ++ e :: later) x
    let f := front.dropWhile (ripe x.through)
    y.copy.isSome = true ∧
      releaseFrom .design (front ++ later) x =
        { y with es := f ++ later, copy := if stands f then y.copy else none,
                 shown := if stands f then y.shown else y.copy.bind Copy.row? } := by
  intro y f
  subst y f
  have ue' : Unripe x.through (e :: later) := fun a r q => (List.cons.inj q).1 ▸ ue
  have effectless : ∀ l : List (Entry R), (∀ a ∈ l, a.settled = true) → stands l = false →
      ∀ a ∈ l, a.eff = none := by
    intro l s q a m
    have t := stands_false q a m
    obtain ⟨v, p⟩ := settled_applied (s a m)
    simpa [Entry.touches, p] using t
  induction front generalizing x with
  | nil => simp [stands] at st
  | cons a g ih =>
    have sg : ∀ b ∈ g, b.settled = true := fun b m => settled b (List.mem_cons_of_mem _ m)
    by_cases h : ripe x.through a = true
    case neg =>
      simp only [Bool.not_eq_true] at h
      simp only [List.cons_append, List.dropWhile_cons, h, Bool.false_eq_true, ↓reduceIte, st]
      rw [release_unripe h, release_unripe h]
      exact ⟨k, rfl⟩
    simp only [List.cons_append, List.dropWhile_cons, h, ↓reduceIte]
    rw [release_ripe h, release_ripe h]
    obtain ⟨v, p⟩ := settled_applied (settled a List.mem_cons_self)
    cases he : a.eff with
    | none =>
      have same : ∀ l, give x a l = x := fun l => by simp [give, p, he]
      have st' : stands g = true := by simpa [stands, Entry.touches, he] using st
      simp only [same]
      exact ih x sg ue ul k st' ue'
    | some op =>
      have both : stands (g ++ e :: later) = true :=
        stands_mem (e := e) (List.mem_append_right _ List.mem_cons_self) te
      have less : stands (g ++ later) = stands g := by
        unfold stands at quiet ⊢
        rw [List.any_append, quiet, Bool.or_false]
      obtain ⟨c, hc⟩ := Option.isSome_iff_exists.1 k
      let m : Copy R → Copy R := fun c => if v ≤ c.ver then c
        else if (x.live && x.listed && Rule.design != .alwaysApply) || Rule.design == .noThird then
          restamp x.through c
        else onCopy v op c
      have y1 : give x a (g ++ e :: later) = { x with copy := some (m c) } := by
        simp only [give, p, he, letGo, both, ↓reduceIte, hc, Option.map_some, m]
      by_cases sg' : stands g = true
      · have y2 : give x a (g ++ later) = { x with copy := some (m c) } := by
          simp only [give, p, he, letGo, less, sg', ↓reduceIte, hc, Option.map_some, m]
        rw [y1, y2]
        exact ih { x with copy := some (m c) } sg ue ul rfl sg' ue'
      · have sg'' : stands g = false := by simpa using sg'
        have y2 : give x a (g ++ later) = { x with copy := none, shown := (m c).row? } := by
          simp only [give, p, he, letGo, less, sg'', Bool.false_eq_true, ↓reduceIte, hc,
            Option.map_some, m]
        have no := effectless g sg sg''
        have left : stands (g.dropWhile (ripe x.through)) = false := by
          cases q : stands (g.dropWhile (ripe x.through))
          · rfl
          obtain ⟨b, mb, t⟩ := List.any_eq_true.1 q
          rw [stands_false sg'' b ((List.dropWhile_sublist _).subset mb)] at t; cases t
        rw [y1, y2, release_effectless g (e :: later) { x with copy := some (m c) } no ue',
          release_effectless g later { x with copy := none, shown := (m c).row? } no ul]
        simp only [left, Bool.false_eq_true, ↓reduceIte, Option.bind_some]
        exact ⟨rfl, trivial⟩

/-! ### Copies alike but for a `gone` row's last -/

/-- One world, or two that differ only in what a `gone` copy last held. -/
def Alike (a b : World R) : Prop :=
  a = b ∨ ∃ (v : Nat) (l l' : R) (w : World R),
    a = { w with copy := some (.gone v l) } ∧ b = { w with copy := some (.gone v l') }

theorem release_alike (es : List (Entry R)) {a b : World R} (h : Alike a b) :
    Alike (releaseFrom .design es a) (releaseFrom .design es b) := by
  rcases h with rfl | ⟨v, l, l', w, rfl, rfl⟩
  · exact .inl rfl
  induction es generalizing w with
  | nil => exact .inr ⟨v, l, l', { w with es := [] }, rfl, rfl⟩
  | cons e rest ih =>
    by_cases r : ripe w.through e = true
    case neg =>
      simp only [Bool.not_eq_true] at r
      rw [release_unripe (x := { w with copy := some (.gone v l) }) r,
        release_unripe (x := { w with copy := some (.gone v l') }) r]
      exact .inr ⟨v, l, l', { w with es := e :: rest }, rfl, rfl⟩
    rw [release_ripe (x := { w with copy := some (.gone v l) }) r,
      release_ripe (x := { w with copy := some (.gone v l') }) r]
    cases p : e.phase with
    | queued => simp [ripe, p] at r
    | refused => simp [ripe, p] at r
    | cut => simp [ripe, p] at r
    | applied u =>
      cases he : e.eff with
      | none =>
        have same : ∀ x : World R, give x e rest = x := fun x => by simp [give, p, he]
        simp only [same]
        exact ih w
      | some f =>
        have keep : ∀ (x : World R) (last : R), x.copy = some (.gone v last) →
            give x e rest = if stands rest then x else { x with copy := none, shown := none } := by
          intro x last q
          have g : (if u ≤ (Copy.gone v last).ver then Copy.gone v last
              else if (x.live && x.listed && Rule.design != .alwaysApply) ||
                  Rule.design == .noThird then restamp x.through (.gone v last)
              else onCopy u f (.gone v last)) = .gone v last := by
            split
            · rfl
            split <;> rfl
          simp only [give, p, he, letGo, q, Option.map_some]
          rw [g]
          split
          · cases x; simp_all
          · rfl
        rw [keep _ l rfl, keep _ l' rfl]
        split
        · exact ih w
        · exact .inl rfl

theorem same_alike {a b : World R} (h : Alike a b) : Same (reshow a) (reshow b) := by
  rcases h with rfl | ⟨v, l, l', w, rfl, rfl⟩
  · exact .refl _
  have flat : ∀ x : R, advanced { w with copy := some (.gone v x) } = none := fun x => by
    simp only [advanced, Option.bind_some]
    exact advance_row _ _ rfl
  by_cases h : appliedOnly w.es = true
  · have q : ∀ x : R, reshow { w with copy := some (.gone v x) } =
        { w with copy := some (.gone v x), shown := none } := fun x => by
      simp only [reshow, h, Option.isSome_some, Bool.and_self, ↓reduceIte, flat]
    rw [q, q]
    exact ⟨rfl, rfl⟩
  · have q : ∀ x : R, reshow { w with copy := some (.gone v x) } =
        { w with copy := some (.gone v x) } := fun x => by
      simp [reshow, h]
    rw [q, q]
    exact ⟨rfl, rfl⟩

/-! ### The transition -/

def sends (x : World R) (v : Nat) (whole : Bool) : Bool :=
  x.live && (whole || changed x.hist x.through v) && ((rowIn x.hist v).isSome || x.listed)

/-- A transition before its release. -/
def reached (x : World R) (v : Nat) (whole : Bool) : World R :=
  { (if sends x v whole then page .design x v else x) with through := v }

theorem land_eq (x : World R) (v : Nat) (whole : Bool) :
    land .design x v whole = releaseFrom .design (reached x v whole).es (reached x v whole) := rfl

theorem reached_es (x : World R) (v : Nat) (whole : Bool) : (reached x v whole).es = x.es := by
  unfold reached; split <;> rfl

theorem reached_wire (x : World R) (v : Nat) (whole : Bool) :
    (reached x v whole).wire = x.wire := by
  unfold reached; split <;> rfl

theorem reached_unsent {x : World R} {v : Nat} {whole : Bool} (h : sends x v whole = false) :
    reached x v whole = { x with through := v } := by
  simp [reached, h]

theorem reached_sent {x : World R} {v : Nat} {whole : Bool} (h : sends x v whole = true) :
    reached x v whole =
      { x with
        listed := (rowIn x.hist v).isSome, carried := x.carried || (rowIn x.hist v).isSome,
        copy := if stands x.es then landed x v (rowIn x.hist v) else x.copy,
        shown := if stands x.es then x.shown else rowIn x.hist v, through := v } := by
  simp only [reached, h, ↓reduceIte]
  rfl

theorem land_stop {x : World R} {v : Nat} {whole : Bool} (h : Unripe v x.es) :
    land .design x v whole = reached x v whole := by
  have u : Unripe (reached x v whole).through (reached x v whole).es := by
    rw [reached_es]; exact h
  rw [land_eq, release_stop u]

/-- A page reads of the queue only whether a record stands and what `advanced` makes of it. -/
theorem reached_queue {x : World R} {es : List (Entry R)} {q : Option Reply} {v : Nat}
    {whole : Bool} (st : stands es = stands x.es)
    (adv : advanced { x with es := es } = advanced x) :
    reached { x with wire := q, es := es } v whole =
      { reached x v whole with wire := q, es := es } := by
  have s : sends { x with wire := q, es := es } v whole = sends x v whole := rfl
  cases h : sends x v whole
  · rw [reached_unsent h, reached_unsent (s.trans h)]
  have l : ∀ r, landed { x with wire := q, es := es } v r = landed x v r := fun r => by
    cases r
    · simp only [landed]
      rw [show advanced { x with wire := q, es := es } = advanced x from adv]
    · rfl
  rw [reached_sent h, reached_sent (s.trans h)]
  simp only [st, l]

theorem reshow_reached (u : World R) (v : Nat) (whole : Bool) :
    reshow (land .design (reshow u) v whole) = reshow (land .design u v whole) := by
  by_cases h : (appliedOnly u.es && u.copy.isSome) = true
  case neg => simp only [reshow, h, Bool.false_eq_true, ↓reduceIte]
  have q : reshow u = { u with shown := advanced u } := by simp only [reshow, h, ↓reduceIte]
  rw [q]
  generalize advanced u = a
  simp only [Bool.and_eq_true] at h
  obtain ⟨only, k⟩ := h
  have st := (appliedOnly_iff.1 only).1
  have s : sends { u with shown := a } v whole = sends u v whole := rfl
  have r : reached { u with shown := a } v whole = { reached u v whole with shown := a } := by
    cases h : sends u v whole
    · rw [reached_unsent h, reached_unsent (s.trans h)]
    · rw [reached_sent h, reached_sent (s.trans h)]
      simp only [st, ↓reduceIte]
      rfl
  have k' : (reached u v whole).copy.isSome = true := by
    cases h : sends u v whole
    · rw [reached_unsent h]; exact k
    rw [reached_sent h]
    obtain ⟨c, hc⟩ := Option.isSome_iff_exists.1 k
    simp only [st, ↓reduceIte]
    cases rowIn u.hist v
    · cases c <;> simp [landed, hc]
    · rfl
  rw [land_eq, land_eq, r]
  exact reshow_release_shown (reached u v whole) a (by rw [reached_es]; exact only) k'

/-! ### The answer and the transition, in both orders -/

/-- The copy a release leaves of `c` when it lets an applied write go. -/
def kept (on : Bool) (t v : Nat) (f : Eff R) (c : Copy R) : Copy R :=
  if v ≤ c.ver then c else if on then restamp t c else onCopy v f c

theorem kept_content (on : Bool) (t t' v : Nat) (f : Eff R) (c : Copy R) :
    (kept on t v f c).content = (kept on t' v f c).content := by
  unfold kept
  split
  · rfl
  split
  · cases c <;> rfl
  · rfl

theorem kept_still (on : Bool) (t v : Nat) (f : Eff R) {c : Copy R} (h : ∀ a r, c ≠ .row a r) :
    kept on t v f c = c := by
  cases c with
  | row a r => exact absurd rfl (h a r)
  | gone => unfold kept; split <;> (try split) <;> rfl
  | unmade => unfold kept; split <;> (try split) <;> rfl

theorem give_kept {x : World R} {e : Entry R} {v : Nat} {f : Eff R} {l : List (Entry R)}
    (p : e.phase = .applied v) (q : e.eff = some f) :
    give x e l =
      if stands l then { x with copy := x.copy.map (kept (x.live && x.listed) x.through v f) }
      else { x with
        copy := none,
        shown := match x.copy.map (kept (x.live && x.listed) x.through v f) with
          | some c => c.row?
          | none => x.shown } := by
  have k : (fun c : Copy R => if v ≤ c.ver then c
      else if (x.live && x.listed && Rule.design != .alwaysApply) || Rule.design == .noThird then
        restamp x.through c
      else onCopy v f c) = kept (x.live && x.listed) x.through v f := by
    funext c
    unfold kept
    rw [show (Rule.design != .alwaysApply) = true from rfl,
      show (Rule.design == .noThird) = false from rfl, Bool.and_true, Bool.or_false]
  simp only [give, p, q, letGo, k]
  rfl

/-- The answer and the transition, in either order: `l` is the page's `live` as the transition
finds it, which differs from the world's only for a page subscribed again. -/
theorem order_land {w : World R} (I : Inv w) (l whole : Bool) (v : Nat) (on : w.through ≤ v)
    (quiet : sends { w with live := l } v whole = false →
      (l && w.listed) = (w.live && w.listed)) :
    Same (reshow (settle .design (land .design { w with live := l } v whole)))
      (reshow (land .design { settle .design w with live := l } v whole)) := by
  have frame := release_frame (reached { w with live := l } v whole).es
    (reached { w with live := l } v whole)
  obtain ⟨fc, fs_, frame⟩ := frame
  rw [reached_es] at frame
  have rt : (reached { w with live := l } v whole).through = v := rfl
  rw [rt] at frame
  have lw : (land .design { w with live := l } v whole).wire = w.wire := by
    rw [land_eq, reached_es, frame]
    exact reached_wire _ _ _
  have les : (land .design { w with live := l } v whole).es = w.es.dropWhile (ripe v) := by
    rw [land_eq, reached_es, frame]
  -- Nothing to settle.
  have nothing : settle .design w = w →
      settle .design (land .design { w with live := l } v whole) =
        land .design { w with live := l } v whole →
      Same (reshow (settle .design (land .design { w with live := l } v whole)))
        (reshow (land .design { settle .design w with live := l } v whole)) := by
    intro a b
    rw [a, b]
    exact .refl _
  obtain hw | ⟨reply, hw⟩ : w.wire = none ∨ ∃ r, w.wire = some r := by cases w.wire <;> simp
  · exact nothing (by simp [settle, hw]) (by unfold settle; rw [lw, hw])
  obtain dw | ⟨e, later, dw⟩ : w.es.dropWhile Entry.settled = [] ∨
      ∃ e later, w.es.dropWhile Entry.settled = e :: later := by
    cases w.es.dropWhile Entry.settled <;> simp
  · refine nothing (by simp [settle, hw, dw]) ?_
    have : (w.es.dropWhile (ripe v)).dropWhile Entry.settled = [] := by
      have sub : ∀ a ∈ w.es, a.settled = true := by
        clear les frame
        generalize w.es = q at dw
        induction q with
        | nil => simp
        | cons x q ih =>
          rw [List.dropWhile_cons] at dw
          split at dw
          · rename_i h
            exact List.forall_mem_cons.2 ⟨h, ih dw⟩
          · cases dw
      have := List.dropWhile_append_of_pos (p := Entry.settled)
        (l₁ := w.es.dropWhile (ripe v)) (l₂ := [])
        (fun a m => sub a ((List.dropWhile_sublist _).subset m))
      simpa using this
    unfold settle
    rw [les, this, lw, hw]
  obtain ⟨front, es, _, fs, es'⟩ := split dw
  have A : At w front e later := ⟨es, fs, es', later_unsettled (es ▸ I.order) es'⟩
  have ue : ∀ t, ripe t e = false := fun t => by
    cases p : e.phase <;> simp [ripe, Entry.settled, p] at es' ⊢
  have ue' : ∀ t, Unripe t (e :: later) := fun t a r q => (List.cons.inj q).1 ▸ ue t
  have ul : ∀ t, Unripe t later := fun t => unripe_unsettled A.later t
  let x : World R := { w with live := l, wire := none }
  let P := reached x v whole
  let f2 := front.dropWhile (ripe v)
  have Pt : P.through = v := rfl
  have Pes : P.es = front ++ e :: later := (reached_es x v whole).trans es
  have PL : reached { w with live := l } v whole = { P with wire := w.wire } := by
    have : ({ w with live := l } : World R) = { x with wire := w.wire, es := x.es } := rfl
    rw [this, reached_queue (x := x) (es := x.es) rfl rfl]
    change ({ P with wire := w.wire, es := x.es } : World R) = _
    rw [show x.es = P.es from (reached_es x v whole).symm]
  have Ld : land .design { w with live := l } v whole =
      { releaseFrom .design (front ++ e :: later) P with wire := w.wire } := by
    rw [land_eq, PL]
    change releaseFrom .design P.es { P with wire := w.wire } = _
    rw [release_wire, Pes]
  obtain ⟨c0, s0, y0⟩ := release_frame (front ++ e :: later) P
  have f2e : (front ++ e :: later).dropWhile (ripe v) = f2 ++ e :: later := by
    rw [List.dropWhile_append]
    split
    · rename_i h
      rw [show f2 = [] by simpa using h, List.dropWhile_cons, ite_eq_right (by simp [ue v])]
      rfl
    · rfl
  rw [Pt, f2e] at y0
  have f2s : ∀ a ∈ f2, a.settled = true := fun a m =>
    fs a ((List.dropWhile_sublist _).subset m)
  have S : ∀ z : World R, z.wire = some reply → z.es = f2 ++ e :: later →
      z.es.dropWhile Entry.settled = e :: later ∧ z.es.takeWhile Entry.settled = f2 := by
    intro z _ q
    rw [q, List.dropWhile_append_of_pos f2s, List.takeWhile_append_of_pos f2s,
      List.dropWhile_cons, List.takeWhile_cons]
    simp [es']
  have Lw : (land .design { w with live := l } v whole).wire = some reply := lw.trans hw
  have Le : (land .design { w with live := l } v whole).es = f2 ++ e :: later := by
    rw [Ld, y0]
  obtain ⟨Sd, St⟩ := S _ Lw Le
  have Wd : w.es.takeWhile Entry.settled = front := by
    rw [es, List.takeWhile_append_of_pos fs, List.takeWhile_cons]
    simp [es']
  have Lx : ({ land .design { w with live := l } v whole with wire := none } : World R) =
      releaseFrom .design (front ++ e :: later) P := by
    rw [Ld]
    change ({ releaseFrom .design (front ++ e :: later) P with wire := none } : World R) = _
    rw [y0]
    have : P.wire = none := reached_wire x v whole
    change _ = _
    simp only [this]
  have sP : ∀ z : World R, z.es = front ++ e :: later → z.wire = none →
      land .design { z with through := z.through } v whole =
        releaseFrom .design (reached z v whole).es (reached z v whole) := fun _ _ _ => rfl
  -- The record leaves or changes, and a page reads the same of the queue either way.
  have swap : ∀ t : List (Entry R), (∀ u, Unripe u t) → stands t = stands (e :: later) →
      (stands (front ++ t) = stands w.es) →
      advanced { x with es := front ++ t } = advanced x →
      land .design { w with wire := none, es := front ++ t, live := l } v whole =
        { releaseFrom .design (front ++ e :: later) P with es := f2 ++ t } := by
    intro t ut same st adv
    have : ({ w with wire := none, es := front ++ t, live := l } : World R) =
        { x with wire := none, es := front ++ t } := rfl
    rw [this, land_eq, reached_queue (x := x) st adv]
    change releaseFrom .design (front ++ t) { P with wire := none, es := front ++ t } = _
    have pw : P.wire = none := reached_wire x v whole
    rw [show ({ P with wire := none, es := front ++ t } : World R) = { P with es := front ++ t } by
      rw [← pw], release_es, release_tail front (e :: later) t P (ue' _) (ut _) same, Pt]
  have leave : e.touches = false → (∀ c, advance c e = c) →
      settle .design w = { w with wire := none, es := front ++ later } →
      settle .design (land .design { w with live := l } v whole) =
        { land .design { w with live := l } v whole with wire := none, es := f2 ++ later } →
      Same (reshow (settle .design (land .design { w with live := l } v whole)))
        (reshow (land .design { settle .design w with live := l } v whole)) := by
    intro nt id a b
    have st : stands (front ++ later) = stands w.es := by rw [es]; simp [stands, nt]
    have same : stands later = stands (e :: later) := by simp [stands, nt]
    have adv : advanced { x with es := front ++ later } = advanced x := by
      simp only [advanced, x, es, List.foldl_append, List.foldl_cons, id]
    rw [a, b, swap later ul same st adv]
    have : ({ land .design { w with live := l } v whole with
        wire := none, es := f2 ++ later } : World R) =
        { releaseFrom .design (front ++ e :: later) P with es := f2 ++ later } := by
      rw [← Lx]
    rw [this]
    exact .refl _
  have born : e.inserts = true → (∀ u made, reply = .applied u made → made = false) →
      sends x v whole = false ∧ w.copy = none ∧ (∀ a ∈ front, a.eff = none) := by
    intro ei un
    have gone := A.unmade I ei (fun u q => by
      rw [hw] at q
      exact Bool.noConfusion (un u true (Option.some.inj q)))
    have nl : w.listed = false := by
      cases h : w.listed
      · rfl
      · rw [I.listing h] at gone; exact absurd gone.2.2.2 (by simp)
    have nr : rowIn w.hist v = none := by
      cases h : rowIn w.hist v with
      | none => rfl
      | some r => exact absurd gone.1 (sent_row h)
    refine ⟨?_, gone.2.1, fun a m => ?_⟩
    · simp [sends, x, nl, nr]
    · have t := A.born_first I ei a m
      obtain ⟨u, p⟩ := settled_applied (fs a m)
      simpa [Entry.touches, p] using t
  -- An insert that made nothing: no page sends the row, and nothing ahead of it has an effect.
  have flat : sends x v whole = false → w.copy = none → (∀ a ∈ front, a.eff = none) →
      releaseFrom .design (front ++ e :: later) P =
        { x with through := v, es := f2 ++ e :: later } := by
    intro ns _ no
    have q : P = { x with through := v } := reached_unsent ns
    rw [release_effectless front (e :: later) P no (ue' _), Pt, q]
  have flat' : sends x v whole = false → (∀ a ∈ front, a.eff = none) →
      ∀ (c : Option (Copy R)) (s : Option R),
      land .design { w with wire := none, es := front ++ later, copy := c, shown := s, live := l }
          v whole =
        { x with through := v, es := f2 ++ later, copy := c, shown := s } := by
    intro ns no c s
    have ns' : sends { w with wire := none, es := front ++ later, copy := c, shown := s, live := l }
        v whole = false := ns
    rw [land_eq, reached_unsent ns', release_effectless front later _ no (ul _)]
  cases reply with
  | refused =>
    cases q : e.phase with
    | applied u => simp [Entry.settled, q] at es'
    | queued =>
      let e' : Entry R := { e with phase := .refused }
      have a : settle .design w = { w with wire := none, es := front ++ e' :: later } := by
        simp only [settle, hw, dw, Wd, q, e']
      have b : settle .design (land .design { w with live := l } v whole) =
          { land .design { w with live := l } v whole with wire := none, es := f2 ++ e' :: later }
              := by
        simp only [settle, Lw, Sd, St, q, e']
      have te' : e'.touches = e.touches := by simp [e', Entry.touches, q]; rfl
      have same : stands (e' :: later) = stands (e :: later) := by simp [stands, te']
      have st : stands (front ++ e' :: later) = stands w.es := by rw [es]; simp [stands, te']
      have id : ∀ c, advance c e' = advance c e := fun c => by simp [advance, e', q]
      have adv : advanced { x with es := front ++ e' :: later } = advanced x := by
        simp only [advanced, x, es, List.foldl_append, List.foldl_cons, id]
      have u' : ∀ u, Unripe u (e' :: later) := fun u a r h =>
        (List.cons.inj h).1 ▸ (by simp [ripe, e'])
      rw [a, b, swap _ u' same st adv]
      have : ({ land .design { w with live := l } v whole with
          wire := none, es := f2 ++ e' :: later } : World R) =
          { releaseFrom .design (front ++ e :: later) P with es := f2 ++ e' :: later } := by
        rw [← Lx]
      rw [this]
      exact .refl _
    | cut =>
      refine leave (by simp [Entry.touches, q]) (fun c => by simp [advance, q]) ?_ ?_
      · simp only [settle, hw, dw, Wd, q]
      · simp only [settle, Lw, Sd, St, q]
    | refused =>
      have a : settle .design w = takeBack { w with wire := none } e (front ++ later) later := by
        simp only [settle, hw, dw, Wd, q]
      have b : settle .design (land .design { w with live := l } v whole) =
          takeBack (releaseFrom .design (front ++ e :: later) P) e (f2 ++ later) later := by
        simp only [settle, Lw, Sd, St, q]
        rw [Lx]
      cases he : e.eff with
      | none =>
        refine leave (by simp [Entry.touches, he]) (fun c => by simp [advance, q]) ?_ ?_
        · rw [a]; simp [takeBack, he]
        · rw [b, ← Lx]; simp [takeBack, he]
      | some g =>
      have te : e.touches = true := by simp [Entry.touches, he, q]
      have adv_e : ∀ c, advance c e = c := fun c => by simp [advance, q]
      cases ei : e.inserts
      case true =>
        obtain ⟨ns, nc, no⟩ := born ei (fun _ _ h => by cases h)
        rw [a, b, flat ns nc no]
        by_cases st : stands later = true
        · have a' : takeBack { w with wire := none } e (front ++ later) later =
              { w with wire := none, es := front ++ later, copy := some .unmade } := by
            simp [takeBack, he, st, ei]
          have b' : takeBack { x with through := v, es := f2 ++ e :: later } e (f2 ++ later) later =
              { x with through := v, es := f2 ++ later, copy := some .unmade } := by
            simp [takeBack, he, st, ei]
          rw [a', b', flat' ns no (some .unmade) w.shown]
          exact .refl _
        · have nf : stands (front ++ later) = false ∧ stands (f2 ++ later) = false := by
            have : ∀ y : List (Entry R), (∀ a ∈ y, a ∈ front) → stands (y ++ later) = false := by
              intro y sub
              unfold stands at st ⊢
              rw [List.any_append, Bool.or_eq_false_iff, List.any_eq_false]
              exact ⟨fun a m => by simp [A.born_first I ei a (sub a m)], by simpa using st⟩
            exact ⟨this front (fun _ m => m),
              this f2 (fun _ m => (List.dropWhile_sublist _).subset m)⟩
          have a' : takeBack { w with wire := none } e (front ++ later) later =
              { w with wire := none, es := front ++ later, copy := none, shown := none } := by
            simp [takeBack, he, st, nf.1, advanced, nc]
          have b' : takeBack { x with through := v, es := f2 ++ e :: later } e (f2 ++ later) later =
              { x with through := v, es := f2 ++ later, copy := none, shown := none } := by
            simp [takeBack, he, st, nf.2, advanced, x, nc]
          rw [a', b', flat' ns no none none]
          exact .refl _
      case false =>
      obtain ⟨c, hc⟩ : ∃ c, w.copy = some c := by
        cases h : w.copy with
        | some c => exact ⟨c, rfl⟩
        | none => rw [A.head_inserts I h te] at ei; cases ei
      by_cases st : stands later = true
      · have keep : ∀ y : World R, takeBack y e (f2 ++ later) later = { y with es := f2 ++ later }
          := by
          intro y; simp [takeBack, he, st, ei]
        have a' : settle .design w = { w with wire := none, es := front ++ later } := by
          rw [a]; simp [takeBack, he, st, ei]
        have s1 : stands (front ++ later) = stands w.es := by
          have : stands w.es = true := stands_mem A.emem te
          rw [this]
          unfold stands at st ⊢
          rw [List.any_append, st, Bool.or_true]
        have s2 : stands later = stands (e :: later) := by
          rw [st]; exact (stands_mem List.mem_cons_self te).symm ▸ rfl
        have adv : advanced { x with es := front ++ later } = advanced x := by
          simp only [advanced, x, es, List.foldl_append, List.foldl_cons, adv_e]
        rw [a', b, keep, swap later ul s2 s1 adv]
        exact .refl _
      · have quiet_ : stands later = false := by simpa using st
        have tb : ∀ (y : World R) (es0 : List (Entry R)), takeBack y e es0 later =
            { y with es := es0, shown := advanced { y with es := es0 },
                     copy := if stands es0 then y.copy else none } := by
          intro y es0; simp [takeBack, he, quiet_]
        have join : ∀ y : List (Entry R), stands (y ++ later) = stands y := by
          intro y
          unfold stands at quiet_ ⊢
          rw [List.any_append, quiet_, Bool.or_false]
        have idle : ∀ (y : List (Entry R)), stands y = false → ∀ z : Copy R,
            (y ++ later).foldl advance z = z := fun y h z => flat_advance (by rw [join, h]) z
        let u : World R :=
          { w with
            wire := none, es := front ++ later,
            shown := advanced { w with wire := none, es := front ++ later },
            copy := if stands (front ++ later) then w.copy else none }
        have a' : settle .design w = u := by rw [a, tb]
        have advu : advanced { w with wire := none, es := front ++ later } =
            ((front ++ later).foldl advance c).row? := by
          simp [advanced, hc]
        have k : P.copy.isSome = true := by
          cases h : sends x v whole
          · rw [show P = { x with through := v } from reached_unsent h]; simp [x, hc]
          · rw [show P = _ from reached_sent h]
            have : stands x.es = true := stands_mem A.emem te
            simp only [this, ↓reduceIte]
            cases rowIn x.hist v
            · cases c <;> simp [landed, x, hc]
            · rfl
        rw [a', b, tb]
        by_cases sf : stands front = true
        case neg =>
          have sf' : stands front = false := by simpa using sf
          have no : ∀ a ∈ front, a.eff = none := fun a m => by
            have t := stands_false sf' a m
            obtain ⟨u, p⟩ := settled_applied (fs a m)
            simpa [Entry.touches, p] using t
          have sf2 : stands f2 = false := by
            cases h : stands f2
            · rfl
            obtain ⟨a, m, t⟩ := List.any_eq_true.1 h
            rw [stands_false sf' a ((List.dropWhile_sublist _).subset m)] at t; cases t
          rw [release_effectless front (e :: later) P no (ue' _), Pt]
          have uc : u.copy = none := by simp [u, join, sf']
          have us : u.shown = c.row? := by
            change advanced _ = _
            rw [advu, idle front sf']
          have ust : stands u.es = false := (join front).trans sf'
          have s : sends { u with live := l } v whole = sends x v whole := rfl
          have landed_ : land .design { u with live := l } v whole =
              { reached { u with live := l } v whole with es := f2 ++ later } := by
            rw [land_eq, reached_es]
            change releaseFrom .design (front ++ later) _ = _
            rw [release_effectless front later _ no (ul _)]
            rfl
          change Same (reshow _) (reshow (land .design { u with live := l } v whole))
          rw [landed_]
          have eq : ({ P with
              es := f2 ++ later, shown := advanced { P with es := f2 ++ later },
              copy := if stands (f2 ++ later) then P.copy else none } : World R) =
              { reached { u with live := l } v whole with es := f2 ++ later } := by
            have shownP : advanced { P with es := f2 ++ later } = P.copy.bind Copy.row? := by
              unfold advanced
              congr 1
              funext z
              exact congrArg Copy.row? (idle f2 sf2 z)
            simp only [shownP, join, sf2, Bool.false_eq_true, ↓reduceIte]
            cases h : sends x v whole
            · rw [show P = { x with through := v } from reached_unsent h,
                reached_unsent (s.trans h)]
              simp only [x, hc, Option.bind_some, ← us, ← uc]
              rfl
            · have pst : stands x.es = true := stands_mem A.emem te
              have ust' : stands ({ u with live := l } : World R).es = false := ust
              rw [show P = _ from reached_sent h, reached_sent (s.trans h)]
              simp only [pst, ust', ↓reduceIte, Bool.false_eq_true]
              have row : (landed x v (rowIn x.hist v)).bind Copy.row? = rowIn w.hist v := by
                show _ = rowIn x.hist v
                cases rowIn x.hist v
                · cases c <;> simp [landed, x, hc, Copy.row?]
                · rfl
              simp only [row, ← uc]
              rfl
          change Same (reshow ({ P with
              es := f2 ++ later, shown := advanced { P with es := f2 ++ later },
              copy := if stands (f2 ++ later) then P.copy else none } : World R))
            (reshow { reached { u with live := l } v whole with es := f2 ++ later })
          rw [eq]
          exact .refl _
        case pos =>
          have st1 : stands (front ++ later) = true := (join front).trans sf
          have uc : u.copy = some c := by simp only [u, st1, ↓reduceIte, hc]
          have adv : advanced { x with es := front ++ later } = advanced x := by
            simp only [advanced, x, es, List.foldl_append, List.foldl_cons, adv_e]
          have pst : stands x.es = true := stands_mem A.emem te
          have s : sends { u with live := l } v whole = sends x v whole := rfl
          have ru : reached { u with live := l } v whole =
              { P with es := front ++ later, shown := u.shown } := by
            have : ({ u with live := l } : World R) =
                { ({ x with shown := u.shown } : World R) with wire := none, es := front ++ later }
                    := by
              change _ = ({ x with shown := u.shown, wire := none, es := front ++ later } : World R)
              simp only [u, st1, ↓reduceIte, x]
            rw [this, reached_queue (x := { x with shown := u.shown }) (st1.trans pst.symm) adv]
            have : reached { x with shown := u.shown } v whole = { P with shown := u.shown } := by
              have s' : sends { x with shown := u.shown } v whole = sends x v whole := rfl
              cases h : sends x v whole
              · rw [show P = { x with through := v } from reached_unsent h,
                  reached_unsent (s'.trans h)]
              · rw [show P = _ from reached_sent h, reached_sent (s'.trans h)]
                simp only [pst, ↓reduceIte]
                rfl
            rw [this]
            have : P.wire = none := reached_wire x v whole
            simp only [← this]
          have pu : ({ P with shown := u.shown } : World R).through = v := rfl
          have landed_ : land .design { u with live := l } v whole =
              releaseFrom .design (front ++ later) { P with shown := u.shown } := by
            rw [land_eq, ru]
            exact release_es (front ++ later) (front ++ later) { P with shown := u.shown }
          change Same (reshow _) (reshow (land .design { u with live := l } v whole))
          rw [landed_]
          obtain ⟨yk, rt⟩ := release_take front later e { P with shown := u.shown } fs te (ue _)
            (ul _) quiet_ k sf
          rw [rt, release_shown_held front (e :: later) P u.shown (ue' _)
            (stands_mem List.mem_cons_self te)]
          rw [release_shown_held front (e :: later) P u.shown (ue' _)
            (stands_mem List.mem_cons_self te)] at yk
          rw [pu]
          generalize hy : releaseFrom .design (front ++ e :: later) P = y at yk ⊢
          have yk : y.copy.isSome = true := yk
          change Same (reshow ({ y with
              es := f2 ++ later, shown := advanced { y with es := f2 ++ later },
              copy := if stands (f2 ++ later) then y.copy else none } : World R))
            (reshow { y with
              es := f2 ++ later, copy := if stands f2 then y.copy else none,
              shown := if stands f2 then u.shown else y.copy.bind Copy.row? })
          rw [join]
          by_cases sf2 : stands f2 = true
          · simp only [sf2, ↓reduceIte]
            have only : appliedOnly (f2 ++ later) = true := by
              rw [appliedOnly_iff, join]
              refine ⟨sf2, fun a m t => ?_⟩
              rcases List.mem_append.1 m with m | m
              · exact f2s a m
              · rw [stands_false quiet_ a m] at t; cases t
            have d := reshow_derived (u := { y with es := f2 ++ later }) u.shown only yk
            have d' := reshow_derived (u := { y with es := f2 ++ later })
              (advanced { y with es := f2 ++ later }) only yk
            rw [show reshow ({ y with
                es := f2 ++ later, shown := advanced { y with es := f2 ++ later },
                copy := y.copy } : World R) = reshow { y with es := f2 ++ later } from d']
            rw [show reshow ({ y with es := f2 ++ later, copy := y.copy, shown := u.shown }
                : World R) = reshow { y with es := f2 ++ later } from d]
            exact .refl _
          · have sf2 : stands f2 = false := by simpa using sf2
            have : advanced { y with es := f2 ++ later } = y.copy.bind Copy.row? := by
              unfold advanced
              congr 1
              funext z
              exact congrArg Copy.row? (idle f2 sf2 z)
            simp only [sf2, Bool.false_eq_true, ↓reduceIte, this]
            exact .refl _
  | applied u made =>
    by_cases ec : e.phase = .cut
    · refine leave (by simp [Entry.touches, ec]) (fun c => by simp [advance, ec]) ?_ ?_
      · simp only [settle, hw, dw, Wd, ec, ↓reduceIte]
      · simp only [settle, Lw, Sd, St, ec, ↓reduceIte]
    by_cases um : (e.inserts && !made) = true
    · simp only [Bool.and_eq_true, Bool.not_eq_true'] at um
      obtain ⟨ei, rfl⟩ := um
      obtain ⟨ns, nc, no⟩ := born ei (fun _ _ h => (by cases h; rfl))
      have a : settle .design w =
          if stands later then { w with wire := none, es := front ++ later, copy := some .unmade }
          else { w with wire := none, es := front ++ later, copy := none, shown := none } := by
        simp only [settle, hw, dw, Wd, ec, ei, ↓reduceIte, Bool.not_false, Bool.and_self]
      have b : settle .design (land .design { w with live := l } v whole) =
          if stands later then
            { x with through := v, es := f2 ++ later, copy := some .unmade }
          else { x with through := v, es := f2 ++ later, copy := none, shown := none } := by
        simp only [settle, Lw, Sd, St, ec, ei, ↓reduceIte, Bool.not_false, Bool.and_self]
        rw [Ld, flat ns nc no]
      rw [a, b]
      by_cases st : stands later = true
      · simp only [st, ↓reduceIte]
        rw [flat' ns no (some .unmade) w.shown]
        exact .refl _
      · simp only [st, Bool.false_eq_true, ↓reduceIte]
        rw [flat' ns no none none]
        exact .refl _
    have made_ : ∀ (z : World R), z.wire = some (.applied u made) →
        z.es.dropWhile Entry.settled = e :: later → ∀ f, z.es.takeWhile Entry.settled = f →
        settle .design z =
          releaseFrom .design (mark_applied f later e u { z with wire := none }).es
            (mark_applied f later e u { z with wire := none }) := by
      intro z a b f c
      simp only [settle, a, b, c, ec, um, ↓reduceIte, reduceCtorEq, Bool.false_eq_true]
      rfl
    have nt : ({ e with phase := .applied u } : Entry R).touches = e.touches := by
      have : (e.phase != .cut) = true := by simpa using ec
      simp only [Entry.touches, this]
      rfl
    let e' : Entry R := { e with phase := .applied u }
    have first : e.inserts = true → ∀ a ∈ front, a.eff = none := fun ei a m => by
      have t := A.born_first I ei a m
      obtain ⟨z, p⟩ := settled_applied (fs a m)
      simpa [Entry.touches, p] using t
    have left : settle .design (land .design { w with live := l } v whole) =
        releaseFrom .design (front ++ e' :: later) (mark_applied front later e u P) := by
      rw [made_ _ Lw Sd f2 St, Lx]
      have := (release_mark front later e u P es' ec Pes first).2
      rw [Pt] at this
      exact this
    have wd : settle .design w =
        releaseFrom .design (front ++ e' :: later)
          (mark_applied front later e u { w with wire := none }) :=
      made_ w hw dw front Wd
    by_cases stop : Unripe w.through (front ++ e' :: later)
    · -- The answer releases nothing.
      have a : settle .design w = mark_applied front later e u { w with wire := none } := by
        rw [wd]
        exact release_stop stop
      have b : ({ settle .design w with live := l } : World R) = mark_applied front later e u x :=
          by
        rw [a]; rfl
      have right : land .design { settle .design w with live := l } v whole =
          releaseFrom .design (front ++ e' :: later) (reached (mark_applied front later e u x) v
              whole) := by
        rw [b, land_eq, reached_es]
        rfl
      rw [left, right]
      refine same_alike (release_alike _ ?_)
      have st : stands (front ++ e' :: later) = stands w.es := by
        rw [es]; simp [stands, e', nt]
      have s : sends (mark_applied front later e u x) v whole = sends x v whole := rfl
      cases h : sends x v whole
      · rw [show P = { x with through := v } from reached_unsent h, reached_unsent (s.trans h)]
        exact .inl rfl
      rw [show P = _ from reached_sent h, reached_sent (s.trans h)]
      have mst : stands (mark_applied front later e u x).es = stands x.es := st
      have xst : stands x.es = stands w.es := rfl
      simp only [mark_applied]
      cases sw : stands w.es
      · have nl : stands later = false := by
          cases q : stands later
          · rfl
          obtain ⟨a, m, t⟩ := List.any_eq_true.1 q
          have am : a ∈ w.es := by
            rw [es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)
          rw [stands_false sw a am] at t; cases t
        have st' : stands (front ++ { e with phase := Phase.applied u } :: later) = false :=
          st.trans sw
        simp only [st', nl, Bool.and_false, Bool.false_and, Bool.false_eq_true, ↓reduceIte]
        exact .inl rfl
      have st' : stands (front ++ { e with phase := Phase.applied u } :: later) = true := st.trans
          sw
      simp only [st', ↓reduceIte]
      cases hr : rowIn x.hist v with
      | some r =>
        refine .inl ?_
        have : (e.inserts && stands later && (landed x v (some r)).isNone) = false := by
          simp [landed]
        have hr' : rowIn (mark_applied front later e u x).hist v = some r := hr
        simp only [mark_applied] at hr'
        rw [show ({ x with
            es := front ++ { e with phase := .applied u } :: later,
            copy := if (e.inserts && stands later && x.copy.isNone) = true
              then e.image.map (Copy.row none) else x.copy } : World R).hist = x.hist from rfl]
        simp only [this, Bool.false_eq_true, ↓reduceIte]
        rfl
      | none =>
        have ls : w.listed = true := by
          have := h
          simp only [sends, Bool.and_eq_true, Bool.or_eq_true] at this
          rcases this.2 with q | q
          · rw [hr] at q; cases q
          · exact q
        obtain ⟨c, hc⟩ := Option.isSome_iff_exists.1 (I.kept (I.listing ls) sw)
        have xc : x.copy = some c := hc
        have cond : (e.inserts && stands later && x.copy.isNone) = false := by simp [xc]
        have some_ : (landed x v none).isNone = false := by
          cases c <;> simp [landed, xc]
        rw [show ({ x with
            es := front ++ { e with phase := .applied u } :: later,
            copy := if (e.inserts && stands later && x.copy.isNone) = true
              then e.image.map (Copy.row none) else x.copy } : World R).hist = x.hist from rfl]
        simp only [cond, some_, Bool.and_false, Bool.false_eq_true, ↓reduceIte]
        cases c with
        | row a r =>
          refine .inr ⟨v, (advanced x).getD r,
            (advanced ({ x with es := front ++ { e with phase := .applied u } :: later } : World
                R)).getD r,
            { x with
              listed := false, carried := x.carried || false, through := v,
              es := front ++ { e with phase := .applied u } :: later }, ?_, ?_⟩
          · simp only [landed, xc]; rfl
          · simp only [landed, xc]; rfl
        | gone a r => exact .inl (by simp only [landed, xc])
        | unmade => exact .inl (by simp only [landed, xc])
    · -- The answer releases its own record, with nothing ahead of it.
      have ripe_ : front = [] ∧ u ≤ w.through := by
        cases front with
        | nil =>
          refine ⟨rfl, Nat.le_of_not_lt fun q => stop fun a r h => ?_⟩
          obtain rfl := (List.cons.inj h).1
          simp [ripe, e', Nat.not_le.2 q]
        | cons a f =>
          refine absurd (fun b r h => ?_) stop
          obtain rfl := (List.cons.inj h).1
          obtain ⟨z, p⟩ := settled_applied (fs a List.mem_cons_self)
          have := I.owed a (by rw [es]; exact List.mem_append_left _ List.mem_cons_self) z p
          simp [ripe, p, Nat.not_le.2 this]
      obtain ⟨rfl, le⟩ := ripe_
      have lev : u ≤ v := Nat.le_trans le on
      let m := mark_applied [] later e u { w with wire := none }
      have rm : ripe m.through e' = true := by
        show ripe w.through e' = true
        simp [ripe, e', le]
      have a : settle .design w = { give m e' later with es := later } := by
        rw [wd]
        change releaseFrom .design (e' :: later) m = _
        rw [release_ripe rm, release_stop (ul _)]
      have rP : ripe (mark_applied [] later e u P).through e' = true := by
        show ripe v e' = true
        simp [ripe, e', lev]
      have left' : settle .design (land .design { w with live := l } v whole) =
          { give (mark_applied [] later e u P) e' later with es := later } := by
        rw [left]
        change releaseFrom .design (e' :: later) (mark_applied [] later e u P) = _
        rw [release_ripe rP, release_stop (ul _)]
      have right : land .design { settle .design w with live := l } v whole =
          reached { give m e' later with es := later, live := l } v whole := by
        rw [a]
        exact land_stop (ul _)
      rw [left', right]
      have p' : e'.phase = .applied u := rfl
      cases he : e.eff with
      | none =>
        have ni : e.inserts = false := by simp [Entry.inserts, he]
        have nte : e.touches = false := by simp [Entry.touches, he]
        have g : ∀ z : World R, give z e' later = z := fun z => by simp [give, e', he]
        have mk : ∀ z : World R, mark_applied [] later e u z = { z with es := e' :: later } :=
          fun z => by simp [mark_applied, ni, e']
        simp only [m, g, mk]
        have st : stands later = stands x.es := by
          change _ = stands w.es
          rw [es]; simp [stands, nte]
        have adv : advanced { x with es := later } = advanced x := by
          simp only [advanced, x, es, List.nil_append, List.foldl_cons]
          congr 1
          funext z
          simp [advance, he]
        have : ({ ({ w with wire := none } : World R) with es := later, live := l } : World R) =
            { x with wire := none, es := later } := rfl
        change Same (reshow _) (reshow (reached { x with wire := none, es := later } v whole))
        rw [reached_queue st adv]
        have : ({ ({ P with es := e' :: later } : World R) with es := later } : World R) =
            { reached x v whole with wire := none, es := later } := by
          have q : P.wire = none := reached_wire x v whole
          change _ = ({ P with wire := none, es := later } : World R)
          rw [← q]
        rw [this]
        exact .refl _
      | some f =>
      have te : e.touches = true := by
        have : (e.phase != .cut) = true := by simpa using ec
        simp [Entry.touches, he, this]
      have sw : stands x.es = true := stands_mem (e := e) A.emem te
      have q' : e'.eff = some f := he
      let c0 : Option (Copy R) := if (e.inserts && stands later && w.copy.isNone) = true
        then e.image.map (Copy.row none) else w.copy
      have mc : m.copy = c0 := rfl
      let on0 := w.live && w.listed
      -- What the transition's world holds of the row.
      have Pc : sends x v whole = true → P.copy = landed x v (rowIn x.hist v) := fun h => by
        rw [show P = _ from reached_sent h]
        simp only [sw, ↓reduceIte]
      have Pc' : sends x v whole = false → P = { x with through := v } := fun h =>
        reached_unsent h
      have has : sends x v whole = true → rowIn x.hist v = none → ∃ c, w.copy = some c := by
        intro h hr
        have ls : w.listed = true := by
          simp only [sends, Bool.and_eq_true, Bool.or_eq_true] at h
          rcases h.2 with q | q
          · rw [hr] at q; cases q
          · exact q
        exact Option.isSome_iff_exists.1 (I.kept (I.listing ls) sw)
      have Pm : (mark_applied [] later e u P).copy =
          if (e.inserts && stands later && P.copy.isNone) = true
          then e.image.map (Copy.row none) else P.copy := rfl
      have Pm' : sends x v whole = true → (mark_applied [] later e u P).copy = P.copy := by
        intro h
        have : P.copy.isNone = false := by
          rw [Pc h]
          cases hr : rowIn x.hist v with
          | some r => rfl
          | none =>
            obtain ⟨c, hc⟩ := has h hr
            have xc : x.copy = some c := hc
            cases c <;> simp [landed, xc]
        rw [Pm, this, Bool.and_false]
        rfl
      let y : World R := { give m e' later with es := later, live := l }
      have sy : sends y v whole = sends x v whole := by
        have : y.hist = w.hist ∧ y.through = w.through ∧ y.listed = w.listed := by
          simp only [y, give_kept (x := m) p' q']
          split <;> exact ⟨rfl, rfl, rfl⟩
        unfold sends
        rw [this.1, this.2.1, this.2.2]
      change Same (reshow ({ give (mark_applied [] later e u P) e' later with es := later }))
        (reshow (reached y v whole))
      by_cases sl : stands later = true
      · have nap : appliedOnly later = false := by
          cases h : appliedOnly later
          · rfl
          obtain ⟨a, am, t⟩ := List.any_eq_true.1 sl
          rw [unsettled_free h am (A.later a am)] at t; cases t
        have id : ∀ z : World R, z.es = later → reshow z = z := fun z h => by
          simp [reshow, h, nap]
        have yq : y = { x with es := later, copy := c0.map (kept on0 w.through u f) } := by
          simp only [y, give_kept (x := m) p' q', sl, ↓reduceIte]
          rfl
        have lq : ({ give (mark_applied [] later e u P) e' later with es := later } : World R) =
            { mark_applied [] later e u P with
              es := later,
              copy := (mark_applied [] later e u P).copy.map
                (kept (P.live && P.listed) v u f) } := by
          simp only [give_kept (x := mark_applied [] later e u P) p' q', sl, ↓reduceIte]
          rfl
        rw [id _ rfl, id _ (reached_es y v whole), lq]
        have yst : stands y.es = true := by rw [yq]; exact sl
        cases h : sends x v whole
        case false =>
          rw [reached_unsent (sy.trans h), yq]
          have mq : (mark_applied [] later e u P).copy = c0 := by
            rw [Pm, Pc' h]
          have onq : (P.live && P.listed) = on0 := by
            rw [Pc' h]
            exact quiet h
          rw [mq, onq]
          refine ⟨?_, ?_⟩
          · rw [show P = _ from Pc' h]
            rfl
          · show Option.map Copy.content (c0.map (kept on0 v u f)) =
              Option.map Copy.content (c0.map (kept on0 w.through u f))
            cases c0 with
            | none => rfl
            | some c => exact congrArg some (kept_content _ _ _ _ _ _)
        case true =>
          have yl : landed y v (rowIn x.hist v) =
              (match rowIn x.hist v with
                | some r => some (.row (some v) r)
                | none => match c0.map (kept on0 w.through u f) with
                  | some (.row _ r) => some (.gone v ((advanced y).getD r))
                  | z => z) := by
            cases rowIn x.hist v
            · simp only [landed]; rw [yq]; rfl
            · rfl
          have rq := reached_sent (x := y) (v := v) (whole := whole) (sy.trans h)
          have yh : y.hist = x.hist := by rw [yq]
          have yc : y.carried = x.carried := by rw [yq]
          have ys : y.shown = x.shown := by rw [yq]
          rw [yst, yh, yc, ys] at rq
          simp only [↓reduceIte] at rq
          rw [yl] at rq
          rw [rq, Pm' h]
          refine ⟨?_, ?_⟩
          · rw [yq]
            have : P.es = e :: later := Pes
            rw [show P = _ from reached_sent h]
            simp only [mark_applied, sw, ↓reduceIte]
          · show Option.map Copy.content (P.copy.map (kept (P.live && P.listed) v u f)) =
              Option.map Copy.content _
            rw [Pc h]
            cases hr : rowIn x.hist v with
            | some r =>
              have : kept (P.live && P.listed) v u f (.row (some v) r) = .row (some v) r := by
                unfold kept
                exact ite_eq_left lev
              simp only [landed, Option.map_some, this]
            | none =>
              obtain ⟨c, hc⟩ := has h hr
              have xc : x.copy = some c := hc
              have cq : c0 = some c := by simp [c0, hc]
              simp only [cq, Option.map_some]
              have still : ∀ k : Copy R, (∀ a r, k ≠ .row a r) → ∀ (on : Bool) (t : Nat),
                  kept on t u f k = k := fun k h on t => kept_still on t u f h
              cases c with
              | row a r =>
                have either : (∃ a' r', kept on0 w.through u f (.row a r) = .row a' r') ∨
                    ∃ a' r', kept on0 w.through u f (.row a r) = .gone a' r' := by
                  unfold kept
                  split
                  · exact .inl ⟨_, _, rfl⟩
                  split
                  · exact .inl ⟨_, _, rfl⟩
                  · simp only [onCopy]
                    split
                    · exact .inl ⟨_, _, rfl⟩
                    · exact .inr ⟨_, _, rfl⟩
                have l : landed x v none = some (.gone v ((advanced x).getD r)) := by
                  simp only [landed, xc]
                rw [l, Option.map_some, still _ (fun _ _ q => by cases q)]
                rcases either with ⟨a', r', q⟩ | ⟨a', r', q⟩ <;> rw [q] <;> rfl
              | gone a r =>
                have l : landed x v none = some (.gone a r) := by simp only [landed, xc]
                rw [l, Option.map_some, still _ (fun _ _ q => by cases q),
                  still _ (fun _ _ q => by cases q)]
              | unmade =>
                have l : landed x v none = some .unmade := by simp only [landed, xc]
                rw [l, Option.map_some, still _ (fun _ _ q => by cases q),
                  still _ (fun _ _ q => by cases q)]
      · have sl : stands later = false := by simpa using sl
        have mq : (mark_applied [] later e u P).copy = P.copy := by
          rw [Pm, sl, Bool.and_false]
          rfl
        have cq : c0 = w.copy := by simp [c0, sl]
        have yq : y = { x with
            es := later, copy := none,
            shown := match w.copy.map (kept on0 w.through u f) with
              | some c => c.row?
              | none => w.shown } := by
          simp only [y, give_kept (x := m) p' q', sl, Bool.false_eq_true, ↓reduceIte, mc, cq]
          rfl
        have lq : ({ give (mark_applied [] later e u P) e' later with es := later } : World R) =
            { P with
              es := later, copy := none,
              shown := match P.copy.map (kept (P.live && P.listed) v u f) with
                | some c => c.row?
                | none => P.shown } := by
          simp only [give_kept (x := mark_applied [] later e u P) p' q', sl, Bool.false_eq_true,
            ↓reduceIte, mq]
          rfl
        have id : ∀ z : World R, z.copy = none → reshow z = z := fun z h => by simp [reshow, h]
        have yst : stands y.es = false := by rw [yq]; exact sl
        have yn : (reached y v whole).copy = none := by
          have yc : y.copy = none := by rw [yq]
          cases h : sends y v whole
          · rw [reached_unsent h]; exact yc
          · rw [reached_sent h]
            simp only [yst, Bool.false_eq_true, ↓reduceIte, yc]
        rw [lq, id _ rfl, id _ yn]
        cases h : sends x v whole
        case false =>
          have onq : (l && w.listed) = on0 := quiet h
          rw [reached_unsent (sy.trans h), yq, show P = _ from Pc' h]
          have : (w.copy.map (kept (l && w.listed) v u f)).bind Copy.row? =
                (w.copy.map (kept on0 w.through u f)).bind Copy.row? ∧
              (w.copy.map (kept (l && w.listed) v u f)).isSome =
                (w.copy.map (kept on0 w.through u f)).isSome := by
            rw [onq]
            cases w.copy with
            | none => exact ⟨rfl, rfl⟩
            | some c => exact ⟨row_content (kept_content _ _ _ _ _ _), rfl⟩
          have eq : (match w.copy.map (kept (l && w.listed) v u f) with
                | some c => c.row?
                | none => w.shown) =
              (match w.copy.map (kept on0 w.through u f) with
                | some c => c.row?
                | none => w.shown) := by
            obtain ⟨a, b⟩ := this
            revert a b
            cases w.copy.map (kept (l && w.listed) v u f) <;>
              cases w.copy.map (kept on0 w.through u f) <;> simp
          change Same ({ ({ x with through := v } : World R) with
              es := later, copy := none,
              shown := match w.copy.map (kept (l && w.listed) v u f) with
                | some c => c.row?
                | none => w.shown } : World R) _
          rw [eq]
          exact .refl _
        case true =>
          have rq := reached_sent (x := y) (v := v) (whole := whole) (sy.trans h)
          have yh : y.hist = x.hist := by rw [yq]
          have yc : y.carried = x.carried := by rw [yq]
          have yc' : y.copy = none := by rw [yq]
          rw [yst, yh, yc, yc'] at rq
          simp only [Bool.false_eq_true, ↓reduceIte] at rq
          have row : (match P.copy.map (kept (P.live && P.listed) v u f) with
                | some c => c.row?
                | none => P.shown) = rowIn x.hist v := by
            rw [Pc h]
            cases hr : rowIn x.hist v with
            | some r =>
              have : kept (P.live && P.listed) v u f (.row (some v) r) = .row (some v) r := by
                unfold kept
                exact ite_eq_left lev
              simp only [landed, Option.map_some, this, Copy.row?]
            | none =>
              obtain ⟨c, hc⟩ := has h hr
              have xc : x.copy = some c := hc
              cases c with
              | row a r =>
                simp only [landed, xc, Option.map_some]
                rw [kept_still _ _ _ _ (fun _ _ q => by cases q)]
                rfl
              | gone a r =>
                simp only [landed, xc, Option.map_some]
                rw [kept_still _ _ _ _ (fun _ _ q => by cases q)]
                rfl
              | unmade =>
                simp only [landed, xc, Option.map_some]
                rw [kept_still _ _ _ _ (fun _ _ q => by cases q)]
                rfl
          rw [row, rq, yq, show P = _ from reached_sent h]
          exact .refl _

theorem reshow_idem (x : World R) : reshow (reshow x) = reshow x := by
  by_cases h : (appliedOnly x.es && x.copy.isSome) = true
  · simp only [Bool.and_eq_true] at h
    have q : reshow x = { x with shown := advanced x } := by
      simp only [reshow, h.1, h.2, Bool.and_self, ↓reduceIte]
    conv => lhs; rw [q]
    exact reshow_derived _ h.1 h.2
  · have : reshow x = x := by simp only [reshow, h, Bool.false_eq_true, ↓reduceIte]
    rw [this, this]

/-- **The third theorem.** After any events, a transition, or a subscribed-again page's first
    answer,
and the answer to the pending call end in the same state in either order: the same shown row, queue,
page and copy, save two things no order can agree on. A `gone` copy's `last` is what the writes
known applied when the page dropped the row made of it: a queued write that ran is not known to have
until its answer arrives, so `last` holds it only where the answer came first, and it feeds only a
refused room write's revision (`transition_order_gone`). A copy's stamp differs where the transition
sends nothing, so only the answer's release restamps it (`transition_order_stamp`). -/
theorem transition_order (live : Bool) (row : Option R) (es : List (Event R)) (v : Nat)
    (ev : Event R) (transition : ev = .land v ∨ ev = .subscribe v) :
    let w := after .design (start live row) es
    Same (after .design w [ev, .reply]) (after .design w [.reply, ev]) := by
  intro w
  have I : Inv w := inv_after (inv_start live row) es
  have left : ∀ x : World R, reshow (settle .design (reshow x)) = reshow (settle .design x) :=
    reshow_settle
  have idem : ∀ x : World R, reshow (reshow x) = reshow x := reshow_idem
  have sw : ∀ (x : World R) (b : Bool),
      ({ reshow x with live := b } : World R) = reshow { x with live := b } := fun x b => by
    by_cases h : (appliedOnly x.es && x.copy.isSome) = true
    · have q : reshow x = { x with shown := advanced x } := by simp only [reshow, h, ↓reduceIte]
      have q' : reshow { x with live := b } = { x with live := b, shown := advanced x } := by
        simp only [reshow, h, ↓reduceIte]
        rfl
      rw [q, q']
    · have q : reshow x = x := by simp only [reshow, h, Bool.false_eq_true, ↓reduceIte]
      have q' : reshow { x with live := b } = { x with live := b } := by
        simp only [reshow, h, Bool.false_eq_true, ↓reduceIte]
      rw [q, q']
  -- A transition that is not enabled leaves both orders the answer alone.
  have off : (∀ x : World R, x.through = w.through → x.ver = w.ver → x.live = w.live →
      act .design x ev = x) →
      Same (after .design w [ev, .reply]) (after .design w [.reply, ev]) := by
    intro h
    have a : act .design w ev = w := h w rfl rfl rfl
    have f : (reshow (settle .design w)).through = w.through ∧
        (reshow (settle .design w)).ver = w.ver ∧ (reshow (settle .design w)).live = w.live := by
      have g : (settle .design w).through = w.through ∧ (settle .design w).ver = w.ver ∧
          (settle .design w).live = w.live := by
        have rel : ∀ z : World R, (release .design z).through = z.through ∧
            (release .design z).ver = z.ver ∧ (release .design z).live = z.live := fun z => by
          obtain ⟨c, s, q⟩ := release_frame z.es z
          rw [release, q]; exact ⟨rfl, rfl, rfl⟩
        unfold settle
        dsimp only
        split
        case h_2 => exact ⟨rfl, rfl, rfl⟩
        split
        · split
          · exact ⟨rfl, rfl, rfl⟩
          split
          · split <;> exact ⟨rfl, rfl, rfl⟩
          · simp only [reduceCtorEq, ↓reduceIte]
            exact rel _
        · split
          · exact ⟨rfl, rfl, rfl⟩
          · exact ⟨rfl, rfl, rfl⟩
          · unfold takeBack
            split
            · exact ⟨rfl, rfl, rfl⟩
            split <;> exact ⟨rfl, rfl, rfl⟩
      unfold reshow
      split <;> exact g
    have b := h _ f.1 f.2.1 f.2.2
    change Same (reshow (settle .design (reshow (act .design w ev))))
      (reshow (act .design (reshow (settle .design w)) ev))
    rw [a, b, left, idem]
    exact .refl _
  -- An enabled one is a landing on `{w with live := l}`.
  have on_ : ∀ (l whole : Bool), w.through ≤ v →
      (sends { w with live := l } v whole = false → (l && w.listed) = (w.live && w.listed)) →
      act .design w ev = land .design { w with live := l } v whole →
      act .design (reshow (settle .design w)) ev =
        land .design { reshow (settle .design w) with live := l } v whole →
      Same (after .design w [ev, .reply]) (after .design w [.reply, ev]) := by
    intro l whole le q a b
    change Same (reshow (settle .design (reshow (act .design w ev))))
      (reshow (act .design (reshow (settle .design w)) ev))
    rw [a, b, left, sw, reshow_reached]
    exact order_land I l whole v le q
  have f : (reshow (settle .design w)).through = w.through ∧
      (reshow (settle .design w)).ver = w.ver ∧ (reshow (settle .design w)).live = w.live := by
    have g : (settle .design w).through = w.through ∧ (settle .design w).ver = w.ver ∧
        (settle .design w).live = w.live := by
      have rel : ∀ z : World R, (release .design z).through = z.through ∧
          (release .design z).ver = z.ver ∧ (release .design z).live = z.live := fun z => by
        obtain ⟨c, s, q⟩ := release_frame z.es z
        rw [release, q]; exact ⟨rfl, rfl, rfl⟩
      unfold settle
      dsimp only
      split
      case h_2 => exact ⟨rfl, rfl, rfl⟩
      split
      · split
        · exact ⟨rfl, rfl, rfl⟩
        split
        · split <;> exact ⟨rfl, rfl, rfl⟩
        · simp only [reduceCtorEq, ↓reduceIte]
          exact rel _
      · split
        · exact ⟨rfl, rfl, rfl⟩
        · exact ⟨rfl, rfl, rfl⟩
        · unfold takeBack
          split
          · exact ⟨rfl, rfl, rfl⟩
          split <;> exact ⟨rfl, rfl, rfl⟩
    unfold reshow
    split <;> exact g
  rcases transition with rfl | rfl
  · by_cases h : w.through < v ∧ v ≤ w.ver
    · refine on_ w.live false (Nat.le_of_lt h.1) (fun _ => rfl) ?_ ?_
      · simp only [act, ite_eq_left h]
      · simp only [act, f.1, f.2.1, ite_eq_left h]
        generalize reshow (settle .design w) = X at f ⊢
        rw [← f.1, ← f.2.1, ← f.2.2]
    · refine off (fun x a b _ => ?_)
      simp only [act, a, b, ite_eq_right h]
  · by_cases h : w.live = false ∧ w.through ≤ v ∧ v ≤ w.ver
    · refine on_ true true h.2.1 (fun q => ?_) ?_ ?_
      · have nl : w.listed = false := by
          simp only [sends, Bool.true_or, Bool.and_true, Bool.true_and, Bool.or_eq_false_iff] at q
          exact q.2
        simp [nl]
      · simp only [act, ite_eq_left h]
      · simp only [act, f.1, f.2.1, f.2.2, ite_eq_left h]
    · refine off (fun x a b c => ?_)
      simp only [act, a, b, c, ite_eq_right h]

/-! ## Where the shown row moves

A write of the app, a schema change, an answer and a transition are the only events that move it. -/

theorem reshown (live : Bool) (row : Option R) (es : List (Event R)) :
    reshow (after .design (start live row) es) = after .design (start live row) es := by
  have : ∀ w : World R, reshow w = w → reshow (after .design w es) = after .design w es := by
    induction es with
    | nil => exact fun _ h => h
    | cons e es ih => exact fun w _ => ih _ (reshow_idem _)
  exact this _ (by simp [reshow, start, appliedOnly, stands])

/-- While a queued or refused write stands on the row, neither an answer nor a transition moves
it. -/
theorem held_shown (w : World R) (ev : Event R)
    (event : ev = .reply ∨ (∃ v, ev = .land v) ∨ ∃ v, ev = .subscribe v)
    (held : unheard (step .design w ev).es = true) : (step .design w ev).shown = w.shown := by
  have es : (step .design w ev).es = (act .design w ev).es := by
    change (reshow (act .design w ev)).es = _
    unfold reshow; split <;> rfl
  rw [es] at held
  have st : ∀ q : List (Entry R), unheard q = true → stands q = true ∧ appliedOnly q = false := by
    intro q h
    obtain ⟨a, m, p⟩ := List.any_eq_true.1 h
    simp only [Bool.and_eq_true] at p
    refine ⟨stands_mem m p.2, ?_⟩
    cases only : appliedOnly q
    · rfl
    rw [unsettled_free only m (unsettled_of_unanswered p.1)] at p; cases p.2
  have id : reshow (act .design w ev) = act .design w ev := by
    simp [reshow, (st _ held).2]
  change (reshow (act .design w ev)).shown = _
  rw [id]
  have rel : ∀ x : World R, unheard (release .design x).es = true →
      (release .design x).shown = x.shown := by
    intro x h
    have := (st _ h).1
    obtain ⟨_, _, q, p, _, _⟩ := releaseFrom_ind
      (fun es y => stands es = true → y.shown = x.shown)
      (fun e rest y v _ _ ih h => by
        have up : stands (e :: rest) = true := by
          unfold stands at h ⊢; rw [List.any_cons, h, Bool.or_true]
        split
        · simp only [letGo, h, ↓reduceIte]; exact ih up
        · exact ih up)
      x.es x (fun _ => rfl)
    rw [release, q] at this ⊢
    exact p this
  have land_ : ∀ (x : World R) (v : Nat) (whole : Bool), unheard (land .design x v whole).es = true
      →
      (land .design x v whole).shown = x.shown := by
    intro x v whole h
    have q : (land .design x v whole).es = x.es.dropWhile (ripe v) := by
      obtain ⟨c, s, f⟩ := release_frame (reached x v whole).es (reached x v whole)
      rw [land_eq, f, reached_es]
      rfl
    have old : stands x.es = true := by
      obtain ⟨a, m, t⟩ := List.any_eq_true.1 (st _ h).1
      rw [q] at m
      exact stands_mem ((List.dropWhile_sublist _).subset m) t
    refine (rel (reached x v whole) h).trans ?_
    cases s : sends x v whole
    · rw [reached_unsent s]
    · rw [reached_sent s]
      simp only [old, ↓reduceIte]
  rcases event with rfl | ⟨v, rfl⟩ | ⟨v, rfl⟩
  · simp only [act] at held ⊢
    unfold settle at held ⊢
    split at held
    case h_2 => rfl
    rename_i reply e later wi dw
    obtain ⟨front, _, tw, fs, _⟩ := split dw
    have behind : unheard (front ++ later) = true → stands later = true := fun h => by
      obtain ⟨a, m, p⟩ := List.any_eq_true.1 h
      simp only [Bool.and_eq_true] at p
      rcases List.mem_append.1 m with m | m
      · have := fs a m
        rw [unsettled_of_unanswered p.1] at this; cases this
      · exact stands_mem m p.2
    dsimp only at held ⊢
    cases reply with
    | applied u made =>
      simp only at held ⊢
      split at held
      · rename_i c; rw [ite_eq_left c]
      rename_i c
      rw [ite_eq_right c]
      split at held
      · rename_i um
        rw [ite_eq_left um]
        split at held
        · rename_i l; rw [ite_eq_left l]
        · rename_i l
          rw [ite_eq_right l]
          rw [tw] at held
          exact absurd (behind held) l
      · rename_i um
        rw [ite_eq_right um]
        simp only [reduceCtorEq, ↓reduceIte] at held ⊢
        exact rel _ held
    | refused =>
      simp only at held ⊢
      split at held
      · rfl
      · rfl
      · unfold takeBack at held ⊢
        split at held
        · rename_i n; rw [ite_eq_left n]
        rename_i n
        rw [ite_eq_right n]
        split at held
        · rename_i l; rw [ite_eq_left l]
        · rename_i l
          rw [tw] at held
          exact absurd (behind held) l
  · simp only [act] at held ⊢
    split at held
    · rename_i c
      rw [ite_eq_left c]
      exact land_ w v false held
    · rename_i c; rw [ite_eq_right c]
  · simp only [act] at held ⊢
    split at held
    · rename_i c
      rw [ite_eq_left c]
      exact land_ { w with live := true } v true held
    · rename_i c; rw [ite_eq_right c]

/-- A world that differs from a reshown one only in records that stand on no row shows the same. -/
theorem shown_requeued {w : World R} (W : reshow w = w) {x : World R} (shown : x.shown = w.shown)
    (copy : x.copy = w.copy) (only : appliedOnly x.es = appliedOnly w.es)
    (adv : advanced x = advanced w) : (reshow x).shown = w.shown := by
  have : (reshow x).shown = (reshow w).shown := by
    simp only [reshow, only, copy, adv]
    split <;> simp [shown]
  rw [this, W]

/-- The deployment, a refusal heard, another row's record and an unsubscribe move no shown row. -/
theorem still_shown (live : Bool) (row : Option R) (es : List (Event R)) (ev : Event R)
    (event : ev = .elsewhere ∨ (∃ x, ev = .run x) ∨ ev = .refuse ∨ (∃ x, ev = .other x) ∨
      ev = .tick ∨ ev = .unsubscribe) :
    let w := after .design (start live row) es
    (step .design w ev).shown = w.shown := by
  intro w
  have W : reshow w = w := reshown live row es
  change (reshow (act .design w ev)).shown = w.shown
  rcases event with rfl | ⟨x, rfl⟩ | rfl | ⟨x, rfl⟩ | rfl | rfl
  · refine shown_requeued W rfl rfl ?_ ?_
    · simp [act, appliedOnly, stands, Entry.touches]
    · simp only [advanced, act, List.foldl_append, List.foldl_cons, List.foldl_nil]
      rfl
  · have : (run w x).shown = w.shown ∧ (run w x).copy = w.copy ∧ (run w x).es = w.es := by
      simp only [run]
      repeat' split
      all_goals exact ⟨rfl, rfl, rfl⟩
    exact shown_requeued W this.1 this.2.1 (congrArg appliedOnly this.2.2)
      (by simp only [advanced, act, this.2.1, this.2.2])
  · simp only [act]
    split
    · exact shown_requeued W rfl rfl rfl rfl
    · rw [W]
  · simp only [act]
    split
    · exact shown_requeued W rfl rfl rfl rfl
    · rw [W]
  · exact shown_requeued W rfl rfl rfl rfl
  · exact shown_requeued W rfl rfl rfl rfl

/-- Nor does the answer to a record that stands on no row: a cut one, or one of other rows. -/
theorem other_answer_shown (live : Bool) (row : Option R) (es : List (Event R)) (e : Entry R) :
    let w := after .design (start live row) es
    head w.es = some e → e.touches = false → (step .design w .reply).shown = w.shown := by
  intro w hd nt
  have W : reshow w = w := reshown live row es
  have I : Inv w := inv_after (inv_start live row) es
  change (reshow (settle .design w)).shown = w.shown
  obtain hw | ⟨reply, hw⟩ : w.wire = none ∨ ∃ r, w.wire = some r := by cases w.wire <;> simp
  · have : settle .design w = w := by simp [settle, hw]
    rw [this, W]
  obtain ⟨later, dw⟩ : ∃ later, w.es.dropWhile Entry.settled = e :: later := by
    unfold head at hd
    obtain ⟨un, a, b, q, no⟩ := List.find?_eq_some_iff_append.1 hd
    refine ⟨b, ?_⟩
    rw [q, List.dropWhile_append_of_pos (fun x m => by simpa using no x m), List.dropWhile_cons]
    have : e.settled = false := by simpa using un
    simp [this]
  obtain ⟨front, es_, tw, fs, es'⟩ := split dw
  have idle : ∀ z : Copy R, advance z e = z := fun z => by
    unfold advance
    split
    · rename_i v f p q
      simp [Entry.touches, p, q] at nt
    · rfl
  have keep : ∀ (q : List (Entry R)), stands q = stands w.es →
      (appliedOnly q = appliedOnly w.es) → (∀ z : Copy R, q.foldl advance z = w.es.foldl advance z)
          →
      (reshow { w with wire := none, es := q }).shown = w.shown := fun q _ only adv =>
    shown_requeued W rfl rfl only (by simp only [advanced, adv])
  have drop : (reshow { w with wire := none, es := front ++ later }).shown = w.shown := by
    refine keep _ ?_ ?_ (fun z => ?_)
    · rw [es_]; simp [stands, nt]
    · rw [es_]; simp [appliedOnly, stands, nt]
    · rw [es_]; simp [List.foldl_append, idle]
  have mark : ∀ e' : Entry R, e'.touches = false → (∀ z : Copy R, advance z e' = z) →
      (reshow { w with wire := none, es := front ++ e' :: later }).shown = w.shown := by
    intro e' nt' idle'
    refine keep _ ?_ ?_ (fun z => ?_)
    · rw [es_]; simp [stands, nt, nt']
    · rw [es_]; simp [appliedOnly, stands, nt, nt']
    · rw [es_]; simp [List.foldl_append, idle, idle']
  have noEff : e.phase ≠ .cut → e.eff = none := fun nc => by
    have : (e.phase != .cut) = true := by simpa using nc
    simp only [Entry.touches, this, Bool.and_true] at nt
    simpa using nt
  unfold settle
  rw [hw, dw, tw]
  cases reply with
  | refused =>
    simp only
    split
    · rename_i p
      have ne := noEff (by simp [p])
      exact mark _ (by simp [Entry.touches, ne]) (fun z => by simp [advance])
    · exact drop
    · rename_i nq nc
      simp only [takeBack, noEff nc, Option.isNone_none, ↓reduceIte]
      exact drop
  | applied u made =>
    simp only
    split
    · exact drop
    rename_i nc
    have ne := noEff nc
    have ni : e.inserts = false := by simp [Entry.inserts, ne]
    simp only [ni, Bool.false_and, Bool.false_eq_true, ↓reduceIte, reduceCtorEq]
    let e' : Entry R := { e with phase := .applied u }
    have nt' : e'.touches = false := by simp [e', Entry.touches, ne]
    have idle' : ∀ z : Copy R, advance z e' = z := fun z => by simp [advance, e', ne]
    change (reshow (releaseFrom .design (front ++ e' :: later)
      { w with wire := none, es := front ++ e' :: later })).shown = w.shown
    cases front with
    | cons a f =>
      have un : ripe w.through a = false := by
        obtain ⟨z, p⟩ := settled_applied (fs a List.mem_cons_self)
        have := I.owed a (by rw [es_]; exact List.mem_append_left _ List.mem_cons_self) z p
        simp [ripe, p, Nat.not_le.2 this]
      rw [List.cons_append, release_unripe
        (x := { w with wire := none, es := a :: (f ++ e' :: later) }) un]
      exact mark e' nt' idle'
    | nil =>
      have later_ : Unripe w.through later :=
        unripe_unsettled (later_unsettled (es_ ▸ I.order) es') _
      by_cases r : ripe w.through e' = true
      · have g : ∀ x : World R, give x e' later = x := fun x => by simp [give, e', ne]
        rw [List.nil_append, release_ripe
          (x := { w with wire := none, es := e' :: later }) r, g,
          release_stop (x := { w with wire := none, es := e' :: later }) later_]
        exact drop
      · simp only [Bool.not_eq_true] at r
        rw [List.nil_append, release_unripe (x := { w with wire := none, es := e' :: later }) r]
        exact mark e' nt' idle'

end Embedded.Copies
