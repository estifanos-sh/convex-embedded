/-!
# A schema change owes a restore only for a new local table, or after a restore refused a row

`docs/spec/storage/outbox.md, Restored`. A restore is owed so the store writes back the kept rows an
earlier schema kept from it. A table declared local again may have any, so it owes one. A table
that stays declared has one only where a restore left a kept row its validator refused: a commit
writes only a row the schema takes and keeps it in the same commit, and no schema change stands
over a held row its validator refuses (`docs/spec/storage/migration.md, Failure`). So the store
records that a restore refused a row, one fact for every partition, and a validator change owes a
restore only while it stands. A change that owes one drops the fact, every partition restoring
again and recording it anew.

`Step.declare` of `Shelf.lean` requires a restore owed wherever the new schema takes a row the one
before refused; `no_row_missed` is that obligation for a change that owes none.
-/

namespace Embedded.Refused

variable {K V : Type} [DecidableEq K]

structure St (K V : Type) where
  /-- The schema declares the row's table local. -/
  decl : K → Bool
  /-- The table's validator takes the value. -/
  takes : K → V → Bool
  /-- The row's newest kept item, none once it is gone. -/
  kept : K → Option V
  /-- The store's row. -/
  held : K → Option V
  /-- The partition owes a restore. -/
  owes : Nat → Bool
  /-- A restore left a kept row refused. -/
  refused : Bool

def set (f : K → Option V) (k : K) (v : Option V) : K → Option V :=
  fun j => if j = k then v else f j

/-- A partition owing no restore holds every kept row of a declared table, but those a restore
recorded it refused. -/
def Whole (s : St K V) (k : K) (v : V) : Prop :=
  s.held k = some v ∨ (s.takes k v = false ∧ s.refused = true)

structure Inv (part : K → Nat) (s : St K V) : Prop where
  held : ∀ k v, s.held k = some v → s.decl k = true ∧ s.takes k v = true ∧ s.kept k = some v
  whole : ∀ k v, s.decl k = true → s.kept k = some v → s.owes (part k) = false → Whole s k v

def write (s : St K V) (k : K) (v : V) : St K V :=
  { s with kept := set s.kept k (some v), held := set s.held k (some v) }

def erase (s : St K V) (k : K) : St K V :=
  { s with kept := set s.kept k none, held := set s.held k none }

/-- A schema change: the store drops a dropped table's rows, which stay kept. -/
def declare (s : St K V) (decl : K → Bool) (takes : K → V → Bool) (owe : Bool) : St K V :=
  { s with
    decl, takes
    held := fun k => if decl k then s.held k else none
    owes := fun p => owe || s.owes p
    refused := !owe && s.refused }

/-- A restore's step over one kept row the store lacks. -/
def restore (s : St K V) (k : K) (v : V) : St K V :=
  if s.takes k v then { s with held := set s.held k (some v) } else { s with refused := true }

def settle (s : St K V) (p : Nat) : St K V :=
  { s with owes := fun q => if q = p then false else s.owes q }

def clear (part : K → Nat) (s : St K V) (p : Nat) : St K V :=
  { s with
    kept := fun k => if part k = p then none else s.kept k
    held := fun k => if part k = p then none else s.held k
    owes := fun q => if q = p then false else s.owes q }

/-- An emptying and the setup after it, which owes a restore in every partition. -/
def empty (s : St K V) : St K V :=
  { s with held := fun _ => none, owes := fun _ => true, refused := false }

inductive Step (part : K → Nat) : St K V → St K V → Prop where
  | write {s : St K V} (k : K) (v : V) : s.decl k = true → s.takes k v = true →
      Step part s (write s k v)
  | erase {s : St K V} (k : K) : Step part s (erase s k)
  /-- No change stands over a held row it refuses, and one owing nothing declares no new table
  and, while the fact stands, keeps every validator. -/
  | declare {s : St K V} (decl : K → Bool) (takes : K → V → Bool) (owe : Bool) :
      (∀ k v, s.held k = some v → decl k = true → takes k v = true) →
      (owe = false → (∀ k, decl k = true → s.decl k = true) ∧
        (s.refused = true → takes = s.takes)) →
      Step part s (declare s decl takes owe)
  | restore {s : St K V} (k : K) (v : V) : s.decl k = true → s.kept k = some v →
      s.held k = none → Step part s (restore s k v)
  /-- A partition's restore ends once each kept row of it is held or recorded refused. -/
  | settle {s : St K V} (p : Nat) :
      (∀ k v, part k = p → s.decl k = true → s.kept k = some v → Whole s k v) →
      Step part s (settle s p)
  | clear {s : St K V} (p : Nat) : Step part s (clear part s p)
  | empty {s : St K V} : Step part s (empty s)

variable {part : K → Nat}

theorem inv_step {s t : St K V} (h : Inv part s) (step : Step part s t) : Inv part t := by
  cases step with
  | write k v d tk =>
    constructor
    · intro j w e
      by_cases jk : j = k
      · subst jk; simp [Refused.write, set] at e ⊢; subst e; exact ⟨d, tk, rfl⟩
      · simp [Refused.write, set, jk] at e ⊢; exact h.held j w e
    · intro j w dj kj oj
      by_cases jk : j = k
      · subst jk; simp [Refused.write, set] at kj; subst kj
        exact Or.inl (by simp [Refused.write, set])
      · simp [Refused.write, set, jk] at kj
        simpa [Whole, Refused.write, set, jk] using h.whole j w dj kj oj
  | erase k =>
    constructor
    · intro j w e
      by_cases jk : j = k
      · simp [Refused.erase, set, jk] at e
      · simp [Refused.erase, set, jk] at e ⊢; exact h.held j w e
    · intro j w dj kj oj
      by_cases jk : j = k
      · simp [Refused.erase, set, jk] at kj
      · simp [Refused.erase, set, jk] at kj
        simpa [Whole, Refused.erase, set, jk] using h.whole j w dj kj oj
  | declare decl takes owe holds owing =>
    constructor
    · intro j w e
      simp only [Refused.declare] at e ⊢
      split at e
      next d => exact ⟨d, holds j w e d, (h.held j w e).2.2⟩
      next => simp at e
    · intro j w dj kj oj
      simp only [Refused.declare, Bool.or_eq_false_iff] at dj kj oj
      obtain ⟨o, oj⟩ := oj
      obtain ⟨new, same⟩ := owing o
      rcases h.whole j w (new j dj) kj oj with e | ⟨no, r⟩
      · exact Or.inl (by simp [Refused.declare, dj, e])
      · exact Or.inr ⟨by simp [Refused.declare, same r, no], by simp [Refused.declare, o, r]⟩
  | restore k v d kv none =>
    by_cases tk : s.takes k v = true
    · constructor
      · intro j w e
        by_cases jk : j = k
        · subst jk; simp [Refused.restore, tk, set] at e ⊢; subst e; exact ⟨d, tk, kv⟩
        · simp [Refused.restore, tk, set, jk] at e ⊢; exact h.held j w e
      · intro j w dj kj oj
        simp [Refused.restore, tk] at dj kj oj
        by_cases jk : j = k
        · subst jk; rw [kv] at kj; cases kj
          exact Or.inl (by simp [Refused.restore, tk, set])
        · simpa [Whole, Refused.restore, tk, set, jk] using h.whole j w dj kj oj
    · constructor
      · intro j w e
        simp [Refused.restore, tk] at e ⊢; exact h.held j w e
      · intro j w dj kj oj
        simp [Refused.restore, tk] at dj kj oj
        rcases h.whole j w dj kj oj with e | ⟨no, _⟩
        · exact Or.inl (by simpa [Refused.restore, tk] using e)
        · exact Or.inr ⟨by simpa [Refused.restore, tk] using no, by simp [Refused.restore, tk]⟩
  | settle p done =>
    constructor
    · exact h.held
    · intro j w dj kj oj
      by_cases jp : part j = p
      · exact done j w jp dj kj
      · simp [Refused.settle, jp] at oj; exact h.whole j w dj kj oj
  | clear p =>
    constructor
    · intro j w e
      by_cases jp : part j = p
      · simp [Refused.clear, jp] at e
      · simp [Refused.clear, jp] at e ⊢; exact h.held j w e
    · intro j w dj kj oj
      by_cases jp : part j = p
      · simp [Refused.clear, jp] at kj
      · simp [Refused.clear, jp] at kj oj
        simpa [Whole, Refused.clear, jp] using h.whole j w dj kj oj
  | empty =>
    constructor
    · intro j w e; simp [Refused.empty] at e
    · intro j w _ _ oj; simp [Refused.empty] at oj

omit [DecidableEq K] in
/-- A change that owes no restore takes no row of a settled partition that the store lacks. -/
theorem no_row_missed {s : St K V} (h : Inv part s) {decl : K → Bool} {takes : K → V → Bool}
    (new : ∀ k, decl k = true → s.decl k = true)
    (same : s.refused = true → takes = s.takes) {k : K} {v : V} (d : decl k = true)
    (kv : s.kept k = some v) (t : takes k v = true) (o : s.owes (part k) = false) :
    s.held k = some v := by
  rcases h.whole k v (new k d) kv o with e | ⟨no, r⟩
  · exact e
  · rw [same r] at t; simp [no] at t

end Embedded.Refused
