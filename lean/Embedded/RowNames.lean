/-!
# A revision cursor and the row it is bound to

A page of a row's revisions, or of its place's refusals, binds its cursors to the row
(`docs/spec/mutations/revisions.yaml`, Bound), and a cursor one replica mints is read by another.
This model is one row, what each replica can call it, and the one cursor a reader holds.

The device always has the row's lineage, and the hosted id once it has learned it. The deployment
has the hosted id once the insert landed, and the lineage only while the row lives, or for good
where the insert filed the way back (`docs/spec/fields/lineage.yaml`, Filed).

Two rules:

- `lineage`: a cursor is bound by the lineage, which the deployment replaces with the hosted id
  where it has no way back. A device's cursor for a row since removed is refused by the
  deployment (`lineage_refuses`).
- `wire`: a cursor is bound by the hosted id where the minter knows it, else by the lineage, and a
  reader takes either name it knows. The device takes every cursor minted for the row
  (`device_takes`); the deployment takes every one but one bound by lineage, read once the row is
  gone and unfiled (`deployment_takes`). Neither takes another row's (`foreign_refused`).

That one left over is a cursor minted before the device learned the hosted id, of a row removed
before the next page: it is refused as `InvalidCursor`, on which a paginated hook starts again and
a mutation's replay is refused.
-/

namespace Embedded.RowNames

inductive Rule
  | lineage
  | wire
deriving DecidableEq, Repr

inductive Replica
  | device
  | deployment
deriving DecidableEq, Repr

/-- What a cursor is bound by: a name of this row, or of another. -/
inductive Name
  | lineage
  | hosted
  | other
deriving DecidableEq, Repr

structure World where
  /-- The insert filed the way back from the hosted id. -/
  filed : Bool := false
  landed : Bool := false
  lives : Bool := true
  learned : Bool := false
  cursor : Option Name := none
deriving DecidableEq, Repr

def World.knows (w : World) : Replica → Name → Bool
  | .device, .lineage => true
  | .device, .hosted => w.learned
  | .deployment, .hosted => w.landed
  | .deployment, .lineage => w.landed && (w.lives || w.filed)
  | _, .other => false

def bound (r : Rule) (w : World) (at_ : Replica) : Name :=
  match r with
  | .lineage => if w.knows at_ .lineage then .lineage else .hosted
  | .wire => if w.knows at_ .hosted then .hosted else .lineage

def takes (r : Rule) (w : World) (at_ : Replica) (n : Name) : Bool :=
  match r with
  | .lineage => decide (n = bound r w at_)
  | .wire => w.knows at_ n

inductive Op
  | land
  | learn
  | remove
  | mint (at_ : Replica)
deriving DecidableEq, Repr

def step (r : Rule) (w : World) : Op → Option World
  | .land => some { w with landed := true }
  | .learn => if w.landed then some { w with learned := true } else none
  | .remove => if w.landed then some { w with lives := false } else none
  | .mint .device => some { w with cursor := some (bound r w .device) }
  -- An app holds device-scoped cursors alone (`docs/spec/runtime/dispatch.yaml`, Served, Copied),
  -- so the model lets the device read a deployment's only once it has the hosted id.
  | .mint .deployment =>
    if w.learned then some { w with cursor := some (bound r w .deployment) } else none

def run (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (run r · os)

inductive Reached (r : Rule) : World → Prop
  | start (filed : Bool) : Reached r { filed }
  | next {w w' : World} (o : Op) : Reached r w → step r w o = some w' → Reached r w'

/-- A cursor held is one of this row's, one bound by the hosted id is known to the device, and a
learned hosted id is one that landed. -/
def Sound (w : World) : Prop :=
  (w.learned = true → w.landed = true) ∧
    ∀ n, w.cursor = some n → n ≠ .other ∧ (n = .hosted → w.learned = true)

theorem sound {w : World} (h : Reached .wire w) : Sound w := by
  induction h with
  | start filed => exact ⟨by simp, by simp⟩
  | next o _ step_ ih =>
    rename_i w w' _
    obtain ⟨landed, held⟩ := ih
    obtain ⟨filed, down, lives, learned, cursor⟩ := w
    cases o with
    | land =>
      simp only [step, Option.some.injEq] at step_
      subst step_
      exact ⟨fun _ => rfl, held⟩
    | learn =>
      simp only [step] at step_
      split at step_
      · rename_i l
        simp only [Option.some.injEq] at step_
        subst step_
        exact ⟨fun _ => l, fun n c => ⟨(held n c).1, fun _ => rfl⟩⟩
      · contradiction
    | remove =>
      simp only [step] at step_
      split at step_
      · simp only [Option.some.injEq] at step_
        subst step_
        exact ⟨landed, held⟩
      · contradiction
    | mint at_ =>
      cases at_ with
      | device =>
        simp only [step, Option.some.injEq] at step_
        subst step_
        refine ⟨landed, fun n c => ?_⟩
        simp only [Option.some.injEq] at c
        subst c
        cases learned <;> simp [bound, World.knows]
      | deployment =>
        simp only [step] at step_
        split at step_
        · rename_i l
          simp only [Option.some.injEq] at step_
          subst step_
          have up : down = true := landed l
          refine ⟨landed, fun n c => ?_⟩
          simp only [Option.some.injEq] at c
          subst c
          simp [bound, World.knows, up, show learned = true from l]
        · contradiction

theorem device_takes {w : World} (h : Reached .wire w) {n : Name} (c : w.cursor = some n) :
    takes .wire w .device n = true := by
  have known := (sound h).2 n c
  cases n with
  | lineage => rfl
  | hosted => exact known.2 rfl
  | other => exact absurd rfl known.1

theorem deployment_takes {w : World} (h : Reached .wire w) (l : w.landed = true) {n : Name}
    (c : w.cursor = some n) :
    takes .wire w .deployment n = true ∨ (n = .lineage ∧ w.lives = false ∧ w.filed = false) := by
  have known := (sound h).2 n c
  cases n with
  | lineage =>
    cases hl : w.lives <;> cases hf : w.filed <;> simp [takes, World.knows, l, hl, hf]
  | hosted => exact Or.inl l
  | other => exact absurd rfl known.1

theorem foreign_refused (w : World) (at_ : Replica) : takes .wire w at_ .other = false := by
  cases at_ <;> rfl

/-- The device mints page 1 of a removed row's revisions and the deployment reads page 2. -/
theorem lineage_refuses :
    ∃ w, run .lineage {} [.land, .learn, .remove, .mint .device] = some w ∧
      w.cursor = some .lineage ∧ takes .lineage w .deployment .lineage = false :=
  ⟨_, rfl, rfl, rfl⟩

theorem wire_takes_it :
    ∃ w, run .wire {} [.land, .learn, .remove, .mint .device] = some w ∧
      w.cursor = some .hosted ∧ takes .wire w .deployment .hosted = true :=
  ⟨_, rfl, rfl, rfl⟩

/-- The one refusal left. -/
theorem wire_left :
    ∃ w, run .wire {} [.mint .device, .land, .learn, .remove] = some w ∧
      w.cursor = some .lineage ∧ takes .wire w .deployment .lineage = false :=
  ⟨_, rfl, rfl, rfl⟩

end Embedded.RowNames
