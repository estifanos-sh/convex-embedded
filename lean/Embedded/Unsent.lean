/-! docs/spec/patterns.yaml, Settled; docs/spec/queries.yaml, Shown -/

set_option linter.unusedVariables false
set_option linter.unusedSimpArgs false
set_option maxRecDepth 4000

namespace Embedded.Unsent

inductive Write
  | ins (n : Nat)
  | del (n : Nat)
  | other
  deriving DecidableEq, Repr

def apply (rows : List Nat) : Write → List Nat
  | .ins n => rows ++ [n]
  | .del n => rows.filter (· ≠ n)
  | .other => rows

structure Part where
  pending : List (Nat × Write) := []
  copy : Option (List Nat) := none
  mark : Nat := 0
  deriving DecidableEq, Repr

def base (p : Part) : List Nat := p.copy.getD []

def view (p : Part) : List Nat := p.pending.foldl (fun rows x => apply rows x.2) (base p)

def first (p : Part) : Option Nat := (p.pending.map (·.1)).head?

def stands (p : Part) (c : List Nat) : Bool :=
  p.pending.any fun x => match x.2 with | .del n => c.contains n | _ => false

structure Run where
  answer : List Nat
  through : Nat
  deriving DecidableEq, Repr

inductive Basis | unrun | reads
  deriving DecidableEq, Repr

inductive Over | copy | store | learn
  deriving DecidableEq, Repr

inductive Watch
  | closed
  | unlanded (shown : Option (List Nat)) (owes : Bool)
  | landed (copy : List Nat) (basis : Basis) (run : Option Run) (ahead : Bool) (owes : Option Over)
      (shown : Option (List Nat))
  deriving DecidableEq, Repr

def shown : Watch → Option (List Nat)
  | .closed => none
  | .unlanded s _ => s
  | .landed _ _ _ _ _ s => s

structure State where
  here : Part := {}
  there : Part := {}
  unreleased : List Nat := []
  parked : List Nat := []
  watch : Watch := .closed
  deriving DecidableEq, Repr

inductive Shape
  | main
  | owned
  deriving DecidableEq, Repr

structure Span where
  first : Option Nat
  through : Nat

def span (sh : Shape) (st : State) : Span :=
  match sh with
  | .main => ⟨st.unreleased.head?, st.unreleased.getLast?.getD 0⟩
  | .owned => ⟨first st.here, st.here.mark⟩

def overlay (u : Span) : Watch → Watch
  | .closed => .closed
  | .unlanded s _ => .unlanded s true
  | .landed c b run ahead owes s =>
      if ahead || u.first.isSome then
        .landed c b run ahead (some (match b with | .unrun => .copy | .reads => .store)) s
      else .landed c b none ahead owes s

def ran (u : Span) (p : Part) : Watch → Watch
  | .unlanded _ true => .unlanded (some (view p)) false
  | .landed c _ run ahead (some .copy) s =>
      if ahead || u.first.isSome then .landed c .reads run ahead (some .store) s
      else .landed c .reads none ahead none (some c)
  | .landed c .reads run ahead (some .store) s =>
      if ahead || u.first.isSome then
        .landed c .reads (some ⟨view p, u.through⟩) ahead none (some (view p))
      else .landed c .reads none ahead none (some c)
  | .landed c .unrun run ahead (some .store) s => .landed c .unrun run ahead none s
  | .landed c _ run ahead (some .learn) s => .landed c .reads run ahead none s
  | w => w

def drain (u : Span) (p : Part) (w : Watch) : Watch := ran u p (ran u p (ran u p w))

def opened (u : Span) (p : Part) : Watch :=
  match p.copy with
  | none => .unlanded none true
  | some c =>
      if stands p c || u.first.isSome then overlay u (.landed c .unrun none (stands p c) none none)
      else .landed c .unrun none (stands p c) (some .learn) (some c)

def released (u : Span) (replaced : Bool) : Watch → Watch
  | .landed c b (some r) ahead owes s =>
      if u.first.all (fun f => decide (r.through < f)) then
        if ahead then .landed c b (some r) ahead (some .copy) s
        else if replaced then .landed c b none ahead owes s
        else .landed c b none ahead (match b, owes with | .unrun, none => some .learn | _, o => o) (some c)
      else .landed c b (some r) ahead owes s
  | w => w

def land (u : Span) (p : Part) (c : List Nat) : Watch → Watch
  | .closed => .closed
  | .unlanded s _ =>
      if stands p c || u.first.isSome then overlay u (.landed c .unrun none (stands p c) none s)
      else .landed c .unrun none (stands p c) (some .learn) (some c)
  | .landed _ _ run _ _ s =>
      if stands p c || u.first.isSome then overlay u (.landed c .unrun run (stands p c) none s)
      else .landed c .unrun none (stands p c) (some .learn) (some c)

def hits (w : Watch) (touches : Bool) : Bool :=
  match w with
  | .closed => false
  | .landed _ .unrun _ _ _ _ => true
  | _ => touches

inductive Event
  | watch
  | unwatch
  | commit (w : Write)
  | landed (gone : List Nat) (answer : Option (List Nat))
  | restart
  | switch
  deriving DecidableEq, Repr

def step (sh : Shape) (st : State) : Event → State
  | .watch =>
      match st.watch with
      | .closed => { st with watch := drain (span sh st) st.here (opened (span sh st) st.here) }
      | _ => st
  | .unwatch => { st with watch := .closed }
  | .commit w =>
      let st : State :=
        { st with here := { st.here with pending := st.here.pending ++ [(st.here.mark + 1, w)],
                                         mark := st.here.mark + 1 },
                  unreleased := st.unreleased ++ [st.here.mark + 1] }
      let hit := if hits st.watch (decide (w ≠ .other)) then overlay (span sh st) st.watch else st.watch
      { st with watch := drain (span sh st) st.here hit }
  | .landed gone answer =>
      let touches := st.here.pending.any fun x => gone.contains x.1 && decide (x.2 ≠ .other)
      let st : State :=
        { st with here := { st.here with pending := st.here.pending.filter (fun x => !gone.contains x.1),
                                         copy := match answer with | some c => some c | none => st.here.copy },
                  unreleased := st.unreleased.filter (fun s => !gone.contains s) }
      let w1 := released (span sh st) answer.isSome st.watch
      let w2 := match answer with | some c => land (span sh st) st.here c w1 | none => w1
      let hit := if hits w2 touches then overlay (span sh st) w2 else w2
      { st with watch := drain (span sh st) st.here hit }
  | .restart => { st with unreleased := [], parked := [], watch := .closed }
  | .switch =>
      let st : State :=
        { st with here := st.there, there := st.here, unreleased := st.parked, parked := st.unreleased }
      match st.watch with
      | .closed => st
      | _ => { st with watch := drain (span sh st) st.here (.unlanded none true) }

def run (sh : Shape) (st : State) : List Event → State
  | [] => st
  | e :: es => run sh (step sh st e) es

def sees (sh : Shape) (es : List Event) : Option (List Nat) := shown (run sh {} es).watch

def Wf (p : Part) : Prop :=
  (p.pending.map (·.1)).Pairwise (· < ·) ∧ ∀ x ∈ p.pending, x.1 ≤ p.mark

def Rest (p : Part) : Watch → Prop
  | .closed => True
  | .unlanded s owes => owes = false ∧ s = some (view p)
  | .landed c b run ahead owes s =>
      owes = none ∧ b = .reads ∧ p.copy = some c ∧ s = some (view p) ∧
        match run with
        | none => ∀ x ∈ p.pending, x.2 = .other
        | some r => ∀ x ∈ p.pending, x.2 ≠ .other → x.1 ≤ r.through

def Good (st : State) : Prop := Wf st.here ∧ Wf st.there ∧ Rest st.here st.watch

theorem fold_other (l : List (Nat × Write)) (b : List Nat) (h : ∀ x ∈ l, x.2 = .other) :
    l.foldl (fun rows x => apply rows x.2) b = b := by
  induction l generalizing b with
  | nil => rfl
  | cons y ys ih =>
      have hy : y.2 = .other := h y (by simp)
      simp only [List.foldl_cons, hy, apply]
      exact ih b (fun x hx => h x (by simp [hx]))

theorem fold_filter (q : Nat × Write → Bool) (l : List (Nat × Write)) (b : List Nat)
    (h : ∀ x ∈ l, q x = false → x.2 = .other) :
    (l.filter q).foldl (fun rows x => apply rows x.2) b = l.foldl (fun rows x => apply rows x.2) b := by
  induction l generalizing b with
  | nil => rfl
  | cons y ys ih =>
      have rest : ∀ x ∈ ys, q x = false → x.2 = .other := fun x hx => h x (by simp [hx])
      by_cases hq : q y = true
      · simp only [List.filter_cons, hq, ite_true, List.foldl_cons]
        exact ih _ rest
      · have hf : q y = false := by simpa using hq
        have hy : y.2 = .other := h y (by simp) hf
        simp only [List.filter_cons, hf, List.foldl_cons, hy]
        have hb : apply b Write.other = b := rfl
        simp only [Bool.false_eq_true, ite_false, hb]
        exact ih b rest

theorem head_least (l : List (Nat × Write)) (f : Nat) (hs : (l.map (·.1)).Pairwise (· < ·))
    (hf : (l.map (·.1)).head? = some f) : ∀ x ∈ l, f ≤ x.1 := by
  cases l with
  | nil => simp at hf
  | cons y ys =>
      simp at hf
      intro x hx
      simp at hx
      rcases hx with rfl | hx
      · exact Nat.le_of_eq hf.symm
      · simp only [List.map_cons, List.pairwise_cons] at hs
        have := hs.1 x.1 (List.mem_map_of_mem hx)
        omega

theorem first_none (p : Part) : first p = none ↔ p.pending = [] := by
  unfold first
  cases p.pending <;> simp

theorem view_empty (p : Part) (c : List Nat) (hc : p.copy = some c) (h : p.pending = []) :
    view p = c := by
  simp [view, base, hc, h]

theorem view_others (p : Part) (c : List Nat) (hc : p.copy = some c)
    (h : ∀ x ∈ p.pending, x.2 = .other) : view p = c := by
  unfold view
  rw [fold_other _ _ h]
  simp [base, hc]

theorem drain_store (u : Span) (p : Part) (c : List Nat) (run : Option Run) (ahead : Bool)
    (s : Option (List Nat)) (h : (ahead || u.first.isSome) = true) :
    drain u p (.landed c .reads run ahead (some .store) s) =
      .landed c .reads (some ⟨view p, u.through⟩) ahead none (some (view p)) := by
  simp [drain, ran, h]

theorem drain_copy (u : Span) (p : Part) (c : List Nat) (b : Basis) (run : Option Run) (ahead : Bool)
    (s : Option (List Nat)) (h : (ahead || u.first.isSome) = true) :
    drain u p (.landed c b run ahead (some .copy) s) =
      .landed c .reads (some ⟨view p, u.through⟩) ahead none (some (view p)) := by
  cases b <;> simp [drain, ran, h]

theorem drain_learn (u : Span) (p : Part) (c : List Nat) (b : Basis) (run : Option Run) (ahead : Bool)
    (s : Option (List Nat)) :
    drain u p (.landed c b run ahead (some .learn) s) = .landed c .reads run ahead none s := by
  cases b <;> simp [drain, ran]

theorem drain_none (u : Span) (p : Part) (c : List Nat) (b : Basis) (run : Option Run) (ahead : Bool)
    (s : Option (List Nat)) :
    drain u p (.landed c b run ahead none s) = .landed c b run ahead none s := by
  cases b <;> simp [drain, ran]

theorem drain_owed (u : Span) (p : Part) (s : Option (List Nat)) :
    drain u p (.unlanded s true) = .unlanded (some (view p)) false := by
  simp [drain, ran]

theorem drain_quiet (u : Span) (p : Part) (s : Option (List Nat)) :
    drain u p (.unlanded s false) = .unlanded s false := by
  simp [drain, ran]

theorem drain_closed (u : Span) (p : Part) : drain u p .closed = .closed := by
  simp [drain, ran]

theorem rest_run (p : Part) (c : List Nat) (ahead : Bool) (hw : Wf p) (hc : p.copy = some c) :
    Rest p (.landed c .reads (some ⟨view p, p.mark⟩) ahead none (some (view p))) := by
  refine ⟨rfl, rfl, hc, rfl, ?_⟩
  intro x hx _
  exact hw.2 x hx

theorem rest_opened (p : Part) (hw : Wf p) :
    Rest p (drain ⟨first p, p.mark⟩ p (opened ⟨first p, p.mark⟩ p)) := by
  unfold opened
  cases hc : p.copy with
  | none => simp only; rw [drain_owed]; exact ⟨rfl, rfl⟩
  | some c =>
      simp only
      by_cases h : (stands p c || (first p).isSome) = true
      · simp only [h, ite_true, overlay]
        rw [drain_copy _ _ _ _ _ _ _ h]
        exact rest_run p c _ hw hc
      · have h' : (stands p c || (first p).isSome) = false := by simpa using h
        simp only [h', Bool.false_eq_true, ite_false]
        rw [drain_learn]
        have hn : first p = none := by
          cases hf : first p with
          | none => rfl
          | some f => simp [hf] at h
        have he := (first_none p).1 hn
        refine ⟨rfl, rfl, hc, by rw [view_empty p c hc he], ?_⟩
        intro x hx
        rw [he] at hx
        cases hx

theorem rest_commit (p : Part) (w : Write) (wt : Watch) (hw : Wf p) (h : Rest p wt) :
    Rest { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 }
      (drain ⟨first { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 }, p.mark + 1⟩
        { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 }
        (if hits wt (decide (w ≠ .other)) then
          overlay ⟨first { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 }, p.mark + 1⟩ wt
         else wt)) ∧
      Wf { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 } := by
  have hwf : Wf { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 } := by
    constructor
    · simp only [List.map_append, List.map_cons, List.map_nil, List.pairwise_append]
      refine ⟨hw.1, by simp, ?_⟩
      intro a ha b hb
      simp at hb
      rcases List.mem_map.1 ha with ⟨x, hx, rfl⟩
      have := hw.2 x hx
      omega
    · intro x hx
      simp at hx
      rcases hx with hx | hx
      · have := hw.2 x hx
        show x.1 ≤ p.mark + 1
        omega
      · rw [hx]
        exact Nat.le_refl _
  have hf : (first { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 }).isSome = true := by
    unfold first
    cases p.pending <;> simp
  have hv : view { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 } = apply (view p) w := by
    simp [view, base, List.foldl_append]
  refine ⟨?_, hwf⟩
  cases wt with
  | closed => simp [hits, drain_closed, Rest]
  | unlanded s owes =>
      obtain ⟨rfl, hs⟩ := h
      by_cases ht : w = .other
      · subst ht
        simp only [hits, ne_eq, not_true, decide_false, Bool.false_eq_true, ite_false]
        rw [drain_quiet]
        exact ⟨rfl, by rw [hv, hs]; rfl⟩
      · simp only [hits, ne_eq, ht, not_false_eq_true, decide_true, ite_true, overlay]
        rw [drain_owed]
        exact ⟨rfl, rfl⟩
  | landed c b run ahead owes s =>
      obtain ⟨rfl, rfl, hc, hs, hr⟩ := h
      by_cases ht : w = .other
      · subst ht
        simp only [hits, ne_eq, not_true, decide_false, Bool.false_eq_true, ite_false]
        rw [drain_none]
        refine ⟨rfl, rfl, hc, by rw [hv, hs]; rfl, ?_⟩
        cases run with
        | none =>
            intro x hx
            simp at hx
            rcases hx with hx | hx
            · exact hr x hx
            · rw [hx]
        | some r =>
            intro x hx hne
            simp at hx
            rcases hx with hx | hx
            · exact hr x hx hne
            · rw [hx] at hne; exact absurd rfl hne
      · have hcond : (ahead ||
            (first { p with pending := p.pending ++ [(p.mark + 1, w)], mark := p.mark + 1 }).isSome) = true := by
          simp [hf]
        simp only [hits, ne_eq, ht, not_false_eq_true, decide_true, ite_true, overlay, hcond]
        rw [drain_store _ _ _ _ _ _ hcond]
        exact rest_run _ c ahead hwf hc

theorem wf_filter (p : Part) (q : Nat × Write → Bool) (c : Option (List Nat)) (hw : Wf p) :
    Wf { p with pending := p.pending.filter q, copy := c } := by
  constructor
  · exact List.Pairwise.sublist (List.Sublist.map _ (List.filter_sublist)) hw.1
  · intro x hx
    exact hw.2 x (List.mem_filter.1 hx).1

theorem land_form (u : Span) (p : Part) (c : List Nat) (w : Watch) (hw : w ≠ .closed) :
    ∃ run s, land u p c w =
      if stands p c || u.first.isSome then .landed c .unrun run (stands p c) (some .copy) s
      else .landed c .unrun none (stands p c) (some .learn) (some c) := by
  cases w with
  | closed => exact absurd rfl hw
  | unlanded s owes =>
      refine ⟨none, s, ?_⟩
      by_cases h : (stands p c || u.first.isSome) = true <;> simp [land, overlay, h]
  | landed c0 b run ahead owes s =>
      refine ⟨run, s, ?_⟩
      by_cases h : (stands p c || u.first.isSome) = true <;> simp [land, overlay, h]

theorem released_closed (u : Span) (r : Bool) (w : Watch) (h : w ≠ .closed) : released u r w ≠ .closed := by
  cases w with
  | closed => exact absurd rfl h
  | unlanded s owes => simp [released]
  | landed c b run ahead owes s =>
      cases run with
      | none => simp [released]
      | some x =>
          simp only [released]
          split
          · split
            · simp
            · split <;> simp
          · simp

theorem rest_answer (p : Part) (c : List Nat) (u : Span) (w : Watch) (touches : Bool)
    (hu : u = ⟨first p, p.mark⟩) (hw : Wf p) (hc : p.copy = some c) :
    Rest p (drain u p (if hits (land u p c w) touches then overlay u (land u p c w) else land u p c w)) := by
  by_cases hcl : w = .closed
  · subst hcl
    simp [land, hits, drain_closed, Rest]
  · obtain ⟨run, s, hl⟩ := land_form u p c w hcl
    rw [hl]
    by_cases h : (stands p c || u.first.isSome) = true
    · simp only [h, ite_true, hits, overlay]
      rw [drain_copy _ _ _ _ _ _ _ h]
      subst hu
      exact rest_run p c _ hw hc
    · have h' : (stands p c || u.first.isSome) = false := by simpa using h
      simp only [h', Bool.false_eq_true, ite_false, hits, ite_true, overlay]
      rw [drain_learn]
      subst hu
      have hn : first p = none := by
        cases hf : first p with
        | none => rfl
        | some f => simp [hf] at h
      have he := (first_none p).1 hn
      refine ⟨rfl, rfl, hc, by rw [view_empty p c hc he], ?_⟩
      intro x hx
      rw [he] at hx
      cases hx

theorem older_other (p q : Part) (t : Nat) (hwq : Wf q) (hsub : ∀ x ∈ q.pending, x ∈ p.pending)
    (hr : ∀ x ∈ p.pending, x.2 ≠ .other → x.1 ≤ t)
    (hcond : ((first q).all fun f => decide (t < f)) = true) : ∀ x ∈ q.pending, x.2 = .other := by
  intro x hx
  by_cases hne : x.2 = .other
  · exact hne
  · exfalso
    have hle := hr x (hsub x hx) hne
    cases hf : first q with
    | none =>
        rw [(first_none q).1 hf] at hx
        cases hx
    | some f =>
        simp [hf] at hcond
        unfold first at hf
        have := head_least q.pending f hwq.1 hf x hx
        omega

theorem rest_release (p : Part) (gone : List Nat) (wt : Watch) (q : Part)
    (hq : q = { p with pending := p.pending.filter (fun x => !gone.contains x.1), copy := p.copy })
    (u : Span) (hu : u = ⟨first q, q.mark⟩) (touches : Bool)
    (ht : touches = p.pending.any fun x => gone.contains x.1 && decide (x.2 ≠ .other))
    (hw : Wf p) (h : Rest p wt) :
    Rest q (drain u q
      (if hits (released u false wt) touches then overlay u (released u false wt) else released u false wt)) := by
  have hwq : Wf q := by rw [hq]; exact wf_filter p _ _ hw
  have hcq : q.copy = p.copy := by rw [hq]
  have hsub : ∀ x ∈ q.pending, x ∈ p.pending := by
    intro x hx
    rw [hq] at hx
    exact (List.mem_filter.1 hx).1
  have hview : touches = false → view q = view p := by
    intro hf
    rw [hf] at ht
    have hall : ∀ x ∈ p.pending, (!gone.contains x.1) = false → x.2 = .other := by
      intro x hx hg
      have := List.any_eq_false.1 ht.symm x hx
      simp at hg
      simp [hg] at this
      simpa using this
    unfold view
    have hb : base q = base p := by simp [base, hcq]
    rw [hb, hq]
    exact fold_filter _ _ _ hall
  cases wt with
  | closed => simp [released, hits, drain_closed, Rest]
  | unlanded s owes =>
      obtain ⟨rfl, hs⟩ := h
      simp only [released]
      cases htc : touches with
      | false =>
          simp only [hits, Bool.false_eq_true, ite_false]
          rw [drain_quiet]
          exact ⟨rfl, by rw [hs, hview htc]⟩
      | true =>
          simp only [hits, ite_true, overlay]
          rw [drain_owed]
          exact ⟨rfl, rfl⟩
  | landed c b run ahead owes s =>
      obtain ⟨rfl, rfl, hc, hs, hr⟩ := h
      have hcq' : q.copy = some c := by rw [hcq, hc]
      cases run with
      | none =>
          have htf : touches = false := by
            rw [ht]
            apply List.any_eq_false.2
            intro x hx
            simp [hr x hx]
          simp only [released, hits, htf, Bool.false_eq_true, ite_false]
          rw [drain_none]
          exact ⟨rfl, rfl, hcq', by rw [hs, hview htf], fun x hx => hr x (hsub x hx)⟩
      | some r =>
          simp only [released]
          by_cases hcond : (u.first.all fun f => decide (r.through < f)) = true
          · simp only [hcond, ite_true]
            cases ahead with
            | true =>
                simp only [ite_true]
                cases htc : touches with
                | false =>
                    simp only [hits, Bool.false_eq_true, ite_false]
                    rw [drain_copy _ _ _ _ _ _ _ (by simp)]
                    subst hu
                    exact rest_run q c _ hwq hcq'
                | true =>
                    simp only [hits, ite_true, overlay, Bool.true_or]
                    rw [drain_store _ _ _ _ _ _ (by simp)]
                    subst hu
                    exact rest_run q c _ hwq hcq'
            | false =>
                simp only [Bool.false_eq_true, ite_false]
                have hk : ∀ x ∈ q.pending, x.2 = .other := by
                  subst hu
                  exact older_other p q r.through hwq hsub hr hcond
                have hrest : Rest q (.landed c .reads none false none (some c)) :=
                  ⟨rfl, rfl, hcq', by rw [view_others q c hcq' hk], hk⟩
                cases htc : touches with
                | false =>
                    simp only [hits, Bool.false_eq_true, ite_false]
                    rw [drain_none]
                    exact hrest
                | true =>
                    simp only [hits, ite_true, overlay, Bool.false_or]
                    by_cases hf : u.first.isSome = true
                    · simp only [hf, ite_true]
                      rw [drain_store _ _ _ _ _ _ (by simp [hf])]
                      subst hu
                      exact rest_run q c _ hwq hcq'
                    · simp only [hf]
                      simp only [Bool.false_eq_true, ite_false]
                      rw [drain_none]
                      exact hrest
          · have hfs : u.first.isSome = true := by
              cases hf : u.first with
              | none => simp [hf] at hcond
              | some f => rfl
            simp only [hcond]
            simp only [Bool.false_eq_true, ite_false]
            cases htc : touches with
            | false =>
                simp only [hits, Bool.false_eq_true, ite_false]
                rw [drain_none]
                exact ⟨rfl, rfl, hcq', by rw [hs, hview htc], fun x hx hne => hr x (hsub x hx) hne⟩
            | true =>
                simp only [hits, ite_true, overlay, hfs, Bool.or_true]
                rw [drain_store _ _ _ _ _ _ (by simp [hfs])]
                subst hu
                exact rest_run q c _ hwq hcq'

theorem good_step (st : State) (e : Event) (h : Good st) : Good (step .owned st e) := by
  obtain ⟨here, there, un, pk, watch⟩ := st
  obtain ⟨hh, ht, hr⟩ := h
  cases e with
  | watch =>
      cases watch with
      | closed => exact ⟨hh, ht, rest_opened here hh⟩
      | unlanded s owes => exact ⟨hh, ht, hr⟩
      | landed c b run ahead owes s => exact ⟨hh, ht, hr⟩
  | unwatch => exact ⟨hh, ht, trivial⟩
  | commit w =>
      have := rest_commit here w watch hh hr
      exact ⟨this.2, ht, this.1⟩
  | landed gone answer =>
      cases answer with
      | none =>
          exact ⟨wf_filter here _ _ hh, ht, rest_release here gone watch _ rfl _ rfl _ rfl hh hr⟩
      | some c =>
          exact ⟨wf_filter here _ _ hh, ht,
            rest_answer _ c _ _ _ rfl (wf_filter here _ _ hh) rfl⟩
  | restart => exact ⟨hh, ht, trivial⟩
  | switch =>
      cases watch with
      | closed => exact ⟨ht, hh, trivial⟩
      | unlanded s owes =>
          refine ⟨ht, hh, ?_⟩
          show Rest there (drain ⟨first there, there.mark⟩ there (.unlanded none true))
          rw [drain_owed]
          exact ⟨rfl, rfl⟩
      | landed c b run ahead owes s =>
          refine ⟨ht, hh, ?_⟩
          show Rest there (drain ⟨first there, there.mark⟩ there (.unlanded none true))
          rw [drain_owed]
          exact ⟨rfl, rfl⟩

theorem good_start : Good {} := by
  refine ⟨⟨by simp, ?_⟩, ⟨by simp, ?_⟩, trivial⟩ <;> intro x hx <;> cases hx

theorem good_run (es : List Event) : ∀ st, Good st → Good (run .owned st es) := by
  induction es with
  | nil => intro st h; exact h
  | cons e es ih => intro st h; exact ih _ (good_step st e h)

theorem open_shows (st : State) (h : Good st) (ho : st.watch ≠ .closed) :
    shown st.watch = some (view st.here) := by
  obtain ⟨_, _, hr⟩ := h
  cases hw : st.watch with
  | closed => exact absurd hw ho
  | unlanded s owes => rw [hw] at hr; exact hr.2
  | landed c b run ahead owes s => rw [hw] at hr; exact hr.2.2.2.1

theorem always (es : List Event) (ho : (run .owned {} es).watch ≠ .closed) :
    sees .owned es = some (view (run .owned {} es).here) :=
  open_shows _ (good_run es _ good_start) ho

theorem owned_blind (st : State) (u k : List Nat) (e : Event) :
    (step .owned { st with unreleased := u, parked := k } e).here = (step .owned st e).here ∧
      (step .owned { st with unreleased := u, parked := k } e).there = (step .owned st e).there ∧
      (step .owned { st with unreleased := u, parked := k } e).watch = (step .owned st e).watch := by
  obtain ⟨here, there, un, pk, watch⟩ := st
  cases e with
  | watch => cases watch <;> exact ⟨rfl, rfl, rfl⟩
  | unwatch => exact ⟨rfl, rfl, rfl⟩
  | commit w => exact ⟨rfl, rfl, rfl⟩
  | landed gone answer => exact ⟨rfl, rfl, rfl⟩
  | restart => exact ⟨rfl, rfl, rfl⟩
  | switch => cases watch <;> exact ⟨rfl, rfl, rfl⟩

theorem restart_same (st : State) :
    (step .owned (step .owned st .restart) .watch).watch =
      (step .owned (step .owned st .unwatch) .watch).watch := by
  obtain ⟨here, there, un, pk, watch⟩ := st
  rfl

theorem fresh_quiet (p : Part) (c : List Nat) (hc : p.copy = some c) (hp : p.pending ≠ []) :
    shown (opened ⟨first p, p.mark⟩ p) = none ∧
      shown (ran ⟨first p, p.mark⟩ p (opened ⟨first p, p.mark⟩ p)) = none ∧
      shown (ran ⟨first p, p.mark⟩ p (ran ⟨first p, p.mark⟩ p (opened ⟨first p, p.mark⟩ p))) =
        some (view p) := by
  have hf : (first p).isSome = true := by
    unfold first
    cases hl : p.pending with
    | nil => exact absurd hl hp
    | cons y ys => simp
  simp [opened, hc, hf, overlay, ran, shown]

def written : List Event := [.watch, .landed [] (some []), .commit (.ins 1)]
example : sees .main (written ++ [.restart, .watch]) = some [] := by decide
example : sees .owned (written ++ [.restart, .watch]) = some [1] := by decide
example : sees .main (written ++ [.unwatch, .watch]) = some [1] := by decide
example : sees .main [.commit (.ins 1), .restart, .watch] = some [1] := by decide
example : sees .main (written ++ [.restart, .watch, .commit .other]) = some [] := by decide
example : sees .main (written ++ [.restart, .watch, .commit .other, .unwatch, .watch]) = some [1] := by
  decide
example : sees .main (written ++ [.restart, .watch, .commit (.ins 2)]) = some [1, 2] := by decide
example : sees .main [.watch, .landed [] (some [1, 2]), .commit (.del 2), .restart, .watch] = some [1] := by
  decide
example : sees .main (written ++ [.restart, .watch, .landed [1] (some [1])]) = some [1] := by decide
example : sees .main (written ++ [.restart, .switch, .switch, .watch]) = some [] := by decide
example : sees .main (written ++ [.unwatch, .switch, .switch, .watch]) = some [1] := by decide
example : sees .owned (written ++ [.restart, .switch, .switch, .watch]) = some [1] := by decide
example : sees .main (written ++ [.restart, .watch, .landed [] (some [7])]) = some [7] := by decide
example : sees .owned (written ++ [.restart, .watch, .landed [] (some [7])]) = some [7, 1] := by decide

end Embedded.Unsent
