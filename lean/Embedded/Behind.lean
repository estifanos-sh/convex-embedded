/-!
# What runs behind a waiting call

The executable model of `docs/spec/fields/disclosure.yaml, Behind`. A device runs its mutations in
call order, and a call typed on the shown rows must find every earlier write in them. Two claims:

* An approval (`sync/keys.yaml, Approved`) and a write commute: the approval adds a member and
  changes neither the generation a write is sealed under nor a row (`commutes`). So running the write
  before a waiting approval ends the same.
* With an approval holding the writes behind it, a second whole-value edit is typed on rows without
  the first and drops it (`held_loses`); running past the approval keeps it (`passed_keeps`).
-/

namespace Embedded.Behind

/-- The account's members, the generation writes are sealed under, and the row's text. -/
structure Device where
  members : List Nat
  generation : Nat
  text : List Nat
deriving DecidableEq, Repr

/-- A write types `typed` into the text its client was `shown`. -/
structure Edit where
  shown : List Nat
  typed : Nat
deriving DecidableEq, Repr

/-- A merged whole value: what the client was not shown is replaced, being the writer's own. -/
def write (e : Edit) (d : Device) : Device := { d with text := e.shown ++ [e.typed] }

def approve (member : Nat) (d : Device) : Device := { d with members := member :: d.members }

theorem commutes (member : Nat) (e : Edit) (d : Device) :
    write e (approve member d) = approve member (write e d) := rfl

/-- Two edits, each typed on what the device showed when it was made. `held` queues the first behind
a waiting approval, so the second is typed before the first shows. -/
def typed (held : Bool) (d : Device) (first second : Nat) : Device :=
  let one : Edit := ⟨d.text, first⟩
  let two : Edit := ⟨if held then d.text else (write one d).text, second⟩
  write two (write one d)

theorem held_loses : 1 ∉ (typed true ⟨[], 0, []⟩ 1 2).text := by decide

theorem passed_keeps (d : Device) (first second : Nat) :
    first ∈ (typed false d first second).text := by
  simp [typed, write]

end Embedded.Behind
