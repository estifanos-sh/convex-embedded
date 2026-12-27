import Embedded.Copies.Invariant

namespace Embedded.Copies

variable {R : Type}

/-! ## Taking a refused write back -/

/-- The world that never made the taken record: the same, its copy and shown row aside. -/
def World.never (w : World R) (copy : Option (Copy R)) (shown : Option R) : World R :=
  { w with es := w.es.filter (!·.taken), copy := copy, shown := shown }

/-- Two copies that differ in no more than a stamp older than every write on them. -/
def Like (c c' : Copy R) : Prop := c = c' ∨ ∃ a r, c = .row a r ∧ c' = .row none r

/-- How the two worlds' rows stand: `es`, `copy` and `shown` with the record, primed without. -/
structure Rows (es es' : List (Entry R)) (copy copy' : Option (Copy R)) (shown shown' : Option R) :
    Prop where
  like : ∀ c', copy' = some c' → ∃ c, copy = some c ∧ Like c c'
  bare : copy' = none → ∀ c, copy = some c → c.row? = shown' ∧ unheard es' = false
  quiet : copy = none → unheard es = false → shown = shown'

def Marked (es : List (Entry R)) : Prop :=
  ∀ x ∈ es, x.taken = true → x.eff.isSome = true ∧ x.inserts = false ∧ x.settled = false

structure Twin (w : World R) (copy' : Option (Copy R)) (shown' : Option R) : Prop where
  mark : Marked w.es
  rows : Rows w.es (w.never copy' shown').es w.copy copy' w.shown shown'
  wired : ∀ v m e, w.wire = some (.applied v m) → head w.es = some e → e.taken = false ∧
    (e.touches = true → ∀ c c', w.copy = some c → copy' = some c' → c ≠ c' → c.ver < v)

theorem Like.row {c c' : Copy R} (h : Like c c') : c.row? = c'.row? := by
  rcases h with rfl | ⟨a, r, rfl, rfl⟩ <;> rfl

theorem Like.refl (c : Copy R) : Like c c := .inl rfl

theorem stands_filter {es : List (Entry R)} {p : Entry R → Bool}
    (h : stands (es.filter p) = true) : stands es = true := by
  obtain ⟨x, m, t⟩ := List.any_eq_true.1 h
  exact stands_mem (List.mem_filter.1 m).1 t

theorem unheard_stands {es : List (Entry R)} (h : stands es = false) : unheard es = false := by
  unfold unheard
  rw [List.any_eq_false]
  intro x m
  simp [stands_false h x m]

/-- A record that stands without pending is applied, so the never-made world holds it too. -/
theorem stands_never {es : List (Entry R)} (M : Marked es) (st : stands es = true)
    (q : unheard es = false) : stands (es.filter (!·.taken)) = true := by
  obtain ⟨x, m, t⟩ := List.any_eq_true.1 st
  cases k : x.taken
  · exact stands_mem (List.mem_filter.2 ⟨m, by simp [k]⟩) t
  · have p := unanswered_of (M x m k).2.2 t
    unfold unheard at q
    exact absurd t (by simpa [p] using List.any_eq_false.1 q x m)

theorem filter_advance {es : List (Entry R)} (M : Marked es) (c : Copy R) :
    (es.filter (!·.taken)).foldl advance c = es.foldl advance c := by
  induction es generalizing c with
  | nil => rfl
  | cons x es ih =>
    have M' : Marked es := fun y m => M y (List.mem_cons_of_mem _ m)
    cases k : x.taken
    · simp only [List.filter_cons, k, Bool.not_false, ↓reduceIte, List.foldl_cons]
      exact ih M' _
    · have same : advance c x = c := by
        have u := (M x List.mem_cons_self k).2.2
        unfold advance
        split
        · rename_i v f p q
          simp [Entry.settled, p] at u
        · rfl
      simp only [List.filter_cons, k, Bool.not_true, Bool.false_eq_true, ↓reduceIte,
        List.foldl_cons, same]
      exact ih M' _

/-- Folding the applied writes over two copies that are alike gives rows alike. -/
theorem like_advance {es : List (Entry R)} {c c' : Copy R} (h : Like c c')
    (old : c ≠ c' → ∀ x ∈ es, x.touches = true → ∀ y, x.phase = .applied y → c.ver < y) :
    Like (es.foldl advance c) (es.foldl advance c') := by
  induction es generalizing c c' with
  | nil => exact h
  | cons x es ih =>
    rcases h with rfl | ⟨a, r, rfl, rfl⟩
    · exact .refl _
    by_cases e : (.row a r : Copy R) = .row none r
    · rw [e]; exact .refl _
    have old' := old e
    have rest : ∀ y ∈ es, y.touches = true → ∀ v, y.phase = .applied v →
        (.row a r : Copy R).ver < v := fun y m => old' y (List.mem_cons_of_mem _ m)
    simp only [List.foldl_cons]
    unfold advance
    split
    · rename_i v f p q
      have t : x.touches = true := by simp [Entry.touches, p, q]
      have lt := old' x List.mem_cons_self t v p
      have n : ¬v ≤ (.row a r : Copy R).ver := Nat.not_le.2 lt
      have n' : ¬v ≤ (.row none r : Copy R).ver := by
        change ¬v ≤ 0
        omega
      rw [ite_eq_right n, ite_eq_right n']
      exact .refl _
    · exact ih (.inr ⟨a, r, rfl, rfl⟩) (fun _ => rest)

/-! ### Release, in both worlds -/

/-- The stamps that differ are older than every applied write still standing. -/
def Older (es : List (Entry R)) (copy copy' : Option (Copy R)) : Prop :=
  ∀ c c', copy = some c → copy' = some c' → c ≠ c' →
    ∀ x ∈ es, x.touches = true → ∀ y, x.phase = .applied y → c.ver < y

theorem twin_letGo {w : World R} {e : Entry R} {rest : List (Entry R)} {v : Nat} {f : Eff R}
    {copy' : Option (Copy R)} {shown' : Option R}
    (p : e.phase = .applied v) (fe : e.eff = some f)
    (C' : Core { w with es := e :: rest.filter (!·.taken), copy := copy', shown := shown' })
    (T : Rows (e :: rest) (e :: rest.filter (!·.taken)) w.copy copy' w.shown shown')
    (O : Older (e :: rest) w.copy copy') :
    ∃ d' s', letGo .design (w.never copy' shown') f v (rest.filter (!·.taken)) =
        { letGo .design w f v rest with
          es := (w.never copy' shown').es, copy := d', shown := s' } ∧
      Rows rest (rest.filter (!·.taken)) (letGo .design w f v rest).copy d'
        (letGo .design w f v rest).shown s' ∧
      (∀ c c', (letGo .design w f v rest).copy = some c → d' = some c' → c ≠ c' →
        w.copy = some c ∧ copy' = some c') := by
  have te : e.touches = true := by simp [Entry.touches, fe, p]
  have np : e.unanswered = false := by simp [Entry.unanswered, p]
  have wr : unheard (e :: rest) = unheard rest := by simp [unheard, np]
  have wr' : unheard (e :: rest.filter (!·.taken)) = unheard (rest.filter (!·.taken)) := by
    simp [unheard, np]
  have no : stands rest = false → stands (rest.filter (!·.taken)) = false := fun h => by
    cases q : stands (rest.filter (!·.taken))
    · rfl
    · rw [stands_filter q] at h; cases h
  let φ : Copy R → Copy R := fun c => if v ≤ c.ver then c
    else if (w.live && w.listed && Rule.design != .alwaysApply) || Rule.design == .noThird then
      restamp w.through c
    else onCopy v f c
  have A : letGo .design w f v rest =
      if stands rest then { w with copy := w.copy.map φ }
      else { w with copy := none,
                    shown := match w.copy.map φ with | some c => c.row? | none => w.shown } := rfl
  have B : letGo .design (w.never copy' shown') f v (rest.filter (!·.taken)) =
      if stands (rest.filter (!·.taken)) then w.never (copy'.map φ) shown'
      else w.never none (match copy'.map φ with | some c => c.row? | none => shown') := by
    simp only [letGo, World.never]
    split <;> rfl
  rw [A, B]
  cases hc' : copy' with
  | some c' =>
    obtain ⟨c, hc, lk⟩ := T.like c' hc'
    have pair : Like (φ c) (φ c') ∧ (φ c ≠ φ c' → φ c = c ∧ φ c' = c') := by
      by_cases q : c = c'
      · subst q; exact ⟨.refl _, fun h => absurd rfl h⟩
      rcases lk with rfl | ⟨a, r, rfl, rfl⟩
      · exact absurd rfl q
      have lt := O _ _ hc hc' q e List.mem_cons_self te v p
      have n : ¬v ≤ (.row a r : Copy R).ver := Nat.not_le.2 lt
      have n' : ¬v ≤ (.row none r : Copy R).ver := by
        change ¬v ≤ 0
        omega
      have eq : φ (.row a r) = φ (.row none r) := by
        simp only [φ, ite_eq_right n, ite_eq_right n']
        split <;> rfl
      exact ⟨eq ▸ .refl _, fun h => absurd eq h⟩
    have row := pair.1.row
    by_cases st : stands rest = true
    · by_cases st' : stands (rest.filter (!·.taken)) = true
      · refine ⟨some (φ c'), shown', ?_, ?_, ?_⟩
        · simp [st, st', World.never]
        · simp only [st, ↓reduceIte, hc, Option.map_some]
          exact ⟨fun d h => by cases h; exact ⟨_, rfl, pair.1⟩, fun h => (by cases h),
            fun h => (by cases h)⟩
        · simp only [st, ↓reduceIte, hc, Option.map_some]
          intro d d' h h' ne
          cases h; cases h'
          obtain ⟨x, y⟩ := pair.2 ne
          exact ⟨congrArg some x.symm, congrArg some y.symm⟩
      · have st' : stands (rest.filter (!·.taken)) = false := by simpa using st'
        refine ⟨none, (φ c').row?, ?_, ?_, fun _ _ _ h => by cases h⟩
        · simp [st, st', World.never]
        · simp only [st, ↓reduceIte, hc, Option.map_some]
          exact ⟨fun _ h => (by cases h),
            fun _ d h => by cases h; exact ⟨row, unheard_stands st'⟩, fun h => (by cases h)⟩
    · have st : stands rest = false := by simpa using st
      refine ⟨none, (φ c').row?, ?_, ?_, fun _ _ _ h => by cases h⟩
      · simp [st, no st, World.never]
      · simp only [st, Bool.false_eq_true, ↓reduceIte, hc, Option.map_some]
        exact ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ _ => row⟩
  | none =>
    have B' : (if stands (rest.filter (!·.taken)) = true
          then w.never (Option.map φ none) shown'
          else w.never none (match Option.map φ none with | some c => c.row? | none => shown')) =
        w.never none shown' := by
      split <;> rfl
    rw [B']
    cases hc : w.copy with
    | some c =>
      have ins : f = .ins := by
        rcases C'.bare hc' e List.mem_cons_self te with a | ⟨a, _⟩
        · have := inserts_eff a; rw [fe] at this; exact Option.some.inj this
        · rw [np] at a; cases a
      have row : (φ c).row? = c.row? := by
        simp only [φ, ins]
        split
        · rfl
        split
        · exact row_restamp _ _
        · cases c <;> rfl
      obtain ⟨br, bw⟩ := T.bare hc' c hc
      rw [wr'] at bw
      by_cases st : stands rest = true
      · refine ⟨none, shown', ?_, ?_, fun _ _ _ h => by cases h⟩
        · simp [st, World.never]
        · simp only [st, ↓reduceIte, Option.map_some]
          exact ⟨fun _ h => (by cases h), fun _ d h => by cases h; exact ⟨row.trans br, bw⟩,
            fun h => (by cases h)⟩
      · have st : stands rest = false := by simpa using st
        refine ⟨none, shown', ?_, ?_, fun _ _ _ h => by cases h⟩
        · simp [st, World.never]
        · simp only [st, Bool.false_eq_true, ↓reduceIte, Option.map_some]
          exact ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ _ => row.trans br⟩
    | none =>
      have q : unheard rest = false → w.shown = shown' := fun h => T.quiet hc (wr.trans h)
      refine ⟨none, shown', ?_, ?_, fun _ _ _ h => by cases h⟩
      · split <;> simp [World.never]
      · split
        · simp only [Option.map_none]
          exact ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ => q⟩
        · simp only [Option.map_none]
          exact ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ => q⟩

theorem twin_releaseFrom (es : List (Entry R)) (w : World R) (copy' : Option (Copy R))
    (shown' : Option R) (C : Core { w with es := es })
    (C' : Core { w with es := es.filter (!·.taken), copy := copy', shown := shown' })
    (M : Marked es)
    (T : Rows es (es.filter (!·.taken)) w.copy copy' w.shown shown')
    (O : Older es w.copy copy') :
    ∃ d' s', releaseFrom .design (es.filter (!·.taken)) (w.never copy' shown') =
        (releaseFrom .design es w).never d' s' ∧
      Marked (releaseFrom .design es w).es ∧
      Rows (releaseFrom .design es w).es ((releaseFrom .design es w).es.filter (!·.taken))
        (releaseFrom .design es w).copy d' (releaseFrom .design es w).shown s' ∧
      head (releaseFrom .design es w).es = head es ∧
      (releaseFrom .design es w).wire = w.wire ∧
      (∀ c c', (releaseFrom .design es w).copy = some c → d' = some c' → c ≠ c' →
        w.copy = some c ∧ copy' = some c') := by
  induction es generalizing w copy' shown' with
  | nil =>
    exact ⟨copy', shown', rfl, fun _ m => (by cases m), T, rfl, rfl, fun _ _ a b _ => ⟨a, b⟩⟩
  | cons e rest ih =>
    have M' : Marked rest := fun x m => M x (List.mem_cons_of_mem _ m)
    have stop : releaseFrom .design (e :: rest) w = { w with es := e :: rest } →
        releaseFrom .design ((e :: rest).filter (!·.taken)) (w.never copy' shown') =
          { w.never copy' shown' with es := (e :: rest).filter (!·.taken) } →
        ∃ d' s', releaseFrom .design ((e :: rest).filter (!·.taken)) (w.never copy' shown') =
            (releaseFrom .design (e :: rest) w).never d' s' ∧
          Marked (releaseFrom .design (e :: rest) w).es ∧
          Rows (releaseFrom .design (e :: rest) w).es
            ((releaseFrom .design (e :: rest) w).es.filter (!·.taken))
            (releaseFrom .design (e :: rest) w).copy d' (releaseFrom .design (e :: rest) w).shown
            s' ∧
          head (releaseFrom .design (e :: rest) w).es = head (e :: rest) ∧
          (releaseFrom .design (e :: rest) w).wire = w.wire ∧
          (∀ c c', (releaseFrom .design (e :: rest) w).copy = some c → d' = some c' → c ≠ c' →
            w.copy = some c ∧ copy' = some c') := by
      intro a b
      rw [a, b]
      exact ⟨copy', shown', rfl, M, T, rfl, rfl, fun _ _ x y _ => ⟨x, y⟩⟩
    have halt : ∀ (x : World R) (a : Entry R) (l : List (Entry R)), ¬Ripe x a →
        releaseFrom .design (a :: l) x = { x with es := a :: l } := by
      intro x a l n
      unfold releaseFrom
      split
      · rename_i v p
        split
        · rename_i le; exact absurd ⟨v, p, le⟩ n
        · rfl
      · rfl
    have stays' : ¬Ripe w e → releaseFrom .design ((e :: rest).filter (!·.taken))
        (w.never copy' shown') =
          { w.never copy' shown' with es := (e :: rest).filter (!·.taken) } := by
      intro n
      cases q : (e :: rest).filter (!·.taken) with
      | nil => rfl
      | cons a l =>
        refine halt _ a l (fun ⟨v, p, le⟩ => ?_)
        have am : a ∈ (e :: rest).filter (!·.taken) := q ▸ List.mem_cons_self
        rcases List.mem_cons.1 (List.mem_filter.1 am).1 with rfl | am
        · exact n ⟨v, p, le⟩
        have o : (e :: rest).Pairwise Before := C.order
        obtain ⟨x, hx, lt⟩ := (List.pairwise_cons.1 o).1 a am v p
        exact n ⟨x, hx, Nat.le_trans (Nat.le_of_lt lt) le⟩
    by_cases r : Ripe w e
    case neg => exact stop (halt w e rest r) (stays' r)
    obtain ⟨v, p, le⟩ := r
    have keep : e.taken = false := by
      cases k : e.taken
      · rfl
      · have := (M e List.mem_cons_self k).2.2
        simp [Entry.settled, p] at this
    have fl : (e :: rest).filter (!·.taken) = e :: rest.filter (!·.taken) := by
      simp [keep]
    have np : e.unanswered = false := by simp [Entry.unanswered, p]
    have O' : Older rest w.copy copy' := fun c c' a b n x m =>
      O c c' a b n x (List.mem_cons_of_mem _ m)
    have unfoldA : releaseFrom .design (e :: rest) w =
        releaseFrom .design rest
          (match e.eff with | some f => letGo .design w f v rest | none => w) := by
      simp only [releaseFrom, p]
      exact ite_eq_left le
    have unfoldB : releaseFrom .design ((e :: rest).filter (!·.taken)) (w.never copy' shown') =
        releaseFrom .design (rest.filter (!·.taken))
          (match e.eff with
            | some f => letGo .design (w.never copy' shown') f v (rest.filter (!·.taken))
            | none => w.never copy' shown') := by
      rw [fl]
      simp only [releaseFrom, p]
      exact ite_eq_left (show v ≤ (w.never copy' shown').through from le)
    have hd : head (e :: rest) = head rest := by
      simp [head, Entry.settled, p]
    rw [unfoldA, unfoldB, hd]
    have Cn := core_letGo p le C
    rw [fl] at C'
    have Cn' := core_letGo (w := w.never copy' shown') p le C'
    cases fe : e.eff with
    | none =>
      have nt : e.touches = false := by simp [Entry.touches, fe]
      simp only [fe] at Cn Cn' ⊢
      refine ih w copy' shown' Cn Cn' M' ?_ O'
      refine ⟨T.like, fun h c q => ?_, fun h q => T.quiet h (by simpa [unheard, np] using q)⟩
      obtain ⟨a, b⟩ := T.bare h c q
      rw [fl] at b
      exact ⟨a, by simpa [unheard, np] using b⟩
    | some f =>
      simp only [fe] at Cn Cn' ⊢
      obtain ⟨d', s', eq, T', diff⟩ := twin_letGo p fe C' (fl ▸ T) O
      have same : ∀ (x : World R), x = letGo .design w f v rest →
          x.through = w.through ∧ x.wire = w.wire := by
        intro x h
        subst h
        simp only [letGo]
        split <;> exact ⟨rfl, rfl⟩
      have shape : letGo .design (w.never copy' shown') f v (rest.filter (!·.taken)) =
          (letGo .design w f v rest).never d' s' := by
        rw [eq]
        have : ∀ x : World R, x = letGo .design w f v rest → x.es = w.es := by
          intro x h; subst h; simp only [letGo]; split <;> rfl
        simp only [World.never, this _ rfl]
      rw [shape] at Cn' ⊢
      have O'' : Older rest (letGo .design w f v rest).copy d' := fun c c' a b n x m t y q => by
        obtain ⟨a, b⟩ := diff c c' a b n
        exact O' c c' a b n x m t y q
      obtain ⟨d, s, q, m, rows, h, wi, diff'⟩ := ih _ d' s' Cn Cn' M' T' O''
      refine ⟨d, s, q, m, rows, h, wi.trans (same _ rfl).2, fun c c' a b n => ?_⟩
      obtain ⟨a', b'⟩ := diff' c c' a b n
      exact diff c c' a' b' n

/-! ### Each event, in both worlds -/

/-- What a trace beside the taken record may hold: the deployment does not reach it, no insert of
the row follows it, and a commit finds the row in both worlds or in neither. -/
def Allowed (w : World R) (shown' : Option R) : Event R → Prop
  | .insert _ => False
  | .write _ | .delete => w.shown.isSome = shown'.isSome
  | .run _ | .refuse | .reply => ∀ e, head w.es = some e → e.taken = false
  | _ => True

/-- The next step of both worlds keeps them twins. -/
def Steps (w w' : World R) : Prop := ∃ c s, w' = w.never c s ∧ Twin w c s

theorem marked_snoc {es : List (Entry R)} {x : Entry R} (M : Marked es) (h : x.taken = false) :
    Marked (es ++ [x]) := by
  intro y m t
  rcases List.mem_append.1 m with m | m
  · exact M y m t
  · obtain rfl := List.mem_singleton.1 m; rw [h] at t; cases t

theorem filter_snoc (es : List (Entry R)) (x : Entry R) (h : x.taken = false) :
    (es ++ [x]).filter (!·.taken) = es.filter (!·.taken) ++ [x] := by
  simp [List.filter_append, h]

theorem head_snoc (es : List (Entry R)) (x e : Entry R) (h : head (es ++ [x]) = some e)
    (some_ : ∃ a, head es = some a) : head es = some e := by
  obtain ⟨a, q⟩ := some_
  rw [head_append q] at h
  exact q.trans h

/-- A write without a copy and with a write waiting in either world has one waiting in both. -/
theorem unheard_both {w : World R} {es' : List (Entry R)} (I : Inv w) (M : Marked w.es)
    (h : es' = w.es.filter (!·.taken)) (nc : w.copy = none) (q : unheard w.es = true) :
    unheard es' = true := by
  obtain ⟨i, im, a, b⟩ := unheard_insert I nc q
  refine List.any_eq_true.2 ⟨i, h ▸ List.mem_filter.2 ⟨im, ?_⟩, by simp [b, touches_of a b]⟩
  cases k : i.taken
  · rfl
  · rw [(M i im k).2.1] at a; cases a

/-- A commit of the same edit or delete in both worlds. The image of a record that inserts nothing
is read by no rule, and each world records the row it showed. -/
theorem twin_commit {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (T : Twin w c s) (f : Eff R) (next next' : Option R) (r r' : R)
    (sh : w.shown = some r) (sh' : s = some r') :
    ∃ c' : Option (Copy R),
      (commit w f next).copy =
          w.copy.or (if unheard w.es = true then none else some (.row none r)) ∧
      c' = c.or (if unheard (w.es.filter (!·.taken)) = true then none else some (.row none r')) ∧
      Rows (commit w f next).es ((commit w f next).es.filter (!·.taken))
        (commit w f next).copy c' next next' := by
  refine ⟨_, ?_, rfl, ?_⟩
  · simp only [commit, sh, unheard]; cases w.copy <;> rfl
  have copy : (commit w f next).copy =
      w.copy.or (if unheard w.es = true then none else some (.row none r)) := by
    simp only [commit, sh, unheard]; cases w.copy <;> rfl
  have es : (commit w f next).es = w.es ++ [written f next] := rfl
  have new : unheard (commit w f next).es = true := by
    simp [es, unheard, Entry.unanswered, Entry.touches, written]
  have fl : (commit w f next).es.filter (!·.taken) =
      w.es.filter (!·.taken) ++ [written f next] := filter_snoc _ _ rfl
  have new' : unheard ((commit w f next).es.filter (!·.taken)) = true := by
    simp [fl, unheard, Entry.unanswered, Entry.touches, written]
  -- Without a copy on either side the rows the two worlds write from agree.
  have agree : w.copy = none → c = none → unheard (w.es.filter (!·.taken)) = false →
      unheard w.es = false ∧ r = r' := by
    intro nc _ q'
    have q : unheard w.es = false := by
      cases q : unheard w.es
      · rfl
      · rw [unheard_both I T.mark rfl nc q] at q'; cases q'
    have := T.rows.quiet nc q
    rw [sh, sh'] at this
    exact ⟨q, Option.some.inj this⟩
  rw [copy]
  refine ⟨fun d h => ?_, fun h d q => ?_, fun _ q => (by rw [new] at q; cases q)⟩
  · cases hc : c with
    | some x =>
      rw [hc, Option.some_or] at h; cases h
      obtain ⟨y, hy, lk⟩ := T.rows.like _ hc
      exact ⟨y, by rw [hy]; rfl, lk⟩
    | none =>
      rw [hc, Option.none_or] at h
      split at h
      · cases h
      rename_i q'
      cases h
      have q' : unheard (w.es.filter (!·.taken)) = false := by simpa using q'
      cases hw : w.copy with
      | some y =>
        have := (T.rows.bare hc y hw).1
        rw [sh'] at this
        cases y with
        | row a x =>
          obtain rfl : x = r' := by simpa [Copy.row?] using this
          exact ⟨_, rfl, .inr ⟨a, x, rfl, rfl⟩⟩
        | gone => cases this
        | unmade => cases this
      | none =>
        obtain ⟨a, rfl⟩ := agree hw hc q'
        exact ⟨_, by simp [a], .refl _⟩
  · cases hc : c with
    | some x => rw [hc, Option.some_or] at h; cases h
    | none =>
      rw [hc, Option.none_or] at h
      split at h
      case isFalse => cases h
      rename_i q'
      cases hw : w.copy with
      | some y =>
        have := (T.rows.bare hc y hw).2
        change unheard (w.es.filter (!·.taken)) = false at this
        rw [this] at q'; cases q'
      | none =>
        have : unheard w.es = true := by
          unfold unheard at q' ⊢
          obtain ⟨x, m, p⟩ := List.any_eq_true.1 q'
          exact List.any_eq_true.2 ⟨x, (List.mem_filter.1 m).1, p⟩
        rw [hw] at q
        simp [this] at q

theorem older_owed {w : World R} (I : Inv w) (copy' : Option (Copy R)) :
    Older w.es w.copy copy' := fun c _ a _ _ x m _ y p =>
  Nat.lt_of_le_of_lt (I.stamp c a) (I.owed x m y p)

/-- What a page's answer leaves is the same in both worlds where the record stands beside
another. -/
theorem landed_same {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (I' : Inv (w.never c s)) (T : Twin w c s) (v : Nat)
    (sent : (rowIn w.hist v).isSome = true ∨ w.listed = true)
    (st' : stands (w.es.filter (!·.taken)) = true) :
    landed (w.never c s) v (rowIn w.hist v) = landed w v (rowIn w.hist v) := by
  cases row : rowIn w.hist v with
  | some r => rfl
  | none =>
    have ls : w.listed = true := by simpa [row] using sent
    have k : c.isSome = true := I'.kept (I'.listing ls) st'
    obtain ⟨c', rfl⟩ := Option.isSome_iff_exists.1 k
    obtain ⟨y, hy, lk⟩ := T.rows.like c' rfl
    have adv : (w.es.filter (!·.taken)).foldl advance c' = w.es.foldl advance c' :=
      filter_advance T.mark c'
    have rows : (w.es.foldl advance c').row? = (w.es.foldl advance y).row? :=
      (like_advance lk (fun ne x m t z p =>
      older_owed I (some c') y c' hy rfl ne x m t z p)).row.symm
    rcases lk with rfl | ⟨a, r, rfl, rfl⟩
    · have same : advanced (w.never (some y) s) = advanced w := by
        simp only [advanced, World.never, hy, Option.bind_some, adv]
      cases y with
      | row a r => simp only [landed, World.never, hy] at same ⊢; rw [same]
      | gone => simp [landed, World.never, hy]
      | unmade => simp [landed, World.never, hy]
    · have same : advanced (w.never (some (.row .none r)) s) = advanced w := by
        simp only [advanced, World.never, hy, Option.bind_some, adv, rows]
      simp only [landed, World.never, hy] at same ⊢
      rw [same]

theorem twin_land {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (I' : Inv (w.never c s)) (T : Twin w c s) (v : Nat) (whole : Bool) (le : v ≤ w.ver)
    (on : w.through ≤ v) :
    Steps (land .design w v whole) (land .design (w.never c s) v whole) := by
  let sent := w.live && (whole || changed w.hist w.through v) &&
    ((rowIn w.hist v).isSome || w.listed)
  have some_ : sent = true → (rowIn w.hist v).isSome = true ∨ w.listed = true := fun h => by
    simp only [sent, Bool.and_eq_true, Bool.or_eq_true] at h; exact h.2
  have C := core_page I v le on sent some_
  have C' := core_page I' v le on sent some_
  have key : ∀ (x : World R), x = { (if sent then page .design w v else w) with through := v } →
      ∀ c1 s1, { (if sent then page .design (w.never c s) v else w.never c s) with through := v } =
          x.never c1 s1 →
        Rows x.es (x.es.filter (!·.taken)) x.copy c1 x.shown s1 → Older x.es x.copy c1 →
        (∀ a b, x.copy = some a → c1 = some b → a ≠ b → w.copy = some a ∧ c = some b) →
        Steps (release .design x) (release .design (x.never c1 s1)) := by
    intro x hx c1 s1 eq rows old same
    have es : x.es = w.es := by rw [hx]; cases sent <;> rfl
    have wire : x.wire = w.wire := by rw [hx]; cases sent <;> rfl
    have Cx : Core { x with es := x.es } := hx ▸ C
    have Cx' : Core { x with es := x.es.filter (!·.taken), copy := c1, shown := s1 } := by
      have := eq ▸ C'
      exact this
    obtain ⟨d, t, q, m, rows', hd, wi, diff⟩ :=
      twin_releaseFrom x.es x c1 s1 Cx Cx' (es ▸ T.mark) rows old
    refine ⟨d, t, q, ⟨m, rows', fun z made e a b => ?_⟩⟩
    have old := T.wired z made e (wire ▸ wi ▸ a) (es ▸ hd ▸ b)
    refine ⟨old.1, fun te p p' hp hp' ne => ?_⟩
    obtain ⟨u, u'⟩ := diff p p' hp hp' ne
    obtain ⟨u, u'⟩ := same p p' u u' ne
    exact old.2 te p p' u u' ne
  unfold land
  change Steps (release .design { (if sent then page .design w v else w) with through := v })
    (release .design { (if sent then page .design (w.never c s) v else w.never c s) with through :=
        v })
  have nocopy : stands w.es = false → w.copy = none := fun st => by
    cases h : w.copy with
    | none => rfl
    | some x => rw [I.held x h] at st; cases st
  have nocopy' : stands (w.es.filter (!·.taken)) = false → c = none := fun st => by
    cases h : c with
    | none => rfl
    | some x =>
      have : stands (w.es.filter (!·.taken)) = true := I'.held x h
      rw [this] at st; cases st
  cases hs : sent with
  | false =>
    rw [hs] at key
    exact key _ rfl c s rfl T.rows (older_owed I c) (fun a b x y _ => ⟨x, y⟩)
  | true =>
    rw [hs] at key
    simp only [↓reduceIte] at key ⊢
    have sends := some_ hs
    have eq : ({ page .design (w.never c s) v with through := v } : World R) =
        ({ page .design w v with through := v } : World R).never
          (if stands (w.es.filter (!·.taken)) then landed (w.never c s) v (rowIn w.hist v) else c)
          (if stands (w.es.filter (!·.taken)) then s else rowIn w.hist v) := rfl
    have hcopy : ({ page .design w v with through := v } : World R).copy =
        if stands w.es then landed w v (rowIn w.hist v) else w.copy := rfl
    have hshown : ({ page .design w v with through := v } : World R).shown =
        if stands w.es then w.shown else rowIn w.hist v := rfl
    by_cases st' : stands (w.es.filter (!·.taken)) = true
    · have st : stands w.es = true := stands_filter st'
      rw [ite_eq_left st', ite_eq_left st', landed_same I I' T v sends st'] at eq
      rw [ite_eq_left st] at hcopy hshown
      refine (congrArg (fun y => Steps (release .design { page .design w v with through := v })
        (release .design y)) eq).mpr ?_
      refine key _ rfl (landed w v (rowIn w.hist v)) s eq ?_ ?_ ?_
      · change Rows w.es (w.es.filter (!·.taken)) ({ page .design w v with through := v } : World
          R).copy
          _ ({ page .design w v with through := v } : World R).shown s
        rw [hcopy, hshown]
        refine ⟨fun d h => ⟨d, h, .refl _⟩, fun h d q => (by rw [h] at q; cases q),
          fun h q => ?_⟩
        have nc : w.copy = none := by
          unfold landed at h
          split at h
          · cases h
          split at h
          · cases h
          · exact h
        exact T.rows.quiet nc q
      · intro a b x y ne
        rw [hcopy] at x
        exact absurd (Option.some.inj (x.symm.trans y)) ne
      · intro a b x y ne
        rw [hcopy] at x
        exact absurd (Option.some.inj (x.symm.trans y)) ne
    · have st' : stands (w.es.filter (!·.taken)) = false := by simpa using st'
      obtain rfl := nocopy' st'
      rw [ite_eq_right (by simp [st']), ite_eq_right (by simp [st'])] at eq
      refine (congrArg (fun y => Steps (release .design { page .design w v with through := v })
        (release .design y)) eq).mpr ?_
      refine key _ rfl none (rowIn w.hist v) eq ?_ (fun _ _ _ h => by cases h)
        (fun _ _ _ h => by cases h)
      change Rows w.es (w.es.filter (!·.taken)) ({ page .design w v with through := v } : World
          R).copy
        none ({ page .design w v with through := v } : World R).shown (rowIn w.hist v)
      rw [hcopy, hshown]
      refine ⟨fun _ h => (by cases h), fun _ d h => ⟨?_, unheard_stands st'⟩, fun h q => ?_⟩
      · split at h
        · unfold landed at h
          split at h
          · rename_i r row; cases h; exact row.symm
          rename_i row
          rw [row]
          split at h
          · cases h; rfl
          · rename_i no
            rw [h] at no
            cases d with
            | row a r => exact absurd rfl (no a r)
            | gone => rfl
            | unmade => rfl
        · rename_i st
          rw [nocopy (by simpa using st)] at h; cases h
      · split
        · rename_i st
          have := stands_never T.mark st q
          rw [st'] at this; cases this
        · rfl

theorem cut_settled (e : Entry R) : (cutEntry e).settled = e.settled := by
  unfold cutEntry
  split
  · rename_i p
    cases q : e.phase <;> simp [Entry.unanswered, q] at p <;> simp [Entry.settled, q]
  · rfl

theorem cut_eff (e : Entry R) : (cutEntry e).eff = e.eff ∧ (cutEntry e).taken = e.taken ∧
    (cutEntry e).inserts = e.inserts := by
  unfold cutEntry; split <;> exact ⟨rfl, rfl, rfl⟩

theorem cut_touches {e : Entry R} (t : (cutEntry e).touches = true) :
    cutEntry e = e ∧ e.touches = true ∧ e.unanswered = false := by
  unfold cutEntry at t ⊢
  split
  · rename_i p
    rw [ite_eq_left p] at t
    simp [Entry.touches] at t
  · rename_i p
    rw [ite_eq_right p] at t
    exact ⟨rfl, t, by simpa using p⟩

theorem cut_applied {e : Entry R} {v : Nat} (p : (cutEntry e).phase = .applied v) :
    e.phase = .applied v := by
  unfold cutEntry at p
  split at p
  · cases p
  · exact p

theorem head_cut (es : List (Entry R)) : head (es.map cutEntry) = (head es).map cutEntry := by
  unfold head
  rw [List.find?_map]
  have : ((fun e : Entry R => !e.settled) ∘ cutEntry) = fun e => !e.settled := by
    funext e; simp [cut_settled]
  rw [this]

theorem filter_cut (es : List (Entry R)) :
    (es.map cutEntry).filter (!·.taken) = (es.filter (!·.taken)).map cutEntry := by
  rw [List.filter_map]
  have : ((fun e : Entry R => !e.taken) ∘ cutEntry) = fun e => !e.taken := by
    funext e; simp [(cut_eff e).2.1]
  rw [this]

theorem unheard_cut (es : List (Entry R)) : unheard (es.map cutEntry) = false := by
  unfold unheard
  rw [List.any_eq_false]
  intro x m h
  obtain ⟨e, _, rfl⟩ := List.mem_map.1 m
  simp only [Bool.and_eq_true] at h
  obtain ⟨q, _, p⟩ := cut_touches h.2
  rw [q, p] at h; cases h.1

theorem twin_cut {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (T : Twin w c s) : Steps (cut w) (cut (w.never c s)) := by
  have M : Marked (w.es.map cutEntry) := fun x m k => by
    obtain ⟨e, em, rfl⟩ := List.mem_map.1 m
    rw [(cut_eff e).2.1] at k
    rw [(cut_eff e).1, (cut_eff e).2.2, cut_settled]
    exact T.mark e em k
  have st : stands ((w.es.filter (!·.taken)).map cutEntry) = stands (w.es.map cutEntry) := by
    rw [← filter_cut]
    cases q : stands (w.es.map cutEntry)
    · cases r : stands ((w.es.map cutEntry).filter (!·.taken))
      · rfl
      · rw [stands_filter r] at q; cases q
    · refine stands_never M q (unheard_cut _)
  have wired : ∀ (copy copy' : Option (Copy R)) (shown : Option R),
      (∀ x, copy = some x → w.copy = some x) → (∀ x, copy' = some x → c = some x) →
      ∀ v m e, w.wire = some (.applied v m) → head (w.es.map cutEntry) = some e →
        e.taken = false ∧
          (e.touches = true → ∀ a b, copy = some a → copy' = some b → a ≠ b → a.ver < v) := by
    intro copy copy' _ h h' v m e wi hd
    rw [head_cut] at hd
    obtain ⟨e0, q, rfl⟩ := Option.map_eq_some_iff.1 hd
    have old := T.wired v m e0 wi q
    exact ⟨(cut_eff e0).2.1.trans old.1,
      fun te a b ha hb ne => old.2 (cut_touches te).2.1 a b (h a ha) (h' b hb) ne⟩
  have noins : unheard (w.es.filter (!·.taken)) = false →
      (w.es.filter (!·.taken)).any (fun e => e.inserts && e.unanswered) = false := by
    intro q
    rw [List.any_eq_false]
    intro e m h
    simp only [Bool.and_eq_true] at h
    unfold unheard at q
    exact List.any_eq_false.1 q e m (by simp [h.2, touches_of h.1 h.2])
  have anyins : (w.es.filter (!·.taken)).any (fun e => e.inserts && e.unanswered) =
      w.es.any (fun e => e.inserts && e.unanswered) := by
    rw [Bool.eq_iff_iff, List.any_eq_true, List.any_eq_true]
    constructor
    · rintro ⟨e, m, h⟩
      exact ⟨e, (List.mem_filter.1 m).1, h⟩
    · rintro ⟨e, m, h⟩
      refine ⟨e, List.mem_filter.2 ⟨m, ?_⟩, h⟩
      cases k : e.taken
      · rfl
      · simp only [Bool.and_eq_true] at h
        rw [(T.mark e m k).2.1] at h; cases h.1
  cases hy : w.copy with
  | some y =>
    have adv : ∀ x : World R, x.es = w.es.map cutEntry → x.copy = some y →
        advanced x = ((w.es.map cutEntry).foldl advance y).row? := by
      intro x a b; simp [advanced, a, b]
    have A : cut w = { w with
        es := w.es.map cutEntry, shown := ((w.es.map cutEntry).foldl advance y).row?,
        copy := if stands (w.es.map cutEntry) then some y else none } := by
      unfold cut; rw [hy]
      simp [advanced]
    cases hc : c with
    | some c' =>
      obtain ⟨y', hy', lk⟩ := T.rows.like c' hc
      rw [hy] at hy'
      obtain rfl := Option.some.inj hy'
      have lk' : Like ((w.es.map cutEntry).foldl advance y)
          ((w.es.map cutEntry).foldl advance c') :=
        like_advance lk (fun ne x m t v p => by
          obtain ⟨e, em, rfl⟩ := List.mem_map.1 m
          exact older_owed I (some c') y c' hy rfl ne e em (cut_touches t).2.1 v (cut_applied p))
      have B : cut (w.never (some c') s) = (cut w).never
          (if stands (w.es.map cutEntry) then some c' else none)
          ((w.es.map cutEntry).foldl advance y).row? := by
        have row : (((w.es.map cutEntry).filter (!·.taken)).foldl advance c').row? =
            ((w.es.map cutEntry).foldl advance y).row? := by
          rw [filter_advance M, lk'.row]
        rw [A]
        unfold cut
        simp only [World.never, advanced, Option.bind_some, ← filter_cut, row]
        rw [show stands ((w.es.map cutEntry).filter (!·.taken)) = stands (w.es.map cutEntry) by
          rw [filter_cut]; exact st]
      refine ⟨_, _, B, ?_⟩
      rw [A]
      refine ⟨M, ?_, wired _ _ (((w.es.map cutEntry).foldl advance y).row?) (fun x h => ?_)
        (fun x h => ?_)⟩
      · cases q : stands (w.es.map cutEntry)
        · exact ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ _ => rfl⟩
        · exact ⟨fun d h => by cases h; exact ⟨y, rfl, lk⟩, fun h => (by cases h),
            fun h => (by cases h)⟩
      · split at h
        · rw [hy]; exact h
        · cases h
      · split at h
        · exact hc.trans h
        · cases h
    | none =>
      obtain ⟨br, bw⟩ := T.rows.bare hc y hy
      change unheard (w.es.filter (!·.taken)) = false at bw
      have B : cut (w.never none s) = (cut w).never none s := by
        rw [A]
        unfold cut
        simp only [World.never, noins bw, Bool.false_eq_true, ↓reduceIte, filter_cut]
      refine ⟨_, _, B, ?_⟩
      rw [A]
      refine ⟨M, ?_, wired _ _ (((w.es.map cutEntry).foldl advance y).row?) (fun x h => ?_)
        (fun _ h => (by cases h))⟩
      · cases q : stands (w.es.map cutEntry)
        · refine ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ _ => ?_⟩
          change ((w.es.map cutEntry).foldl advance y).row? = s
          rw [flat_advance q, br]
        · refine ⟨fun _ h => (by cases h), fun _ d h => ?_, fun h => (by cases h)⟩
          cases h
          exact ⟨br, by change unheard ((w.es.map cutEntry).filter (!·.taken)) = false
                        rw [filter_cut]; exact unheard_cut _⟩
      · split at h
        · rw [hy]; exact h
        · cases h
  | none =>
    have hc : c = none := by
      cases h : c with
      | none => rfl
      | some c' =>
        obtain ⟨y, q, _⟩ := T.rows.like c' h
        rw [hy] at q; cases q
    subst hc
    let sh := if w.es.any (fun e => e.inserts && e.unanswered) then none else w.shown
    let sh' := if w.es.any (fun e => e.inserts && e.unanswered) then none else s
    have A : cut w = { w with es := w.es.map cutEntry, shown := sh, copy := none } := by
      unfold cut; rw [hy]
    have B : cut (w.never none s) = (cut w).never none sh' := by
      rw [A]
      unfold cut
      simp only [World.never, anyins, filter_cut, sh']
    refine ⟨_, _, B, ?_⟩
    rw [A]
    refine ⟨M, ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ _ => ?_⟩,
      wired _ _ sh (fun _ h => (by cases h)) (fun _ h => (by cases h))⟩
    change sh = sh'
    simp only [sh, sh']
    split
    · rfl
    rename_i no
    refine T.rows.quiet hy ?_
    cases q : unheard w.es
    · rfl
    · obtain ⟨i, im, a, b⟩ := unheard_insert I hy q
      exact absurd (List.any_eq_true.2 ⟨i, im, by simp [a, b]⟩) no

/-! ### An answer, in both worlds -/

theorem unheard_sublist {es es' : List (Entry R)} (h : es'.Sublist es) (q : unheard es = false) :
    unheard es' = false := by
  unfold unheard at q ⊢
  rw [List.any_eq_false] at q ⊢
  exact fun x m => q x (h.subset m)

/-- A head record the row does not wait on leaves both queues, and nothing else moves. -/
theorem twin_drop {w : World R} {c : Option (Copy R)} {s : Option R} {f l : List (Entry R)}
    {e : Entry R} (T : Twin w c s) (A : At w f e l) (no : (e.unanswered && e.touches) = false) :
    Twin { w with wire := none, es := f ++ l } c s := by
  refine ⟨fun x m => T.mark x (A.mem m), ⟨T.rows.like, fun h d q => ?_, fun h q => ?_⟩,
    fun _ _ _ h => (by cases h)⟩
  · obtain ⟨a, b⟩ := T.rows.bare h d q
    exact ⟨a, unheard_sublist (A.sub.filter _) b⟩
  · refine T.rows.quiet h ?_
    have : unheard w.es = unheard (f ++ l) := by
      rw [A.es]; simp [unheard, no]
    exact this.trans q

/-- The files of a refusal, the row's in both worlds. -/
theorem twin_takeBack {w : World R} {c : Option (Copy R)} {s : Option R}
    {f l : List (Entry R)} {e : Entry R} (I : Inv w) (I' : Inv (w.never c s)) (T : Twin w c s)
    (A : At w f e l) (A' : At (w.never c s) f e (l.filter (!·.taken)))
    (refused : w.wire = some .refused) (live : e.touches = e.eff.isSome)
    (un : e.settled = false) :
    Steps (takeBack { w with wire := none } e (f ++ l) l)
      (takeBack { w.never c s with wire := none } e (f ++ l.filter (!·.taken))
        (l.filter (!·.taken))) := by
  have fl : (f ++ l).filter (!·.taken) = f ++ l.filter (!·.taken) := by
    have : f.filter (!·.taken) = f := by
      rw [List.filter_eq_self]
      intro x m
      cases k : x.taken
      · rfl
      · have := (T.mark x (by rw [A.es]; exact List.mem_append_left _ m) k).2.2
        rw [A.front x m] at this; cases this
    rw [List.filter_append, this]
  have M : Marked (f ++ l) := fun x m => T.mark x (A.mem m)
  have sub : (f ++ l.filter (!·.taken)).Sublist ((w.never c s).es) := A'.sub
  have twin : ∀ (copy copy' : Option (Copy R)) (shown shown' : Option R),
      Rows (f ++ l) (f ++ l.filter (!·.taken)) copy copy' shown shown' →
      Steps { w with wire := none, es := f ++ l, copy := copy, shown := shown }
        { w.never c s with
          wire := none, es := f ++ l.filter (!·.taken), copy := copy', shown := shown' } := by
    intro copy copy' shown shown' rows
    refine ⟨copy', shown', (by simp only [World.never, fl]), ⟨M, ?_, fun _ _ _ h => by cases h⟩⟩
    change Rows (f ++ l) ((f ++ l).filter (!·.taken)) copy copy' shown shown'
    rw [fl]; exact rows
  have B : ∀ x : World R, x = { w.never c s with wire := none } →
      x.copy = c ∧ x.shown = s := fun x h => by subst h; exact ⟨rfl, rfl⟩
  unfold takeBack
  cases he : e.eff with
  | none =>
    have nt : e.touches = false := by simp [live, he]
    simp only [Option.isNone_none, ↓reduceIte]
    obtain ⟨c1, s1, eq, T1⟩ : Steps { w with wire := none, es := f ++ l }
        { w.never c s with wire := none, es := f ++ l.filter (!·.taken) } := by
      have T1 := twin_drop T A (by simp [nt])
      exact ⟨c, s, (by simp only [World.never, fl]), T1⟩
    exact ⟨c1, s1, eq, T1⟩
  | some g =>
    have te : e.touches = true := by simp [live, he]
    have pe : e.unanswered = true := unanswered_of un te
    simp only [Option.isNone_some, Bool.false_eq_true, ↓reduceIte]
    have noIns : e.inserts = false → w.copy.isSome = true ∧ c.isSome = true := fun ni => by
      constructor
      · cases h : w.copy with
        | some _ => rfl
        | none => rw [A.head_inserts I h te] at ni; cases ni
      · cases h : c with
        | some _ => rfl
        | none => rw [A'.head_inserts I' h te] at ni; cases ni
    have unmade : e.inserts = true → w.copy = none ∧ c = none := fun ei =>
      ⟨(A.unmade I ei (by simp [refused])).2.1,
      (A'.unmade I' ei (by simp [World.never, refused])).2.1⟩
    have sl : stands (l.filter (!·.taken)) = true → stands l = true := stands_filter
    by_cases st' : stands (l.filter (!·.taken)) = true
    · have st := sl st'
      simp only [st, st', ↓reduceIte]
      refine twin _ _ _ _ ⟨fun d h => ?_, fun h d q => ?_, fun h q => ?_⟩
      · cases ei : e.inserts
        · rw [ei] at h
          exact T.rows.like d h
        · rw [ei] at h
          cases h
          exact ⟨_, rfl, .refl _⟩
      · cases ei : e.inserts
        · rw [ei] at h
          have := (noIns ei).2
          rw [show c = none from h] at this; cases this
        · rw [ei] at h; cases h
      · cases ei : e.inserts
        · rw [ei] at h
          have := (noIns ei).1
          rw [show w.copy = none from h] at this; cases this
        · rw [ei] at h; cases h
    have st' : stands (l.filter (!·.taken)) = false := by simpa using st'
    have split' : stands (f ++ l.filter (!·.taken)) = stands f := by
      have : (l.filter (!·.taken)).any Entry.touches = false := st'
      simp [stands, List.any_append, this]
    by_cases st : stands l = true
    · simp only [st, st', Bool.false_eq_true, ↓reduceIte]
      cases ei : e.inserts
      · obtain ⟨y, hy⟩ := Option.isSome_iff_exists.1 (noIns ei).1
        obtain ⟨c', hc⟩ := Option.isSome_iff_exists.1 (noIns ei).2
        obtain ⟨y', hy', lk⟩ := T.rows.like c' hc
        rw [hy] at hy'
        obtain rfl := Option.some.inj hy'
        simp only [Bool.false_eq_true, ↓reduceIte]
        refine twin _ _ _ _ ⟨fun d h => ?_, fun h d q => ?_, fun h => (by rw [hy] at h; cases h)⟩
        · split at h
          · cases h.symm.trans hc
            exact ⟨y, hy, lk⟩
          · cases h
        · rw [hy] at q; cases q
          split at h
          · have : c = none := h
            rw [hc] at this; cases this
          rename_i none_
          have none_ : stands (f ++ l.filter (!·.taken)) = false := by simpa using none_
          refine ⟨?_, unheard_stands none_⟩
          simp only [advanced, World.never, hc, Option.bind_some, flat_advance none_]
          exact lk.row
      · have nc := (unmade ei).2
        have front : stands f = false := by
          unfold stands
          rw [List.any_eq_false]
          exact fun x m => by simp [A.born_first I ei x m]
        have none_ : stands (f ++ l.filter (!·.taken)) = false := split'.trans front
        simp only [↓reduceIte, none_, Bool.false_eq_true]
        refine twin _ _ _ _ ⟨fun _ h => (by cases h), fun _ d h => ?_, fun h => (by cases h)⟩
        cases h
        refine ⟨?_, unheard_stands none_⟩
        simp [advanced, World.never, nc, Copy.row?]
    · have st : stands l = false := by simpa using st
      simp only [st, st', Bool.false_eq_true, ↓reduceIte]
      have split_ : stands (f ++ l) = stands f := by
        have : l.any Entry.touches = false := st
        simp [stands, List.any_append, this]
      rw [split_, split']
      have adv : advanced { w with wire := none, es := f ++ l } =
          w.copy.bind fun y => ((f ++ l).foldl advance y).row? := rfl
      have adv' : advanced { w.never c s with wire := none, es := f ++ l.filter (!·.taken) } =
          c.bind fun y => ((f ++ l).foldl advance y).row? := by
        simp only [advanced, World.never, ← fl, filter_advance M]
      rw [adv, adv']
      have rows : (c.bind fun y => ((f ++ l).foldl advance y).row?) =
          (w.copy.bind fun y => ((f ++ l).foldl advance y).row?) := by
        cases ei : e.inserts
        · obtain ⟨y, hy⟩ := Option.isSome_iff_exists.1 (noIns ei).1
          obtain ⟨c', hc⟩ := Option.isSome_iff_exists.1 (noIns ei).2
          obtain ⟨y', hy', lk⟩ := T.rows.like c' hc
          rw [hy] at hy'
          obtain rfl := Option.some.inj hy'
          rw [hy, hc]
          exact (like_advance lk (fun ne x m t v p =>
            older_owed I (some c') y c' hy rfl ne x (A.mem m) t v p)).row.symm
        · rw [(unmade ei).1, (unmade ei).2]
      rw [rows]
      refine twin _ _ _ _ ⟨fun d h => ?_, fun h d q => ?_, fun _ _ => rfl⟩
      · split at h
        · rename_i some_
          obtain ⟨y, hy, lk⟩ := T.rows.like d h
          exact ⟨y, by rw [ite_eq_left some_]; exact hy, lk⟩
        · cases h
      · split at q
        case isFalse => cases q
        rename_i some_
        rw [ite_eq_left some_] at h
        have := (T.rows.bare h d q).2
        refine absurd q fun _ => ?_
        cases ei : e.inserts
        · have := (noIns ei).2
          rw [show c = none from h] at this; cases this
        · rw [(unmade ei).1] at q; cases q

theorem twin_settle {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (I' : Inv (w.never c s)) (T : Twin w c s) (A_ : ∀ e, head w.es = some e → e.taken = false) :
    Steps (settle .design w) (settle .design (w.never c s)) := by
  cases hw : w.wire with
  | none =>
    have a : settle .design w = w := by simp [settle, hw]
    have b : settle .design (w.never c s) = w.never c s := by simp [settle, World.never, hw]
    rw [a, b]; exact ⟨c, s, rfl, T⟩
  | some reply =>
  cases dw : w.es.dropWhile Entry.settled with
  | nil =>
    have a : settle .design w = w := by simp [settle, hw, dw]
    have b : settle .design (w.never c s) = w.never c s := by
      have all : ∀ x ∈ w.es, x.settled = true := by
        generalize w.es = q at dw
        induction q with
        | nil => simp
        | cons x q ih =>
          rw [List.dropWhile_cons] at dw
          split at dw
          · rename_i h
            exact List.forall_mem_cons.2 ⟨h, ih dw⟩
          · cases dw
      have : (w.es.filter (!·.taken)).dropWhile Entry.settled = [] := by
        have := List.dropWhile_append_of_pos (p := Entry.settled)
          (l₁ := w.es.filter (!·.taken)) (l₂ := []) (fun x m => all x (List.mem_filter.1 m).1)
        simpa using this
      simp [settle, World.never, hw, this]
    rw [a, b]; exact ⟨c, s, rfl, T⟩
  | cons e later =>
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have A : At w front e later := ⟨es, fs, es', later_unsettled (es ▸ I.order) es'⟩
  have keep : e.taken = false := A_ e (by rw [es]; exact head_split fs es')
  have ff : front.filter (!·.taken) = front := by
    rw [List.filter_eq_self]
    intro x m
    cases k : x.taken
    · rfl
    · have := (T.mark x (by rw [es]; exact List.mem_append_left _ m) k).2.2
      rw [fs x m] at this; cases this
  have fes : w.es.filter (!·.taken) = front ++ e :: later.filter (!·.taken) := by
    rw [es, List.filter_append, ff, List.filter_cons]
    simp [keep]
  have A' : At (w.never c s) front e (later.filter (!·.taken)) :=
    ⟨fes, fs, es', fun x m => A.later x (List.mem_filter.1 m).1⟩
  have dw' : (w.never c s).es.dropWhile Entry.settled = e :: later.filter (!·.taken) := by
    change (w.es.filter (!·.taken)).dropWhile Entry.settled = _
    rw [fes, List.dropWhile_append_of_pos fs, List.dropWhile_cons]
    simp [es']
  have tw' : (w.never c s).es.takeWhile Entry.settled = front := by
    change (w.es.filter (!·.taken)).takeWhile Entry.settled = _
    rw [fes, List.takeWhile_append_of_pos fs, List.takeWhile_cons]
    simp [es']
  have hw' : (w.never c s).wire = some reply := hw
  have fl : (front ++ later).filter (!·.taken) = front ++ later.filter (!·.taken) := by
    rw [List.filter_append, ff]
  have drop : (e.unanswered && e.touches) = false →
      Steps { w with wire := none, es := front ++ later }
        { w.never c s with wire := none, es := front ++ later.filter (!·.taken) } := fun no =>
    ⟨c, s, (by simp only [World.never, fl]), twin_drop T A no⟩
  have cutNo : e.phase = .cut → (e.unanswered && e.touches) = false := fun h => by
    simp [Entry.unanswered, h]
  unfold settle
  rw [hw, hw', dw, dw', tw, tw']
  cases reply with
  | applied v made =>
    simp only
    by_cases ec : e.phase = .cut
    · rw [ite_eq_left ec, ite_eq_left ec]; exact drop (cutNo ec)
    rw [ite_eq_right ec, ite_eq_right ec]
    have te : e.touches = e.eff.isSome := by
      have : (e.phase != .cut) = true := by simpa using ec
      simp [Entry.touches, this]
    have sl : stands (later.filter (!·.taken)) = true → stands later = true := stands_filter
    by_cases um : (e.inserts && !made) = true
    · rw [ite_eq_left um, ite_eq_left um]
      simp only [Bool.and_eq_true, Bool.not_eq_true'] at um
      obtain ⟨ei, rfl⟩ := um
      have gone := A.unmade I ei (by simp [hw])
      have gone' := A'.unmade I' ei (by simp [World.never, hw])
      have nc : c = none := gone'.2.1
      have M : Marked (front ++ later) := fun x m => T.mark x (A.mem m)
      have twin : ∀ (copy copy' : Option (Copy R)) (shown shown' : Option R),
          Rows (front ++ later) (front ++ later.filter (!·.taken)) copy copy' shown shown' →
          Steps { w with wire := none, es := front ++ later, copy := copy, shown := shown }
            { w.never c s with
              wire := none, es := front ++ later.filter (!·.taken), copy := copy',
              shown := shown' } := by
        intro copy copy' shown shown' rows
        refine ⟨copy', shown', (by simp only [World.never, fl]),
          ⟨M, ?_, fun _ _ _ h => by cases h⟩⟩
        change Rows _ ((front ++ later).filter (!·.taken)) _ _ _ _
        rw [fl]; exact rows
      by_cases st' : stands (later.filter (!·.taken)) = true
      · rw [ite_eq_left (sl st'), ite_eq_left st']
        exact twin _ _ _ _ ⟨fun d h => (by cases h; exact ⟨_, rfl, .refl _⟩),
          fun h => (by cases h), fun h => (by cases h)⟩
      · rw [ite_eq_right st']
        have st' : stands (later.filter (!·.taken)) = false := by simpa using st'
        have front_ : ∀ x ∈ front, x.touches = false := A.born_first I ei
        have none_ : stands (front ++ later.filter (!·.taken)) = false := by
          unfold stands
          rw [List.any_eq_false]
          intro x m
          rcases List.mem_append.1 m with m | m
          · simp [front_ x m]
          · simp [stands_false st' x m]
        by_cases st : stands later = true
        · rw [ite_eq_left st]
          refine twin _ _ _ _ ⟨fun _ h => (by cases h), fun _ d h => ?_, fun h => (by cases h)⟩
          cases h
          exact ⟨rfl, unheard_stands none_⟩
        · rw [ite_eq_right st]
          exact twin _ _ _ _ ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ _ => rfl⟩
    · rw [ite_eq_right um, ite_eq_right um]
      simp only [reduceCtorEq, ↓reduceIte]
      let e' : Entry R := { e with phase := .applied v }
      let image : Option (Copy R) := e.image.map (.row none)
      let c0 : Option (Copy R) :=
        if (e.inserts && stands later && w.copy.isNone) = true then image else w.copy
      let c1 : Option (Copy R) :=
        if (e.inserts && stands (later.filter (!·.taken)) && c.isNone) = true then image else c
      let x : World R := { w with wire := none, es := front ++ e' :: later, copy := c0 }
      have fx : x.es.filter (!·.taken) = front ++ e' :: later.filter (!·.taken) := by
        change (front ++ e' :: later).filter (!·.taken) = _
        rw [List.filter_append, ff, List.filter_cons]
        simp [e', keep]
      have eq : ({ w.never c s with
            wire := none, es := front ++ e' :: later.filter (!·.taken), copy := c1 } : World R) =
          x.never c1 s := by
        simp only [World.never, fx]
        rfl
      change Steps (release .design x) (release .design { w.never c s with
        wire := none, es := front ++ e' :: later.filter (!·.taken), copy := c1 })
      have Cx : Core x := core_applied I A hw te
      have Cx' : Core (x.never c1 s) := eq ▸ core_applied I' A' hw' te
      have te' : e'.touches = e.touches := by rw [te]; exact Bool.and_true _
      have M : Marked x.es := by
        intro y m k
        rcases List.mem_append.1 m with m | m
        · exact T.mark y (by rw [es]; exact List.mem_append_left _ m) k
        rcases List.mem_cons.1 m with rfl | m
        · rw [show e'.taken = e.taken from rfl, keep] at k; cases k
        · exact T.mark y (by
            rw [es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)) k
      -- A record that stands without a copy is the head's own insert.
      have rows : Rows x.es (x.es.filter (!·.taken)) c0 c1 w.shown s := by
        rw [fx]
        have wait : ∀ l, unheard (front ++ e' :: l) = unheard (front ++ l) := fun l => by
          have : e'.unanswered = false := rfl
          simp [unheard, this]
        cases hy : w.copy with
        | some y =>
          have h0 : c0 = some y := by simp [c0, hy]
          cases hc : c with
          | some c' =>
            have h1 : c1 = some c' := by simp [c1, hc]
            obtain ⟨y', hy', lk⟩ := T.rows.like c' hc
            rw [hy] at hy'
            obtain rfl := Option.some.inj hy'
            rw [h0, h1]
            exact ⟨fun d h => (by cases h; exact ⟨_, rfl, lk⟩), fun h => (by cases h),
              fun h => (by cases h)⟩
          | none =>
            obtain ⟨br, bw⟩ := T.rows.bare hc y hy
            change unheard (w.es.filter (!·.taken)) = false at bw
            have no : ¬(e.inserts && stands (later.filter (!·.taken))) = true := fun h => by
              simp only [Bool.and_eq_true] at h
              obtain ⟨z, m, t⟩ := List.any_eq_true.1 h.2
              have p := unanswered_of (A'.later z m) t
              rw [fes] at bw
              unfold unheard at bw
              exact List.any_eq_false.1 bw z
                (List.mem_append_right _ (List.mem_cons_of_mem _ m)) (by simp [p, t])
            have h1 : c1 = none := by
              simp only [c1, hc, Option.isNone_none, Bool.and_true, ite_eq_right no]
            rw [h0, h1]
            refine ⟨fun _ h => (by cases h), fun _ d h => ?_, fun h => (by cases h)⟩
            cases h
            refine ⟨br, ?_⟩
            rw [wait]
            refine unheard_sublist ?_ (fes ▸ bw)
            exact (List.sublist_cons_self _ _).append_left _
        | none =>
          have hc : c = none := by
            cases h : c with
            | none => rfl
            | some c' =>
              obtain ⟨y, q, _⟩ := T.rows.like c' h
              rw [hy] at q; cases q
          have h0 : c0 = if (e.inserts && stands later) = true then image else none := by
            simp only [c0, hy, Option.isNone_none, Bool.and_true]
          have h1 : c1 = if (e.inserts && stands (later.filter (!·.taken))) = true
              then image else none := by
            simp only [c1, hc, Option.isNone_none, Bool.and_true]
          rw [h0, h1]
          cases ei : e.inserts
          · simp only [Bool.false_and, Bool.false_eq_true, ↓reduceIte]
            have nt : e.touches = false := by
              cases t : e.touches
              · rfl
              · rw [A.head_inserts I hy t] at ei; cases ei
            refine ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ q => ?_⟩
            refine T.rows.quiet hy ?_
            have : unheard w.es = unheard (front ++ later) := by
              rw [es]; simp [unheard, nt]
            rw [this, ← wait]; exact q
          · simp only [Bool.true_and]
            have te_ : e.touches = true := by rw [te, inserts_eff ei]; rfl
            have img := I.image e A.emem ei
            obtain ⟨r, hr⟩ := Option.isSome_iff_exists.1 img
            have himg : image = some (.row none r) := by simp [image, hr]
            -- With nothing else standing in a world, it shows the insert's image.
            have lone' : stands (later.filter (!·.taken)) = false → s = some r := by
              intro st'
              have := I'.lone hc e A'.emem ei te_ (fun z m t => by
                change z ∈ w.es.filter (!·.taken) at m
                rw [fes] at m
                rcases List.mem_append.1 m with m | m
                · rw [A.born_first I ei z m] at t; cases t
                rcases List.mem_cons.1 m with rfl | m
                · exact ei
                · rw [stands_false st' z m] at t; cases t)
              exact this.trans hr
            by_cases st' : stands (later.filter (!·.taken)) = true
            · have st : stands later = true := stands_filter st'
              simp only [st, st', ↓reduceIte, himg]
              exact ⟨fun d h => (by cases h; exact ⟨_, rfl, .refl _⟩), fun h => (by cases h),
                fun h => (by cases h)⟩
            have st' : stands (later.filter (!·.taken)) = false := by simpa using st'
            have quiet_ : unheard (front ++ e' :: later.filter (!·.taken)) = false := by
              rw [wait]
              unfold unheard
              rw [List.any_eq_false]
              intro z m h
              simp only [Bool.and_eq_true] at h
              rcases List.mem_append.1 m with m | m
              · have := unsettled_of_unanswered h.1
                rw [fs z m] at this; cases this
              · rw [stands_false st' z m] at h; cases h.2
            by_cases st : stands later = true
            · simp only [st, st', Bool.false_eq_true, ↓reduceIte, himg]
              refine ⟨fun _ h => (by cases h), fun _ d h => ?_, fun h => (by cases h)⟩
              cases h
              exact ⟨(lone' st').symm, quiet_⟩
            · have st : stands later = false := by simpa using st
              simp only [st, st', Bool.false_eq_true, ↓reduceIte]
              refine ⟨fun _ h => (by cases h), fun _ d h => (by cases h), fun _ _ => ?_⟩
              have : w.shown = some r := by
                have := I.lone hy e A.emem ei te_ (fun z m t => by
                  rw [es] at m
                  rcases List.mem_append.1 m with m | m
                  · rw [A.born_first I ei z m] at t; cases t
                  rcases List.mem_cons.1 m with rfl | m
                  · exact ei
                  · rw [stands_false st z m] at t; cases t)
                exact this.trans hr
              rw [this, lone' st']
      have old : Older x.es c0 c1 := by
        intro a b ha hb ne z m t y p
        have diff : w.copy = some a ∧ c = some b := by
          cases hy : w.copy with
          | none =>
            have hc : c = none := by
              cases h : c with
              | none => rfl
              | some c' =>
                obtain ⟨y, q, _⟩ := T.rows.like c' h
                rw [hy] at q; cases q
            simp only [c0, hy, Option.isNone_none, Bool.and_true] at ha
            simp only [c1, hc, Option.isNone_none, Bool.and_true] at hb
            split at ha
            case isFalse => cases ha
            split at hb
            case isFalse => cases hb
            exact absurd (Option.some.inj (ha.symm.trans hb)) ne
          | some y' =>
            simp only [c0, hy, Option.isNone_some, Bool.and_false, Bool.false_eq_true,
              ↓reduceIte] at ha
            refine ⟨ha, ?_⟩
            cases hc : c with
            | some c' =>
              simp only [c1, hc, Option.isNone_some, Bool.and_false, Bool.false_eq_true,
                ↓reduceIte] at hb
              exact hb
            | none =>
              simp only [c1, hc, Option.isNone_none, Bool.and_true] at hb
              split at hb
              case isFalse => cases hb
              rename_i h
              simp only [Bool.and_eq_true] at h
              obtain ⟨z', m', t'⟩ := List.any_eq_true.1 h.2
              have p' := unanswered_of (A'.later z' m') t'
              have bw : unheard (w.es.filter (!·.taken)) = false := (T.rows.bare hc y' hy).2
              rw [fes] at bw
              unfold unheard at bw
              exact absurd (by simp [p', t']) (List.any_eq_false.1 bw z'
                (List.mem_append_right _ (List.mem_cons_of_mem _ m')))
        obtain ⟨hy, hc⟩ := diff
        rcases List.mem_append.1 m with m | m
        · exact Nat.lt_of_le_of_lt (I.stamp a hy)
            (I.owed z (by rw [es]; exact List.mem_append_left _ m) y p)
        rcases List.mem_cons.1 m with rfl | m
        · obtain rfl : v = y := Phase.applied.inj p
          exact (T.wired v made e hw (by rw [es]; exact head_split fs es')).2
            (te'.symm.trans t) a b hy hc ne
        · have := A.later z m
          simp [Entry.settled, p] at this
      obtain ⟨d, t, q, m, rows', _, wi, _⟩ :=
        twin_releaseFrom x.es x c1 s Cx Cx' M rows old
      have wn : (release .design x).wire = none := wi
      exact ⟨d, t, (congrArg (release .design) eq).trans q,
        ⟨m, rows', fun _ _ _ h => by rw [wn] at h; cases h⟩⟩
  | refused =>
    simp only
    cases q : e.phase with
    | queued =>
      let e' : Entry R := { e with phase := .refused }
      have pe' : e'.unanswered = e.unanswered := by simp [e', Entry.unanswered, q]
      have te' : e'.touches = e.touches := by simp [e', Entry.touches, q]; rfl
      have fx : (front ++ e' :: later).filter (!·.taken) =
          front ++ e' :: later.filter (!·.taken) := by
        rw [List.filter_append, ff, List.filter_cons]
        simp [e', keep]
      have same : ∀ l, unheard (front ++ e' :: l) = unheard (front ++ e :: l) := fun l => by
        simp [unheard, pe', te']
      refine ⟨c, s, ?_, ⟨fun y m k => ?_, ?_, fun _ _ _ h => by cases h⟩⟩
      · change _ = ({ w with
          wire := none, es := (front ++ e' :: later).filter (!·.taken), copy := c,
          shown := s } : World R)
        rw [fx]
        rfl
      · rcases List.mem_append.1 m with m | m
        · exact T.mark y (by rw [es]; exact List.mem_append_left _ m) k
        rcases List.mem_cons.1 m with rfl | m
        · rw [show ({ e with phase := Phase.refused } : Entry R).taken = e.taken from rfl,
            keep] at k
          cases k
        · exact T.mark y (by
            rw [es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)) k
      · change Rows (front ++ e' :: later) ((front ++ e' :: later).filter (!·.taken))
          w.copy c w.shown s
        rw [fx]
        refine ⟨T.rows.like, fun h d p => ?_, fun h p => ?_⟩
        · obtain ⟨a, b⟩ := T.rows.bare h d p
          change unheard (w.es.filter (!·.taken)) = false at b
          rw [fes] at b
          exact ⟨a, (same _).trans b⟩
        · exact T.rows.quiet h (es ▸ (same _).symm.trans p)
    | cut => exact drop (cutNo q)
    | refused =>
      have te : e.touches = e.eff.isSome := by simp [Entry.touches, q]
      exact twin_takeBack I I' T A A' hw te es'
    | applied y => simp [Entry.settled, q] at es'

theorem steps_commit {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (T : Twin w c s) (f : Eff R) (next next' : Option R) (r r' : R)
    (sh : w.shown = some r) (sh' : s = some r') (same : written f next = written f next') :
    Steps (commit w f next) (commit (w.never c s) f next') := by
  obtain ⟨c', hc, hc', rows⟩ := twin_commit I T f next next' r r' sh sh'
  have es : (commit w f next).es = w.es ++ [written f next] := rfl
  have keep : (written f next).taken = false := rfl
  have fl := filter_snoc w.es (written f next) keep
  have copy' : (commit (w.never c s) f next').copy = c' := by
    have : (commit (w.never c s) f next').copy =
        c.or (if unheard (w.es.filter (!·.taken)) = true then none
          else some (.row none r')) := by
      simp only [commit, World.never, sh', unheard]; cases c <;> rfl
    rw [this, hc']
  refine ⟨c', next', ?_, ⟨es ▸ marked_snoc T.mark keep, rows, fun v m e wi hd => ?_⟩⟩
  · have : (commit (w.never c s) f next').es = (commit w f next).es.filter (!·.taken) := by
      change w.es.filter (!·.taken) ++ [written f next'] = (w.es ++ [written f next]).filter _
      rw [fl, same]
    unfold World.never
    rw [← this, ← copy']
    rfl
  · change w.wire = some _ at wi
    have q : head w.es = some e := head_snoc _ _ _ (es ▸ hd) (I.asked (by rw [wi]; rfl))
    have un : e.settled = false := by
      have := List.find?_some (p := fun x : Entry R => !x.settled) q
      simpa using this
    have m' := List.mem_of_find?_eq_some q
    have old := T.wired v m e wi q
    refine ⟨old.1, fun te a b ha hb ne => ?_⟩
    have wait : unheard w.es = true :=
      List.any_eq_true.2 ⟨e, m', by simp [unanswered_of un te, te]⟩
    have wait' : unheard (w.es.filter (!·.taken)) = true :=
      List.any_eq_true.2 ⟨e, List.mem_filter.2 ⟨m', by simp [old.1]⟩,
        by simp [unanswered_of un te, te]⟩
    rw [hc, wait] at ha
    rw [hc', wait'] at hb
    simp only [↓reduceIte, Option.or_none] at ha hb
    exact old.2 te a b ha hb ne

theorem steps_act {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (I' : Inv (w.never c s)) (T : Twin w c s) (ev : Event R) (ok : Allowed w s ev) :
    Steps (act .design w ev) (act .design (w.never c s) ev) := by
  cases ev with
  | insert => exact ok.elim
  | write g =>
    change w.shown.isSome = s.isSome at ok
    simp only [act]
    change Steps _ (match s with
      | some r => commit (w.never c s) (.write g) (some (g r))
      | none => w.never c s)
    cases sh : w.shown with
    | none =>
      cases sh' : s with
      | some => rw [sh, sh'] at ok; cases ok
      | none => subst sh'; exact ⟨c, none, rfl, T⟩
    | some r =>
      cases sh' : s with
      | none => rw [sh, sh'] at ok; cases ok
      | some r' =>
        subst sh'
        exact steps_commit I T (.write g) (some (g r)) (some (g r')) r r' sh rfl rfl
  | delete =>
    change w.shown.isSome = s.isSome at ok
    simp only [act]
    change Steps _ (match s with
      | some _ => commit (w.never c s) .del none
      | none => w.never c s)
    cases sh : w.shown with
    | none =>
      cases sh' : s with
      | some => rw [sh, sh'] at ok; cases ok
      | none => subst sh'; exact ⟨c, none, rfl, T⟩
    | some r =>
      cases sh' : s with
      | none => rw [sh, sh'] at ok; cases ok
      | some r' =>
        subst sh'
        exact steps_commit I T .del none none r r' sh rfl rfl
  | elsewhere =>
    have nt : ({ eff := none } : Entry R).touches = false := rfl
    have fl : (w.es ++ [({ eff := none } : Entry R)]).filter (!·.taken) =
        w.es.filter (!·.taken) ++ [{ eff := none }] := filter_snoc _ _ rfl
    have wait : ∀ l : List (Entry R), unheard (l ++ [{ eff := none }]) = unheard l := fun l => by
      simp [unheard, nt]
    refine ⟨c, s, (by simp only [act, World.never, fl]),
      ⟨marked_snoc T.mark rfl, ?_, fun v m e wi hd => ?_⟩⟩
    · change Rows (w.es ++ [({ eff := none } : Entry R)])
        ((w.es ++ [({ eff := none } : Entry R)]).filter (!·.taken))
        w.copy c w.shown s
      rw [fl]
      refine ⟨T.rows.like, fun h d q => ?_, fun h q => T.rows.quiet h ((wait _).symm.trans q)⟩
      obtain ⟨a, b⟩ := T.rows.bare h d q
      exact ⟨a, (wait _).trans b⟩
    · exact T.wired v m e wi (head_snoc _ _ _ hd (I.asked (by
        change w.wire = _ at wi; rw [wi]; rfl)))
  | run x =>
    change ∀ e, head w.es = some e → e.taken = false at ok
    have hd : head (w.es.filter (!·.taken)) = head w.es := by
      unfold head
      rw [List.find?_filter]
      cases h : w.es.find? (!·.settled) with
      | none =>
        rw [List.find?_eq_none] at h ⊢
        intro y m
        simpa using fun _ => by simpa using h y m
      | some e =>
        have k := ok e h
        obtain ⟨p, a, b, q, no⟩ := List.find?_eq_some_iff_append.1 h
        rw [List.find?_eq_some_iff_append]
        refine ⟨by simp [k, p], a, b, q, fun y m => ?_⟩
        have := no y m
        simp_all
    have keep : ∀ (w1 : World R), w1 = run w x →
        run (w.never c s) x = w1.never c s ∧ w1.es = w.es ∧ w1.copy = w.copy ∧
          w1.shown = w.shown ∧
          (∀ v m e, w1.wire = some (.applied v m) → head w1.es = some e → e.taken = false ∧
            (e.touches = true → ∀ a b, w1.copy = some a → c = some b → a ≠ b → a.ver < v)) := by
      intro w1 h
      subst h
      have hd' : (w.never c s).es.find? (!·.settled) = w.es.find? (!·.settled) := hd
      have later : ∀ a, w.copy = some a → a.ver < w.ver + 1 := fun a h =>
        Nat.lt_succ_of_le (Nat.le_trans (I.stamp a h) I.through)
      have wired : ∀ (made : Bool) (v m : _), some (Reply.applied (w.ver + 1) made) =
          some (.applied v m) → ∀ a, w.copy = some a → a.ver < v := fun _ v m h a ha => by
        cases h; exact later a ha
      cases wi : w.wire with
      | some y =>
        have a : run w x = w := by simp [run, wi]
        have b : run (w.never c s) x = w.never c s := by simp [run, World.never, wi]
        rw [a, b]
        exact ⟨rfl, rfl, rfl, rfl, T.wired⟩
      | none =>
        cases h : w.es.find? (!·.settled) with
        | none =>
          have a : run w x = w := by simp [run, wi, h]
          have b : run (w.never c s) x = w.never c s := by
            unfold run
            rw [hd', h, show (w.never c s).wire = none from wi]
          rw [a, b]
          exact ⟨rfl, rfl, rfl, rfl, T.wired⟩
        | some e =>
          unfold run
          rw [hd', h, wi, show (w.never c s).wire = none from wi]
          simp only [World.never]
          split
          · split
            all_goals exact ⟨rfl, rfl, rfl, rfl,
              fun v m e q he => ⟨ok e (h.trans (by
                rw [show e = _ from Option.some.inj (he.symm.trans h)])), fun _ a _ ha _ _ =>
                wired _ v m q a ha⟩⟩
          · split
            all_goals exact ⟨rfl, rfl, rfl, rfl,
              fun v m e q he => ⟨ok e (h.trans (by
                rw [show e = _ from Option.some.inj (he.symm.trans h)])), fun _ a _ ha _ _ =>
                wired _ v m q a ha⟩⟩
    obtain ⟨eq, es, co, sh, wd⟩ := keep _ rfl
    refine ⟨c, s, eq, ⟨es ▸ T.mark, ?_, wd⟩⟩
    change Rows (act .design w (.run x)).es ((act .design w (.run x)).es.filter (!·.taken))
      (act .design w (.run x)).copy c (act .design w (.run x)).shown s
    simp only [act]
    rw [es, co, sh]
    exact T.rows
  | refuse =>
    change ∀ e, head w.es = some e → e.taken = false at ok
    have any : (w.es.filter (!·.taken)).any (!·.settled) = w.es.any (!·.settled) := by
      rw [Bool.eq_iff_iff, List.any_eq_true, List.any_eq_true]
      constructor
      · rintro ⟨e, m, h⟩
        exact ⟨e, (List.mem_filter.1 m).1, h⟩
      · rintro ⟨e, m, h⟩
        have some_ : (w.es.find? (!·.settled)).isSome = true := List.find?_isSome.2 ⟨e, m, h⟩
        obtain ⟨a, q⟩ := Option.isSome_iff_exists.1 some_
        exact ⟨a, List.mem_filter.2 ⟨List.mem_of_find?_eq_some q, by simp [ok a q]⟩,
          List.find?_some (p := fun x : Entry R => !x.settled) q⟩
    simp only [act]
    have same : (w.never c s).es.any (!·.settled) = w.es.any (!·.settled) := any
    rw [same, show (w.never c s).wire = w.wire from rfl]
    split
    · exact ⟨c, s, rfl, ⟨T.mark, T.rows, fun _ _ _ h => by cases h⟩⟩
    · exact ⟨c, s, rfl, T⟩
  | reply => exact twin_settle I I' T ok
  | other x =>
    cases h : rowIn w.hist w.ver with
    | none =>
      have a : act .design w (.other x) = w := by simp [act, h]
      have b : act .design (w.never c s) (.other x) = w.never c s := by
        simp [act, World.never, h]
      rw [a, b]; exact ⟨c, s, rfl, T⟩
    | some r =>
      have a : act .design w (.other x) =
          { w with ver := w.ver + 1, hist := (w.ver + 1, x) :: w.hist } := by simp [act, h]
      have b : act .design (w.never c s) (.other x) =
          { w.never c s with ver := w.ver + 1, hist := (w.ver + 1, x) :: w.hist } := by
        simp [act, World.never, h]
      rw [a, b]; exact ⟨c, s, rfl, ⟨T.mark, T.rows, T.wired⟩⟩
  | tick => exact ⟨c, s, rfl, ⟨T.mark, T.rows, T.wired⟩⟩
  | land v =>
    simp only [act]
    change Steps _ (if w.through < v ∧ v ≤ w.ver then land .design (w.never c s) v false
      else w.never c s)
    split
    · rename_i h; exact twin_land I I' T v false h.2 (Nat.le_of_lt h.1)
    · exact ⟨c, s, rfl, T⟩
  | unsubscribe => exact ⟨c, s, rfl, ⟨T.mark, T.rows, T.wired⟩⟩
  | subscribe v =>
    simp only [act]
    change Steps _ (if w.live = false ∧ w.through ≤ v ∧ v ≤ w.ver then
      land .design { w.never c s with live := true } v true else w.never c s)
    split
    · rename_i h
      exact twin_land (w := { w with live := true }) (inv_live I true) (inv_live I' true)
        ⟨T.mark, T.rows, T.wired⟩ v true h.2.2 h.2.1
    · exact ⟨c, s, rfl, T⟩
  | cut => exact twin_cut I T

theorem steps_reshow {w w' : World R} (h : Steps w w') : Steps (reshow w) (reshow w') := by
  obtain ⟨c, s, rfl, T⟩ := h
  refine ⟨c, (reshow (w.never c s)).shown, ?_, ?_⟩
  · have a : ∀ x : World R, (reshow x).never c (reshow (w.never c s)).shown =
        x.never c (reshow (w.never c s)).shown := fun x => by unfold reshow; split <;> rfl
    rw [a]
    unfold reshow
    split <;> rfl
  refine ⟨?_, ?_, ?_⟩
  · rcases reshow_cases w with e | ⟨_, e⟩ <;> rw [e] <;> exact T.mark
  · have fixed : c = none → reshow (w.never c s) = w.never c s := fun h => by
      unfold reshow
      simp [World.never, h]
    have bare : reshow (w.never c s) = w.never c s → ∀ (_ : c = none) (y : Copy R),
        w.copy = some y → y.row? = (reshow (w.never c s)).shown ∧
          unheard (w.never c (reshow (w.never c s)).shown).es = false := fun q h y m => by
      rw [q]; exact T.rows.bare h y m
    rcases reshow_cases w with e | ⟨k, e⟩
    · rw [e]
      refine ⟨T.rows.like, fun h => bare (fixed h) h, fun h q => ?_⟩
      have nc : c = none := by
        cases hc : c with
        | none => rfl
        | some d =>
          obtain ⟨y, q, _⟩ := T.rows.like d hc
          rw [h] at q; cases q
      rw [fixed nc]
      exact T.rows.quiet h q
    · rw [e]
      exact ⟨T.rows.like, fun h => bare (fixed h) h, fun h => by
        change w.copy = none at h
        rw [h] at k; cases k⟩
  · rcases reshow_cases w with e | ⟨_, e⟩ <;> rw [e] <;> exact T.wired

theorem steps_step {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (I' : Inv (w.never c s)) (T : Twin w c s) (ev : Event R) (ok : Allowed w s ev) :
    Steps (step .design w ev) (step .design (w.never c s) ev) :=
  steps_reshow (steps_act I I' T ev ok)

/-- Every event of a trace is `Allowed` where it falls: `w` with the taken record, `n` without. -/
def Beside : World R → World R → List (Event R) → Prop
  | _, _, [] => True
  | w, n, e :: es => Allowed w n.shown e ∧ Beside (step .design w e) (step .design n e) es

/-- Both worlds, their invariants and what relates them. -/
structure Pair (w n : World R) : Prop where
  inv : Inv w
  never : Inv n
  eq : n = w.never n.copy n.shown
  twin : Twin w n.copy n.shown

theorem Pair.of_steps {w n : World R} (I : Inv w) (J : Inv n) (h : Steps w n) : Pair w n := by
  obtain ⟨c, s, eq, T⟩ := h
  have a : n.copy = c := by rw [eq]; rfl
  have b : n.shown = s := by rw [eq]; rfl
  exact ⟨I, J, by rw [a, b]; exact eq, by rw [a, b]; exact T⟩

theorem Pair.step {w n : World R} (P : Pair w n) (ev : Event R) (ok : Allowed w n.shown ev) :
    Pair (step .design w ev) (step .design n ev) := by
  have J : Inv (w.never n.copy n.shown) := P.eq ▸ P.never
  have h := steps_step P.inv J P.twin ev ok
  rw [← P.eq] at h
  exact .of_steps (inv_step P.inv ev) (inv_step P.never ev) h

theorem Pair.after {w n : World R} (P : Pair w n) (es : List (Event R)) (ok : Beside w n es) :
    Pair (after .design w es) (after .design n es) := by
  induction es generalizing w n with
  | nil => exact P
  | cons e es ih => exact ih (P.step e ok.1) ok.2

/-! ### Theorem 1 -/

/-- The world in which the newest record is the one to be taken back. -/
def markAs (w : World R) (f : Eff R) (next : Option R) : World R :=
  { commit w f next with es := w.es ++ [{ written f next with taken := true }] }

/-- `.write` and `.delete`, their record marked. -/
def mark (w : World R) (f : Eff R) : World R := markAs w f (w.shown.bind (onRow f))

/-- A commit of an edit or a delete on a shown row starts a pair of twins. -/
theorem twin_start {w : World R} (I : Inv w) (none_ : ∀ e ∈ w.es, e.taken = false) (f : Eff R)
    (next : Option R) (r : R) (sh : w.shown = some r) (nf : f ≠ .ins) :
    (markAs w f next).never w.copy w.shown = w ∧ Twin (markAs w f next) w.copy w.shown := by
  have fl : w.es.filter (!·.taken) = w.es :=
    List.filter_eq_self.2 (fun x m => by simp [none_ x m])
  have es : (markAs w f next).es.filter (!·.taken) = w.es := by
    change (w.es ++ [_]).filter _ = _
    rw [List.filter_append, fl]
    simp
  have ni : (written f next : Entry R).inserts = false := by
    cases f <;> first | rfl | exact absurd rfl nf
  have copy : (markAs w f next).copy =
      w.copy.or (if unheard w.es = true then none else some (.row none r)) := by
    simp only [markAs, commit, sh, unheard]; cases w.copy <;> rfl
  have new : unheard (markAs w f next).es = true := by
    simp [markAs, unheard, Entry.unanswered, Entry.touches, written]
  refine ⟨?_, ⟨fun x m k => ?_, ?_, fun v m e wi hd => ?_⟩⟩
  · unfold World.never
    rw [es]
    rfl
  · change x ∈ w.es ++ [_] at m
    rcases List.mem_append.1 m with m | m
    · rw [none_ x m] at k; cases k
    · obtain rfl := List.mem_singleton.1 m
      exact ⟨rfl, ni, rfl⟩
  · change Rows (markAs w f next).es ((markAs w f next).es.filter (!·.taken)) (markAs w f next).copy
      w.copy (markAs w f next).shown w.shown
    rw [es, copy]
    refine ⟨fun d h => ⟨d, by rw [h, Option.some_or], .refl _⟩, fun h d q => ?_,
      fun _ q => (by rw [new] at q; cases q)⟩
    rw [h, Option.none_or] at q
    split at q
    · cases q
    rename_i no
    cases q
    exact ⟨sh.symm, by simpa using no⟩
  · change w.wire = some _ at wi
    have q : head w.es = some e := head_snoc _ _ _ hd (I.asked (by rw [wi]; rfl))
    have un : e.settled = false := by
      have := List.find?_some (p := fun x : Entry R => !x.settled) q
      simpa using this
    have m := List.mem_of_find?_eq_some q
    refine ⟨none_ e m, fun te a b ha hb ne => ?_⟩
    have : unheard w.es = true :=
      List.any_eq_true.2 ⟨e, m, by simp [unanswered_of un te, te]⟩
    rw [copy, this] at ha
    simp only [↓reduceIte, Option.or_none] at ha
    exact absurd (Option.some.inj (ha.symm.trans hb)) ne

/-- The answer filing the taken record's refusal leaves the pair twins, the record in neither. -/
theorem twin_filed {w : World R} {c : Option (Copy R)} {s : Option R} (I : Inv w)
    (held : ∀ d, c = some d → stands (w.es.filter (!·.taken)) = true)
    (T : Twin w c s) (e : Entry R) (hd : head w.es = some e)
    (k : e.taken = true) (p : e.phase = .refused) (wi : w.wire = some .refused) :
    Twin (settle .design w) c s ∧
      (settle .design w).never c s = { w.never c s with wire := none } := by
  have dw : ∃ later, w.es.dropWhile Entry.settled = e :: later := by
    unfold head at hd
    obtain ⟨un, a, b, q, no⟩ := List.find?_eq_some_iff_append.1 hd
    refine ⟨b, ?_⟩
    rw [q, List.dropWhile_append_of_pos (fun x m => by simpa using no x m), List.dropWhile_cons]
    have : e.settled = false := by simpa using un
    simp [this]
  obtain ⟨later, dw⟩ := dw
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have A : At w front e later := ⟨es, fs, es', later_unsettled (es ▸ I.order) es'⟩
  have m := T.mark e A.emem k
  have te : e.touches = true := by simp [Entry.touches, m.1, p]
  have ni : e.inserts = false := m.2.1
  have fl : (front ++ later).filter (!·.taken) = w.es.filter (!·.taken) := by
    rw [es]; simp [List.filter_append, k]
  have M : Marked (front ++ later) := fun x q => T.mark x (A.mem q)
  obtain ⟨y, hy⟩ : ∃ y, w.copy = some y := by
    cases h : w.copy with
    | some y => exact ⟨y, rfl⟩
    | none => rw [A.head_inserts I h te] at ni; cases ni
  have done : ∀ (copy : Option (Copy R)) (shown : Option R),
      settle .design w = { w with wire := none, es := front ++ later, copy := copy,
                                  shown := shown } →
      Rows (front ++ later) ((front ++ later).filter (!·.taken)) copy c shown s →
      Twin (settle .design w) c s ∧
        (settle .design w).never c s = { w.never c s with wire := none } := by
    intro copy shown eq rows
    rw [eq]
    exact ⟨⟨M, rows, fun _ _ _ h => by cases h⟩, by simp only [World.never, fl]⟩
  have unfold_ : settle .design w =
      takeBack { w with wire := none } e (front ++ later) later := by
    unfold settle
    rw [wi, dw, tw]
    simp only [p]
  have some_ : e.eff.isNone = false := by
    cases h : e.eff with
    | none => rw [h] at m; cases m.1
    | some => rfl
  by_cases st : stands later = true
  · refine done w.copy w.shown ?_ ?_
    · rw [unfold_]
      simp [takeBack, some_, st, ni]
    · refine ⟨fun d h => ?_, fun h d q => ?_, fun h => (by rw [hy] at h; cases h)⟩
      · exact T.rows.like d h
      · obtain ⟨a, b⟩ := T.rows.bare h d q
        refine ⟨a, ?_⟩
        rw [fl]; exact b
  · have st : stands later = false := by simpa using st
    have none_ : stands (front ++ later) = false → ∀ z, (front ++ later).foldl advance z = z :=
      fun h z => flat_advance h z
    refine done (if stands (front ++ later) then w.copy else none)
      (advanced { w with wire := none, es := front ++ later }) ?_ ?_
    · rw [unfold_]
      simp [takeBack, some_, st]
    have adv : advanced { w with wire := none, es := front ++ later } =
        ((front ++ later).foldl advance y).row? := by simp [advanced, hy]
    rw [adv]
    refine ⟨fun d h => ?_, fun h d q => ?_, fun h q => ?_⟩
    · obtain ⟨z, hz, lk⟩ := T.rows.like d h
      have : stands (front ++ later) = true := by
        have h' := held d h
        rw [← fl] at h'
        exact stands_filter h'
      exact ⟨z, by rw [ite_eq_left this]; exact hz, lk⟩
    · split at q
      case isFalse => cases q
      obtain ⟨a, b⟩ := T.rows.bare h d q
      refine ⟨a, ?_⟩
      rw [fl]; exact b
    · split at h
      · rw [hy] at h; cases h
      rename_i no
      have no : stands (front ++ later) = false := by simpa using no
      rw [none_ no]
      cases hc : c with
      | some d =>
        have h' := held d hc
        rw [← fl] at h'
        rw [stands_filter h'] at no; cases no
      | none => exact (T.rows.bare hc y hy).1

/-! ### What the pair says -/

theorem release_sublist (w : World R) : (release .design w).es.Sublist w.es := by
  obtain ⟨es', _, q, h, _, _⟩ :=
    releaseFrom_ind (fun es _ => es.Sublist w.es)
      (fun e rest _ _ _ _ h => (List.sublist_cons_self e rest).trans h)
      w.es w (List.Sublist.refl _)
  rw [release, q]; exact h

def Unmarked (es : List (Entry R)) : Prop := ∀ e ∈ es, e.taken = false

theorem unmarked_head {front later : List (Entry R)} {e x : Entry R}
    (U : Unmarked (front ++ e :: later)) (same : x.taken = e.taken) :
    Unmarked (front ++ x :: later) := fun y m => by
  rcases List.mem_append.1 m with m | m
  · exact U y (List.mem_append_left _ m)
  rcases List.mem_cons.1 m with rfl | m
  · exact same.trans (U e (List.mem_append_right _ List.mem_cons_self))
  · exact U y (List.mem_append_right _ (List.mem_cons_of_mem _ m))

theorem unmarked_settle {w : World R} (U : Unmarked w.es) : Unmarked (settle .design w).es := by
  unfold settle
  split
  case h_2 => exact U
  rename_i reply e later wi dw
  obtain ⟨front, es, tw, _, _⟩ := split dw
  rw [tw]
  have drop : Unmarked (front ++ later) := fun x m => U x (by
    rw [es]
    rcases List.mem_append.1 m with m | m
    · exact List.mem_append_left _ m
    · exact List.mem_append_right _ (List.mem_cons_of_mem _ m))
  have put : ∀ p, Unmarked (front ++ { e with phase := p } :: later) := fun p =>
    unmarked_head (e := e) (by rw [es] at U; exact U) rfl
  cases reply with
  | applied v made =>
    simp only
    split
    · exact drop
    split
    · split <;> exact drop
    · simp only [reduceCtorEq, ↓reduceIte]
      exact fun x m => put _ x ((release_sublist _).subset m)
  | refused =>
    simp only
    split
    · exact put _
    · exact drop
    · unfold takeBack
      split
      · exact drop
      split <;> exact drop

theorem unmarked_act {w : World R} (U : Unmarked w.es) (ev : Event R) :
    Unmarked (act .design w ev).es := by
  have snoc : ∀ x : Entry R, x.taken = false → Unmarked (w.es ++ [x]) := fun x h y m => by
    rcases List.mem_append.1 m with m | m
    · exact U y m
    · obtain rfl := List.mem_singleton.1 m; exact h
  have rel : ∀ x : World R, x.es = w.es → Unmarked (release .design x).es := fun x h y m =>
    U y (h ▸ (release_sublist x).subset m)
  have page_ : ∀ (b : Bool) (v : Nat),
      ({ (if b then page .design w v else w) with through := v } : World R).es = w.es := fun b v =>
          by
    cases b <;> rfl
  cases ev with
  | insert r =>
    simp only [act]; split
    · exact snoc _ rfl
    · exact U
  | write f =>
    simp only [act]; split
    · exact snoc _ rfl
    · exact U
  | delete =>
    simp only [act]; split
    · exact snoc _ rfl
    · exact U
  | elsewhere => exact snoc _ rfl
  | run x =>
    have : (run w x).es = w.es := by
      simp only [run]
      repeat' split
      all_goals rfl
    exact fun y m => U y (this ▸ m)
  | refuse => simp only [act]; split <;> exact U
  | reply => exact unmarked_settle U
  | other x => simp only [act]; split <;> exact U
  | tick => exact U
  | land v =>
    simp only [act]; split
    · exact rel _ (page_ _ v)
    · exact U
  | unsubscribe => exact U
  | subscribe v =>
    simp only [act]; split
    · refine rel _ ?_
      split <;> rfl
    · exact U
  | cut =>
    have : (cut w).es = w.es.map cutEntry := by unfold cut; split <;> rfl
    intro y m
    change y ∈ (cut w).es at m
    rw [this] at m
    obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
    exact (cut_eff x).2.1.trans (U x xm)

theorem unmarked_step {w : World R} (U : Unmarked w.es) (ev : Event R) :
    Unmarked (step .design w ev).es := by
  have : (step .design w ev).es = (act .design w ev).es := by
    change (reshow (act .design w ev)).es = _
    unfold reshow; split <;> rfl
  rw [this]
  exact unmarked_act U ev

theorem unmarked_after (live : Bool) (row : Option R) (es : List (Event R)) :
    Unmarked (after .design (start live row) es).es := by
  have : ∀ w : World R, Unmarked w.es → Unmarked (after .design w es).es := by
    induction es with
    | nil => exact fun _ U => U
    | cons e es ih => exact fun w U => ih _ (unmarked_step U e)
  exact this _ (fun _ m => by cases m)

/-- A write the app commits, after any events, and its twin world that never made it. -/
theorem made_and_never (live : Bool) (row : Option R) (before : List (Event R)) (f : Eff R)
    (r : R) (nf : f ≠ .ins) :
    let n := after .design (start live row) before
    n.shown = some r → Pair (mark n f) n := by
  intro n sh
  unfold mark
  generalize n.shown.bind (onRow f) = next
  have J : Inv n := inv_after (inv_start live row) before
  have U := unmarked_after live row before
  obtain ⟨eq, T⟩ := twin_start J U f next r sh nf
  have a : n.never n.copy n.shown = n := by
    have : n.es.filter (!·.taken) = n.es := List.filter_eq_self.2 (fun x m => by simp [U x m])
    unfold World.never
    rw [this]
  have I : Inv (markAs n f next) := inv_commit J f next r sh nf true
  exact ⟨I, J, eq.symm, T⟩

theorem Pair.reshow {w n : World R} (P : Pair w n) : Pair (Copies.reshow w) n := by
  refine ⟨inv_reshow P.inv, P.never, ?_, ?_⟩
  · refine P.eq.trans ?_
    unfold Copies.reshow
    split <;> rfl
  rcases reshow_cases w with e | ⟨k, e⟩
  · rw [e]; exact P.twin
  rw [e]
  exact ⟨P.twin.mark, ⟨P.twin.rows.like, P.twin.rows.bare, fun h => by
    change w.copy = none at h
    rw [h] at k; cases k⟩, P.twin.wired⟩

/-- A refusal and the answer to it, on a world no answer is on its way to. -/
theorem refuse_reply {w : World R} (idle : w.wire = none)
    (some_ : w.es.any (!·.settled) = true) :
    after .design w [.refuse, .reply] =
      Copies.reshow (settle .design { w with wire := some .refused }) := by
  have a : act .design w .refuse = { w with wire := some .refused } := by
    simp [act, idle, some_]
  change Copies.reshow (settle .design (Copies.reshow (act .design w .refuse))) = _
  rw [a, reshow_settle]

/-- A refusal heard of the taken record changes its phase alone. -/
theorem heard {w n : World R} (P : Pair w n) (e : Entry R) (hd : head w.es = some e)
    (k : e.taken = true) (p : e.phase = .queued) (idle : w.wire = none) :
    let w' := after .design w [.refuse, .reply]
    Pair w' n ∧ head w'.es = some { e with phase := .refused } ∧ w'.wire = none := by
  have some_ : w.es.any (!·.settled) = true :=
    List.any_eq_true.2 ⟨e, List.mem_of_find?_eq_some hd,
      List.find?_some (p := fun x : Entry R => !x.settled) hd⟩
  have I1 : Inv { w with wire := some .refused } := inv_refuse P.inv idle some_
  have dw : ∃ later, w.es.dropWhile Entry.settled = e :: later := by
    unfold head at hd
    obtain ⟨un, a, b, q, no⟩ := List.find?_eq_some_iff_append.1 hd
    refine ⟨b, ?_⟩
    rw [q, List.dropWhile_append_of_pos (fun x m => by simpa using no x m), List.dropWhile_cons]
    have : e.settled = false := by simpa using un
    simp [this]
  obtain ⟨later, dw⟩ := dw
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have step2 : settle .design { w with wire := some .refused } =
      { w with es := front ++ { e with phase := .refused } :: later } := by
    simp only [settle, dw, tw, p]
    rw [← idle]
  have m := P.twin.mark e (List.mem_of_find?_eq_some hd) k
  have run : after .design w [.refuse, .reply] =
      { w with es := front ++ { e with phase := .refused } :: later } := by
    rw [refuse_reply idle some_, step2]
    have te : ({ e with phase := .refused } : Entry R).touches = true := by
      obtain ⟨g, hg⟩ := Option.isSome_iff_exists.1 m.1
      simp [Entry.touches, hg]
    have : appliedOnly (front ++ { e with phase := .refused } :: later) = false := by
      cases h : appliedOnly (front ++ { e with phase := .refused } :: later)
      · rfl
      have := unsettled_free h (List.mem_append_right _ List.mem_cons_self) rfl
      rw [te] at this; cases this
    simp [Copies.reshow, this]
  intro w'
  have q : w' = { w with es := front ++ { e with phase := .refused } :: later } := run
  rw [q]
  have te : ({ e with phase := .refused } : Entry R).touches = e.touches := by
    simp [Entry.touches, p]; rfl
  have pe : ({ e with phase := .refused } : Entry R).unanswered = e.unanswered := by
    simp [Entry.unanswered, p]
  have fl : (front ++ { e with phase := .refused } :: later).filter (!·.taken) =
      w.es.filter (!·.taken) := by
    rw [es]; simp [List.filter_append, k]
  have same : unheard (front ++ { e with phase := .refused } :: later) = unheard w.es := by
    rw [es]; simp [unheard, te, pe]
  have eq : n = ({ w with es := front ++ { e with phase := .refused } :: later } : World R).never
      n.copy n.shown := by
    refine P.eq.trans ?_
    simp only [World.never, fl]
  refine ⟨⟨?_, P.never, eq, ?_⟩, head_split fs rfl, idle⟩
  · have := inv_settle I1
    rwa [step2] at this
  refine ⟨fun x xm t => ?_, ?_, fun v made _ wi => by rw [idle] at wi; cases wi⟩
  · rcases List.mem_append.1 xm with xm | xm
    · exact P.twin.mark x (by rw [es]; exact List.mem_append_left _ xm) t
    rcases List.mem_cons.1 xm with rfl | xm
    · exact ⟨m.1, m.2.1, rfl⟩
    · exact P.twin.mark x (by
        rw [es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ xm)) t
  · change Rows (front ++ { e with phase := .refused } :: later)
      ((front ++ { e with phase := .refused } :: later).filter (!·.taken)) w.copy n.copy w.shown
      n.shown
    rw [fl]
    exact ⟨P.twin.rows.like, P.twin.rows.bare, fun h q => P.twin.rows.quiet h (same.symm.trans q)⟩

/-- **Theorem 1.** The answer that files the taken record's refusal leaves the never-made world what
it was, and the pair twins again. -/
theorem filed {w n : World R} (P : Pair w n) (e : Entry R) (hd : head w.es = some e)
    (k : e.taken = true) (p : e.phase = .refused) (idle : w.wire = none) :
    Pair (after .design w [.refuse, .reply]) n := by
  have some_ : w.es.any (!·.settled) = true :=
    List.any_eq_true.2 ⟨e, List.mem_of_find?_eq_some hd,
      List.find?_some (p := fun x : Entry R => !x.settled) hd⟩
  have I1 : Inv { w with wire := some .refused } := inv_refuse P.inv idle some_
  have T1 : Twin { w with wire := some .refused } n.copy n.shown :=
    ⟨P.twin.mark, P.twin.rows, fun _ _ _ h => by cases h⟩
  have held : ∀ d, n.copy = some d → stands (w.es.filter (!·.taken)) = true := fun d h => by
    have := P.never.held d h
    rw [P.eq] at this
    exact this
  obtain ⟨T2, eq⟩ := twin_filed (w := { w with wire := some .refused }) I1 held T1 e hd k p rfl
  have back : ({ w.never n.copy n.shown with wire := none } : World R) = n := by
    have : ({ w.never n.copy n.shown with wire := none } : World R) = w.never n.copy n.shown := by
      unfold World.never
      rw [idle]
    rw [this, ← P.eq]
  have eq : (settle .design { w with wire := some .refused }).never n.copy n.shown = n :=
    eq.trans back
  rw [refuse_reply idle some_]
  exact (Pair.of_steps (inv_settle I1) P.never ⟨_, _, eq.symm, T2⟩).reshow

/-- While no record stands on the row, the two worlds show the same. -/
theorem Pair.shown {w n : World R} (P : Pair w n) (st : stands w.es = false) :
    w.shown = n.shown := by
  have nc : w.copy = none := by
    cases h : w.copy with
    | none => rfl
    | some c => rw [P.inv.held c h] at st; cases st
  exact P.twin.rows.quiet nc (unheard_stands st)

/-- With nothing waiting on the row, what the never-made world's writes make of its copy. -/
def World.view (w : World R) : Option R := if w.copy.isSome then advanced w else w.shown

/-- **Theorem 1, at the answer.** With no record waiting behind the taken one, the row shows what
the never-made world's applied writes make of its copy. -/
theorem filed_shows {w n : World R} (P : Pair w n) (e : Entry R) (hd : head w.es = some e)
    (k : e.taken = true) (p : e.phase = .refused) (idle : w.wire = none)
    (alone : stands (w.es.dropWhile Entry.settled).tail = false) :
    (after .design w [.refuse, .reply]).shown = n.view := by
  have some_ : w.es.any (!·.settled) = true :=
    List.any_eq_true.2 ⟨e, List.mem_of_find?_eq_some hd,
      List.find?_some (p := fun x : Entry R => !x.settled) hd⟩
  have dw : ∃ later, w.es.dropWhile Entry.settled = e :: later := by
    unfold head at hd
    obtain ⟨un, a, b, q, no⟩ := List.find?_eq_some_iff_append.1 hd
    refine ⟨b, ?_⟩
    rw [q, List.dropWhile_append_of_pos (fun x m => by simpa using no x m), List.dropWhile_cons]
    have : e.settled = false := by simpa using un
    simp [this]
  obtain ⟨later, dw⟩ := dw
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have A : At w front e later := ⟨es, fs, es', later_unsettled (es ▸ P.inv.order) es'⟩
  have m := P.twin.mark e A.emem k
  have te : e.touches = true := by simp [Entry.touches, m.1, p]
  have ni : e.inserts = false := m.2.1
  have nes : n.es = w.es.filter (!·.taken) := by
    have := congrArg World.es P.eq
    exact this
  have fl : (front ++ later).filter (!·.taken) = n.es := by
    rw [nes, es]; simp [List.filter_append, k]
  have M : Marked (front ++ later) := fun x q => P.twin.mark x (A.mem q)
  have quiet : stands later = false := by rw [dw] at alone; exact alone
  obtain ⟨y, hy⟩ : ∃ y, w.copy = some y := by
    cases h : w.copy with
    | some y => exact ⟨y, rfl⟩
    | none => rw [A.head_inserts P.inv h te] at ni; cases ni
  have some' : e.eff.isNone = false := by
    cases h : e.eff with
    | none => rw [h] at m; cases m.1
    | some => rfl
  have run : (after .design w [.refuse, .reply]).shown =
      ((front ++ later).foldl advance y).row? := by
    rw [refuse_reply idle some_]
    have s : settle .design { w with wire := some .refused } =
        takeBack { w with wire := none } e (front ++ later) later := by
      unfold settle
      simp only [dw, tw, p]
    have shown : (settle .design { w with wire := some .refused }).shown =
        ((front ++ later).foldl advance y).row? := by
      rw [s]
      simp [takeBack, some', quiet, advanced, hy]
    have es_ : (settle .design { w with wire := some .refused }).es = front ++ later := by
      rw [s]
      simp [takeBack, some', quiet]
    have copy_ : ∀ z, (settle .design { w with wire := some .refused }).copy = some z → z = y := by
      intro z h
      rw [s] at h
      simp only [takeBack, some', quiet, Bool.false_eq_true, ↓reduceIte] at h
      split at h
      · exact Option.some.inj (h.symm.trans hy)
      · cases h
    rcases reshow_cases (settle .design { w with wire := some .refused }) with q | ⟨k', q⟩
    · rw [q]; exact shown
    · rw [q]
      obtain ⟨z, hz⟩ := Option.isSome_iff_exists.1 k'
      change advanced _ = _
      simp only [advanced, hz, es_, copy_ z hz, Option.bind_some]
  rw [run]
  unfold World.view advanced
  cases hc : n.copy with
  | some c =>
    obtain ⟨y', hy', lk⟩ := P.twin.rows.like c hc
    rw [hy] at hy'
    obtain rfl := Option.some.inj hy'
    simp only [Option.isSome_some, ↓reduceIte, Option.bind_some]
    rw [← fl, filter_advance M]
    exact (like_advance lk (fun ne x xm t v q =>
      older_owed P.inv (some c) y c hy rfl ne x (A.mem xm) t v q)).row
  | none =>
    simp only [Option.isSome_none, Bool.false_eq_true, ↓reduceIte]
    have row := (P.twin.rows.bare hc y hy).1
    rw [← row]
    have inserts : ∀ x ∈ front ++ later, x.touches = true → x.inserts = true := by
      intro x xm t
      rcases List.mem_append.1 xm with q | q
      · have keep : x.taken = false := by
          cases xk : x.taken
          · rfl
          have := (M x xm xk).2.2
          rw [A.front x q] at this; cases this
        have xn : x ∈ n.es := by
          rw [← fl]; exact List.mem_filter.2 ⟨xm, by simp [keep]⟩
        rcases P.never.bare hc x xn t with a | ⟨a, _⟩
        · exact a
        · have := unsettled_of_unanswered a
          rw [A.front x q] at this; cases this
      · rw [stands_false quiet x q] at t; cases t
    have keeps : ∀ (l : List (Entry R)), (∀ x ∈ l, x.touches = true → x.inserts = true) →
        ∀ z : Copy R, (l.foldl advance z).row? = z.row? := by
      intro l
      induction l with
      | nil => exact fun _ _ => rfl
      | cons x l ih =>
        intro all z
        rw [List.foldl_cons, ih (fun a am => all a (List.mem_cons_of_mem _ am))]
        unfold advance
        split
        case h_2 => rfl
        rename_i v f q r
        have t : x.touches = true := by simp [Entry.touches, q, r]
        have := inserts_eff (all x List.mem_cons_self t)
        rw [r] at this
        obtain rfl := Option.some.inj this
        split
        · rfl
        · cases z <;> rfl
    exact keeps _ inserts y

/-- **Theorem 1.** After any events, a write the app commits and the deployment refuses, with any
others on the row before and behind it in any phase: taken back, then any events, and whenever no
record stands on the row it shows what it would had the write never been made. -/
theorem taken_back (live : Bool) (row : Option R) (before mid rest : List (Event R)) (f : Eff R)
    (nf : f ≠ .ins) (r : R) :
    let n0 := after .design (start live row) before
    let w1 := after .design (mark n0 f) mid
    let n1 := after .design n0 mid
    let w2 := after .design w1 [.refuse, .reply]
    n0.shown = some r → Beside (mark n0 f) n0 mid →
      ∀ e, head w1.es = some e → e.taken = true → e.phase = .refused → w1.wire = none →
        Beside w2 n1 rest → stands (after .design w2 rest).es = false →
          (after .design w2 rest).shown = (after .design n1 rest).shown := by
  intro n0 w1 n1 w2 sh ok e hd k p idle ok' st
  have P := (made_and_never live row before f r nf sh).after mid ok
  exact ((filed P e hd k p idle).after rest ok').shown st

/-- A refused insert with nothing behind it leaves no row. One with a later write on it stays
`Unmade` under that write, and there is no world that made the later write without it. -/
theorem refused_insert {w : World R} (I : Inv w) (e : Entry R) (hd : head w.es = some e)
    (ins : e.inserts = true) (p : e.phase = .refused) (wi : w.wire = some .refused)
    (alone : stands (w.es.dropWhile Entry.settled).tail = false) :
    (settle .design w).shown = none ∧ (settle .design w).copy = none := by
  have dw : ∃ later, w.es.dropWhile Entry.settled = e :: later := by
    unfold head at hd
    obtain ⟨un, a, b, q, no⟩ := List.find?_eq_some_iff_append.1 hd
    refine ⟨b, ?_⟩
    rw [q, List.dropWhile_append_of_pos (fun x m => by simpa using no x m), List.dropWhile_cons]
    have : e.settled = false := by simpa using un
    simp [this]
  obtain ⟨later, dw⟩ := dw
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have A : At w front e later := ⟨es, fs, es', later_unsettled (es ▸ I.order) es'⟩
  have quiet : stands later = false := by rw [dw] at alone; exact alone
  have nc : w.copy = none := (A.unmade I ins (by simp [wi])).2.1
  have none_ : stands (front ++ later) = false := by
    unfold stands
    rw [List.any_eq_false]
    intro x m
    rcases List.mem_append.1 m with m | m
    · simp [A.born_first I ins x m]
    · simp [stands_false quiet x m]
  have some_ : e.eff.isNone = false := by rw [inserts_eff ins]; rfl
  unfold settle
  rw [wi, dw, tw]
  simp only [p]
  simp [takeBack, some_, quiet, none_, advanced, nc]

end Embedded.Copies
