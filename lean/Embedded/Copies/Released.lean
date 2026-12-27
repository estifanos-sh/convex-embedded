import Embedded.Copies.Invariant

namespace Embedded.Copies

variable {R : Type}

/-! ## A released row is the deployment's -/

/-- The row is not `Uncarried`: it was not inserted here, or some answer has held it. -/
def World.listable (w : World R) : Prop := w.mine = true → w.carried = true

/-- `page`: whether the page is owed to agree, which the first answer of a page subscribed again
is not until it lands. -/
structure Shows (page : Bool) (w : World R) : Prop where
  gone : w.listed = false → ∀ c, w.copy = .some c → c.row? = .none
  dropped : stands w.es = false → w.listed = false → w.shown = .none
  live : page = true → w.live = true → w.listed = (rowIn w.hist w.through).isSome ∧
    (∀ c, w.copy = .some c → c.row? = rowIn w.hist w.through) ∧
    (stands w.es = false → w.shown = rowIn w.hist w.through)

theorem has_copy {w : World R} (I : Core w) (k : w.listable) (st : stands w.es = true) :
    ∃ c, w.copy = .some c := by
  cases c : w.copy with
  | some x => exact ⟨x, rfl⟩
  | none =>
    cases m : w.carried
    · obtain ⟨e, em, t⟩ := List.any_eq_true.1 st
      have : ∃ i ∈ w.es, i.inserts = true := by
        rcases I.bare c e em t with a | ⟨_, i, im, a, _⟩
        · exact ⟨e, em, a⟩
        · exact ⟨i, im, a⟩
      obtain ⟨i, im, a⟩ := this
      rw [k (I.owner i im a)] at m; cases m
    · have := I.kept m st
      rw [c] at this; cases this

theorem row_onCopy {c : Copy R} (h : c.row? = .none) (v : Nat) (f : Eff R) :
    (onCopy v f c).row? = .none := by
  cases c <;> simp_all [onCopy, Copy.row?]

theorem shows_letGo {w : World R} {e : Entry R} {rest : List (Entry R)} {v : Nat}
    (p : e.phase = .applied v) (I : Core { w with es := e :: rest }) (k : w.listable)
    (S : Shows true { w with es := e :: rest }) :
    Shows true { (match e.eff with | some f => letGo .design w f v rest | none => w) with
                 es := rest } := by
  cases he : e.eff with
  | none =>
    have nt : e.touches = false := by simp [Entry.touches, he]
    have st : stands (e :: rest) = stands rest := by simp [stands, nt]
    exact ⟨S.gone, fun a b => S.dropped (st.trans a) b,
      fun a b => ⟨(S.live a b).1, (S.live a b).2.1, fun c => (S.live a b).2.2 (st.trans c)⟩⟩
  | some f =>
    have te : e.touches = true := by simp [Entry.touches, he, p]
    obtain ⟨c, hc⟩ := has_copy I k (stands_mem List.mem_cons_self te)
    replace hc : w.copy = .some c := hc
    let d : Copy R := if v ≤ c.ver then c
      else if (w.live && w.listed && Rule.design != .alwaysApply) || Rule.design == .noThird then
        restamp w.through c
      else onCopy v f c
    have gone : w.listed = false → d.row? = .none := by
      intro nl
      have n : c.row? = .none := S.gone nl c hc
      simp only [d]
      split
      · exact n
      split
      · rw [row_restamp]; exact n
      · exact row_onCopy n v f
    have live : w.live = true → d.row? = rowIn w.hist w.through := by
      intro l
      have at_ := (S.live rfl l).2.1 c hc
      change c.row? = rowIn w.hist w.through at at_
      cases ls : w.listed
      · have n : c.row? = .none := S.gone ls c hc
        rw [gone ls, ← at_, n]
      · simp only [d, l, ls]
        split
        · exact at_
        · simp [row_restamp, at_, show (Rule.design != .alwaysApply) = true from rfl]
    have copy : w.copy.map (fun c => if v ≤ c.ver then c
        else if (w.live && w.listed && Rule.design != .alwaysApply) || Rule.design == .noThird then
          restamp w.through c
        else onCopy v f c) = .some d := by rw [hc]; rfl
    simp only [letGo, copy]
    split
    · rename_i st
      refine ⟨fun nl x h => ?_, fun a _ => ?_, fun _ l => ?_⟩
      · cases h; exact gone nl
      · change stands rest = false at a
        rw [st] at a; cases a
      · refine ⟨(S.live rfl l).1, fun x h => ?_, fun a => ?_⟩
        · cases h; exact live l
        · change stands rest = false at a
          rw [st] at a; cases a
    · refine ⟨fun _ x h => (by cases h), fun _ nl => gone nl, fun _ l => ?_⟩
      exact ⟨(S.live rfl l).1, fun x h => (by cases h), fun _ => live l⟩

theorem shows_release {w : World R} (I : Core w) (k : w.listable) (S : Shows true w) :
    Shows true (release .design w) := by
  obtain ⟨es', w', q, ⟨_, _, S'⟩, _, _⟩ :=
    releaseFrom_ind (fun es x => Core { x with es := es } ∧ x.listable ∧
      Shows true { x with es := es })
      (fun e rest x v p le ⟨C, k, S⟩ => by
        have k' : (match e.eff with
            | some f => letGo .design x f v rest
            | none => x).listable := by
          split
          · simp only [letGo]; split <;> exact k
          · exact k
        exact ⟨core_letGo p le C, k', shows_letGo p C k S⟩)
      w.es w ⟨I, k, S⟩
  rw [release, q]
  exact S'

theorem release_facts (w : World R) :
    (release .design w).mine = w.mine ∧ (release .design w).carried = w.carried ∧
      (release .design w).live = w.live := by
  obtain ⟨es', w', q, h, _, _⟩ :=
    releaseFrom_ind (fun _ x => x.mine = w.mine ∧ x.carried = w.carried ∧ x.live = w.live)
      (fun e rest x v _ _ h => by
        split
        · simp only [letGo]; split <;> exact h
        · exact h)
      w.es w ⟨rfl, rfl, rfl⟩
  rw [release, q]; exact h

/-- A transition establishes `Shows` for a live page. -/
theorem shows_page {w : World R} (I : Inv w) (v : Nat) (whole : Bool)
    (le : v ≤ w.ver) (on : w.through ≤ v)
    (S : w.listable → Shows (!whole) w)
    (k : (land .design w v whole).listable) : Shows true (land .design w v whole) := by
  unfold land at k ⊢
  have C := core_page I v le on
    (w.live && (whole || changed w.hist w.through v) && ((rowIn w.hist v).isSome || w.listed))
    (fun h => by
      simp only [Bool.and_eq_true, Bool.or_eq_true] at h; exact h.2)
  have f := release_facts { (if (w.live && (whole || changed w.hist w.through v) &&
      ((rowIn w.hist v).isSome || w.listed)) = true then page .design w v else w) with through := v
          }
  have k' : ({ (if (w.live && (whole || changed w.hist w.through v) &&
      ((rowIn w.hist v).isSome || w.listed)) = true then page .design w v else w) with through := v
          }
        : World R).listable := fun m => f.2.1 ▸ k (f.1.symm ▸ m)
  refine shows_release C k' ?_
  clear f k
  revert C k'
  split
  · intro _ _
    have copy : (page .design w v).copy = if stands w.es then landed w v (rowIn w.hist v) else
        w.copy := rfl
    have nocopy : stands w.es = false → w.copy = .none := fun st => by
      cases c : w.copy with
      | none => rfl
      | some c' => rw [I.held c' c] at st; cases st
    have row : ∀ c, (page .design w v).copy = .some c → c.row? = rowIn w.hist v := by
      intro c h
      rw [copy] at h
      split at h
      · rename_i st
        unfold landed at h
        split at h
        · rename_i q; cases h; exact q.symm
        rename_i nr
        rw [nr]
        split at h
        · cases h; rfl
        · rename_i notrow
          rw [h] at notrow
          cases c with
          | row a r => exact absurd rfl (notrow a r)
          | gone => rfl
          | unmade => rfl
      · rename_i st
        rw [nocopy (by simpa using st)] at h; cases h
    have shown : stands w.es = false → (page .design w v).shown = rowIn w.hist v := fun st => by
      show (if stands w.es then w.shown else rowIn w.hist v) = _
      simp [st]
    refine ⟨fun nl c h => ?_, fun st nl => ?_, fun _ _ => ⟨rfl, row, shown⟩⟩
    · change (rowIn w.hist v).isSome = false at nl
      rw [row c h]; simpa using nl
    · change (rowIn w.hist v).isSome = false at nl
      rw [shown st]; simpa using nl
  · rename_i unsent
    intro _ k'
    replace S := S k'
    refine ⟨S.gone, S.dropped, fun _ l => ?_⟩
    change w.live = true at l
    change w.listed = (rowIn w.hist v).isSome ∧ (∀ c, w.copy = .some c → c.row? = rowIn w.hist v) ∧
      (stands w.es = false → w.shown = rowIn w.hist v)
    simp only [l, Bool.true_and, Bool.and_eq_true, Bool.or_eq_true] at unsent
    by_cases moved : (whole || changed w.hist w.through v) = true
    · have : (rowIn w.hist v).isSome = false ∧ w.listed = false := by
        cases a : (rowIn w.hist v).isSome <;> cases b : w.listed
        · exact ⟨rfl, rfl⟩
        all_goals exact absurd ⟨Bool.or_eq_true_iff.1 moved, by simp [a, b]⟩ unsent
      obtain ⟨nr, nl⟩ := this
      have nr' : rowIn w.hist v = .none := by simpa using nr
      rw [nr']
      exact ⟨nl, S.gone nl, fun st => S.dropped st nl⟩
    · simp only [Bool.not_eq_true, Bool.or_eq_false_iff] at moved
      rw [rowIn_unchanged on moved.2]
      exact S.live (by simp [moved.1]) l

/-- `Shows` sees neither the queue, save whether a record stands, nor the wire. -/
theorem shows_congr {w x : World R} (S : Shows true w) (a : x.listed = w.listed)
    (b : x.live = w.live) (c : x.copy = w.copy) (d : x.shown = w.shown)
    (e : rowIn x.hist x.through = rowIn w.hist w.through) (f : stands x.es = stands w.es) :
    Shows true x :=
  ⟨fun l y h => S.gone (a ▸ l) y (c ▸ h), fun g l => d ▸ S.dropped (f ▸ g) (a ▸ l),
    fun _ l => by
      rw [a, c, d, e, f]
      exact S.live rfl (b ▸ l)⟩

/-- A commit of an edit or a delete on a shown row. -/
theorem shows_commit {w : World R} (I : Inv w) (k : w.listable) (S : Shows true w) (f : Eff R)
    (next : Option R) (r : R) (sh : w.shown = .some r) : Shows true (commit w f next) := by
  have st : stands (commit w f next).es = true :=
    stands_mem (e := written f next)
      (List.mem_append_right _ (List.mem_singleton_self _)) rfl
  have copy : ∀ c, (commit w f next).copy = .some c →
      w.copy = .some c ∨ (w.copy = .none ∧ c = .row .none r) := by
    intro c h
    simp only [commit, sh] at h
    cases q : w.copy with
    | some d => rw [q] at h; exact .inl h
    | none =>
      rw [q] at h
      simp only at h
      split at h
      · cases h
      · cases h; exact .inr ⟨rfl, rfl⟩
  have quiet : w.copy = .none → stands w.es = false := by
    intro h
    cases q : stands w.es
    · rfl
    · obtain ⟨c, x⟩ := has_copy I.toCore k q
      rw [h] at x; cases x
  refine ⟨fun nl c h => ?_, fun a => (by rw [st] at a; cases a), fun _ l => ?_⟩
  · rcases copy c h with h | ⟨q, rfl⟩
    · exact S.gone nl c h
    · rw [S.dropped (quiet q) nl] at sh; cases sh
  · refine ⟨(S.live rfl l).1, fun c h => ?_, fun a => (by rw [st] at a; cases a)⟩
    rcases copy c h with h | ⟨q, rfl⟩
    · exact (S.live rfl l).2.1 c h
    · exact sh.symm.trans ((S.live rfl l).2.2 (quiet q))

theorem shows_cut {w : World R} (I : Inv w) (k : w.listable) (S : Shows true w) :
    Shows true (cut w) := by
  have st : stands (w.es.map cutEntry) = true → stands w.es = true := by
    intro h
    obtain ⟨x, m, t⟩ := List.any_eq_true.1 h
    obtain ⟨e, em, rfl⟩ := List.mem_map.1 m
    refine stands_mem em ?_
    unfold cutEntry at t
    split at t
    · simp [Entry.touches] at t
    · exact t
  unfold cut
  cases hc : w.copy with
  | some c =>
    simp only
    have adv : stands (w.es.map cutEntry) = false →
        advanced { w with es := w.es.map cutEntry, copy := .some c } = c.row? := by
      intro h
      simp only [advanced, Option.bind_some, flat_advance h]
    have keep : ∀ d, (if stands (w.es.map cutEntry) then some c else none) = some d → d = c := by
      intro d h
      split at h
      · exact (Option.some.inj h).symm
      · cases h
    refine ⟨fun nl d h => ?_, fun a nl => ?_, fun _ l => ⟨(S.live rfl l).1, fun d h => ?_,
      fun a => ?_⟩⟩
    · exact keep d h ▸ S.gone nl c hc
    · change stands (w.es.map cutEntry) = false at a
      exact (adv a).trans (S.gone nl c hc)
    · exact keep d h ▸ (S.live rfl l).2.1 c hc
    · change stands (w.es.map cutEntry) = false at a
      exact (adv a).trans ((S.live rfl l).2.1 c hc)
  | none =>
    simp only
    have same : stands (w.es.map cutEntry) = false →
        (if w.es.any (fun e => e.inserts && e.unanswered) then .none else w.shown) = w.shown ∧
          stands w.es = false := by
      intro _
      have q : stands w.es = false := by
        cases q : stands w.es
        · rfl
        · obtain ⟨c, x⟩ := has_copy I.toCore k q
          rw [hc] at x; cases x
      have : w.es.any (fun e => e.inserts && e.unanswered) = false := by
        rw [List.any_eq_false]
        intro e m h
        simp only [Bool.and_eq_true] at h
        have := stands_false q e m
        rw [touches_of h.1 h.2] at this; cases this
      exact ⟨by simp [this], q⟩
    refine ⟨fun _ d h => (by cases h), fun a nl => ?_, fun _ l => ⟨(S.live rfl l).1,
      fun d h => (by cases h), fun a => ?_⟩⟩
    · change stands (w.es.map cutEntry) = false at a
      exact (same a).1.trans (S.dropped (same a).2 nl)
    · change stands (w.es.map cutEntry) = false at a
      exact (same a).1.trans ((S.live rfl l).2.2 (same a).2)

theorem shows_takeBack {w : World R} {f l : List (Entry R)} {e : Entry R} (I : Inv w)
    (A : At w f e l) (refused : w.wire = .some .refused) (live : e.touches = e.eff.isSome)
    (k : w.listable) (S : Shows true w) :
    Shows true (takeBack { w with wire := .none } e (f ++ l) l) := by
  unfold takeBack
  split
  · rename_i no
    have ne : e.eff = .none := by simpa using no
    have nt : e.touches = false := by simp [live, ne]
    have st : stands w.es = stands (f ++ l) := by simp [A.es, stands, nt]
    exact shows_congr S rfl rfl rfl rfl rfl st.symm
  rename_i some_
  have te : e.touches = true := by
    rw [live]
    cases h : e.eff <;> simp [h] at some_ ⊢
  have all : stands w.es = true := stands_mem A.emem te
  obtain ⟨c, hc⟩ := has_copy I.toCore k all
  have unmade : e.inserts = true → False := fun ei => by
    have := A.unmade I ei (by simp [refused])
    rw [this.2.1] at hc; cases hc
  split
  · rename_i st
    have stl : stands (f ++ l) = true := by
      simp only [stands, List.any_append, Bool.or_eq_true]; exact .inr st
    cases ei : e.inserts
    · exact shows_congr S rfl rfl rfl rfl rfl (stl.trans all.symm)
    · exact (unmade ei).elim
  · have adv : stands (f ++ l) = false →
        advanced { w with wire := .none, es := f ++ l } = c.row? := by
      intro h
      simp only [advanced, hc, Option.bind_some, flat_advance h]
    have keep : ∀ d, (if stands (f ++ l) then w.copy else .none) = .some d → d = c := by
      intro d h
      split at h
      · exact Option.some.inj (h.symm.trans hc)
      · cases h
    refine ⟨fun nl d h => ?_, fun a nl => ?_, fun _ q => ⟨(S.live rfl q).1, fun d h => ?_,
      fun a => ?_⟩⟩
    · exact keep d h ▸ S.gone nl c hc
    · exact (adv a).trans (S.gone nl c hc)
    · exact keep d h ▸ (S.live rfl q).2.1 c hc
    · exact (adv a).trans ((S.live rfl q).2.1 c hc)

theorem shows_settle {w : World R} (I : Inv w) (k : (settle .design w).listable)
    (S : w.listable → Shows true w) : Shows true (settle .design w) := by
  revert k
  unfold settle
  split
  case h_2 => exact S
  rename_i reply e later wi dw
  obtain ⟨front, es, tw, fs, es'⟩ := split dw
  have A : At w front e later := ⟨es, fs, es', later_unsettled (es ▸ I.order) es'⟩
  rw [tw]
  have drop : e.touches = false → w.listable →
      Shows true { w with wire := .none, es := front ++ later } := by
    intro nt k
    have st : stands w.es = stands (front ++ later) := by simp [A.es, stands, nt]
    exact shows_congr (S k) rfl rfl rfl rfl rfl st.symm
  have cutNt : e.phase = .cut → e.touches = false := fun h => by simp [Entry.touches, h]
  cases reply with
  | applied v made =>
    simp only
    split
    · exact drop (cutNt ‹_›)
    rename_i nc
    have te : e.touches = e.eff.isSome := by
      have : (e.phase != .cut) = true := by simpa using nc
      simp [Entry.touches, this]
    split
    · rename_i unmade
      simp only [Bool.and_eq_true, Bool.not_eq_true'] at unmade
      obtain ⟨ei, rfl⟩ := unmade
      have gone := A.unmade I ei (by simp [wi])
      have mine : w.mine = true := I.owner e A.emem ei
      split <;>
      · intro k
        rw [k mine] at gone
        exact absurd gone.2.2.2 (by simp)
    · rename_i made_
      simp only [reduceCtorEq, ↓reduceIte]
      intro k
      have f := release_facts
        { w with
          wire := .none, es := front ++ { e with phase := .applied v } :: later,
          copy := if (e.inserts && stands later && w.copy.isNone) = true
            then e.image.map (Copy.row .none) else w.copy }
      have k' : w.listable := fun m => f.2.1 ▸ k (f.1.symm ▸ m)
      have same : (if (e.inserts && stands later && w.copy.isNone) = true
          then e.image.map (Copy.row .none) else w.copy) = w.copy := by
        split
        · rename_i cond
          simp only [Bool.and_eq_true] at cond
          obtain ⟨c, q⟩ := has_copy I.toCore k'
            (stands_mem A.emem (touches_of cond.1.1 (by
              cases p : e.unanswered
              · have := cut_of es' p; exact absurd this nc
              · rfl)))
          rw [q] at cond; simp at cond
        · rfl
      have st : stands (front ++ { e with phase := .applied v } :: later) = stands w.es := by
        have : ({ e with phase := .applied v } : Entry R).touches = e.touches := by
          rw [te]; exact Bool.and_true _
        simp [A.es, stands, this]
      exact shows_release (core_applied I A wi te) k' (shows_congr (S k') rfl rfl same rfl rfl st)
  | refused =>
    simp only
    split
    · rename_i q
      intro k
      have te' : ({ e with phase := .refused } : Entry R).touches = e.touches := by
        simp [Entry.touches, q]
        rfl
      have st : stands (front ++ { e with phase := .refused } :: later) = stands w.es := by
        simp [A.es, stands, te']
      exact shows_congr (S k) rfl rfl rfl rfl rfl st
    · exact drop (cutNt ‹_›)
    · rename_i nq nc
      intro k
      have live : e.touches = e.eff.isSome := by
        have : (e.phase != .cut) = true := by simpa using nc
        simp [Entry.touches, this]
      have k' : w.listable := by
        unfold takeBack at k
        split at k
        · exact k
        split at k <;> exact k
      exact shows_takeBack I A wi live k' (S k')

theorem shows_act {w : World R} (I : Inv w) (S : w.listable → Shows true w) (ev : Event R)
    (k : (act .design w ev).listable) : Shows true (act .design w ev) := by
  have same : ∀ x : World R, x.listed = w.listed → x.live = w.live → x.copy = w.copy →
      x.shown = w.shown → rowIn x.hist x.through = rowIn w.hist w.through →
      stands x.es = stands w.es → x.mine = w.mine → x.carried = w.carried → x.listable →
      Shows true x := fun x a b c d e f m n k =>
    shows_congr (S (fun h => n ▸ k (m.symm ▸ h))) a b c d e f
  cases ev with
  | insert r =>
    simp only [act] at k ⊢
    split at k
    · rename_i h
      rw [ite_eq_left h]
      simp only [Bool.and_eq_true, Bool.not_eq_true', Option.isNone_iff_eq_none] at h
      obtain ⟨⟨⟨⟨_, hn⟩, _⟩, _⟩, _⟩ := h
      have c : w.carried = true := k rfl
      obtain ⟨x, m, q⟩ := I.known c
      rw [Option.isNone_iff_eq_none.1 (List.all_eq_true.1 hn x m)] at q; cases q
    · rename_i h
      rw [ite_eq_right h]; exact S k
  | write f =>
    simp only [act] at k ⊢
    split at k
    · rename_i r sh
      exact shows_commit I k (S k) _ _ r sh
    · exact S k
  | delete =>
    simp only [act] at k ⊢
    split at k
    · rename_i r sh
      exact shows_commit I k (S k) _ _ r sh
    · exact S k
  | elsewhere =>
    exact same _ rfl rfl rfl rfl rfl (by simp [act, stands, Entry.touches]) rfl rfl k
  | run x =>
    have key : ∀ y : World R, run w x = y → y.listed = w.listed ∧ y.live = w.live ∧
        y.copy = w.copy ∧ y.shown = w.shown ∧ rowIn y.hist y.through = rowIn w.hist w.through ∧
        stands y.es = stands w.es ∧ y.mine = w.mine ∧ y.carried = w.carried := by
      intro y h
      subst h
      have past : ∀ z : Option R,
          rowIn ((w.ver + 1, z) :: w.hist) w.through = rowIn w.hist w.through :=
        fun z => rowIn_past I.through
      simp only [run]
      split
      · split
        · split
          · exact ⟨rfl, rfl, rfl, rfl, past _, rfl, rfl, rfl⟩
          · exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
        · split
          · exact ⟨rfl, rfl, rfl, rfl, past _, rfl, rfl, rfl⟩
          · exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
      · exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
    obtain ⟨a, b, c, d, e, f, m, n⟩ := key _ rfl
    exact same _ a b c d e f m n k
  | refuse =>
    simp only [act] at k ⊢
    split at k
    · rename_i h
      rw [ite_eq_left h]
      exact same _ rfl rfl rfl rfl rfl rfl rfl rfl k
    · rename_i h
      rw [ite_eq_right h]; exact S k
  | reply => exact shows_settle I k S
  | other x =>
    simp only [act] at k ⊢
    split at k
    · exact same _ rfl rfl rfl rfl (rowIn_past I.through) rfl rfl rfl k
    · exact S k
  | tick => exact same _ rfl rfl rfl rfl rfl rfl rfl rfl k
  | land v =>
    simp only [act] at k ⊢
    split at k
    · rename_i h
      rw [ite_eq_left h]
      exact shows_page I v false h.2 (Nat.le_of_lt h.1) S k
    · rename_i h
      rw [ite_eq_right h]; exact S k
  | unsubscribe =>
    have S' := S k
    exact ⟨S'.gone, S'.dropped, fun _ l => by cases l⟩
  | subscribe v =>
    simp only [act] at k ⊢
    split at k
    · rename_i h
      rw [ite_eq_left h]
      refine shows_page (inv_live I true) v true h.2.2 h.2.1 (fun k' => ?_) k
      have S' := S k'
      exact ⟨S'.gone, S'.dropped, fun q => by cases q⟩
    · rename_i h
      rw [ite_eq_right h]; exact S k
  | cut =>
    have k' : w.listable := by
      simp only [act, cut] at k
      split at k <;> exact k
    exact shows_cut I k' (S k')

theorem reshow_keeps (w : World R) : (reshow w).mine = w.mine ∧ (reshow w).carried = w.carried := by
  unfold reshow; split <;> exact ⟨rfl, rfl⟩

theorem shows_reshow {w : World R} (S : Shows true w) : Shows true (reshow w) := by
  unfold reshow
  split
  case isFalse => exact S
  rename_i h
  simp only [appliedOnly, Bool.and_eq_true] at h
  have no : stands w.es ≠ false := fun x => by rw [h.1.1] at x; cases x
  exact ⟨S.gone, fun x => absurd x no,
    fun a b => ⟨(S.live a b).1, (S.live a b).2.1, fun x => absurd x no⟩⟩

theorem shows_step {w : World R} (I : Inv w) (S : w.listable → Shows true w) (ev : Event R)
    (k : (step .design w ev).listable) : Shows true (step .design w ev) := by
  have f := reshow_keeps (act .design w ev)
  exact shows_reshow (shows_act I S ev (fun m => f.2 ▸ k (f.1.symm ▸ m)))

theorem shows_start (live : Bool) (row : Option R) : Shows true (start live row) := by
  refine ⟨fun _ _ h => (by cases h), fun _ h => ?_,
    fun _ _ => ⟨?_, fun _ h => (by cases h), fun _ => ?_⟩⟩
  · change row.isSome = false at h
    simpa [start] using h
  all_goals simp [start, rowIn]

theorem shows_after {w : World R} (I : Inv w) (S : w.listable → Shows true w)
    (es : List (Event R)) :
    (after .design w es).listable → Shows true (after .design w es) := by
  unfold after
  induction es generalizing w with
  | nil => exact S
  | cons e es ih => exact ih (inv_step I e) (shows_step I S e)

/-- **Theorem 2.** After any events, on a live page, once no record stands on the row it is the
deployment's at the version the session has answered, unless the row is `Uncarried`. -/
theorem released_row (live : Bool) (row : Option R) (es : List (Event R)) :
    let w := after .design (start live row) es
    w.live = true → (w.mine = true → w.carried = true) → stands w.es = false →
      w.shown = rowIn w.hist w.through ∧ w.copy = none := by
  intro w l k st
  have I : Inv w := inv_after (inv_start live row) es
  have S := shows_after (inv_start live row) (fun _ => shows_start live row) es k
  refine ⟨(S.live rfl l).2.2 st, ?_⟩
  cases c : w.copy with
  | none => rfl
  | some x => rw [I.held x c] at st; cases st

/-- A row a live page lists, every write on it released: the deployment's. -/
theorem listed_row (live : Bool) (row : Option R) (es : List (Event R)) :
    let w := after .design (start live row) es
    w.live = true → w.listed = true → w.es = [] → w.through = w.ver →
      w.shown = rowIn w.hist w.ver := by
  intro w l ls e t
  have I : Inv w := inv_after (inv_start live row) es
  rw [← t]
  exact (released_row live row es l (fun _ => I.listing ls) (by rw [e]; rfl)).1

/-- No applied record the session has passed is left waiting. -/
theorem passed_released (live : Bool) (row : Option R) (es : List (Event R)) :
    let w := after .design (start live row) es
    ∀ e ∈ w.es, ∀ v, e.phase = .applied v → w.through < v :=
  (inv_after (inv_start live row) es).owed

end Embedded.Copies
