import Embedded.Copies.Order
import Embedded.Copies.TakeBack

namespace Embedded.Copies

variable {R : Type}

/-! ## Cases -/

abbrev Row := Nat × Nat

def setA (v : Nat) : Event Row := .write fun r => (v, r.2)

def setB (v : Nat) : Event Row := .write fun r => (r.1, v)

/-- While a later write waits on the row, the refused write's field still shows beside it. -/
theorem later_keeps_refused_shown :
    let w := after .design (mark (start true (some (1, 1))) (.write fun r => (2, r.2)))
      [setB 3, .refuse, .reply, .refuse, .reply]
    let n := after .design (start true (some (1, 1))) [setB 3]
    w.shown = some (2, 3) ∧ n.shown = some (1, 3) ∧ w.copy = n.copy := by decide

/-- The exception of theorem 2: inserted, applied, and deleted by another client before any page
held it. -/
theorem uncarried_stays :
    let w := after .design (start true (none : Option Row))
      [.insert (1, 1), .run (some (some (1, 1))), .reply, .other none, .land 2]
    w.live = true ∧ w.es.length = 0 ∧ w.through = w.ver ∧ w.shown = some (1, 1) ∧
      rowIn w.hist w.ver = none ∧ w.carried = false := by decide

/-! ### Settling before and after the transition -/

/-- Two writes; the deployment runs the first, and another client deletes the row. -/
def removed : List (Event Row) := [setA 2, setB 3, .run (some (some (2, 1))), .other none]

/-- Why `transition_order` excludes `Gone.last`. The transition first records the copy `Gone`
    holding
the row without the first write, which it does not yet know applied; the answer first, with it. The
answer then finds the copy newer and leaves it. -/
theorem transition_order_gone :
    let a := after .design (start true (some (1, 1))) (removed ++ [.land 2, .reply])
    let b := after .design (start true (some (1, 1))) (removed ++ [.reply, .land 2])
    a.copy = some (.gone 2 (1, 1)) ∧ b.copy = some (.gone 2 (2, 1)) ∧ a.shown = b.shown := by
  decide

/-- Why `transition_order` excludes `Copy.at`: where the transition does not send the row, only the
answer's release stamps the copy, and here that stamp is all that differs. -/
theorem transition_order_stamp :
    let es : List (Event Row) := [setA 2, setB 3, .run none, .land 1, .tick]
    let a := after .design (start true (some (1, 1))) (es ++ [.land 2, .reply])
    let b := after .design (start true (some (1, 1))) (es ++ [.reply, .land 2])
    a.copy = some (.row (some 2) (1, 1)) ∧ b.copy = some (.row (some 1) (1, 1)) := by decide

/-- A write of `b`, then one of `a`; another client changes `a`; the deployment runs the first and
refuses the second, whose refusal is heard and awaits the answer that files it. -/
def refusedBehind : List (Event Row) :=
  [setB 5, setA 6, .other (some (400, 1)), .run (some (some (400, 5))), .reply, .refuse, .reply,
    .refuse]

/-- Under the rule the design replaced the shown row depends on the order. The transition first
lands the other client's change in the copy, and the refusal shows the first write over it; the
refusal first shows it over the old copy, which the transition does not reshow while that write
stands. The design reshows it. -/
theorem transition_order_shown :
    let w := after .keepShown (start true (some (1, 1))) refusedBehind
    let a := after .keepShown w [.land 1, .reply]
    let b := after .keepShown w [.reply, .land 1]
    let d := after .design (after .design (start true (some (1, 1))) refusedBehind)
      [.reply, .land 1]
    a.shown = some (400, 5) ∧ b.shown = some (1, 5) ∧ d.shown = some (400, 5) ∧ a.copy = b.copy ∧
      a.es.map (·.phase) = [.applied 2] ∧ b.es.map (·.phase) = [.applied 2] := by decide

/-- A write; another client deletes the row; the deployment runs the write, to no effect, and its
answer is on the way. -/
def answeredBehind : List (Event Row) := [setA 2, .other none, .run none]

/-- Reshowing only when a transition lands depends on the order too. The transition first finds the
write queued and leaves the shown row, and the answer, which does not release it, leaves it too. The
answer first leaves only applied writes standing, so the transition shows the row gone. -/
theorem transition_order_queued :
    let w := after .onLand (start true (some (1, 1))) answeredBehind
    let a := after .onLand w [.land 1, .reply]
    let b := after .onLand w [.reply, .land 1]
    a.shown = some (2, 1) ∧ b.shown = none ∧ a.es.map (·.phase) = [.applied 2] ∧
      b.es.map (·.phase) = [.applied 2] := by decide

/-- The same rule, where a cut record counts against reshowing: two writes, the first applied by a
run that did nothing, the second cut and its refusal on the way. The transition first finds the cut
record and leaves the row; the answer drops the record without showing it. -/
theorem transition_order_cut :
    let w := after .onLand (start true (some (1, 1)))
      [setA 2, setB 3, .other (some (1, 400)), .run none, .reply, .cut, .refuse]
    let a := after .onLand w [.land 1, .reply]
    let b := after .onLand w [.reply, .land 1]
    a.shown = some (2, 1) ∧ b.shown = some (2, 400) ∧ a.copy = b.copy ∧
      a.es.map (·.phase) = [.applied 2] ∧ b.es.map (·.phase) = [.applied 2] := by decide

/-! ### The three that fail -/

/-- Without release's third case an applied write on a row only an unsubscribed page lists stops
showing. -/
theorem noThird_fails :
    let es : List (Event Row) := [setA 2, .run (some (some (2, 1))), .reply, .land 1]
    (after .noThird (start false (some (1, 1))) es).shown = some (1, 1) ∧
      (after .design (start false (some (1, 1))) es).shown = some (2, 1) := by decide

/-- A settlement that releases nothing leaves a write answered after the session passed it waiting
on a transition that is not owed. -/
theorem noSettleRelease_fails :
    let es : List (Event Row) := [setA 2, .run none, .land 1, .reply]
    let w := after .noSettleRelease (start true (some (1, 1))) es
    w.es.map (·.phase) = [.applied 1] ∧ w.through = 1 ∧ w.shown = some (2, 1) ∧
      rowIn w.hist w.through = some (1, 1) := by decide

/-- A release that always writes the effect shows, on a live page, a write the deployment's run did
not make. -/
theorem alwaysApply_fails :
    let es : List (Event Row) := [setA 2, .run none, .reply, .land 1]
    let w := after .alwaysApply (start true (some (1, 1))) es
    w.es.length = 0 ∧ w.through = w.ver ∧ w.shown = some (2, 1) ∧
      rowIn w.hist w.ver = some (1, 1) := by decide

end Embedded.Copies
