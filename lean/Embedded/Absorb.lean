/-!
# A nested mutation's run is absorbed into its caller's

The model of one writer for pushed, hosted and nested mutations (docs/spec/mutations/replay.yaml).
Every write goes straight to the database, which a nested mutation shares, and each run keeps only
what the component must judge or file: the ids it inserted, in order, and for each held field it
wrote the value the row held before its first write and the value it left. A nested mutation runs in
Convex's subtransaction with a `Ran` of its own, which its caller absorbs when it returns; one that
throws rolls its rows back and its `Ran` is never seen.

`flat` is the same run with the nesting erased and every thrown call's work removed. The two leave
the same database and the same `Ran` (`absorbed_is_flat`), so a thrown call leaves no part of its
own (`caught_throw_leaves_nothing`), and what crosses names each field's first earlier value and last
written one whichever run wrote them.
-/

namespace Embedded.Absorb

inductive Step (V : Type) where
  | insert (row : Nat)
  /-- A held field's write; `none` removes it. -/
  | write (field : Nat) (value : Option V)
  | throw
  /-- A nested mutation whose throw its caller does not catch. -/
  | call (body : List (Step V))
  /-- A nested mutation whose throw its caller catches. -/
  | caught (body : List (Step V))

variable {V : Type}

abbrev Db (V : Type) := Nat → Option V

structure Ran (V : Type) where
  inserts : List Nat
  /-- Per field: the value before the first write, and the value left. -/
  held : Nat → Option (Option V × Option V)

def Ran.empty : Ran V := ⟨[], fun _ => none⟩

def Ran.wrote (r : Ran V) (f : Nat) (before value : Option V) : Ran V :=
  { r with held := fun g => if g = f then some (((r.held f).map Prod.fst).getD before, value) else r.held g }

/-- A nested run's part, after this run's own. -/
def Ran.absorb (p c : Ran V) : Ran V :=
  ⟨p.inserts ++ c.inserts, fun f =>
    match c.held f with
    | none => p.held f
    | some (before, value) => some (((p.held f).map Prod.fst).getD before, value)⟩

structure State (V : Type) where
  db : Db V
  ran : Ran V

mutual
def step (s : State V) : Step V → Option (State V)
  | .insert row => some ⟨s.db, { s.ran with inserts := s.ran.inserts ++ [row] }⟩
  | .write f value =>
    some ⟨fun g => if g = f then value else s.db g, s.ran.wrote f (s.db f) value⟩
  | .throw => none
  | .call body => (run ⟨s.db, .empty⟩ body).map fun c => ⟨c.db, s.ran.absorb c.ran⟩
  | .caught body =>
    match run ⟨s.db, .empty⟩ body with
    | some c => some ⟨c.db, s.ran.absorb c.ran⟩
    | none => some s

def run (s : State V) : List (Step V) → Option (State V)
  | [] => some s
  | x :: rest => (step s x).bind fun next => run next rest
end

mutual
/-- A step with its nesting erased: `none` where it throws past its caller. -/
def flat : Step V → Option (List (Step V))
  | .insert row => some [.insert row]
  | .write f value => some [.write f value]
  | .throw => none
  | .call body => flats body
  | .caught body => some ((flats body).getD [])

def flats : List (Step V) → Option (List (Step V))
  | [] => some []
  | x :: rest => (flat x).bind fun a => (flats rest).map (a ++ ·)
end

/-- Only writes and inserts: what `flats` answers. -/
def Plain : List (Step V) → Prop
  | [] => True
  | .insert _ :: rest => Plain rest
  | .write _ _ :: rest => Plain rest
  | _ :: _ => False

theorem plain_append {a b : List (Step V)} (ha : Plain a) (hb : Plain b) : Plain (a ++ b) := by
  induction a with
  | nil => exact hb
  | cons x rest ih =>
    cases x <;> simp only [Plain, List.cons_append] at ha ⊢ <;> exact ih ha

mutual
theorem flat_plain : ∀ (x : Step V) (l : List (Step V)), flat x = some l → Plain l
  | .insert _, l, h => by simp [flat] at h; subst h; trivial
  | .write _ _, l, h => by simp [flat] at h; subst h; trivial
  | .throw, l, h => by simp [flat] at h
  | .call body, l, h => flats_plain body l (by simpa [flat] using h)
  | .caught body, l, h => by
    simp only [flat, Option.some.injEq] at h
    cases e : flats body with
    | none => simp [e] at h; subst h; trivial
    | some b => simp [e] at h; subst h; exact flats_plain body b e

theorem flats_plain : ∀ (xs : List (Step V)) (l : List (Step V)), flats xs = some l → Plain l
  | [], l, h => by simp [flats] at h; subst h; trivial
  | x :: rest, l, h => by
    simp only [flats] at h
    cases ex : flat x with
    | none => simp [ex] at h
    | some a =>
      cases er : flats rest with
      | none => simp [ex, er] at h
      | some b =>
        simp [ex, er] at h
        subst h
        exact plain_append (flat_plain x a ex) (flats_plain rest b er)
end

theorem run_append (s : State V) (a b : List (Step V)) :
    run s (a ++ b) = (run s a).bind fun t => run t b := by
  induction a generalizing s with
  | nil => simp [run]
  | cons x rest ih =>
    simp only [List.cons_append, run]
    cases step s x with
    | none => rfl
    | some t => simpa using ih t

theorem absorb_empty (p : Ran V) : p.absorb .empty = p := by
  cases p
  simp [Ran.absorb, Ran.empty]

theorem absorb_insert (p q : Ran V) (row : Nat) :
    { p.absorb q with inserts := (p.absorb q).inserts ++ [row] } =
      p.absorb { q with inserts := q.inserts ++ [row] } := by
  simp [Ran.absorb, List.append_assoc]

theorem absorb_wrote (p q : Ran V) (f : Nat) (before value : Option V) :
    (p.absorb q).wrote f before value = p.absorb (q.wrote f before value) := by
  simp only [Ran.wrote, Ran.absorb, Ran.mk.injEq, true_and]
  funext g
  by_cases h : g = f
  · subst h
    cases eq : q.held g with
    | none => cases p.held g <;> simp
    | some pair => cases p.held g <;> simp
  · simp [h]

/-- A plain run after a caller's `Ran` is that run alone, absorbed. -/
theorem run_absorb (db : Db V) (p q : Ran V) (l : List (Step V)) (h : Plain l) :
    run ⟨db, p.absorb q⟩ l = (run ⟨db, q⟩ l).map fun c => ⟨c.db, p.absorb c.ran⟩ := by
  induction l generalizing db q with
  | nil => simp [run]
  | cons x rest ih =>
    cases x with
    | insert row =>
      simp only [Plain] at h
      simp only [run, step, Option.bind_some]
      rw [absorb_insert]
      exact ih _ _ h
    | write f value =>
      simp only [Plain] at h
      simp only [run, step, Option.bind_some]
      rw [absorb_wrote]
      exact ih _ _ h
    | throw => simp [Plain] at h
    | call body => simp [Plain] at h
    | caught body => simp [Plain] at h

theorem run_from_empty (db : Db V) (p : Ran V) (l : List (Step V)) (h : Plain l) :
    run ⟨db, p⟩ l = (run ⟨db, .empty⟩ l).map fun c => ⟨c.db, p.absorb c.ran⟩ := by
  have := run_absorb db p .empty l h
  rwa [absorb_empty] at this

theorem plain_runs (s : State V) (l : List (Step V)) (h : Plain l) : ∃ t, run s l = some t := by
  induction l generalizing s with
  | nil => exact ⟨s, rfl⟩
  | cons x rest ih =>
    cases x with
    | insert row => simp only [Plain] at h; simpa [run, step] using ih _ h
    | write f value => simp only [Plain] at h; simpa [run, step] using ih _ h
    | throw => simp [Plain] at h
    | call body => simp [Plain] at h
    | caught body => simp [Plain] at h

mutual
theorem step_is_flat (s : State V) :
    ∀ x : Step V, step s x = (flat x).bind fun l => run s l
  | .insert row => by simp [step, flat, run]
  | .write f value => by simp [step, flat, run]
  | .throw => by simp [step, flat]
  | .call body => by
    simp only [step, flat]
    rw [run_is_flat ⟨s.db, .empty⟩ body]
    cases e : flats body with
    | none => rfl
    | some l =>
      simp only [Option.bind_some]
      exact (run_from_empty s.db s.ran l (flats_plain body l e)).symm
  | .caught body => by
    simp only [step, flat, Option.bind_some]
    rw [run_is_flat ⟨s.db, .empty⟩ body]
    cases e : flats body with
    | none => simp [run]
    | some l =>
      have plain := flats_plain body l e
      obtain ⟨c, hc⟩ := plain_runs ⟨s.db, .empty⟩ l plain
      simp only [Option.bind_some, Option.getD_some, hc]
      rw [run_from_empty s.db s.ran l plain, hc]
      rfl

theorem run_is_flat (s : State V) :
    ∀ xs : List (Step V), run s xs = (flats xs).bind fun l => run s l
  | [] => by simp [run, flats]
  | x :: rest => by
    simp only [run, flats]
    rw [step_is_flat s x]
    cases ex : flat x with
    | none => simp
    | some a =>
      cases er : flats rest with
      | none =>
        simp only [Option.bind_some, Option.map_none, Option.bind_none]
        cases run s a with
        | none => rfl
        | some t => simp [run_is_flat t rest, er]
      | some b =>
        simp only [Option.bind_some, Option.map_some]
        rw [run_append]
        cases run s a with
        | none => rfl
        | some t => simp [run_is_flat t rest, er]
end

/-- A nested run leaves what the same run with its nesting erased leaves. -/
theorem absorbed_is_flat (db : Db V) (xs : List (Step V)) :
    run ⟨db, .empty⟩ xs = (flats xs).bind fun l => run ⟨db, .empty⟩ l :=
  run_is_flat _ xs

/-- A caught call that threw leaves neither rows nor any part of its `Ran`. -/
theorem caught_throw_leaves_nothing (s : State V) (body : List (Step V))
    (threw : run ⟨s.db, .empty⟩ body = none) : step s (.caught body) = some s := by
  simp [step, threw]

/-- A field the parent wrote before a nested call keeps the parent's earlier value, and the value
the nested call left. -/
theorem first_before_last_written :
    (run ⟨fun _ => some 0, .empty⟩ [.write 1 (some 2), .call [.write 1 (some 3)]]).map
      (fun t => t.ran.held 1) = some (some (some 0, some 3)) := by
  simp [run, step, Ran.wrote, Ran.absorb, Ran.empty]

/-- The same field written only in a call that threw leaves the caller's next write its own. -/
theorem a_thrown_before_is_gone :
    (run ⟨fun _ => some 0, .empty⟩ [.caught [.write 1 (some 3), .throw], .write 1 (some 2)]).map
      (fun t => t.ran.held 1) = some (some (some 0, some 2)) := by
  simp [run, step, Ran.wrote, Ran.empty]

end Embedded.Absorb
