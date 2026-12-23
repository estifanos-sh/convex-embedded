import Embedded.First

/-!
# A row that lands after the rows naming it

The model of `docs/spec/storage/ids.md, Unnamed`. A row names another by a `v.id` field, and an
index on the field finds it by the id the store files the named row under (`First`). A row the
deployment's own code wrote carries no pair, so where it lands first its field holds the hosted id
and no mapping says what that row's lineage is. The store notes such a holder as it writes it
(`note`), and the named row's landing rewrites the holders noted for it and no other (`step`).

- Once a row has landed, every field naming it holds the id it is filed under, whatever landed
  first and however often a holder was written or deleted between (`named_filed`), so an index asked
  by the row's `_id` finds every row naming it (`found`).
- A holder the landing must rewrite is always noted (`noted`), so no table is scanned for one.
- A landing that rewrites none, the rule before, leaves a field the index misses for good
  (`unrepaired_misses`).
-/

namespace Embedded.Late

open Embedded.First (Id Lineage)

structure Store where
  landed : Nat → Bool
  /-- The id each holder's field holds. -/
  field : Nat → Option Id
  /-- `note r h`: holder `h` is noted under row `r`'s hosted id. -/
  note : Nat → Nat → Bool

def empty : Store := ⟨fun _ => false, fun _ => none, fun _ _ => false⟩

inductive Event where
  /-- Holder `h` is written naming row `r`, by its hosted id or by its lineage. -/
  | write (h r : Nat) (hosted : Bool)
  | delete (h : Nat)
  | land (r : Nat)

variable (lineage : Lineage)

/-- The id a write stores: the one row `r` is filed under once it has landed, else as written. -/
def Store.stored (s : Store) (r : Nat) (hosted : Bool) : Id :=
  if hosted && !s.landed r then .hosted r else (lineage r).val

def step (s : Store) : Event → Store
  | .write h r hosted =>
    { s with
      field := fun k => if k = h then some (s.stored lineage r hosted) else s.field k
      note := fun q k => s.note q k || (q == r && k == h && hosted && !s.landed r) }
  | .delete h =>
    { s with
      field := fun k => if k = h then none else s.field k
      note := fun q k => s.note q k && k != h }
  | .land r =>
    { landed := fun q => q == r || s.landed q
      field := fun k =>
        if s.note r k && s.field k == some (.hosted r) then some (lineage r).val else s.field k
      note := fun q k => s.note q k && q != r }

def run (s : Store) (events : List Event) : Store := events.foldl (step lineage) s

/-- A field holds its row's lineage, or the hosted id of a row not landed that notes the holder. -/
def Sound (s : Store) : Prop :=
  ∀ h i, s.field h = some i →
    i = (lineage i.row).val ∨
      (i = .hosted i.row ∧ s.landed i.row = false ∧ s.note i.row h = true)

theorem empty_sound : Sound lineage empty := by
  intro h i held
  simp [empty] at held

theorem step_sound {s : Store} (sound : Sound lineage s) (e : Event) :
    Sound lineage (step lineage s e) := by
  intro h i held
  cases e with
  | write w r hosted =>
    by_cases same : h = w
    · subst same
      simp only [step, ite_true, Option.some.injEq, Store.stored] at held
      split at held
      · rename_i fresh
        simp only [Bool.and_eq_true, Bool.not_eq_true'] at fresh
        subst held
        exact .inr ⟨rfl, fresh.2, by simp [step, Id.row, fresh.1, fresh.2]⟩
      · subst held
        exact .inl (by rw [(lineage r).property])
    · simp only [step, ite_eq_right same] at held
      rcases sound h i held with named | ⟨spelled, absent, noted⟩
      · exact .inl named
      · exact .inr ⟨spelled, absent, by simp [step, noted]⟩
  | delete w =>
    by_cases same : h = w
    · simp [step, same] at held
    · simp only [step, ite_eq_right same] at held
      rcases sound h i held with named | ⟨spelled, absent, noted⟩
      · exact .inl named
      · exact .inr ⟨spelled, absent, by simp [step, noted, same]⟩
  | land r =>
    simp only [step] at held
    split at held
    · simp only [Option.some.injEq] at held
      subst held
      exact .inl (by rw [(lineage r).property])
    · rename_i kept
      rcases sound h i held with named | ⟨spelled, absent, noted⟩
      · exact .inl named
      · by_cases lands : i.row = r
        · refine absurd ?_ kept
          rw [← lands]
          simp only [noted, held, Bool.true_and, beq_iff_eq, Option.some.injEq]
          exact spelled
        · exact .inr ⟨spelled, by simp [step, lands, absent], by simp [step, noted, lands]⟩

theorem run_sound (events : List Event) : Sound lineage (run lineage empty events) := by
  suffices ∀ s, Sound lineage s → Sound lineage (run lineage s events) from
    this empty (empty_sound lineage)
  induction events with
  | nil => exact fun _ sound => sound
  | cons e rest ih => exact fun s sound => ih _ (step_sound lineage sound e)

/-- A holder whose field a landing must rewrite is noted under the row it names. -/
theorem noted (events : List Event) (h : Nat) (i : Id)
    (held : (run lineage empty events).field h = some i) (other : i ≠ (lineage i.row).val) :
    (run lineage empty events).note i.row h = true := by
  rcases run_sound lineage events h i held with named | ⟨_, _, noted⟩
  · exact absurd named other
  · exact noted

/-- A field naming a landed row holds the id the store files that row under. -/
theorem named_filed (events : List Event) (h : Nat) (i : Id)
    (held : (run lineage empty events).field h = some i)
    (lands : (run lineage empty events).landed i.row = true) :
    i = (lineage i.row).val := by
  rcases run_sound lineage events h i held with named | ⟨_, absent, _⟩
  · exact named
  · simp [lands] at absent

/-- An index on the field, asked by a landed row's `_id`, holds every row that names it. -/
theorem found (events : List Event) (h : Nat) (i : Id)
    (held : (run lineage empty events).field h = some i)
    (lands : (run lineage empty events).landed i.row = true) :
    (run lineage empty events).field h = some (lineage i.row).val := by
  rw [held, ← named_filed lineage events h i held lands]

/-- The rule before: a landing rewrites no holder. -/
def unrepaired (s : Store) : Event → Store
  | .land r => { s with landed := fun q => q == r || s.landed q }
  | e => step lineage s e

/-- Every row's lineage is the id a device minted. -/
def minted : Lineage := fun r => ⟨.minted r, rfl⟩

/-- A holder written by the hosted id, then the row it names: the rule before leaves the hosted id
in the field, and this one leaves the row's lineage. -/
theorem unrepaired_misses :
    let events := [Event.write 1 0 true, .land 0]
    (events.foldl (unrepaired minted) empty).field 1 = some (.hosted 0) ∧
      (run minted empty events).field 1 = some (.minted 0) := by
  decide

end Embedded.Late
