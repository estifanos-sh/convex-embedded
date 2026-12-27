import Embedded.RichBorn

/-!
# A co-member holds an inserted row's field on the maker's seed

The model of `docs/spec/sync/peers.yaml, Projected` for a collaborative field of a row a record
inserts. The field is bare (`docs/spec/fields/log.yaml, Born`): the run writes no op for it, so the
row as its commit stored it holds the whole value, and the maker holds the field on the seed of
that value. The record's frame carries the row's image, which the co-member seeds the field from.
`value` is that stored value, its items' `_id`s with it (`docs/spec/fields/merge.yaml, Born`), never
the handler's, which the commit may have named.

What is proved:

- With the value in the image, the co-member's field is the maker's, so the same later ops render
  the same text on both (`member_same`), and it is the state every start of the bare field makes,
  so a record either keys on it lands as its own fold applied it (`member_start`).
- An image without the value shows no text (`stripped_empty`), and what the maker types into the
  field next is judged against ids the co-member never held (`stripped_differs`).
- An image of any other value, the handler's before the commit named its items among them, is
  another field (`other_differs`).

The second model is one write of a standing row as a frame shows it to a co-member, some of its
fields text fields (`docs/spec/sync/peers.yaml, Enrolled`).

- A frame that carries the write's other fields and no text field shows a row that was never
  written: neither the one before the write nor the one after it (`half_seen`).
- A frame that carries nothing of the row leaves the one before (`withheld_whole`), and one that
  carries every field written shows the one after (`carried_whole`).
-/

namespace Embedded.Imaged

open Embedded.Bare Embedded.RichBorn

variable {V : Type} [DecidableEq V]

/-- The field a device holds of an inserted row, from the value it has of it. -/
def holds (value : List V) : St V := seed value

/-- The co-member's field from the frame's image: `none` is an image without the field, which it
seeds empty. -/
def member (image : Option (List V)) : St V := holds (image.getD [])

omit [DecidableEq V] in
theorem member_same (value : List V) (ops : List (Op V)) :
    ops.foldlM apply (member (some value)) = ops.foldlM apply (holds value) := rfl

omit [DecidableEq V] in
theorem member_start (value : List V) : member (some value) = begin (.bare value) := rfl

omit [DecidableEq V] in
theorem stripped_empty (value : List V) :
    text (member (none : Option (List V))) = [] ∧ text (holds value) = value :=
  ⟨rfl, seed_text value⟩

omit [DecidableEq V] in
theorem stripped_differs (value : List V) (written : value ≠ []) :
    text (member none) ≠ text (holds value) := by
  rw [(stripped_empty value).1, (stripped_empty value).2]
  exact fun same => written same.symm

omit [DecidableEq V] in
theorem other_differs (value other : List V) (changed : other ≠ value) :
    member (some other) ≠ holds value := by
  intro same
  have := congrArg text same
  simp only [member, holds, Option.getD_some, seed_text] at this
  exact changed this

abbrev Row := Nat → Nat

/-- `before` with the fields `carried` names taken from `after`. -/
def shows (before after : Row) (carried : Nat → Bool) : Row :=
  fun field => if carried field then after field else before field

theorem half_seen (before after : Row) (text : Nat → Bool) (typed other : Nat)
    (isText : text typed = true) (isOther : text other = false)
    (typedMoved : before typed ≠ after typed) (otherMoved : before other ≠ after other) :
    let peer := shows before after (fun field => !text field)
    peer ≠ before ∧ peer ≠ after := by
  refine ⟨fun same => ?_, fun same => ?_⟩
  · have := congrFun same other
    simp [shows, isOther] at this
    exact otherMoved this.symm
  · have := congrFun same typed
    simp [shows, isText] at this
    exact typedMoved this

theorem withheld_whole (before after : Row) : shows before after (fun _ => false) = before := by
  funext field
  simp [shows]

theorem carried_whole (before after : Row) : shows before after (fun _ => true) = after := by
  funext field
  simp [shows]

end Embedded.Imaged
