import Embedded.First

/-!
# A row whose hosted id is filed after rows name it by it

The model of `docs/spec/storage/ids.md, Unnamed`. A row names another by a `v.id` field, and an
index on the field finds it by the id the store files the named row under (`First`). A row the
deployment's own code wrote carries no pair, so where it lands before the store files the hosted id
of the row it names, its field holds that hosted id. The store notes such a holder as it writes it
(`note`), and whatever first files the hosted id (`Source`: the row's landing, the settlement of the
insert that made it here, or a pair) rewrites the holders noted for it and no other (`Store.file`).

- Once a row's hosted id is filed, every field naming it holds the id the row is filed under,
  whatever came first and however often a holder was written or deleted between (`named_filed`), so
  an index asked by the row's `_id` finds every row naming it (`found`).
- A holder that must be rewritten is always noted (`noted`), so no table is scanned for one.
- A filing that rewrites none leaves a field the index misses for good (`unrepaired_misses`), and a
  rule that rewrites only at a row's first landing misses it after a settlement or a pair, though
  the row's page lands later (`landing_only_misses`).
-/

namespace Embedded.Late

open Embedded.First (Id Lineage)

structure Store where
  /-- A mapping names the row's hosted id. -/
  filed : Nat → Bool
  /-- The id each holder's field holds. -/
  field : Nat → Option Id
  /-- `note r h`: holder `h` is noted under row `r`'s hosted id. -/
  note : Nat → Nat → Bool

def empty : Store := ⟨fun _ => false, fun _ => none, fun _ _ => false⟩

/-- What files a row's hosted id. -/
inductive Source where
  | page
  | settlement
  | pair

inductive Event where
  /-- Holder `h` is written naming row `r`, by its hosted id or by its lineage. -/
  | write (h r : Nat) (hosted : Bool)
  | delete (h : Nat)
  | file (r : Nat) (source : Source)

variable (lineage : Lineage)

/-- The id a write stores: the one row `r` is filed under once a mapping names it, else the one
written. -/
def Store.stored (s : Store) (r : Nat) (hosted : Bool) : Id :=
  if hosted && !s.filed r then .hosted r else (lineage r).val

/-- Row `r`'s hosted id is filed: the first time, the holders noted for it are rewritten. -/
def Store.file (s : Store) (r : Nat) : Store :=
  { filed := fun q => q == r || s.filed q
    field := fun k =>
      if !s.filed r && s.note r k && s.field k == some (.hosted r) then some (lineage r).val
      else s.field k
    note := fun q k => s.note q k && (s.filed r || q != r) }

def step (s : Store) : Event → Store
  | .write h r hosted =>
    { s with
      field := fun k => if k = h then some (s.stored lineage r hosted) else s.field k
      note := fun q k => s.note q k || (q == r && k == h && hosted && !s.filed r) }
  | .delete h =>
    { s with
      field := fun k => if k = h then none else s.field k
      note := fun q k => s.note q k && k != h }
  | .file r _ => s.file lineage r

def run (s : Store) (events : List Event) : Store := events.foldl (step lineage) s

/-- A field holds its row's lineage, or the hosted id of an unfiled row that notes the holder. -/
def Sound (s : Store) : Prop :=
  ∀ h i, s.field h = some i →
    i = (lineage i.row).val ∨
      (i = .hosted i.row ∧ s.filed i.row = false ∧ s.note i.row h = true)

theorem empty_sound : Sound lineage empty := by
  intro h i held
  simp [empty] at held

theorem file_sound {s : Store} (sound : Sound lineage s) (r : Nat) :
    Sound lineage (s.file lineage r) := by
  intro h i held
  simp only [Store.file] at held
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
        simp only [absent, noted, held, Bool.not_false, Bool.true_and, beq_iff_eq,
          Option.some.injEq]
        exact spelled
      · exact .inr
          ⟨spelled, by simp [Store.file, lands, absent], by simp [Store.file, noted, lands]⟩

theorem step_sound {s : Store} (sound : Sound lineage s) (e : Event) :
    Sound lineage (step lineage s e) := by
  cases e with
  | write w r hosted =>
    intro h i held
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
    intro h i held
    by_cases same : h = w
    · simp [step, same] at held
    · simp only [step, ite_eq_right same] at held
      rcases sound h i held with named | ⟨spelled, absent, noted⟩
      · exact .inl named
      · exact .inr ⟨spelled, absent, by simp [step, noted, same]⟩
  | file r _ => exact file_sound lineage sound r

theorem run_sound (events : List Event) : Sound lineage (run lineage empty events) := by
  suffices ∀ s, Sound lineage s → Sound lineage (run lineage s events) from
    this empty (empty_sound lineage)
  induction events with
  | nil => exact fun _ sound => sound
  | cons e rest ih => exact fun s sound => ih _ (step_sound lineage sound e)

/-- A holder whose field must be rewritten is noted under the row it names. -/
theorem noted (events : List Event) (h : Nat) (i : Id)
    (held : (run lineage empty events).field h = some i) (other : i ≠ (lineage i.row).val) :
    (run lineage empty events).note i.row h = true := by
  rcases run_sound lineage events h i held with named | ⟨_, _, noted⟩
  · exact absurd named other
  · exact noted

/-- A field naming a row whose hosted id is filed holds the id the store files that row under. -/
theorem named_filed (events : List Event) (h : Nat) (i : Id)
    (held : (run lineage empty events).field h = some i)
    (files : (run lineage empty events).filed i.row = true) :
    i = (lineage i.row).val := by
  rcases run_sound lineage events h i held with named | ⟨_, absent, _⟩
  · exact named
  · simp [files] at absent

/-- An index on the field, asked by such a row's `_id`, holds every row that names it. -/
theorem found (events : List Event) (h : Nat) (i : Id)
    (held : (run lineage empty events).field h = some i)
    (files : (run lineage empty events).filed i.row = true) :
    (run lineage empty events).field h = some (lineage i.row).val := by
  rw [held, ← named_filed lineage events h i held files]

/-- The first rule before: no filing rewrites a holder. -/
def unrepaired (s : Store) : Event → Store
  | .file r _ => { s with filed := fun q => q == r || s.filed q }
  | e => step lineage s e

/-- The second rule before: only a landing rewrites the holders, where it is what files the row. -/
def landingOnly (s : Store) : Event → Store
  | .file r .page => s.file lineage r
  | .file r _ => { s with filed := fun q => q == r || s.filed q }
  | e => step lineage s e

/-- Every row's lineage is the id a device minted. -/
def minted : Lineage := fun r => ⟨.minted r, rfl⟩

/-- A holder written by the hosted id, then the row it names: the rule before leaves the hosted id
in the field, and this one leaves the row's lineage. -/
theorem unrepaired_misses :
    let events := [Event.write 1 0 true, .file 0 .page]
    (events.foldl (unrepaired minted) empty).field 1 = some (.hosted 0) ∧
      (run minted empty events).field 1 = some (.minted 0) := by
  decide

/-- The same holder, then the settlement of the insert that made the row or a pair of it, then its
page: the second rule before leaves the hosted id in the field after both, and this one the row's
lineage. -/
theorem landing_only_misses :
    ∀ first ∈ [Source.settlement, .pair],
      let events := [Event.write 1 0 true, .file 0 first, .file 0 .page]
      (events.foldl (landingOnly minted) empty).field 1 = some (.hosted 0) ∧
        (run minted empty events).field 1 = some (.minted 0) := by
  decide

end Embedded.Late
