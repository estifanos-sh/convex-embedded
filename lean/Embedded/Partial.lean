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

A collaborative field is refused one at a time, or with its record whole, and the same write and
row is archived again, so a revision is built, then rebuilt over itself or over the landed copy.
Each time it takes the landed copy of then without the fields the write changed, the write set and
the views of those fields, never the row the device renders: so in every state each of its values
is one of those (`mine`), a field the write changed holds a view of it or nothing (`viewed`), a
refusal of the whole record keeps the view of each record that still pends (`pending_kept`) and a
later archive keeps each view held (`refused_kept`, `rebuilt_kept`). Other designs take a value
only a peer wrote, from the rendered row (`rendered_discloses`) or filling from it what the landed
copy lacks (`filled_discloses`); restore an older value over an applied one, from a landed copy
kept whole (`landed_reverts`); or lose what was typed, from the plain after-image alone
(`unviewed_loses`).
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

/-! ## Collaborative fields refused one at a time -/

/-- `base` with `field` as the write's view rendered it. -/
def refused (base : Row) (field : Nat) (view : Option Nat) : Row := fun at_ =>
  if at_ = field then view else base at_

/-- The landed copy's values of the fields the write changed are of before it. -/
def unwritten (changed : Nat → Bool) (base : Row) : Row := fun field =>
  if changed field then none else base field

/-- The whole record's archive over the revision held, empty where none is: a field the write
changed is the view of its pending record, else as held; any other as the landed copy and write set
give it, else as held. -/
def rebuilt (built : Row) (changed : Nat → Bool) (pending kept : Row) : Row := fun field =>
  if changed field then (pending field).or (kept field) else (built field).or (kept field)

/-- The revisions of a write that changed the collaborative fields `changed`, where `mine` holds
every landed value, run's value and view, and `view` every view. -/
inductive Built (changed : Nat → Bool) (mine view : Nat → Nat → Prop) : Row → Prop where
  | empty : Built changed mine view fun _ => none
  | first (landed : Option Row) (inserted : Bool) (run : Run) (field : Nat) (shown : Option Nat)
      (of : ∀ at_ value, (archive landed inserted run).value at_ = some value → mine at_ value)
      (seen : ∀ value, shown = some value → view field value) :
      Built changed mine view
        (refused (unwritten changed (archive landed inserted run).value) field shown)
  | later (field : Nat) (shown : Option Nat)
      (seen : ∀ value, shown = some value → view field value) :
      Built changed mine view kept → Built changed mine view (refused kept field shown)
  | whole (landed : Option Row) (inserted : Bool) (run : Run) (pending : Row)
      (of : ∀ at_ value, (archive landed inserted run).value at_ = some value → mine at_ value)
      (seen : ∀ at_ value, pending at_ = some value → view at_ value) :
      Built changed mine view kept →
        Built changed mine view
          (rebuilt (archive landed inserted run).value changed pending kept)

theorem mine {changed : Nat → Bool} {own view : Nat → Nat → Prop} {revision : Row}
    (own_view : ∀ field value, view field value → own field value)
    (built : Built changed own view revision) :
    ∀ field value, revision field = some value → own field value := by
  induction built with
  | empty => simp
  | first landed inserted run at_ shown of seen =>
    intro field value held
    by_cases same : field = at_
    · subst same; exact own_view _ _ (seen value (by simpa [refused] using held))
    · cases wrote : changed field with
      | true => simp [refused, unwritten, same, wrote] at held
      | false => exact of field value (by simpa [refused, unwritten, same, wrote] using held)
  | later at_ shown seen _ ih =>
    intro field value held
    by_cases same : field = at_
    · subst same; exact own_view _ _ (seen value (by simpa [refused] using held))
    · exact ih field value (by simpa [refused, same] using held)
  | @whole kept landed inserted run pending of seen _ ih =>
    intro field value held
    cases wrote : changed field with
    | true =>
      cases now : pending field with
      | none => exact ih field value (by simpa [rebuilt, wrote, now] using held)
      | some other =>
        have : other = value := by simpa [rebuilt, wrote, now] using held
        exact own_view _ _ (seen field value (this ▸ now))
    | false =>
      cases found : (archive landed inserted run).value field with
      | none => exact ih field value (by simpa [rebuilt, wrote, found] using held)
      | some other =>
        have : other = value := by simpa [rebuilt, wrote, found] using held
        exact of field value (this ▸ found)

theorem viewed {changed : Nat → Bool} {own view : Nat → Nat → Prop} {revision : Row}
    (built : Built changed own view revision) :
    ∀ field value, changed field = true → revision field = some value → view field value := by
  induction built with
  | empty => simp
  | first landed inserted run at_ shown of seen =>
    intro field value wrote held
    by_cases same : field = at_
    · subst same; exact seen value (by simpa [refused] using held)
    · simp [refused, unwritten, same, wrote] at held
  | later at_ shown seen _ ih =>
    intro field value wrote held
    by_cases same : field = at_
    · subst same; exact seen value (by simpa [refused] using held)
    · exact ih field value wrote (by simpa [refused, same] using held)
  | @whole kept landed inserted run pending of seen _ ih =>
    intro field value wrote held
    cases now : pending field with
    | none => exact ih field value wrote (by simpa [rebuilt, wrote, now] using held)
    | some other =>
      have : other = value := by simpa [rebuilt, wrote, now] using held
      exact seen field value (this ▸ now)

theorem pending_kept (built pending kept : Row) (changed : Nat → Bool) (field value : Nat)
    (wrote : changed field = true) (now : pending field = some value) :
    rebuilt built changed pending kept field = some value := by
  simp [rebuilt, wrote, now]

theorem refused_kept (base : Row) (first second : Nat) (one two : Option Nat)
    (apart : first ≠ second) : refused (refused base first one) second two first = one := by
  simp [refused, apart]

theorem rebuilt_kept (built pending kept : Row) (changed : Nat → Bool) (field : Nat)
    (wrote : changed field = true) (gone : pending field = none) :
    rebuilt built changed pending kept field = kept field := by
  simp [rebuilt, wrote, gone]

/-- The rendered row holds a peer's 2 at field 1, which the deployment holds as 1; field 0 is
refused. -/
theorem rendered_discloses :
    let shown : Row := fun field => if field = 1 then some 2 else none
    refused shown 0 (some 3) 1 = some 2 := by decide

/-- The landed copy lacks field 1, and it is filled from the rendered row. -/
theorem filled_discloses :
    let shown : Row := fun field => if field = 1 then some 2 else none
    let landed : Row := fun _ => none
    (refused landed 0 (some 3) 1).or (shown 1) = some 2 := by decide

/-- The write changed fields 0 and 1, field 1 applied as 2 and field 0 refused. The landed copy
kept whole holds 1 at field 1, and a restore writes it over the 2. -/
theorem landed_reverts :
    let landed : Row := fun field => if field = 1 then some 1 else none
    let applied : Row := fun field => if field = 1 then some 2 else none
    restore applied { value := refused landed 0 (some 3), clears := none } 1 = some 1 := by decide

/-- The record refused whole, built from the plain after-image, which holds no collaborative value:
what was typed is gone. -/
theorem unviewed_loses :
    rebuilt (fun _ => none) (fun _ => true) (fun _ => none) (fun _ => none) 0 = none := by decide

end Embedded.Partial
