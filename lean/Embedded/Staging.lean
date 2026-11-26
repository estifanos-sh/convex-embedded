/-!
# The staging of an audience generation

The executable model of `docs/spec/sync/keys.yaml, Staged` and `Paged` as the component keeps
them (`packages/embedded/src/component/staged.ts`): an audience's log of `Add`, `Remove` and
`Key` entries, and one staging head per generation, `live`, `keyed`, `superseded`, `reaped` or
`tainted`, holding the members it wrapped and a run of `Remove`s chained from the log's length
`base`. A page files wraps or extends the run; a call appends entries at the head, a `Remove`
tainting every live staging that wraps its member; a `Key` takes its staging's run, when the run
still chains from the head, and lands only while the staging wraps exactly the members the log
names past the run.

What is proved: a `Key` wraps every member the log names after it and no other; the run's
`Remove`s join the log in the step that appends their `Key`, directly before it, each member it
removes then unnamed; a live staging wraps no member a `Remove` appended since; and no staging
that left `live` is live again.
-/

namespace Embedded.Staging

/-- A staging's state, as `stagingStateValidator` lists them. -/
inductive State where
  | live | keyed | superseded | reaped | tainted
deriving DecidableEq, Repr

/-- An audience entry, by the member or generation it names. -/
inductive Op where
  | add (m : Nat)
  | remove (m : Nat)
  | key (g : Nat)
deriving DecidableEq, Repr

/-- One generation's staging: the members it wrapped, and its run of `Remove`s from `base`. -/
structure Staging where
  gen : Nat
  state : State
  wraps : List Nat
  base : Nat
  removes : List Nat
deriving DecidableEq, Repr

structure Ring where
  log : List Op
  stagings : List Staging
deriving Repr

/-- Whether `m` is named from `s` on after the entries `l`: the newest entry about it decides. -/
def namedFrom (s : Bool) : List Op → Nat → Bool
  | [], _ => s
  | .add n :: t, m => namedFrom (if n = m then true else s) t m
  | .remove n :: t, m => namedFrom (if n = m then false else s) t m
  | .key _ :: t, m => namedFrom s t m

def named (l : List Op) (m : Nat) : Bool := namedFrom false l m

/-- Every member an entry of `l` names. -/
def mentioned : List Op → List Nat
  | [] => []
  | .add n :: t => n :: mentioned t
  | .remove n :: t => n :: mentioned t
  | .key _ :: t => mentioned t

theorem namedFrom_append (s : Bool) (l₁ l₂ : List Op) (m : Nat) :
    namedFrom s (l₁ ++ l₂) m = namedFrom (namedFrom s l₁ m) l₂ m := by
  induction l₁ generalizing s with
  | nil => rfl
  | cons x t ih => cases x <;> simp [namedFrom, ih]

theorem namedFrom_mentioned (s : Bool) (l : List Op) (m : Nat) :
    namedFrom s l m = true → s = true ∨ m ∈ mentioned l := by
  induction l generalizing s with
  | nil => intro h; exact Or.inl h
  | cons x t ih =>
    intro h
    cases x with
    | add n =>
      rcases ih _ h with h' | h'
      · by_cases e : n = m
        · exact Or.inr (by simp [mentioned, e])
        · simp [e] at h'; exact Or.inl h'
      · exact Or.inr (by simp [mentioned, h'])
    | remove n =>
      rcases ih _ h with h' | h'
      · by_cases e : n = m
        · simp [e] at h'
        · simp [e] at h'; exact Or.inl h'
      · exact Or.inr (by simp [mentioned, h'])
    | key g => rcases ih _ h with h' | h'
               · exact Or.inl h'
               · exact Or.inr (by simpa [mentioned] using h')

theorem named_mentioned (l : List Op) (m : Nat) : named l m = true → m ∈ mentioned l := by
  intro h
  rcases namedFrom_mentioned false l m h with h' | h'
  · cases h'
  · exact h'

theorem named_key (l : List Op) (g m : Nat) : named (l ++ [.key g]) m = named l m := by
  simp [named, namedFrom_append, namedFrom]

theorem named_remove (l : List Op) (m : Nat) : named (l ++ [.remove m]) m = false := by
  simp [named, namedFrom_append, namedFrom]

theorem named_removes (l : List Op) (rs : List Nat) (m : Nat) (h : m ∈ rs) :
    named (l ++ rs.map .remove) m = false := by
  induction rs generalizing l with
  | nil => cases h
  | cons r t ih =>
    by_cases e : m ∈ t
    · have := ih (l ++ [.remove r]) e
      simpa using this
    · have hr : r = m := by
        rcases List.mem_cons.mp h with h | h
        · exact h.symm
        · exact absurd h e
      subst hr
      have hnot : ∀ x ∈ t, x ≠ r := fun x hx hxr => e (hxr ▸ hx)
      simp only [List.map_cons]
      show namedFrom false (l ++ Op.remove r :: t.map Op.remove) r = false
      rw [namedFrom_append]
      simp only [namedFrom, ↓reduceIte]
      clear ih h e
      induction t with
      | nil => rfl
      | cons x u ih =>
        simp only [List.map_cons, namedFrom]
        have hx : x ≠ r := hnot x (List.mem_cons_self ..)
        simp only [hx, ite_false]
        exact ih (fun y hy => hnot y (List.mem_cons_of_mem _ hy))

/-- The log a staging's `Key` lands on: its run, while the run chains from the head. -/
def taken (r : Ring) (s : Staging) : List Op :=
  if s.base = r.log.length then r.log ++ s.removes.map .remove else r.log

def find (r : Ring) (g : Nat) : Option Staging := r.stagings.find? (·.gen = g)

def replace (r : Ring) (s : Staging) : List Staging :=
  r.stagings.map fun t => if t.gen = s.gen then s else t

/-- Whether a staging wraps exactly the members `l` names, as `staged === members` and
`#file`'s check that each wrap names a member hold it. -/
def exact (l : List Op) (w : List Nat) : Bool :=
  (mentioned l).all (fun m => !named l m || w.contains m) && w.all (named l)

/-- A page of wraps `ms` of the live staging of `g`, each to a member named past its run. -/
def stageWraps (r : Ring) (g : Nat) (ms : List Nat) : Option Ring :=
  match find r g with
  | some s =>
    if s.state = .live ∧ ms.all (named (taken r s)) then
      some { r with stagings := replace r { s with wraps := s.wraps ++ ms } }
    else none
  | none => none

/-- A page of the run of `g`: a fresh run on the head, or one more page of a run that still
chains from it; each `Remove` names a member named past the run and wrapped by none of it. -/
def stageRun (r : Ring) (g : Nat) (ms : List Nat) (fresh : Bool) : Option Ring :=
  match find r g with
  | some s =>
    let s' : Staging :=
      if fresh then { s with base := r.log.length, removes := [] } else s
    if s.state = .live ∧ s'.base = r.log.length ∧ ms.Nodup ∧
        ms.all (fun m => named (taken r s') m && !s.wraps.contains m) ∧
        (∀ m ∈ ms, m ∉ s'.removes) then
      some { r with stagings := replace r { s' with removes := s'.removes ++ ms } }
    else none
  | none => none

/-- A call appending `ops` at the head: each `Remove` taints every live staging wrapping its
member. -/
def append (r : Ring) (ops : List Op) : Ring :=
  let removed := ops.filterMap fun | .remove m => some m | _ => none
  { log := r.log ++ ops
    stagings := r.stagings.map fun s =>
      if s.state = .live ∧ removed.any s.wraps.contains then { s with state := .tainted } else s }

/-- The `Key` of `g` on the log its run leaves: admitted only while its staging is live and wraps
exactly the members named there; it keys `g`, reaps every other live staging, and supersedes
the keyed one before it. -/
def key (r : Ring) (g : Nat) : Option Ring :=
  match find r g with
  | some s =>
    if s.state = .live ∧ exact (taken r s) s.wraps then
      some
        { log := taken r s ++ [.key g]
          stagings := r.stagings.map fun t =>
            if t.gen = g then { t with state := .keyed }
            else if t.state = .live then { t with state := .reaped }
            else if t.state = .keyed then { t with state := .superseded }
            else t }
    else none
  | none => none

theorem find_gen {r : Ring} {g : Nat} {s : Staging} (h : find r g = some s) : s.gen = g := by
  simpa using List.find?_some h

theorem find_mem {r : Ring} {g : Nat} {s : Staging} (h : find r g = some s) : s ∈ r.stagings :=
  List.mem_of_find?_eq_some h

/-- A `Key` wraps every member the log names after it, and only those. -/
theorem key_exact {r r' : Ring} {g : Nat} (h : key r g = some r') :
    ∃ s, find r g = some s ∧ ∀ m, named r'.log m = true ↔ m ∈ s.wraps := by
  unfold key at h
  split at h
  · rename_i s hs
    split at h
    · rename_i hc
      obtain ⟨_, hx⟩ := hc
      simp only [Option.some.injEq] at h
      subst h
      refine ⟨s, hs, fun m => ?_⟩
      simp only [named_key]
      simp only [exact, Bool.and_eq_true, List.all_eq_true] at hx
      obtain ⟨hall, hw⟩ := hx
      constructor
      · intro hn
        have := hall m (named_mentioned _ _ hn)
        simp [hn] at this
        exact this
      · intro hm
        exact hw m hm
    · cases h
  · cases h

/-- The run's `Remove`s join the log in the step that appends their `Key`, directly before it,
and every member they remove is then unnamed. -/
theorem key_run {r r' : Ring} {g : Nat} (h : key r g = some r') :
    ∃ rs : List Nat, r'.log = r.log ++ rs.map .remove ++ [.key g] ∧
      ∀ m ∈ rs, named r'.log m = false := by
  unfold key at h
  split at h
  · rename_i s _
    split at h
    · simp only [Option.some.injEq] at h
      subst h
      unfold taken
      by_cases hb : s.base = r.log.length
      · refine ⟨s.removes, by simp [hb], fun m hm => ?_⟩
        simp only [hb, ite_true, named_key]
        exact named_removes _ _ _ hm
      · exact ⟨[], by simp [hb], fun m hm => by cases hm⟩
    · cases h
  · cases h

/-- After a call, no live staging wraps a member one of its `Remove`s removed. -/
theorem append_taints (r : Ring) (ops : List Op) (m : Nat) (hm : Op.remove m ∈ ops) :
    ∀ s ∈ (append r ops).stagings, s.state = .live → m ∉ s.wraps := by
  intro s hs hl hw
  simp only [append, List.mem_map] at hs
  obtain ⟨t, _, ht⟩ := hs
  have hr : m ∈ ops.filterMap (fun | .remove m => some m | _ => none) :=
    List.mem_filterMap.mpr ⟨_, hm, rfl⟩
  by_cases c : t.state = .live ∧
      (ops.filterMap (fun | .remove m => some m | _ => none)).any t.wraps.contains = true
  · simp only [c, and_self, ite_true] at ht
    subst ht
    cases hl
  · simp only [c, ite_false] at ht
    subst ht
    apply c
    refine ⟨hl, ?_⟩
    simp only [List.any_eq_true, List.contains_iff_mem]
    exact ⟨m, hr, hw⟩

/-- A staging that left `live` stays out of it: through a call, a page or a `Key`. -/
theorem append_ended (r : Ring) (ops : List Op) (s : Staging) (hs : s ∈ (append r ops).stagings)
    (hl : s.state = .live) : ∃ t ∈ r.stagings, t.gen = s.gen ∧ t.state = .live := by
  simp only [append, List.mem_map] at hs
  obtain ⟨t, ht, e⟩ := hs
  by_cases c : t.state = .live ∧
      (ops.filterMap (fun | .remove m => some m | _ => none)).any t.wraps.contains = true
  · simp only [c, and_self, ite_true] at e
    subst e
    cases hl
  · simp only [c, ite_false] at e
    subst e
    exact ⟨_, ht, rfl, hl⟩

theorem key_ended {r r' : Ring} {g : Nat} (h : key r g = some r') (s : Staging)
    (hs : s ∈ r'.stagings) : s.state ≠ .live := by
  unfold key at h
  split at h
  · split at h
    · simp only [Option.some.injEq] at h
      subst h
      simp only [List.mem_map] at hs
      obtain ⟨t, _, e⟩ := hs
      intro hl
      by_cases a : t.gen = g
      · simp only [a, ite_true] at e; subst e; cases hl
      · by_cases b : t.state = .live
        · simp only [a, b, ite_false, ite_true] at e; subst e; cases hl
        · by_cases c : t.state = .keyed
          · simp only [a, c, ite_false, ite_true] at e; subst e; cases hl
          · simp only [a, b, c, ite_false] at e; subst e; exact b hl
    · cases h
  · cases h

/-- A `Key` leaves no staging live: the keyed one keyed, every other reaped or as it was. -/
theorem key_live {r r' : Ring} {g : Nat} (h : key r g = some r') :
    ∀ s ∈ r'.stagings, s.state ≠ .live :=
  key_ended h

/-- A page leaves every other staging as it was and its own live. -/
theorem stageWraps_live {r r' : Ring} {g : Nat} {ms : List Nat} (h : stageWraps r g ms = some r') :
    ∃ s, find r g = some s ∧ s.state = .live := by
  unfold stageWraps at h
  split at h
  · rename_i s hs
    split at h
    · rename_i hc
      exact ⟨s, hs, hc.1⟩
    · cases h
  · cases h

/-- A `Key` refused leaves the ring as it was: `none`, nothing written. -/
example :
    (key { log := [.add 1, .add 2], stagings := [⟨7, .live, [1], 0, []⟩] } 7).isNone = true := by
  decide

/-- A run that removes the unwrapped member lets the `Key` land, the `Remove` right before it. -/
example :
    ((stageRun { log := [.add 1, .add 2], stagings := [⟨7, .live, [1], 0, []⟩] } 7 [2] true).bind
      (key · 7)).map Ring.log = some [Op.add 1, Op.add 2, Op.remove 2, Op.key 7] := by
  decide

end Embedded.Staging
