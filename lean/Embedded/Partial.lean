/-!
# A revision that holds only what its record wrote, and the row before a write of a rendered row

The executable model of `docs/spec/mutations/revisions.yaml, Archive, Patch` for a row a room
renders (`docs/spec/sync/peers.yaml, Overlaid`), and of the row the sealer reads before a delete
or a move of it (`docs/spec/sync/keys.yaml, Removed`).

A device holds two things of such a row beside what it shows: the landed copy, the deployment's
answer, which a render is never stored as; and, on a queued write of a row with no landed copy,
the row as the write found it. A refused write's revision is the landed copy with the run's write
set over it. With no landed copy it is the write set alone, and names the fields the run unset.

What is proved:

- A partial revision holds no value the run did not write (`only_written`).
- Restoring it over the standing row keeps every field the run neither set nor unset, another
  writer's among them (`others_kept`), and writes the run's own (`set_restored`, `unset_cleared`).
- A revision of a row with a landed copy, or that the record inserted, restores whole
  (`whole_restored`).
- The sealer reads a row before the write whether or not the deployment sent one (`before_read`).

Restored as if it were whole, a partial revision clears another writer's field (`unmarked_clears`).
-/

namespace Embedded.Partial

abbrev Row := Nat → Option Nat

structure Run where
  set : Row
  unset : Nat → Bool

structure Revision where
  value : Row
  /-- `none` clears every field the value lacks. -/
  clears : Option (Nat → Bool)

def written (under : Row) (run : Run) : Row := fun field =>
  match run.set field with
  | some value => some value
  | none => if run.unset field then none else under field

/-- `inserted` is a row the record made, whose write set is the whole row. -/
def archive (landed : Option Row) (inserted : Bool) (run : Run) : Revision :=
  match landed with
  | some row => { value := written row run, clears := none }
  | none =>
    { value := written (fun _ => none) run
      clears := if inserted then none else some run.unset }

def restore (current : Row) (revision : Revision) : Row := fun field =>
  match revision.value field with
  | some value => some value
  | none =>
    match revision.clears with
    | none => none
    | some cleared => if cleared field then none else current field

theorem only_written (inserted : Bool) (run : Run) (field value : Nat)
    (held : (archive none inserted run).value field = some value) :
    run.set field = some value := by
  cases at_field : run.set field with
  | none => simp [archive, written, at_field] at held
  | some found => simpa [archive, written, at_field] using held

theorem others_kept (current : Row) (run : Run) (field : Nat)
    (unwritten : run.set field = none) (kept : run.unset field = false) :
    restore current (archive none false run) field = current field := by
  simp [restore, archive, written, unwritten, kept]

theorem set_restored (current : Row) (inserted : Bool) (run : Run) (field value : Nat)
    (wrote : run.set field = some value) :
    restore current (archive none inserted run) field = some value := by
  simp [restore, archive, written, wrote]

theorem unset_cleared (current : Row) (inserted : Bool) (run : Run) (field : Nat)
    (unwritten : run.set field = none) (removed : run.unset field = true) :
    restore current (archive none inserted run) field = none := by
  cases inserted <;> simp [restore, archive, written, unwritten, removed]

theorem whole_restored (current : Row) (landed : Option Row) (inserted : Bool) (run : Run)
    (whole : landed.isSome = true ∨ inserted = true) (field : Nat) :
    restore current (archive landed inserted run) field =
      (archive landed inserted run).value field := by
  have unmarked : (archive landed inserted run).clears = none := by
    cases landed with
    | some row => rfl
    | none => simp [archive, Option.isSome] at whole ⊢; simp [whole]
  cases at_field : (archive landed inserted run).value field <;>
    simp [restore, unmarked, at_field]

/-- What a device keeps of a row with a queued write: at most one of the two. -/
def held (landed shown : Option Row) : Option Row :=
  match landed with
  | some _ => none
  | none => shown

def before (landed held : Option Row) : Option Row :=
  match landed with
  | some row => some row
  | none => held

theorem before_read (landed : Option Row) (shown : Row) :
    (before landed (held landed (some shown))).isSome = true := by
  cases landed <;> rfl

theorem unmarked_clears :
    ∃ (current : Row) (run : Run) (field : Nat),
      run.set field = none ∧ run.unset field = false ∧
        restore current { (archive none false run) with clears := none } field ≠
          current field := by
  refine ⟨fun _ => some 1, { set := fun _ => none, unset := fun _ => false }, 0, rfl, rfl, ?_⟩
  simp [restore, archive, written]

end Embedded.Partial
