import Embedded.Copies

namespace Embedded.Copies

variable {R : Type}

/-! ## The invariant -/

/-- Records are applied in commit order, so the applied ones lead the queue with rising versions. -/
def Before (a b : Entry R) : Prop :=
  ∀ y, b.phase = .applied y → ∃ x, a.phase = .applied x ∧ x < y

def head (es : List (Entry R)) : Option (Entry R) := es.find? (!·.settled)

def unheard (es : List (Entry R)) : Bool := es.any fun e => e.unanswered && e.touches

/-- What holds of the design between any two steps, and within a release. -/
structure Core (w : World R) : Prop where
  order : w.es.Pairwise Before
  one : w.es.Pairwise fun a b => ¬(a.inserts = true ∧ b.inserts = true)
  first : w.es.Pairwise fun a b => b.inserts = true → a.touches = false
  ran : ∀ e ∈ w.es, ∀ v, e.phase = .applied v → v ≤ w.ver
  wire : ∀ v m, w.wire = some (.applied v m) →
    v ≤ w.ver ∧ ∀ e ∈ w.es, ∀ x, e.phase = .applied x → x < v
  asked : w.wire.isSome = true → ∃ e, head w.es = some e
  through : w.through ≤ w.ver
  stamp : ∀ c, w.copy = some c → c.ver ≤ w.through
  hist : ∀ h ∈ w.hist, h.1 ≤ w.ver
  held : ∀ c, w.copy = some c → stands w.es = true
  image : ∀ e ∈ w.es, e.inserts = true → e.image.isSome = true
  owner : ∀ e ∈ w.es, e.inserts = true → w.mine = true
  bare : w.copy = none → ∀ e ∈ w.es, e.touches = true →
    e.inserts = true ∨ e.unanswered = true ∧ ∃ i ∈ w.es, i.inserts = true ∧ i.unanswered = true
  lone : w.copy = none → ∀ i ∈ w.es, i.inserts = true → i.touches = true →
    (∀ e ∈ w.es, e.touches = true → e.inserts = true) → w.shown = i.image
  born : ∀ i ∈ w.es, i.inserts = true → i.settled = false →
    (∀ h ∈ w.hist, h.2 = none) ∧ w.copy = none ∧ (i.phase = .cut → w.shown = none) ∨
      (∃ v, w.wire = some (.applied v true)) ∧ head w.es = some i
  known : w.carried = true → ∃ h ∈ w.hist, h.2.isSome = true
  listing : w.listed = true → w.carried = true
  kept : w.carried = true → stands w.es = true → w.copy.isSome = true

/-- `Core`, and no applied record the session has passed is still waiting. -/
structure Inv (w : World R) : Prop extends Core w where
  owed : ∀ e ∈ w.es, ∀ v, e.phase = .applied v → w.through < v

theorem inv_start (live : Bool) (row : Option R) : Inv (start live row) := by
  constructor
  constructor
  all_goals simp [start, stands, head]

/-! ## Entries -/

theorem touches_eff {e : Entry R} (h : e.touches = true) : e.eff.isSome = true := by
  simp only [Entry.touches, Bool.and_eq_true] at h; exact h.1

theorem inserts_eff {e : Entry R} (h : e.inserts = true) : e.eff = some .ins := by
  unfold Entry.inserts at h; split at h
  · assumption
  · cases h

theorem unanswered_of {e : Entry R} (s : e.settled = false) (t : e.touches = true) :
    e.unanswered = true := by
  cases p : e.phase <;> simp [Entry.settled, Entry.touches, Entry.unanswered, p] at s t ⊢

theorem unsettled_of_unanswered {e : Entry R} (h : e.unanswered = true) : e.settled = false := by
  cases p : e.phase <;> simp [Entry.settled, Entry.unanswered, p] at h ⊢

theorem settled_applied {e : Entry R} (h : e.settled = true) : ∃ v, e.phase = .applied v := by
  cases p : e.phase <;> simp [Entry.settled, p] at h ⊢

theorem touches_of {e : Entry R} (i : e.inserts = true) (p : e.unanswered = true) :
    e.touches = true := by
  cases q : e.phase <;> simp [Entry.touches, Entry.unanswered, inserts_eff i, q] at p ⊢

theorem cut_of {e : Entry R} (s : e.settled = false) (p : e.unanswered = false) :
    e.phase = .cut := by
  cases q : e.phase <;> simp [Entry.settled, Entry.unanswered, q] at s p ⊢

theorem stands_mem {es : List (Entry R)} {e : Entry R} (m : e ∈ es) (t : e.touches = true) :
    stands es = true := List.any_eq_true.2 ⟨e, m, t⟩

theorem stands_false {es : List (Entry R)} (h : stands es = false) :
    ∀ e ∈ es, e.touches = false := by
  intro e m
  cases t : e.touches
  · rfl
  · rw [stands_mem m t] at h; cases h

theorem head_append {es : List (Entry R)} {e x : Entry R} (h : head es = some e) :
    head (es ++ [x]) = some e := by
  unfold head at h ⊢; rw [List.find?_append, h]; rfl

theorem split {es later : List (Entry R)} {e : Entry R}
    (h : es.dropWhile Entry.settled = e :: later) :
    ∃ front, es = front ++ e :: later ∧ es.takeWhile Entry.settled = front ∧
      (∀ x ∈ front, x.settled = true) ∧ e.settled = false := by
  refine ⟨_, ?_, rfl, ?_, ?_⟩
  · rw [← h, List.takeWhile_append_dropWhile]
  · clear h
    induction es with
    | nil => simp
    | cons a es ih =>
      rw [List.takeWhile_cons]
      split
      · rename_i s
        intro x m
        rcases List.mem_cons.1 m with rfl | m
        · exact s
        · exact ih x m
      · simp
  · induction es with
    | nil => simp at h
    | cons a es ih =>
      rw [List.dropWhile_cons] at h
      split at h
      · exact ih h
      · rename_i s
        obtain ⟨rfl, _⟩ := List.cons.inj h
        simpa using s

theorem head_split {front later : List (Entry R)} {e : Entry R}
    (f : ∀ x ∈ front, x.settled = true) (s : e.settled = false) :
    head (front ++ e :: later) = some e := by
  unfold head
  rw [List.find?_append, List.find?_eq_none.2 (fun x m => by simp [f x m])]
  simp [s]

theorem later_unsettled {front later : List (Entry R)} {e : Entry R}
    (o : (front ++ e :: later).Pairwise Before) (s : e.settled = false) :
    ∀ b ∈ later, b.settled = false := by
  intro b m
  have h := (List.pairwise_cons.1 (List.pairwise_append.1 o).2.1).1 b m
  cases t : b.settled
  · rfl
  · obtain ⟨y, hy⟩ := settled_applied t
    obtain ⟨x, hx, _⟩ := h y hy
    simp [Entry.settled, hx] at s

/-! ## Release -/

def Ripe (w : World R) (e : Entry R) : Prop := ∃ v, e.phase = .applied v ∧ v ≤ w.through

theorem releaseFrom_ind (P : List (Entry R) → World R → Prop)
    (go : ∀ e rest (w : World R) v, e.phase = .applied v → v ≤ w.through → P (e :: rest) w →
      P rest (match e.eff with | some f => letGo .design w f v rest | none => w)) :
    ∀ es w, P es w → ∃ es' w', releaseFrom .design es w = { w' with es := es' } ∧ P es' w' ∧
      w'.through = w.through ∧ ∀ e r, es' = e :: r → ¬Ripe w e := by
  intro es
  induction es with
  | nil => exact fun w h => ⟨[], w, rfl, h, rfl, by simp⟩
  | cons e rest ih =>
    intro w h
    have stop : ¬Ripe w e → releaseFrom .design (e :: rest) w = { w with es := e :: rest } →
        ∃ es' w', releaseFrom .design (e :: rest) w = { w' with es := es' } ∧ P es' w' ∧
          w'.through = w.through ∧ ∀ a r, es' = a :: r → ¬Ripe w a :=
      fun n q => ⟨_, w, q, h, rfl, fun a r x => (List.cons.inj x).1 ▸ n⟩
    cases p : e.phase with
    | applied v =>
      by_cases le : v ≤ w.through
      · have n := go e rest w v p le h
        have t : (match e.eff with
            | some f => letGo .design w f v rest
            | none => w).through = w.through := by
          split
          · simp only [letGo]; split <;> rfl
          · rfl
        obtain ⟨es', w', q, pw, th, hd⟩ := ih _ n
        refine ⟨es', w', ?_, pw, th.trans t, fun a r x => ?_⟩
        · simp only [releaseFrom, p, ite_eq_left le]; exact q
        · have := hd a r x
          unfold Ripe at this ⊢
          rwa [t] at this
      · refine stop ?_ (by simp only [releaseFrom, p, ite_eq_right le])
        rintro ⟨x, hx, l⟩
        rw [p] at hx
        exact le (Phase.applied.inj hx ▸ l)
    | queued =>
      exact stop (by rintro ⟨x, hx, _⟩; rw [p] at hx; cases hx) (by simp only [releaseFrom, p])
    | refused =>
      exact stop (by rintro ⟨x, hx, _⟩; rw [p] at hx; cases hx) (by simp only [releaseFrom, p])
    | cut =>
      exact stop (by rintro ⟨x, hx, _⟩; rw [p] at hx; cases hx) (by simp only [releaseFrom, p])

/-- The release of one applied record keeps `Core`. -/
theorem core_letGo {w : World R} {e : Entry R} {rest : List (Entry R)} {v : Nat}
    (p : e.phase = .applied v) (le : v ≤ w.through) (C : Core { w with es := e :: rest }) :
    Core { (match e.eff with | some f => letGo .design w f v rest | none => w) with
           es := rest } := by
  have ne : e.unanswered = false := by simp [Entry.unanswered, p]
  have se : e.settled = true := by simp [Entry.settled, p]
  have sub : ∀ x ∈ rest, x ∈ e :: rest := fun x m => List.mem_cons_of_mem _ m
  have insRest : ∀ i ∈ e :: rest, i.unanswered = true → i ∈ rest := by
    intro i m h
    rcases List.mem_cons.1 m with rfl | m
    · rw [ne] at h; cases h
    · exact m
  have born' : ∀ i ∈ rest, i.inserts = true → i.settled = false →
      (∀ h ∈ w.hist, h.2 = none) ∧ w.copy = none ∧ (i.phase = .cut → w.shown = none) ∨
        (∃ v, w.wire = some (.applied v true)) ∧ head rest = some i := by
    intro i m a b
    have := C.born i (sub i m) a b
    simpa only [head, List.find?_cons, se, Bool.not_true] using this
  have asked' : w.wire.isSome = true → ∃ x, head rest = some x := by
    intro h
    have := C.asked h
    simpa only [head, List.find?_cons, se, Bool.not_true] using this
  cases he : e.eff with
  | none =>
    have nt : e.touches = false := by simp [Entry.touches, he]
    have st : stands (e :: rest) = stands rest := by simp [stands, nt]
    exact
      { order := C.order.tail, one := C.one.tail, first := C.first.tail
        ran := fun x m => C.ran x (sub x m)
        wire := fun a b h => ⟨(C.wire a b h).1, fun x m => (C.wire a b h).2 x (sub x m)⟩
        asked := asked', through := C.through, stamp := C.stamp, hist := C.hist
        held := fun c h => st ▸ C.held c h
        image := fun x m => C.image x (sub x m)
        owner := fun x m => C.owner x (sub x m)
        bare := fun h x m t => by
          rcases C.bare h x (sub x m) t with a | ⟨a, i, im, b, c⟩
          · exact .inl a
          · exact .inr ⟨a, i, insRest i im c, b, c⟩
        lone := fun h i m a t all => C.lone h i (sub i m) a t (fun x xm xt => by
          rcases List.mem_cons.1 xm with rfl | xm
          · rw [nt] at xt; cases xt
          · exact all x xm xt)
        born := born', known := C.known, listing := C.listing
        kept := fun a b => C.kept a (st ▸ b) }
  | some f =>
    have te : e.touches = true := by simp [Entry.touches, he, p]
    have all : stands (e :: rest) = true := stands_mem List.mem_cons_self te
    have stamp' : ∀ c, w.copy = some c →
        (if v ≤ c.ver then c
          else if (w.live && w.listed && Rule.design != .alwaysApply) ||
              Rule.design == .noThird then restamp w.through c
          else onCopy v f c).ver ≤ w.through := by
      intro c h
      have s := C.stamp c h
      change c.ver ≤ w.through at s
      split
      · exact s
      split
      · cases c <;> simp_all [restamp, Copy.ver]
      · cases c with
        | row a r =>
          simp only [onCopy]
          split <;> simpa [Copy.ver] using le
        | gone a l => exact s
        | unmade => exact s
    simp only [letGo]
    split
    · rename_i st
      refine
        { order := C.order.tail, one := C.one.tail, first := C.first.tail
          ran := fun x m => C.ran x (sub x m)
          wire := fun a b h => ⟨(C.wire a b h).1, fun x m => (C.wire a b h).2 x (sub x m)⟩
          asked := asked', through := C.through, stamp := ?_, hist := C.hist
          held := fun _ _ => st
          image := fun x m => C.image x (sub x m)
          owner := fun x m => C.owner x (sub x m)
          bare := ?_, lone := ?_, born := ?_, known := C.known, listing := C.listing
          kept := ?_ }
      · intro c h
        obtain ⟨c0, h0, rfl⟩ := Option.map_eq_some_iff.1 h
        exact stamp' c0 h0
      · intro h x m t
        replace h := Option.map_eq_none_iff.1 h
        rcases C.bare h x (sub x m) t with a | ⟨a, i, im, b, c⟩
        · exact .inl a
        · exact .inr ⟨a, i, insRest i im c, b, c⟩
      · intro h i m a t every
        replace h := Option.map_eq_none_iff.1 h
        have o := (List.pairwise_cons.1 C.one).1 i m
        have ei : e.inserts = false := by
          cases q : e.inserts
          · rfl
          · exact absurd ⟨q, a⟩ o
        have := (List.pairwise_cons.1 C.first).1 i m a
        rw [te] at this; cases this
      · intro i m a b
        rcases born' i m a b with ⟨x, y, z⟩ | z
        · exact .inl ⟨x, by simp [show w.copy = none from y], fun c => by
            simpa using z c⟩
        · exact .inr z
      · intro a _
        have := C.kept a all
        simpa using this
    · rename_i st
      have st : stands rest = false := by simpa using st
      refine
        { order := C.order.tail, one := C.one.tail, first := C.first.tail
          ran := fun x m => C.ran x (sub x m)
          wire := fun a b h => ⟨(C.wire a b h).1, fun x m => (C.wire a b h).2 x (sub x m)⟩
          asked := asked', through := C.through, stamp := by simp, hist := C.hist
          held := by simp
          image := fun x m => C.image x (sub x m)
          owner := fun x m => C.owner x (sub x m)
          bare := ?_, lone := ?_, born := ?_, known := C.known, listing := C.listing
          kept := fun _ h => by rw [st] at h; cases h }
      · intro _ x m t
        rw [stands_false st x m] at t; cases t
      · intro _ i m _ t
        rw [stands_false st i m] at t; cases t
      · intro i m a b
        rcases born' i m a b with ⟨x, y, z⟩ | z
        · refine .inl ⟨x, rfl, fun c => ?_⟩
          have y : w.copy = none := y
          have z : w.shown = none := z c
          simp [y, z]
        · exact .inr z

theorem inv_release {w : World R} (C : Core w) : Inv (release .design w) := by
  obtain ⟨es', w', q, C', th, hd⟩ :=
    releaseFrom_ind (fun es w => Core { w with es := es })
      (fun e rest w v p le C => core_letGo p le C) w.es w C
  rw [release, q]
  refine { toCore := C', owed := fun x m y h => ?_ }
  change w'.through < y
  rw [th]
  cases es' with
  | nil => simp at m
  | cons a r =>
    have n := hd a r rfl
    have o : (a :: r).Pairwise Before := C'.order
    rcases List.mem_cons.1 m with rfl | m
    · exact Nat.lt_of_not_le fun le => n ⟨y, h, le⟩
    · obtain ⟨z, hz, lt⟩ := (List.pairwise_cons.1 o).1 x m y h
      exact Nat.lt_trans (Nat.lt_of_not_le fun le => n ⟨z, hz, le⟩) lt



theorem flat_advance {es : List (Entry R)} (h : stands es = false) (c : Copy R) :
    es.foldl advance c = c := by
  have none := stands_false h
  clear h
  induction es with
  | nil => rfl
  | cons x es ih =>
    have : advance c x = c := by
      have t := none x List.mem_cons_self
      unfold advance
      split
      · rename_i v g p r
        simp [Entry.touches, p, r] at t
      · rfl
    rw [List.foldl_cons, this]
    exact ih (fun y m => none y (List.mem_cons_of_mem _ m))

theorem row_restamp (c : Copy R) (v : Nat) : (restamp v c).row? = c.row? := by
  cases c <;> rfl

/-! ## Every event keeps the invariant -/

theorem pairwise_snoc {α : Type} {P : α → α → Prop} {l : List α} {x : α} (h : l.Pairwise P)
    (n : ∀ a ∈ l, P a x) : (l ++ [x]).Pairwise P :=
  List.pairwise_append.2 ⟨h, List.pairwise_singleton _ _, fun a m b mb => by
    obtain rfl := List.mem_singleton.1 mb; exact n a m⟩

theorem asked_append {w : World R} (I : Inv w) (x : Entry R) :
    w.wire.isSome = true → ∃ e, head (w.es ++ [x]) = some e := fun h =>
  let ⟨e, q⟩ := I.asked h
  ⟨e, head_append q⟩

theorem unheard_insert {w : World R} (I : Inv w) (h : w.copy = none) (q : unheard w.es = true) :
    ∃ i ∈ w.es, i.inserts = true ∧ i.unanswered = true := by
  obtain ⟨e, m, pt⟩ := List.any_eq_true.1 q
  simp only [Bool.and_eq_true] at pt
  rcases I.bare h e m pt.2 with a | ⟨_, b⟩
  · exact ⟨e, m, a, pt.1⟩
  · exact b

/-- A commit of an edit or a delete on a shown row. -/
theorem inv_commit {w : World R} (I : Inv w) (f : Eff R) (next : Option R) (r : R)
    (sh : w.shown = some r) (nf : f ≠ .ins) (k : Bool) :
    Inv { commit w f next with es := w.es ++ [{ written f next with taken := k }] } := by
  generalize hx : ({ written f next with taken := k } : Entry R) = x
  have ni : x.inserts = false := by
    rw [← hx]; cases f <;> first | rfl | exact absurd rfl nf
  have te : x.touches = true := by rw [← hx]; rfl
  have pe : x.unanswered = true := by rw [← hx]; rfl
  have np : ∀ y, x.phase ≠ .applied y := fun y h => by rw [← hx] at h; cases h
  have st : stands (w.es ++ [x]) = true :=
    stands_mem (List.mem_append_right _ (List.mem_singleton_self _)) te
  have copy : (commit w f next).copy =
      match w.copy with
      | none => if unheard w.es then none else some (.row none r)
      | c => c := by
    simp only [commit, sh, unheard]; cases w.copy <;> rfl
  have none_ : (commit w f next).copy = none → w.copy = none ∧ unheard w.es = true := by
    rw [copy]
    cases w.copy with
    | some c => simp
    | none => simp only; split <;> simp_all
  refine { toCore := ?_, owed := ?_ }
  · refine
      { order := pairwise_snoc I.order (fun _ _ y h => absurd h (np y))
        one := pairwise_snoc I.one (fun a _ h => by rw [ni] at h; cases h.2)
        first := pairwise_snoc I.first (fun a _ h => by rw [ni] at h; cases h)
        ran := ?_, wire := ?_, asked := asked_append I _, through := I.through, stamp := ?_
        hist := I.hist, held := fun _ _ => st, image := ?_, owner := ?_, bare := ?_
        lone := ?_, born := ?_, known := I.known, listing := I.listing, kept := ?_ }
    · intro e m v h
      rcases List.mem_append.1 m with m | m
      · exact I.ran e m v h
      · obtain rfl := List.mem_singleton.1 m; exact absurd h (np _)
    · intro v m h
      refine ⟨(I.wire v m h).1, fun e em x p => ?_⟩
      rcases List.mem_append.1 em with em | em
      · exact (I.wire v m h).2 e em x p
      · obtain rfl := List.mem_singleton.1 em; exact absurd p (np _)
    · intro c h
      rw [copy] at h
      split at h
      · split at h
        · cases h
        · cases h; exact Nat.zero_le _
      · exact I.stamp c h
    · intro e m h
      rcases List.mem_append.1 m with m | m
      · exact I.image e m h
      · obtain rfl := List.mem_singleton.1 m; rw [ni] at h; cases h
    · intro e m h
      rcases List.mem_append.1 m with m | m
      · exact I.owner e m h
      · obtain rfl := List.mem_singleton.1 m; rw [ni] at h; cases h
    · intro h e m t
      obtain ⟨c, q⟩ := none_ h
      obtain ⟨i, im, a, b⟩ := unheard_insert I c q
      have ex : ∃ i ∈ (w.es ++ [x]), i.inserts = true ∧ i.unanswered = true :=
        ⟨i, List.mem_append_left _ im, a, b⟩
      rcases List.mem_append.1 m with m | m
      · rcases I.bare c e m t with a | ⟨a, _⟩
        · exact .inl a
        · exact .inr ⟨a, ex⟩
      · obtain rfl := List.mem_singleton.1 m
        exact .inr ⟨pe, ex⟩
    · intro _ i _ _ _ every
      have := every _ (List.mem_append_right _ (List.mem_singleton_self _)) te
      rw [ni] at this; cases this
    · intro i m a b
      rcases List.mem_append.1 m with m | m
      · rcases I.born i m a b with ⟨x, y, z⟩ | ⟨x, y⟩
        · cases p : i.unanswered with
          | false =>
            have := z (cut_of b p)
            rw [sh] at this; cases this
          | true =>
            have q : unheard w.es = true :=
              List.any_eq_true.2 ⟨i, m, by simp [p, touches_of a p]⟩
            refine .inl ⟨x, by rw [copy, y]; simp [q], fun c => ?_⟩
            simp [Entry.unanswered, c] at p
        · exact .inr ⟨x, head_append y⟩
      · obtain rfl := List.mem_singleton.1 m; rw [ni] at a; cases a
    · intro a _
      show (commit w f next).copy.isSome = true
      cases h : (commit w f next).copy with
      | some c => rfl
      | none =>
        obtain ⟨c, q⟩ := none_ h
        obtain ⟨i, im, x, y⟩ := unheard_insert I c q
        have old : stands w.es = true := stands_mem im (touches_of x y)
        have := I.kept a old
        rw [c] at this; cases this
  · intro e m v h
    rcases List.mem_append.1 m with m | m
    · exact I.owed e m v h
    · obtain rfl := List.mem_singleton.1 m; exact absurd h (np _)

theorem inv_insert {w : World R} (I : Inv w) (r : R) (nm : w.mine = false)
    (hn : w.hist.all (·.2.isNone) = true) (sn : w.shown = .none) (ns : stands w.es = false)
    (nc : w.copy = .none) :
    Inv { commit w .ins (some r) with mine := true } := by
  have none : ∀ h ∈ w.hist, h.2 = none := fun h m => by
    simpa using List.all_eq_true.1 hn h m
  have nc' : w.carried = false := by
    cases c : w.carried
    · rfl
    · obtain ⟨h, m, x⟩ := I.known c
      rw [none h m] at x; cases x
  have noins : ∀ e ∈ w.es, e.inserts = false := fun e m => by
    cases q : e.inserts
    · rfl
    · rw [I.owner e m q] at nm; cases nm
  have copy : (commit w .ins (some r)).copy = .none := by
    simp [commit, nc, sn]
  have te : (written .ins (some r) : Entry R).touches = true := rfl
  have st : stands (w.es ++ [written .ins (some r)]) = true :=
    stands_mem (List.mem_append_right _ (List.mem_singleton_self _)) te
  refine { toCore := ?_, owed := ?_ }
  · refine
      { order := pairwise_snoc I.order (fun _ _ y h => by cases h)
        one := pairwise_snoc I.one (fun a m h => by rw [noins a m] at h; cases h.1)
        first := pairwise_snoc I.first (fun a m _ => stands_false ns a m)
        ran := ?_, wire := ?_, asked := asked_append I _, through := I.through, stamp := ?_
        hist := I.hist, held := fun _ _ => st, image := ?_, owner := fun _ _ _ => rfl, bare := ?_
        lone := ?_, born := ?_, known := I.known, listing := I.listing, kept := ?_ }
    · intro e m v h
      rcases List.mem_append.1 m with m | m
      · exact I.ran e m v h
      · obtain rfl := List.mem_singleton.1 m; cases h
    · intro v m h
      refine ⟨(I.wire v m h).1, fun e em x p => ?_⟩
      rcases List.mem_append.1 em with em | em
      · exact (I.wire v m h).2 e em x p
      · obtain rfl := List.mem_singleton.1 em; cases p
    · intro c h
      rw [show ({ commit w .ins (some r) with mine := true } : World R).copy = .none from copy] at h
      cases h
    · intro e m h
      rcases List.mem_append.1 m with m | m
      · exact I.image e m h
      · obtain rfl := List.mem_singleton.1 m; rfl
    · intro _ e m t
      rcases List.mem_append.1 m with m | m
      · rw [stands_false ns e m] at t; cases t
      · obtain rfl := List.mem_singleton.1 m
        exact .inl rfl
    · intro _ i m a t _
      rcases List.mem_append.1 m with m | m
      · rw [noins i m] at a; cases a
      · obtain rfl := List.mem_singleton.1 m; rfl
    · intro i m a b
      rcases List.mem_append.1 m with m | m
      · rw [noins i m] at a; cases a
      · obtain rfl := List.mem_singleton.1 m
        exact .inl ⟨none, copy, fun c => by cases c⟩
    · intro a _
      change w.carried = true at a
      rw [nc'] at a; cases a
  · intro e m v h
    rcases List.mem_append.1 m with m | m
    · exact I.owed e m v h
    · obtain rfl := List.mem_singleton.1 m; cases h

theorem inv_elsewhere {w : World R} (I : Inv w) :
    Inv { w with es := w.es ++ [{ eff := .none }] } := by
  have ni : ({ eff := .none } : Entry R).inserts = false := rfl
  have nt : ({ eff := .none } : Entry R).touches = false := rfl
  have st : stands (w.es ++ [{ eff := .none }]) = stands w.es := by simp [stands, nt]
  have old : ∀ x ∈ w.es ++ [({ eff := .none } : Entry R)], x.touches = true → x ∈ w.es := by
    intro x m t
    rcases List.mem_append.1 m with m | m
    · exact m
    · obtain rfl := List.mem_singleton.1 m; rw [nt] at t; cases t
  have oldi : ∀ x ∈ w.es ++ [({ eff := .none } : Entry R)], x.inserts = true → x ∈ w.es := by
    intro x m t
    rcases List.mem_append.1 m with m | m
    · exact m
    · obtain rfl := List.mem_singleton.1 m; rw [ni] at t; cases t
  refine { toCore := ?_, owed := ?_ }
  · refine
      { order := pairwise_snoc I.order (fun _ _ y h => by cases h)
        one := pairwise_snoc I.one (fun a _ h => by rw [ni] at h; cases h.2)
        first := pairwise_snoc I.first (fun a _ h => by rw [ni] at h; cases h)
        ran := ?_, wire := ?_, asked := asked_append I _, through := I.through, stamp := I.stamp
        hist := I.hist, held := fun c h => st.trans (I.held c h)
        image := fun e m h => I.image e (oldi e m h) h
        owner := fun e m h => I.owner e (oldi e m h) h, bare := ?_
        lone := ?_, born := ?_, known := I.known, listing := I.listing
        kept := fun a b => I.kept a (st.symm.trans b) }
    · intro e m v h
      rcases List.mem_append.1 m with m | m
      · exact I.ran e m v h
      · obtain rfl := List.mem_singleton.1 m; cases h
    · intro v m h
      refine ⟨(I.wire v m h).1, fun e em x p => ?_⟩
      rcases List.mem_append.1 em with em | em
      · exact (I.wire v m h).2 e em x p
      · obtain rfl := List.mem_singleton.1 em; cases p
    · intro h e m t
      rcases I.bare h e (old e m t) t with a | ⟨a, i, im, b⟩
      · exact .inl a
      · exact .inr ⟨a, i, List.mem_append_left _ im, b⟩
    · intro h i m a t every
      exact I.lone h i (oldi i m a) a t (fun x xm => every x (List.mem_append_left _ xm))
    · intro i m a b
      rcases I.born i (oldi i m a) a b with x | ⟨x, y⟩
      · exact .inl x
      · exact .inr ⟨x, head_append y⟩
  · intro e m v h
    rcases List.mem_append.1 m with m | m
    · exact I.owed e m v h
    · obtain rfl := List.mem_singleton.1 m; cases h

theorem rowIn_mem {hist : List (Nat × Option R)} {v : Nat} {r : R}
    (h : rowIn hist v = .some r) : ∃ x ∈ hist, x.2 = .some r := by
  simp only [rowIn, Option.bind_eq_some_iff] at h
  obtain ⟨x, found, value⟩ := h
  exact ⟨x, List.mem_of_find?_eq_some found, value⟩

theorem inv_answered {w : World R} (I : Inv w) (made : Bool) (h' : List (Nat × Option R))
    (e : Entry R) (hd : head w.es = .some e) (idle : w.wire = .none)
    (past : ∀ h ∈ h', h.1 ≤ w.ver + 1)
    (more : ∀ h ∈ w.hist, h ∈ h')
    (inserted : ∀ i ∈ w.es, i.inserts = true → i.settled = false →
      (∀ h ∈ w.hist, h.2 = .none) → h' = w.hist ∨ made = true ∧ head w.es = .some i) :
    Inv { w with ver := w.ver + 1, hist := h', wire := .some (.applied (w.ver + 1) made) } := by
  refine { toCore := ?_, owed := I.owed }
  refine
    { order := I.order, one := I.one, first := I.first
      ran := fun e m v p => Nat.le_succ_of_le (I.ran e m v p)
      wire := fun v m h => ?_, asked := fun _ => ⟨e, hd⟩
      through := Nat.le_succ_of_le I.through, stamp := I.stamp, hist := past, held := I.held
      image := I.image, owner := I.owner, bare := I.bare, lone := I.lone, born := ?_
      known := fun c => let ⟨h, m, x⟩ := I.known c; ⟨h, more h m, x⟩
      listing := I.listing, kept := I.kept }
  · cases h
    exact ⟨Nat.le_refl _, fun e m x p => Nat.lt_succ_of_le (I.ran e m x p)⟩
  · intro i m a b
    rcases I.born i m a b with ⟨x, y, z⟩ | ⟨⟨v, wi⟩, _⟩
    · rcases inserted i m a b x with q | ⟨q, q'⟩
      · exact .inl ⟨q ▸ x, y, z⟩
      · exact .inr ⟨⟨w.ver + 1, by simp [q]⟩, q'⟩
    · rw [idle] at wi; cases wi

theorem one_insert {w : World R} (I : Inv w) {a b : Entry R} (ma : a ∈ w.es) (mb : b ∈ w.es)
    (ia : a.inserts = true) (ib : b.inserts = true) : a = b := by
  have one := I.one
  generalize w.es = l at one ma mb
  induction l with
  | nil => cases ma
  | cons x l ih =>
    obtain ⟨h, t⟩ := List.pairwise_cons.1 one
    rcases List.mem_cons.1 ma with e | m <;> rcases List.mem_cons.1 mb with f | n
    · rw [e, f]
    · exact absurd ⟨e ▸ ia, ib⟩ (h b n)
    · exact absurd ⟨f ▸ ib, ia⟩ (h a m)
    · exact ih t m n

theorem inv_run {w : World R} (I : Inv w) (x : Option (Option R)) : Inv (run w x) := by
  simp only [run]
  split
  case h_2 => exact I
  rename_i e idle hd
  change head w.es = .some e at hd
  have em : e ∈ w.es := List.mem_of_find?_eq_some hd
  have past : ∀ h ∈ w.hist, h.1 ≤ w.ver + 1 := fun h m => Nat.le_succ_of_le (I.hist h m)
  have cons : ∀ y : Option R, ∀ h ∈ (w.ver + 1, y) :: w.hist, h.1 ≤ w.ver + 1 := by
    intro y h m
    rcases List.mem_cons.1 m with rfl | m
    · exact Nat.le_refl _
    · exact past h m
  split
  · rename_i ins
    have only : ∀ i ∈ w.es, i.inserts = true → head w.es = .some i := fun i m a => by
      rw [one_insert I m em a ins]; exact hd
    split
    · exact inv_answered I true _ e hd idle (cons _) (fun _ m => List.mem_cons_of_mem _ m)
        (fun i m a _ _ => .inr ⟨rfl, only i m a⟩)
    · exact inv_answered I false _ e hd idle past (fun _ m => m) (fun _ _ _ _ _ => .inl rfl)
  · split
    · rename_i x y there _
      refine inv_answered I true _ e hd idle (cons _) (fun _ m => List.mem_cons_of_mem _ m)
        (fun _ _ _ _ none => ?_)
      obtain ⟨h, m, value⟩ := rowIn_mem ‹rowIn _ _ = .some _›
      rw [none h m] at value
      cases value
    · exact inv_answered I true _ e hd idle past (fun _ m => m) (fun _ _ _ _ _ => .inl rfl)

theorem inv_refuse {w : World R} (I : Inv w) (idle : w.wire = .none)
    (some_ : w.es.any (!·.settled) = true) : Inv { w with wire := .some .refused } := by
  refine { toCore := ?_, owed := I.owed }
  refine
    { order := I.order, one := I.one, first := I.first, ran := I.ran
      wire := fun v m h => (by cases h), asked := fun _ => ?_
      through := I.through, stamp := I.stamp, hist := I.hist, held := I.held
      image := I.image, owner := I.owner, bare := I.bare, lone := I.lone, born := ?_
      known := I.known, listing := I.listing, kept := I.kept }
  · exact Option.isSome_iff_exists.1 (List.find?_isSome.2 (List.any_eq_true.1 some_))
  · intro i m a b
    rcases I.born i m a b with x | ⟨⟨v, wi⟩, _⟩
    · exact .inl x
    · rw [idle] at wi; cases wi

/-- The deployment's version moves, with or without a change of the row. -/
theorem inv_moved {w : World R} (I : Inv w) (h' : List (Nat × Option R))
    (past : ∀ h ∈ h', h.1 ≤ w.ver + 1) (more : ∀ h ∈ w.hist, h ∈ h')
    (same : (∀ h ∈ w.hist, h.2 = .none) → h' = w.hist) :
    Inv { w with ver := w.ver + 1, hist := h' } := by
  refine { toCore := ?_, owed := I.owed }
  refine
    { order := I.order, one := I.one, first := I.first
      ran := fun e m v p => Nat.le_succ_of_le (I.ran e m v p)
      wire := fun v m h => ⟨Nat.le_succ_of_le (I.wire v m h).1, (I.wire v m h).2⟩
      asked := I.asked, through := Nat.le_succ_of_le I.through, stamp := I.stamp, hist := past
      held := I.held, image := I.image, owner := I.owner, bare := I.bare, lone := I.lone
      born := ?_, known := fun c => let ⟨h, m, x⟩ := I.known c; ⟨h, more h m, x⟩
      listing := I.listing, kept := I.kept }
  intro i m a b
  rcases I.born i m a b with ⟨x, y⟩ | x
  · exact .inl ⟨same x ▸ x, y⟩
  · exact .inr x

theorem inv_cut {w : World R} (I : Inv w) : Inv (cut w) := by
  have eff : ∀ e : Entry R, (cutEntry e).eff = e.eff := fun e => by
    simp only [cutEntry]; split <;> rfl
  have img : ∀ e : Entry R, (cutEntry e).image = e.image := fun e => by
    simp only [cutEntry]; split <;> rfl
  have ins : ∀ e : Entry R, (cutEntry e).inserts = e.inserts := fun e => by
    simp only [Entry.inserts, eff]
  have set : ∀ e : Entry R, (cutEntry e).settled = e.settled := fun e => by
    unfold cutEntry; split
    · rename_i p
      cases q : e.phase <;> simp [Entry.unanswered, q] at p <;> simp [Entry.settled, q]
    · rfl
  have app : ∀ e : Entry R, ∀ v, (cutEntry e).phase = .applied v ↔ e.phase = .applied v := by
    intro e v
    unfold cutEntry; split
    · rename_i p
      cases q : e.phase <;> simp [Entry.unanswered, q] at p ⊢
    · rfl
  have pend : ∀ e : Entry R, (cutEntry e).unanswered = false := fun e => by
    unfold cutEntry; split
    · rfl
    · rename_i p; simpa using p
  have touch : ∀ e : Entry R, (cutEntry e).touches = true → e.touches = true ∧ e.unanswered = false
      ∧ cutEntry e = e := by
    intro e t
    unfold cutEntry at t ⊢; split
    · rename_i p
      rw [ite_eq_left p] at t
      simp [Entry.touches] at t
    · rename_i p
      rw [ite_eq_right p] at t
      exact ⟨t, by simpa using p, rfl⟩
  have st : stands (w.es.map cutEntry) = true → stands w.es = true := by
    intro h
    obtain ⟨x, m, t⟩ := List.any_eq_true.1 h
    obtain ⟨e, em, rfl⟩ := List.mem_map.1 m
    exact stands_mem em (touch e t).1
  have hd : ∀ i, head w.es = .some i → head (w.es.map cutEntry) = .some (cutEntry i) := by
    intro i h
    unfold head at h ⊢
    rw [List.find?_map]
    have : ((fun e : Entry R => !e.settled) ∘ cutEntry) = fun e => !e.settled := by
      funext e; simp [set]
    rw [this, h]; rfl
  have base : ∀ (shown : Option R) (copy : Option (Copy R)),
      (∀ c, copy = .some c → w.copy = .some c ∧ stands (w.es.map cutEntry) = true) →
      (copy = .none → ∀ e ∈ w.es.map cutEntry, e.touches = true → e.inserts = true) →
      (copy = .none → ∀ i ∈ w.es.map cutEntry, i.inserts = true → i.touches = true →
        shown = i.image) →
      (∀ i ∈ w.es, i.inserts = true → i.settled = false → (∀ h ∈ w.hist, h.2 = .none) →
        w.copy = .none → (i.phase = .cut → w.shown = .none) → copy = .none ∧ shown = .none) →
      (w.carried = true → stands (w.es.map cutEntry) = true → copy.isSome = true) →
      Inv { w with es := w.es.map cutEntry, shown := shown, copy := copy } := by
    intro shown copy c1 c2 c3 c4 c5
    refine { toCore := ?_, owed := ?_ }
    · refine
        { order := List.pairwise_map.2 (I.order.imp fun h y p => ?_)
          one := List.pairwise_map.2 (I.one.imp fun h => by rw [ins, ins]; exact h)
          first := List.pairwise_map.2 (I.first.imp fun h p => ?_)
          ran := ?_, wire := ?_, asked := ?_, through := I.through
          stamp := fun c h => I.stamp c (c1 c h).1, hist := I.hist
          held := fun c h => (c1 c h).2, image := ?_, owner := ?_
          bare := fun h e m t => .inl (c2 h e m t)
          lone := fun h i m a t _ => c3 h i m a t, born := ?_, known := I.known
          listing := I.listing, kept := c5 }
      · obtain ⟨x, q, l⟩ := h y ((app _ _).1 p)
        exact ⟨x, (app _ _).2 q, l⟩
      · rename_i a b
        rw [ins] at p
        cases t : (cutEntry a).touches
        · rfl
        · have := (touch a t).1
          rw [h p] at this
          cases this
      · intro e m v p
        obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
        exact I.ran x xm v ((app _ _).1 p)
      · intro v m h
        refine ⟨(I.wire v m h).1, fun e em x p => ?_⟩
        obtain ⟨a, am, rfl⟩ := List.mem_map.1 em
        exact (I.wire v m h).2 a am x ((app _ _).1 p)
      · intro h
        obtain ⟨e, q⟩ := I.asked h
        exact ⟨_, hd e q⟩
      · intro e m h
        obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
        rw [img]; exact I.image x xm (by rwa [ins] at h)
      · intro e m h
        obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
        exact I.owner x xm (by rwa [ins] at h)
      · intro i m a b
        obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
        rw [ins] at a
        rw [set] at b
        rcases I.born x xm a b with ⟨p, q, z⟩ | ⟨p, q⟩
        · obtain ⟨r, s'⟩ := c4 x xm a b p q z
          exact .inl ⟨p, r, fun _ => s'⟩
        · exact .inr ⟨p, hd x q⟩
    · intro e m v p
      obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
      exact I.owed x xm v ((app _ _).1 p)
  unfold cut
  cases hc : w.copy with
  | some c =>
    simp only
    refine base _ _ (fun d h => ?_) (fun h e m t => ?_) (fun h i m _ t => ?_)
      (fun _ _ _ _ _ q _ => (by rw [hc] at q; cases q)) (fun _ h => by simp [h])
    · split at h
      · exact ⟨hc ▸ h, by assumption⟩
      · cases h
    · split at h
      · cases h
      · rename_i no; exact absurd (stands_mem m t) no
    · split at h
      · cases h
      · rename_i no; exact absurd (stands_mem m t) no
  | none =>
    simp only
    have kept : w.carried = true → stands (w.es.map cutEntry) = true → w.copy.isSome = true :=
      fun a b => I.kept a (st b)
    have := base (if w.es.any (fun e => e.inserts && e.unanswered) then .none else w.shown) .none
      (fun d h => (by cases h)) (fun _ e m t => ?_) (fun _ i m a t => ?_)
      (fun i m a b _ _ z => ⟨rfl, ?_⟩) (hc ▸ kept)
    · exact this
    · obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
      obtain ⟨t, p, q⟩ := touch x t
      rw [q]
      rcases I.bare hc x xm t with a | ⟨a, _⟩
      · exact a
      · rw [p] at a; cases a
    · obtain ⟨x, xm, rfl⟩ := List.mem_map.1 m
      obtain ⟨t, p, q⟩ := touch x t
      rw [q] at a ⊢
      have no : w.es.any (fun e => e.inserts && e.unanswered) = false := by
        rw [List.any_eq_false]
        intro y ym h
        simp only [Bool.and_eq_true] at h
        rw [one_insert I ym xm h.1 a, p] at h
        cases h.2
      simp only [no, Bool.false_eq_true, ↓reduceIte]
      refine I.lone hc x xm a t (fun y ym ty => ?_)
      rcases I.bare hc y ym ty with b | ⟨_, z, zm, b, c⟩
      · exact b
      · rw [one_insert I zm xm b a, p] at c; cases c
    · split
      · rfl
      · rename_i no
        have p : i.unanswered = false := by
          cases p : i.unanswered
          · rfl
          · exact absurd (List.any_eq_true.2 ⟨i, m, by simp [a, p]⟩) no
        exact z (cut_of b p)

/-- The queue with its oldest unapplied record `e`. -/
structure At (w : World R) (front : List (Entry R)) (e : Entry R) (later : List (Entry R)) :
    Prop where
  es : w.es = front ++ e :: later
  front : ∀ x ∈ front, x.settled = true
  head : e.settled = false
  later : ∀ x ∈ later, x.settled = false

theorem At.mem {w : World R} {f l : List (Entry R)} {e x : Entry R} (A : At w f e l)
    (m : x ∈ f ++ l) : x ∈ w.es := by
  rw [A.es]
  rcases List.mem_append.1 m with m | m
  · exact List.mem_append_left _ m
  · exact List.mem_append_right _ (List.mem_cons_of_mem _ m)

theorem At.sub {w : World R} {f l : List (Entry R)} {e : Entry R} (A : At w f e l) :
    (f ++ l).Sublist w.es := by
  rw [A.es]; exact (List.sublist_cons_self _ _).append_left _

theorem At.emem {w : World R} {f l : List (Entry R)} {e : Entry R} (A : At w f e l) : e ∈ w.es := by
  rw [A.es]; exact List.mem_append_right _ List.mem_cons_self

theorem At.cases {w : World R} {f l : List (Entry R)} {e x : Entry R} (A : At w f e l)
    (m : x ∈ w.es) : x ∈ f ++ l ∨ x = e := by
  rw [A.es] at m
  rcases List.mem_append.1 m with m | m
  · exact .inl (List.mem_append_left _ m)
  rcases List.mem_cons.1 m with rfl | m
  · exact .inr rfl
  · exact .inl (List.mem_append_right _ m)

theorem At.alone {w : World R} {f l : List (Entry R)} {e x : Entry R} (I : Inv w) (A : At w f e l)
    (ei : e.inserts = true) (m : x ∈ f ++ l) : x.inserts = false := by
  cases xi : x.inserts
  · rfl
  have one := I.one
  rw [A.es, List.pairwise_append, List.pairwise_cons] at one
  obtain ⟨_, ⟨after, _⟩, before⟩ := one
  rcases List.mem_append.1 m with m | m
  · exact absurd ⟨xi, ei⟩ (before x m e List.mem_cons_self)
  · exact absurd ⟨ei, xi⟩ (after x m)

/-- Nothing ahead of an insert touches the row. -/
theorem At.born_first {w : World R} {f l : List (Entry R)} {e : Entry R} (I : Inv w)
    (A : At w f e l) (ei : e.inserts = true) : ∀ x ∈ f, x.touches = false := by
  have first := I.first
  rw [A.es, List.pairwise_append] at first
  exact fun x m => first.2.2 x m e List.mem_cons_self ei

/-- A record that touches the row ahead of a later insert does not exist. -/
theorem At.no_later_insert {w : World R} {f l : List (Entry R)} {e x : Entry R} (I : Inv w)
    (A : At w f e l) (t : e.touches = true) (m : x ∈ l) : x.inserts = false := by
  have first := I.first
  rw [A.es, List.pairwise_append, List.pairwise_cons] at first
  cases xi : x.inserts
  · rfl
  rw [first.2.1.1 x m xi] at t; cases t

/-- Without a copy, a record on the row that inserts nothing has its insert behind it in the queue's
own order, so the oldest unapplied record on the row is the insert. -/
theorem At.head_inserts {w : World R} {f l : List (Entry R)} {e : Entry R} (I : Inv w)
    (A : At w f e l) (nc : w.copy = .none) (t : e.touches = true) : e.inserts = true := by
  rcases I.bare nc e A.emem t with a | ⟨_, i, im, a, b⟩
  · exact a
  rcases A.cases im with m | rfl
  · rcases List.mem_append.1 m with m | m
    · have := A.front i m
      rw [unsettled_of_unanswered b] at this; cases this
    · rw [A.no_later_insert I t m] at a; cases a
  · exact a

/-- The head record leaves the queue with its answer. -/
theorem inv_drop {w : World R} {f l : List (Entry R)} {e : Entry R} (I : Inv w) (A : At w f e l)
    (copy : Option (Copy R)) (shown : Option R)
    (stamp : ∀ c, copy = .some c → c.ver ≤ w.through)
    (held : ∀ c, copy = .some c → stands (f ++ l) = true)
    (bare : copy = .none → ∀ x ∈ f ++ l, x.touches = true →
      x.inserts = true ∨ x.unanswered = true ∧ ∃ i ∈ f ++ l, i.inserts = true ∧ i.unanswered = true)
    (lone : copy = .none → ∀ i ∈ f ++ l, i.inserts = true → i.touches = true →
      (∀ x ∈ f ++ l, x.touches = true → x.inserts = true) → shown = i.image)
    (born : ∀ i ∈ f ++ l, i.inserts = true → i.settled = false →
      (∀ h ∈ w.hist, h.2 = .none) ∧ copy = .none ∧ (i.phase = .cut → shown = .none))
    (kept : w.carried = true → stands (f ++ l) = true → copy.isSome = true) :
    Inv { w with wire := .none, es := f ++ l, copy := copy, shown := shown } := by
  refine { toCore := ?_, owed := fun x m => I.owed x (A.mem m) }
  exact
    { order := I.order.sublist A.sub, one := I.one.sublist A.sub, first := I.first.sublist A.sub
      ran := fun x m => I.ran x (A.mem m)
      wire := fun _ _ h => (by cases h), asked := fun h => (by cases h)
      through := I.through, stamp := stamp, hist := I.hist, held := held
      image := fun x m => I.image x (A.mem m), owner := fun x m => I.owner x (A.mem m)
      bare := bare, lone := lone, born := fun i m a b => .inl (born i m a b)
      known := I.known, listing := I.listing, kept := kept }

/-- The born clause of an insert that outlives the answer of the record ahead of it. -/
theorem At.born_later {w : World R} {f l : List (Entry R)} {e i : Entry R} (I : Inv w)
    (A : At w f e l) (m : i ∈ f ++ l) (a : i.inserts = true) (b : i.settled = false) :
    (∀ h ∈ w.hist, h.2 = .none) ∧ w.copy = .none ∧ (i.phase = .cut → w.shown = .none) := by
  rcases I.born i (A.mem m) a b with x | ⟨_, hd⟩
  · exact x
  rw [A.es, head_split A.front A.head] at hd
  obtain rfl : e = i := Option.some.inj hd
  rw [A.alone I a m] at a; cases a

/-- The head's answer refuses it, or finds its insert unmade: nothing of the row was made. -/
theorem At.unmade {w : World R} {f l : List (Entry R)} {e : Entry R} (I : Inv w)
    (A : At w f e l) (ei : e.inserts = true)
    (no : ∀ v, w.wire ≠ .some (.applied v true)) :
    (∀ h ∈ w.hist, h.2 = .none) ∧ w.copy = .none ∧ (e.phase = .cut → w.shown = .none) ∧
      w.carried = false := by
  rcases I.born e A.emem ei A.head with ⟨x, y, z⟩ | ⟨⟨v, wi⟩, _⟩
  · refine ⟨x, y, z, ?_⟩
    cases c : w.carried
    · rfl
    · obtain ⟨h, m, q⟩ := I.known c
      rw [x h m] at q; cases q
  · exact absurd wi (no v)

theorem inv_takeBack {w : World R} {f l : List (Entry R)} {e : Entry R} (I : Inv w) (A : At w f e l)
    (refused : w.wire = .some .refused) (live : e.touches = e.eff.isSome) :
    Inv (takeBack { w with wire := .none } e (f ++ l) l) := by
  have insMade : e.inserts = true → (∀ h ∈ w.hist, h.2 = .none) ∧ w.copy = .none :=
    fun ei => by
      have := A.unmade I ei (by simp [refused])
      exact ⟨this.1, this.2.1⟩
  unfold takeBack
  split
  · rename_i no
    have ne : e.eff = .none := by simpa using no
    have nt : e.touches = false := by simp [live, ne]
    have ni : e.inserts = false := by simp [Entry.inserts, ne]
    have st : stands w.es = stands (f ++ l) := by simp [A.es, stands, nt]
    refine inv_drop I A w.copy w.shown I.stamp (fun c h => st ▸ I.held c h) (fun nc x m t => ?_)
      (fun nc i m a t every => ?_) (fun i m a b => A.born_later I m a b)
      (fun a b => I.kept a (st.trans b))
    · rcases I.bare nc x (A.mem m) t with a | ⟨a, i, im, b, c⟩
      · exact .inl a
      rcases A.cases im with q | rfl
      · exact .inr ⟨a, i, q, b, c⟩
      · rw [ni] at b; cases b
    · refine I.lone nc i (A.mem m) a t (fun x xm xt => ?_)
      rcases A.cases xm with q | rfl
      · exact every x q xt
      · rw [nt] at xt; cases xt
  rename_i some_
  have te : e.touches = true := by
    rw [live]
    cases h : e.eff <;> simp [h] at some_ ⊢
  have all : stands w.es = true := stands_mem A.emem te
  split
  · rename_i st
    have stl : stands (f ++ l) = true := by
      simp only [stands, List.any_append, Bool.or_eq_true]
      exact .inr st
    cases ei : e.inserts
    · have some' : w.copy.isSome = true := by
        cases nc : w.copy with
        | some c => rfl
        | none => rw [A.head_inserts I nc te] at ei; cases ei
      refine inv_drop I A w.copy w.shown I.stamp (fun _ _ => stl) (fun nc => ?_) (fun nc => ?_)
        (fun i m a b => A.born_later I m a b) (fun _ _ => some')
      · rw [nc] at some'; cases some'
      · rw [nc] at some'; cases some'
    · simp only [↓reduceIte]
      refine inv_drop I A (.some .unmade) w.shown (fun c h => ?_) (fun _ _ => stl)
        (fun h => (by cases h)) (fun h => (by cases h)) (fun i m a b => ?_) (fun _ _ => rfl)
      · cases h; exact Nat.zero_le _
      · rw [A.alone I ei m] at a; cases a
  · rename_i st
    have stl : stands l = false := by simpa using st
    have split_ : stands (f ++ l) = stands f := by
      have : l.any Entry.touches = false := stl
      simp [stands, List.any_append, this]
    refine inv_drop I A (if stands (f ++ l) then w.copy else .none)
      (advanced { w with wire := .none, es := f ++ l }) (fun c h => ?_) (fun c h => ?_)
      (fun nc x m t => ?_) (fun nc i m a t every => ?_) (fun i m a b => ?_) (fun a b => ?_)
    · split at h
      · exact I.stamp c h
      · cases h
    · split at h
      · assumption
      · cases h
    · rcases List.mem_append.1 m with q | q
      · have nc' : w.copy = .none := by
          rw [ite_eq_left (stands_mem m t)] at nc; exact nc
        rcases I.bare nc' x (A.mem m) t with a | ⟨a, _⟩
        · exact .inl a
        · have := unsettled_of_unanswered a
          rw [A.front x q] at this; cases this
      · rw [stands_false stl x q] at t; cases t
    · have q : i ∈ f := by
        rcases List.mem_append.1 m with q | q
        · exact q
        · rw [stands_false stl i q] at t; cases t
      have nc' : w.copy = .none := by
        rw [ite_eq_left (stands_mem m t)] at nc; exact nc
      cases ei : e.inserts
      · rw [A.head_inserts I nc' te] at ei; cases ei
      · rw [A.born_first I ei i q] at t; cases t
    · cases ei : e.inserts
      · have := A.born_later I m a b
        refine ⟨this.1, by simp [this.2.1], fun c => ?_⟩
        rcases List.mem_append.1 m with q | q
        · rw [A.front i q] at b; cases b
        have nc := this.2.1
        rw [A.head_inserts I nc te] at ei; cases ei
      · rw [A.alone I ei m] at a; cases a
    · have some' : w.copy.isSome = true := I.kept a all
      rw [ite_eq_left b]; exact some'

/-- The answer of an applied push, before the release it calls. -/
theorem core_applied {w : World R} {front later : List (Entry R)} {e : Entry R} {v : Nat}
    {made : Bool} (I : Inv w) (A : At w front e later) (wi : w.wire = .some (.applied v made))
    (te : e.touches = e.eff.isSome) :
    Core { w with
      wire := .none, es := front ++ { e with phase := .applied v } :: later,
      copy := if (e.inserts && stands later && w.copy.isNone) = true
        then e.image.map (Copy.row .none) else w.copy } := by
  have es' := A.head
  have bound := I.wire v made wi
  have vt : ∀ x ∈ front, ∀ y, x.phase = .applied y → y < v :=
    fun x m => bound.2 x (by rw [A.es]; exact List.mem_append_left _ m)
  have te' : ({ e with phase := .applied v } : Entry R).touches = e.touches := by
    rw [te]; exact Bool.and_true _
  have st : stands (front ++ { e with phase := .applied v } :: later) = stands w.es := by
    simp [A.es, stands, te']
  have eins : ({ e with phase := .applied v } : Entry R).inserts = e.inserts := rfl
  have mem : ∀ x ∈ front ++ { e with phase := .applied v } :: later,
      x ∈ front ∨ x = { e with phase := .applied v } ∨ x ∈ later := by
    intro x m
    rcases List.mem_append.1 m with m | m
    · exact .inl m
    · exact .inr (List.mem_cons.1 m)
  have old : ∀ x ∈ front ++ { e with phase := .applied v } :: later,
      ∃ y ∈ w.es, y.inserts = x.inserts ∧ y.touches = x.touches ∧ y.image = x.image := by
    intro x m
    rcases mem x m with m | rfl | m
    · exact ⟨x, by rw [A.es]; exact List.mem_append_left _ m, rfl, rfl, rfl⟩
    · exact ⟨e, A.emem, rfl, te'.symm, rfl⟩
    · exact ⟨x, by rw [A.es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m), rfl,
        rfl, rfl⟩
  have pair : ∀ {P : Entry R → Entry R → Prop}, w.es.Pairwise P →
      (∀ x ∈ front, P x e → P x { e with phase := .applied v }) →
      (∀ x ∈ later, P e x → P { e with phase := .applied v } x) →
      (front ++ { e with phase := .applied v } :: later).Pairwise P := by
    intro P h p q
    rw [A.es, List.pairwise_append, List.pairwise_cons] at h
    obtain ⟨hf, ⟨he, hl⟩, hb⟩ := h
    rw [List.pairwise_append, List.pairwise_cons]
    refine ⟨hf, ⟨fun x m => q x m (he x m), hl⟩, fun x m y ym => ?_⟩
    rcases List.mem_cons.1 ym with rfl | ym
    · exact p x m (hb x m e List.mem_cons_self)
    · exact hb x m y (List.mem_cons_of_mem _ ym)
  have imageCopy : ∀ c, (if (e.inserts && stands later && w.copy.isNone) = true
      then e.image.map (Copy.row .none) else w.copy) = .some c →
      w.copy = .some c ∨ (c.ver = 0 ∧ e.inserts = true ∧ stands later = true) := by
    intro c h
    split at h
    · rename_i cond
      simp only [Bool.and_eq_true] at cond
      obtain ⟨r, _, rfl⟩ := Option.map_eq_some_iff.1 h
      exact .inr ⟨rfl, cond.1.1, cond.1.2⟩
    · exact .inl h
  have noCopy : (if (e.inserts && stands later && w.copy.isNone) = true
      then e.image.map (Copy.row .none) else w.copy) = .none →
      w.copy = .none ∧ (e.inserts = true → stands later = false) := by
    intro h
    split at h
    · rename_i cond
      simp only [Bool.and_eq_true] at cond
      have := I.image e A.emem cond.1.1
      obtain ⟨r, q⟩ := Option.isSome_iff_exists.1 this
      rw [q] at h; cases h
    · rename_i cond
      refine ⟨h, fun ei => ?_⟩
      simpa [ei, h] using cond
  exact
    { order := pair I.order
        (fun x m _ y p => by
          cases p
          obtain ⟨z, q⟩ := settled_applied (A.front x m)
          exact ⟨z, q, vt x m z q⟩)
        (fun x m _ y p => by
          have := A.later x m
          simp [Entry.settled, p] at this)
      one := pair I.one (fun _ _ h => h) (fun _ _ h => h)
      first := pair I.first (fun _ _ h => h) (fun _ _ h p => te'.trans (h p))
      ran := fun x m y p => by
        rcases mem x m with m | rfl | m
        · exact I.ran x (by rw [A.es]; exact List.mem_append_left _ m) y p
        · cases p; exact bound.1
        · exact I.ran x (by
            rw [A.es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)) y p
      wire := fun _ _ h => (by cases h), asked := fun h => (by cases h)
      through := I.through
      stamp := fun c h => by
        rcases imageCopy c h with q | ⟨q, _⟩
        · exact I.stamp c q
        · rw [q]; exact Nat.zero_le _
      hist := I.hist
      held := fun c h => by
        rcases imageCopy c h with q | ⟨_, _, q⟩
        · exact st.trans (I.held c q)
        · simp [stands, List.any_append] at q ⊢
          exact .inr (.inr q)
      image := fun x m a => by
        obtain ⟨y, ym, p, _, q⟩ := old x m
        exact q ▸ I.image y ym (p.trans a)
      owner := fun x m a => by
        obtain ⟨y, ym, p, _⟩ := old x m
        exact I.owner y ym (p.trans a)
      bare := fun h x m t => by
        obtain ⟨nc', alone⟩ := noCopy h
        rcases mem x m with q | rfl | q
        · have xm : x ∈ w.es := by rw [A.es]; exact List.mem_append_left _ q
          rcases I.bare nc' x xm t with a | ⟨a, _⟩
          · exact .inl a
          · have := unsettled_of_unanswered a
            rw [A.front x q] at this; cases this
        · exact .inl (show e.inserts = true from A.head_inserts I nc' (te'.symm.trans t))
        · have xm : x ∈ w.es := by
            rw [A.es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ q)
          rcases I.bare nc' x xm t with a | ⟨a, i, im, b, c⟩
          · exact .inl a
          rcases A.cases im with r | rfl
          · refine .inr ⟨a, i, ?_, b, c⟩
            rcases List.mem_append.1 r with r | r
            · exact List.mem_append_left _ r
            · exact List.mem_append_right _ (List.mem_cons_of_mem _ r)
          · have := alone b
            rw [stands_mem q t] at this; cases this
      lone := fun h i m a t every => by
        obtain ⟨nc', _⟩ := noCopy h
        obtain ⟨y, ym, p, q, r⟩ := old i m
        refine r ▸ I.lone nc' y ym (p.trans a) (q.trans t) (fun x xm xt => ?_)
        rcases A.cases xm with xm | rfl
        · refine every x ?_ xt
          rcases List.mem_append.1 xm with xm | xm
          · exact List.mem_append_left _ xm
          · exact List.mem_append_right _ (List.mem_cons_of_mem _ xm)
        · exact every { x with phase := .applied v }
            (List.mem_append_right _ List.mem_cons_self) (te'.trans xt)
      born := fun i m a b => by
        have il : i ∈ later := by
          rcases mem i m with q | rfl | q
          · rw [A.front i q] at b; cases b
          · simp [Entry.settled] at b
          · exact q
        have im : i ∈ front ++ later := List.mem_append_right _ il
        have := A.born_later I im a b
        have copy : (if (e.inserts && stands later && w.copy.isNone) = true
            then e.image.map (Copy.row .none) else w.copy) = .none := by
          cases ei : e.inserts
          · simp [this.2.1]
          · rw [A.alone I ei im] at a; cases a
        exact .inl ⟨this.1, copy, this.2.2⟩
      known := I.known, listing := I.listing
      kept := fun a b => by
        have := I.kept a (st.symm.trans b)
        show Option.isSome (if _ then _ else _) = true
        split
        · rename_i cond
          simp only [Bool.and_eq_true] at cond
          rw [Option.isNone_iff_eq_none.1 cond.2] at this; cases this
        · exact this }

theorem inv_settle {w : World R} (I : Inv w) : Inv (settle .design w) := by
  unfold settle
  split
  case h_2 => exact I
  rename_i reply e later wi dw
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have A : At w front e later :=
    ⟨es, fs, es', later_unsettled (es ▸ I.order) es'⟩
  rw [tw]
  have dropCut : e.phase = .cut → Inv { w with wire := .none, es := front ++ later } := by
    intro ec
    have nt : e.touches = false := by simp [Entry.touches, ec]
    have np : e.unanswered = false := by simp [Entry.unanswered, ec]
    have st : stands w.es = stands (front ++ later) := by simp [A.es, stands, nt]
    refine inv_drop I A w.copy w.shown I.stamp (fun c h => st ▸ I.held c h) (fun nc x m t => ?_)
      (fun nc i m a t every => ?_) (fun i m a b => A.born_later I m a b)
      (fun a b => I.kept a (st.trans b))
    · rcases I.bare nc x (A.mem m) t with a | ⟨a, i, im, b, c⟩
      · exact .inl a
      rcases A.cases im with q | rfl
      · exact .inr ⟨a, i, q, b, c⟩
      · rw [np] at c; cases c
    · refine I.lone nc i (A.mem m) a t (fun x xm xt => ?_)
      rcases A.cases xm with q | rfl
      · exact every x q xt
      · rw [nt] at xt; cases xt
  cases reply with
  | applied v made =>
    simp only
    split
    · exact dropCut ‹_›
    rename_i nc
    have te : e.touches = e.eff.isSome := by
      have : (e.phase != .cut) = true := by simpa using nc
      simp [Entry.touches, this]
    split
    · rename_i unmade
      simp only [Bool.and_eq_true, Bool.not_eq_true'] at unmade
      obtain ⟨ei, rfl⟩ := unmade
      have gone := A.unmade I ei (by simp [wi])
      have alone : ∀ i ∈ front ++ later, i.inserts = false := fun i m => A.alone I ei m
      split
      · rename_i st
        have stl : stands (front ++ later) = true := by
          simp only [stands, List.any_append, Bool.or_eq_true]; exact .inr st
        refine inv_drop I A (.some .unmade) w.shown (fun c h => ?_) (fun _ _ => stl)
          (fun h => (by cases h)) (fun h => (by cases h)) (fun i m a b => ?_) (fun _ _ => rfl)
        · cases h; exact Nat.zero_le _
        · rw [alone i m] at a; cases a
      · rename_i st
        have stl : stands later = false := by simpa using st
        have none_ : ∀ x ∈ front ++ later, x.touches = false := by
          intro x m
          rcases List.mem_append.1 m with q | q
          · exact A.born_first I ei x q
          · exact stands_false stl x q
        refine inv_drop I A .none .none (fun c h => (by cases h)) (fun c h => (by cases h))
          (fun _ x m t => ?_) (fun _ i m a => ?_) (fun i m a b => ?_) (fun a => ?_)
        · rw [none_ x m] at t; cases t
        · rw [alone i m] at a; cases a
        · rw [alone i m] at a; cases a
        · rw [gone.2.2.2] at a; cases a
    · simp only [reduceCtorEq, ↓reduceIte]
      exact inv_release (core_applied I A wi te)
  | refused =>
    simp only
    split
    · rename_i q
      have te : e.touches = e.eff.isSome := by simp [Entry.touches, q]
      have te' : ({ e with phase := .refused } : Entry R).touches = e.touches := by
        rw [te]; exact Bool.and_true _
      have pe' : ({ e with phase := .refused } : Entry R).unanswered = e.unanswered := by
        simp [Entry.unanswered, q]
      have se' : ({ e with phase := .refused } : Entry R).settled = e.settled := by
        simp [Entry.settled, q]
      have st : stands (front ++ { e with phase := .refused } :: later) = stands w.es := by
        simp [A.es, stands, te']
      have old : ∀ x ∈ front ++ { e with phase := .refused } :: later,
          ∃ y ∈ w.es, y.inserts = x.inserts ∧ y.touches = x.touches ∧ y.unanswered = x.unanswered ∧
            y.settled = x.settled ∧ y.image = x.image ∧ y.phase ≠ .cut ∨ (y = x ∧ y ∈ w.es) := by
        intro x m
        rcases List.mem_append.1 m with m | m
        · have : x ∈ w.es := by rw [A.es]; exact List.mem_append_left _ m
          exact ⟨x, this, .inr ⟨rfl, this⟩⟩
        rcases List.mem_cons.1 m with rfl | m
        · exact ⟨e, A.emem, .inl ⟨rfl, te'.symm, pe'.symm, se'.symm, rfl, by simp [q]⟩⟩
        · have : x ∈ w.es := by
            rw [A.es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)
          exact ⟨x, this, .inr ⟨rfl, this⟩⟩
      have new : ∀ x ∈ w.es, ∃ y ∈ front ++ { e with phase := .refused } :: later,
          y.inserts = x.inserts ∧ y.touches = x.touches ∧ y.unanswered = x.unanswered := by
        intro x m
        rcases A.cases m with m | rfl
        · refine ⟨x, ?_, rfl, rfl, rfl⟩
          rcases List.mem_append.1 m with m | m
          · exact List.mem_append_left _ m
          · exact List.mem_append_right _ (List.mem_cons_of_mem _ m)
        · exact ⟨_, List.mem_append_right _ List.mem_cons_self, rfl, te', pe'⟩
      have pair : ∀ {P : Entry R → Entry R → Prop}, w.es.Pairwise P →
          (∀ x, P x e → P x { e with phase := .refused }) →
          (∀ x, P e x → P { e with phase := .refused } x) →
          (front ++ { e with phase := .refused } :: later).Pairwise P := by
        intro P h p r
        rw [A.es, List.pairwise_append, List.pairwise_cons] at h
        obtain ⟨hf, ⟨he, hl⟩, hb⟩ := h
        rw [List.pairwise_append, List.pairwise_cons]
        refine ⟨hf, ⟨fun x m => r x (he x m), hl⟩, fun x m y ym => ?_⟩
        rcases List.mem_cons.1 ym with rfl | ym
        · exact p x (hb x m e List.mem_cons_self)
        · exact hb x m y (List.mem_cons_of_mem _ ym)
      have applied : ∀ x ∈ front ++ { e with phase := .refused } :: later, ∀ y,
          x.phase = .applied y → x ∈ w.es := by
        intro x m y p
        rcases List.mem_append.1 m with m | m
        · rw [A.es]; exact List.mem_append_left _ m
        rcases List.mem_cons.1 m with rfl | m
        · cases p
        · rw [A.es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)
      have facts : ∀ x ∈ front ++ { e with phase := .refused } :: later,
          (x.inserts = true → x.image.isSome = true ∧ w.mine = true) := by
        intro x m a
        rcases List.mem_append.1 m with m | m
        · have : x ∈ w.es := by rw [A.es]; exact List.mem_append_left _ m
          exact ⟨I.image x this a, I.owner x this a⟩
        rcases List.mem_cons.1 m with rfl | m
        · exact ⟨I.image e A.emem a, I.owner e A.emem a⟩
        · have : x ∈ w.es := by
            rw [A.es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)
          exact ⟨I.image x this a, I.owner x this a⟩
      have back : ∀ x ∈ front ++ { e with phase := .refused } :: later,
          x = { e with phase := .refused } ∨ x ∈ front ++ later := by
        intro x m
        rcases List.mem_append.1 m with m | m
        · exact .inr (List.mem_append_left _ m)
        rcases List.mem_cons.1 m with rfl | m
        · exact .inl rfl
        · exact .inr (List.mem_append_right _ m)
      have orig : ∀ x ∈ front ++ { e with phase := .refused } :: later,
          ∃ y ∈ w.es, y.inserts = x.inserts ∧ y.touches = x.touches ∧ y.unanswered = x.unanswered ∧
            y.image = x.image := by
        intro x m
        rcases back x m with rfl | m
        · exact ⟨e, A.emem, rfl, te'.symm, pe'.symm, rfl⟩
        · exact ⟨x, A.mem m, rfl, rfl, rfl, rfl⟩
      refine { toCore := ?_, owed := fun x m y p => I.owed x (applied x m y p) y p }
      exact
        { order := pair I.order (fun _ _ _ p => by cases p)
            (fun x h y p => by
              obtain ⟨z, r, _⟩ := h y p
              rw [q] at r; cases r)
          one := pair I.one (fun _ h => h) (fun _ h => h)
          first := pair I.first (fun _ h => h) (fun _ h p => te'.trans (h p))
          ran := fun x m y p => I.ran x (applied x m y p) y p
          wire := fun _ _ h => (by cases h), asked := fun h => (by cases h)
          through := I.through, stamp := I.stamp, hist := I.hist
          held := fun c h => st.trans (I.held c h)
          image := fun x m a => (facts x m a).1
          owner := fun x m a => (facts x m a).2
          bare := fun nc x m t => by
            obtain ⟨y, ym, a, b, c, _⟩ := orig x m
            rcases I.bare nc y ym (b.trans t) with d | ⟨d, i, im, f, g⟩
            · exact .inl (a.symm.trans d)
            obtain ⟨j, jm, j1, _, j3⟩ := new i im
            exact .inr ⟨c.symm.trans d, j, jm, j1.trans f, j3.trans g⟩
          lone := fun nc i m a t every => by
            obtain ⟨y, ym, p, r, _, s'⟩ := orig i m
            refine s' ▸ I.lone nc y ym (p.trans a) (r.trans t) (fun x xm xt => ?_)
            obtain ⟨j, jm, j1, j2, _⟩ := new x xm
            exact j1.symm.trans (every j jm (j2.trans xt))
          born := fun i m a b => by
            have gone : (∀ h ∈ w.hist, h.2 = .none) ∧ w.copy = .none ∧
                (i.phase = .cut → w.shown = .none) := by
              rcases back i m with rfl | m
              · have := A.unmade I a (by simp [wi])
                exact ⟨this.1, this.2.1, fun h => by cases h⟩
              · exact A.born_later I m a b
            exact .inl gone
          known := I.known, listing := I.listing
          kept := fun a b => I.kept a (st.symm.trans b) }
    · exact dropCut ‹_›
    · rename_i nq nc
      refine inv_takeBack I A wi ?_
      have : (e.phase != .cut) = true := by simpa using nc
      simp [Entry.touches, this]

theorem rowIn_past {w : World R} {x : Option R} {v : Nat} (le : v ≤ w.ver) :
    rowIn ((w.ver + 1, x) :: w.hist) v = rowIn w.hist v := by
  have : ¬w.ver + 1 ≤ v := by omega
  simp [rowIn, this]

theorem rowIn_unchanged {hist : List (Nat × Option R)} {a b : Nat} (le : a ≤ b)
    (same : changed hist a b = false) : rowIn hist b = rowIn hist a := by
  unfold rowIn
  congr 1
  induction hist with
  | nil => rfl
  | cons h t ih =>
    simp only [changed, List.any_cons, Bool.or_eq_false_iff] at same
    have : decide (h.1 ≤ b) = decide (h.1 ≤ a) := by
      have := same.1
      simp only [Bool.and_eq_false_iff, decide_eq_false_iff_not] at this
      by_cases x : h.1 ≤ a
      · simp [x, Nat.le_trans x le]
      · simp [x]; omega
    rw [List.find?_cons, List.find?_cons, this, ih same.2]

theorem sent_row {w : World R} {v : Nat} {r : R} (h : rowIn w.hist v = .some r) :
    ¬∀ x ∈ w.hist, x.2 = .none := fun all => by
  obtain ⟨x, m, q⟩ := rowIn_mem h
  rw [all x m] at q; cases q

/-- A transition keeps `Core`, whether or not the page sends the row. -/
theorem core_page {w : World R} (I : Inv w) (v : Nat) (le : v ≤ w.ver) (on : w.through ≤ v)
    (sent : Bool) (some_ : sent = true → (rowIn w.hist v).isSome = true ∨ w.listed = true) :
    Core { (if sent then page .design w v else w) with through := v } := by
  cases sent with
  | false =>
    exact
      { order := I.order, one := I.one, first := I.first, ran := I.ran, wire := I.wire
        asked := I.asked, through := le, stamp := fun c h => Nat.le_trans (I.stamp c h) on
        hist := I.hist, held := I.held, image := I.image, owner := I.owner, bare := I.bare
        lone := I.lone, born := I.born, known := I.known, listing := I.listing, kept := I.kept }
  | true =>
    specialize some_ rfl
    have nocopy : stands w.es = false → w.copy = .none := fun st => by
      cases c : w.copy with
      | none => rfl
      | some c' => rw [I.held c' c] at st; cases st
    have noland : landed w v (rowIn w.hist v) = .none → w.copy = .none := by
      unfold landed
      split
      · intro h; cases h
      · split
        · intro h; cases h
        · exact id
    have copy : (page .design w v).copy = if stands w.es then landed w v (rowIn w.hist v) else
        w.copy := rfl
    have none_ : (page .design w v).copy = .none → w.copy = .none := by
      rw [copy]; split
      · exact noland
      · exact id
    refine
      { order := I.order, one := I.one, first := I.first, ran := I.ran, wire := I.wire
        asked := I.asked, through := le, stamp := ?_, hist := I.hist, held := ?_, image := I.image
        owner := I.owner, bare := fun h => I.bare (none_ h), lone := ?_, born := ?_, known := ?_
        listing := ?_, kept := ?_ }
    · intro c h
      change (page .design w v).copy = .some c at h
      rw [copy] at h
      split at h
      · unfold landed at h
        split at h
        · cases h; exact Nat.le_refl _
        · split at h
          · cases h; exact Nat.le_refl _
          · exact Nat.le_trans (I.stamp c h) on
      · exact Nat.le_trans (I.stamp c h) on
    · intro c h
      change (page .design w v).copy = .some c at h
      change stands w.es = true
      rw [copy] at h
      split at h
      · assumption
      · exact I.held c h
    · intro h i m a t every
      have st : stands w.es = true := stands_mem m t
      show (if stands w.es then w.shown else rowIn w.hist v) = i.image
      rw [ite_eq_left st]
      exact I.lone (none_ h) i m a t every
    · intro i m a b
      rcases I.born i m a b with ⟨x, y, z⟩ | x
      · have nr : rowIn w.hist v = .none := by
          cases q : rowIn w.hist v with
          | none => rfl
          | some r => exact absurd x (sent_row q)
        have nl : w.listed = true := by simpa [nr] using some_
        obtain ⟨h, hm, q⟩ := I.known (I.listing nl)
        rw [x h hm] at q; cases q
      · exact .inr x
    · intro c
      change (w.carried || (rowIn w.hist v).isSome) = true at c
      rcases Bool.or_eq_true_iff.1 c with c | c
      · exact I.known c
      · obtain ⟨r, q⟩ := Option.isSome_iff_exists.1 c
        obtain ⟨x, m, e⟩ := rowIn_mem q
        exact ⟨x, m, by rw [e]; rfl⟩
    · intro c
      change (rowIn w.hist v).isSome = true at c
      change (w.carried || (rowIn w.hist v).isSome) = true
      simp [c]
    · intro c st
      change stands w.es = true at st
      change (page .design w v).copy.isSome = true
      rw [copy, ite_eq_left st]
      unfold landed
      split
      · rfl
      rename_i nr
      have c' : w.carried = true := by
        change (w.carried || (rowIn w.hist v).isSome) = true at c
        simpa [nr] using c
      have k := I.kept c' st
      split
      · rfl
      · exact k

theorem inv_land {w : World R} (I : Inv w) (v : Nat) (whole : Bool) (le : v ≤ w.ver)
    (on : w.through ≤ v) : Inv (land .design w v whole) := by
  refine inv_release (core_page I v le on _ (fun h => ?_))
  simp only [Bool.and_eq_true, Bool.or_eq_true] at h
  exact h.2

theorem inv_live {w : World R} (I : Inv w) (b : Bool) : Inv { w with live := b } :=
  { order := I.order, one := I.one, first := I.first, ran := I.ran, wire := I.wire
    asked := I.asked, through := I.through, stamp := I.stamp, hist := I.hist, held := I.held
    image := I.image, owner := I.owner, bare := I.bare, lone := I.lone, born := I.born
    known := I.known, listing := I.listing, kept := I.kept, owed := I.owed }

theorem inv_act {w : World R} (I : Inv w) (e : Event R) : Inv (act .design w e) := by
  cases e with
  | insert r =>
    simp only [act]
    split
    · rename_i h
      simp only [Bool.and_eq_true, Bool.not_eq_true', Option.isNone_iff_eq_none] at h
      obtain ⟨⟨⟨⟨nm, hn⟩, sn⟩, ns⟩, nc⟩ := h
      exact inv_insert I r nm hn sn ns nc
    · exact I
  | write f =>
    simp only [act]
    split
    · exact inv_commit I _ _ _ ‹_› (fun h => by cases h) false
    · exact I
  | delete =>
    simp only [act]
    split
    · exact inv_commit I _ _ _ ‹_› (fun h => by cases h) false
    · exact I
  | elsewhere => exact inv_elsewhere I
  | run x => exact inv_run I x
  | refuse =>
    simp only [act]
    split
    · rename_i h
      simp only [Bool.and_eq_true, Option.isNone_iff_eq_none] at h
      exact inv_refuse I h.1 h.2
    · exact I
  | reply => exact inv_settle I
  | other x =>
    simp only [act]
    split
    · rename_i r there
      refine inv_moved I _ (fun h m => ?_) (fun _ m => List.mem_cons_of_mem _ m) (fun none => ?_)
      · rcases List.mem_cons.1 m with rfl | m
        · exact Nat.le_refl _
        · exact Nat.le_succ_of_le (I.hist h m)
      · exact absurd none (sent_row there)
    · exact I
  | tick =>
    exact inv_moved I _ (fun h m => Nat.le_succ_of_le (I.hist h m)) (fun _ m => m) (fun _ => rfl)
  | land v =>
    simp only [act]
    split
    · rename_i h; exact inv_land I v false h.2 (Nat.le_of_lt h.1)
    · exact I
  | unsubscribe => exact inv_live I false
  | subscribe v =>
    simp only [act]
    split
    · rename_i h; exact inv_land (inv_live I true) v true h.2.2 h.2.1
    · exact I
  | cut => exact inv_cut I

theorem reshow_cases (w : World R) : reshow w = w ∨
    w.copy.isSome = true ∧ reshow w = { w with shown := advanced w } := by
  unfold reshow
  split
  · rename_i h
    simp only [Bool.and_eq_true] at h
    exact .inr ⟨h.2, rfl⟩
  · exact .inl rfl

theorem inv_reshow {w : World R} (I : Inv w) : Inv (reshow w) := by
  rcases reshow_cases w with h | ⟨k, h⟩
  · rw [h]; exact I
  rw [h]
  have no : w.copy ≠ none := fun x => by rw [x] at k; cases k
  exact
    { order := I.order, one := I.one, first := I.first, ran := I.ran, wire := I.wire
      asked := I.asked, through := I.through, stamp := I.stamp, hist := I.hist, held := I.held
      image := I.image, owner := I.owner, bare := I.bare, lone := fun x => absurd x no
      born := fun i m a b => by
        rcases I.born i m a b with ⟨_, y, _⟩ | x
        · exact absurd y no
        · exact .inr x
      known := I.known, listing := I.listing, kept := I.kept, owed := I.owed }

theorem inv_step {w : World R} (I : Inv w) (e : Event R) : Inv (step .design w e) :=
  inv_reshow (inv_act I e)

/-! ## The derived row -/

/-- Where only applied writes stand, no unsettled record does. -/
theorem unsettled_free {es : List (Entry R)} (h : appliedOnly es = true) {e : Entry R} (m : e ∈ es)
    (s : e.settled = false) : e.touches = false := by
  simp only [appliedOnly, Bool.and_eq_true, List.all_eq_true] at h
  have := h.2 e m
  simpa [s] using this

theorem appliedOnly_iff {es : List (Entry R)} : appliedOnly es = true ↔
    stands es = true ∧ ∀ e ∈ es, e.touches = true → e.settled = true := by
  simp only [appliedOnly, Bool.and_eq_true, List.all_eq_true, Bool.or_eq_true, Bool.not_eq_true']
  refine and_congr_right fun _ => forall_congr' fun e => forall_congr' fun _ => ?_
  cases e.touches <;> simp

/-- Releasing overrides the shown row an applied-only queue derived, or leaves a queue that derives
it again. -/
theorem reshow_release {a : Option R} (es : List (Entry R)) (w : World R)
    (only : appliedOnly es = true) (k : w.copy.isSome = true) :
    reshow (releaseFrom .design es { w with shown := a }) =
      reshow (releaseFrom .design es w) := by
  induction es generalizing w with
  | nil => simp [appliedOnly, stands] at only
  | cons e rest ih =>
    have same : reshow { w with shown := a, es := e :: rest } =
        reshow { w with es := e :: rest } := by
      simp only [reshow, only, k, Bool.and_self, ↓reduceIte]
      rfl
    have tail : stands rest = true → appliedOnly rest = true := fun st => by
      rw [appliedOnly_iff] at only ⊢
      exact ⟨st, fun x m => only.2 x (List.mem_cons_of_mem _ m)⟩
    unfold releaseFrom
    split
    case h_2 => exact same
    rename_i v p
    split
    case isFalse => exact same
    rename_i le
    cases he : e.eff with
    | none =>
      refine ih w (tail ?_) k
      rw [appliedOnly_iff] at only
      simpa [stands, Entry.touches, he] using only.1
    | some f =>
      simp only [letGo]
      by_cases st : stands rest = true
      · simp only [st, ↓reduceIte]
        exact ih { w with copy := w.copy.map (fun c => if v ≤ c.ver then c else
          if (w.live && w.listed && Rule.design != .alwaysApply) || Rule.design == .noThird
          then restamp w.through c else onCopy v f c) } (tail st) (by simpa using k)
      · simp only [st, Bool.false_eq_true, ↓reduceIte]
        obtain ⟨c, hc⟩ := Option.isSome_iff_exists.1 k
        simp only [hc, Option.map_some]

/-- A derived shown row survives no event that leaves it behind. -/
theorem reshow_release_shown (u : World R) (a : Option R) (only : appliedOnly u.es = true)
    (k : u.copy.isSome = true) :
    reshow (release .design { u with shown := a }) = reshow (release .design u) :=
  reshow_release u.es u only k

theorem reshow_derived {u : World R} (a : Option R) (only : appliedOnly u.es = true)
    (k : u.copy.isSome = true) : reshow { u with shown := a } = reshow u := by
  simp only [reshow, only, k, Bool.and_self, ↓reduceIte]
  rfl

theorem reshow_settle (u : World R) :
    reshow (settle .design (reshow u)) = reshow (settle .design u) := by
  by_cases h : (appliedOnly u.es && u.copy.isSome) = true
  case neg => simp only [reshow, h, Bool.false_eq_true, ↓reduceIte]
  have q : reshow u = { u with shown := advanced u } := by simp only [reshow, h, ↓reduceIte]
  rw [q]
  generalize advanced u = a
  simp only [Bool.and_eq_true] at h
  obtain ⟨only, k⟩ := h
  unfold settle
  dsimp only
  split
  case h_2 => exact reshow_derived a only k
  rename_i reply e later wi dw
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have em : e ∈ u.es := by rw [es]; exact List.mem_append_right _ List.mem_cons_self
  have nt := unsettled_free only em es'
  rw [tw]
  have drop : appliedOnly (front ++ later) = true := by
    rw [appliedOnly_iff] at only ⊢
    have st : stands u.es = stands (front ++ later) := by rw [es]; simp [stands, nt]
    refine ⟨st ▸ only.1, fun x m => only.2 x ?_⟩
    rw [es]
    rcases List.mem_append.1 m with m | m
    · exact List.mem_append_left _ m
    · exact List.mem_append_right _ (List.mem_cons_of_mem _ m)
  have put : ∀ p, p ≠ Phase.cut → e.phase ≠ .cut →
      appliedOnly (front ++ { e with phase := p } :: later) = true := by
    intro p np nc
    have ne : e.eff = none := by
      have : (e.phase != .cut) = true := by simpa using nc
      simp only [Entry.touches, this, Bool.and_true] at nt
      simpa using nt
    have nt' : ({ e with phase := p } : Entry R).touches = false := by simp [Entry.touches, ne]
    rw [appliedOnly_iff] at only ⊢
    have st : stands u.es = stands (front ++ { e with phase := p } :: later) := by
      rw [es]; simp [stands, nt, nt']
    refine ⟨st ▸ only.1, fun x m t => ?_⟩
    rcases List.mem_append.1 m with m | m
    · exact only.2 x (by rw [es]; exact List.mem_append_left _ m) t
    rcases List.mem_cons.1 m with rfl | m
    · rw [nt'] at t; cases t
    · exact only.2 x (by rw [es]; exact List.mem_append_right _ (List.mem_cons_of_mem _ m)) t
  have noEff : e.phase ≠ .cut → e.eff = none := fun nc => by
    have : (e.phase != .cut) = true := by simpa using nc
    simp only [Entry.touches, this, Bool.and_true] at nt
    simpa using nt
  cases reply with
  | applied v made =>
    simp only
    split
    · exact reshow_derived (u := { u with wire := none, es := front ++ later }) a drop k
    rename_i nc
    have ni : e.inserts = false := by simp [Entry.inserts, noEff nc]
    simp only [ni, Bool.false_and, Bool.false_eq_true, ↓reduceIte, reduceCtorEq]
    exact reshow_release_shown
      { u with wire := none, es := front ++ { e with phase := .applied v } :: later } a
      (put _ (by simp) nc) k
  | refused =>
    simp only
    split
    · rename_i p
      exact reshow_derived
        (u := { u with wire := none, es := front ++ { e with phase := .refused } :: later }) a
        (put _ (by simp) (by simp [p])) k
    · exact reshow_derived (u := { u with wire := none, es := front ++ later }) a drop k
    · rename_i nc
      have ne := noEff nc
      simp only [takeBack, ne, Option.isNone_none, ↓reduceIte]
      exact reshow_derived (u := { u with wire := none, es := front ++ later }) a drop k

theorem inv_after {w : World R} (I : Inv w) (es : List (Event R)) : Inv (after .design w es) := by
  unfold after
  induction es generalizing w with
  | nil => exact I
  | cons e es ih => exact ih (inv_step I e)

end Embedded.Copies
