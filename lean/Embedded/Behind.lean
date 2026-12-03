/-!
# A run's record naming a row an earlier record of the run inserted

The model of `docs/spec/mutations/replay.yaml, Runs` and `docs/spec/storage/ids.md, Behind` for a
record whose arguments name, by the id its device minted, a row a record before it in the call
inserts: the deployment hands its handler the hosted id of the row the earlier record's run
inserted for it, and an id of its table naming no row where no run inserted one (`bind`).

The rule this replaces ended a run before such a record, for the call binds a minted id only once
the record inserting it ran: each such record ran alone, handed whole the held value the record
before it left (`docs/spec/mutations/replay.yaml, Runs`), so a chain of `n` inserts each placed
after the last carried the list `n` times.

Now the call leaves an id an earlier record of the run inserts as minted (`behind`), and the run
binds it with the pairs its earlier records took, beside those the call handed it (`shared`). A
record's binding in the run is its binding alone (`run_binds_alone`): the pairs the run's records
took name only ids the call left, so an id the call bound reads the same past them
(`lookup_append_none`), and an id it left reads through the pairs an alone record's call would
have found once the records before it ran (`before_split`).

What the record reads of the held field is what the record before it wrote (`left`): a respelled
write is `render(S + ops)` with each id the call found hosted (fields/lineage.yaml, Respelled), the
value the field holds past that record's correction, which an alone record reads
(`reads_alone`).
-/

namespace Embedded.Behind

/-- A record of the call: the minted ids its arguments name and the pairs its run took, each a
minted id it inserted and the hosted id of the row its run inserted for it. -/
structure Rec where
  args : List Nat
  took : List (Nat × Nat)

/-- The hosted id a pair of `ps` names for `m`. -/
def lookup (ps : List (Nat × Nat)) (m : Nat) : Option Nat := (ps.find? (·.1 == m)).map (·.2)

/-- `m` bound by the pairs `ps`: the row a run inserted for it, or `missing m`, an id of its table
naming no row. -/
def bind (missing : Nat → Nat) (ps : List (Nat × Nat)) (m : Nat) : Nat :=
  (lookup ps m).getD (missing m)

/-- The pairs the records of `rs` before `k` took. -/
def before (rs : List Rec) (k : Nat) : List (Nat × Nat) := ((rs.take k).map Rec.took).flatten

/-- Record `k` alone: its call ran the records before it, and binds with what it knew before the
call (`known`) and what they took. -/
def alone (missing : Nat → Nat) (known : List (Nat × Nat)) (rs : List Rec) (k : Nat) : List Nat :=
  ((rs.getD k ⟨[], []⟩).args).map (bind missing (known ++ before rs k))

/-- The ids the run's records from `start` before `k` insert, which the call leaves minted. -/
def behind (rs : List Rec) (start k : Nat) : List Nat :=
  ((((rs.drop start).take (k - start)).map Rec.took).flatten).map (·.1)

/-- Record `k` of a run from `start`: the call binds each id but those `behind`, with the pairs it
knows once the records before the run ran; the run binds those with the pairs it was handed and
those its records before `k` took. -/
def shared (missing : Nat → Nat) (known : List (Nat × Nat)) (rs : List Rec) (start k : Nat) :
    List Nat :=
  let handed := known ++ before rs start
  let taken := (((rs.drop start).take (k - start)).map Rec.took).flatten
  ((rs.getD k ⟨[], []⟩).args).map fun m =>
    if m ∈ behind rs start k then bind missing (handed ++ taken) m else bind missing handed m

theorem lookup_append_none (a b : List (Nat × Nat)) (m : Nat) (h : m ∉ b.map (·.1)) :
    lookup (a ++ b) m = lookup a m := by
  unfold lookup
  rw [List.find?_append]
  have hb : b.find? (·.1 == m) = none := by
    rw [List.find?_eq_none]
    intro x hx hm
    apply h
    simp only [beq_iff_eq] at hm
    exact List.mem_map.mpr ⟨x, hx, hm⟩
  rw [hb]
  cases a.find? (·.1 == m) <;> rfl

theorem before_split (rs : List Rec) (start k : Nat) (hk : start ≤ k) :
    before rs k = before rs start ++ (((rs.drop start).take (k - start)).map Rec.took).flatten := by
  unfold before
  have : rs.take k = rs.take start ++ (rs.drop start).take (k - start) := by
    have e : k = start + (k - start) := by omega
    conv => lhs; rw [e]
    exact List.take_add ..
  rw [this, List.map_append, List.flatten_append]

/-- A record's binding in the run is its binding alone. -/
theorem run_binds_alone (missing : Nat → Nat) (known : List (Nat × Nat)) (rs : List Rec)
    (start k : Nat) (hk : start ≤ k) :
    shared missing known rs start k = alone missing known rs k := by
  unfold shared alone
  apply List.map_congr_left
  intro m _
  rw [before_split rs start k hk, ← List.append_assoc]
  by_cases hm : m ∈ behind rs start k
  · simp [hm]
  · simp only [hm, ite_false, bind]
    rw [lookup_append_none _ _ _ hm]

/-- What a record of the run reads of a held field the record before it wrote: that record's
write. A respelled write is `spell (expected)`, the field's value past its correction. -/
def left (write : α) : α := write

/-- An alone record reads the field as it stands past the earlier record's correction, which
takes `expected` to `spell expected`. -/
theorem reads_alone {α : Type} (spell : α → α) (expected write : α)
    (respelled : write = spell expected) : left write = spell expected := respelled

end Embedded.Behind
