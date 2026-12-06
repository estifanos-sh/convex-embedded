/-!
# The switch: a room row moves to the deployment's copy once, on the copy's landing

The executable model of `docs/spec/sync/peers.yaml` Released and Waited as revision 3 states them
(review 2, F5; the O10 verdict's rule 4). Offline, another principal's cell placed from a room frame
renders over the deployment's last answer. Reaching the deployment again changes nothing visible:
a row keeps what it showed until the deployment's answer for that row, read at or past this end's
reconnect, lands. That landing drops every foreign cell on the row, ends every wait on the records
that wrote them, and the row renders the answer under this end's own pending writes. A foreign cell
on a row whose answer so landed is never placed, so a member whose writes never reach the deployment,
or a viewer whose writes the application refuses, shows nothing on an end that reaches it, and
shows nothing again when that end goes offline.

* `reconnect_holds`: reaching the deployment, a stale answer landing, or another row's answer moves
  no row that shows a foreign cell.
* `switch_lands`: the fresh answer for a row is what the row then renders, under own writes, with
  no foreign cell left on it.
* `switch_once`: along any run of such events and then the row's fresh answer, the row shows the
  room's value and then the answer: one move, never a stale answer between.
* `dropped_stays`: no record the switch dropped renders again, through any later events, offline
  ones included and a relayer sending its frame again among them: the end holds it decided.
* `waits_end`: once a fresh answer has landed for every row a foreign record's cells were on, no
  own record waits on that record.

Rows, records and values are small numbers.
-/

namespace Embedded
namespace RoomSwitch

/-- A foreign cell: the record that wrote it, its row and its value (one field a row). -/
structure Cell where
  record : Nat
  row : Nat
  val : Nat
deriving DecidableEq, Repr

structure End where
  /-- The deployment's last answer for each row. -/
  base : Nat → Nat
  /-- Foreign cells placed, in the order placed. -/
  cells : List Cell
  /-- Own pending writes, `(row, value)`. -/
  own : List (Nat × Nat)
  /-- Foreign records an own record waits on (peers.yaml, Waited). -/
  waits : List Nat
  /-- Rows whose answer landed at or past this end's last reconnect. -/
  settled : List Nat
  /-- Records the switch dropped: decided at this end, never placed again. -/
  gone : List Nat

inductive Ev where
  /-- A foreign room frame's cell placed. -/
  | place (c : Cell)
  /-- An own record's run read a foreign record's cell. -/
  | read (r : Nat)
  | write (row v : Nat)
  /-- The deployment out of reach. -/
  | down
  /-- The deployment reachable again; its answers since are fresh. -/
  | reconnect
  /-- An answer for `rows` lands, `fresh` when read at or past this end's reconnect. -/
  | land (fresh : Bool) (rows : List Nat) (ans : Nat → Nat)

def End.step (e : End) : Ev → End
  | .place c =>
    if c.row ∈ e.settled ∨ c.record ∈ e.gone then e else { e with cells := e.cells ++ [c] }
  | .read r => if e.cells.any (·.record == r) then { e with waits := e.waits ++ [r] } else e
  | .write row v => { e with own := e.own ++ [(row, v)] }
  | .down => { e with settled := [] }
  | .reconnect => e
  | .land fresh rows ans =>
    let base := fun r => if r ∈ rows then ans r else e.base r
    if fresh then
      let cells := e.cells.filter (fun c => c.row ∉ rows)
      { e with base, cells, settled := e.settled ++ rows,
               gone := e.gone ++ (e.cells.filter (fun c => c.row ∈ rows)).map (·.record),
               waits := e.waits.filter (fun r => cells.any (·.record == r)) }
    else { e with base }

def End.run (e : End) (es : List Ev) : End := es.foldl End.step e

/-- A row renders its last own write, else its last foreign cell, else the answer. -/
def End.render (e : End) (row : Nat) : Nat :=
  match (e.own.filter (·.1 == row)).getLast? with
  | some w => w.2
  | none =>
    match (e.cells.filter (·.row == row)).getLast? with
    | some c => c.val
    | none => e.base row

/-- An event that leaves a row's foreign cells and own writes as they are. -/
def Quiet (row : Nat) : Ev → Prop
  | .place c => c.row ≠ row
  | .read _ => True
  | .write r _ => r ≠ row
  | .down => True
  | .reconnect => True
  | .land fresh rows _ => fresh = false ∨ row ∉ rows

theorem quiet_step (row : Nat) (e : End) (ev : Ev) (hq : Quiet row ev) :
    (e.step ev).own.filter (·.1 == row) = e.own.filter (·.1 == row) ∧
    (e.step ev).cells.filter (·.row == row) = e.cells.filter (·.row == row) := by
  cases ev with
  | place c =>
    simp only [Quiet] at hq
    simp only [End.step]
    split
    · exact ⟨rfl, rfl⟩
    · refine ⟨rfl, ?_⟩
      simp [List.filter_append, hq]
  | read r =>
    simp only [End.step]; split <;> exact ⟨rfl, rfl⟩
  | write r v =>
    simp only [Quiet] at hq
    simp [End.step, List.filter_append, hq]
  | down => exact ⟨rfl, rfl⟩
  | reconnect => exact ⟨rfl, rfl⟩
  | land fresh rows ans =>
    simp only [Quiet] at hq
    cases fresh with
    | false => exact ⟨rfl, rfl⟩
    | true =>
      have hr : row ∉ rows := by simpa using hq
      refine ⟨rfl, ?_⟩
      simp only [End.step, ite_true, List.filter_filter]
      congr 1
      funext c
      by_cases hc : c.row = row
      · simp [hc, hr]
      · simp [hc]

theorem render_of (row : Nat) (e e' : End)
    (ho : e'.own.filter (·.1 == row) = e.own.filter (·.1 == row))
    (hc : e'.cells.filter (·.row == row) = e.cells.filter (·.row == row))
    (hf : e.cells.filter (·.row == row) ≠ []) : e'.render row = e.render row := by
  unfold End.render
  rw [ho, hc]
  cases (e.own.filter (·.1 == row)).getLast? with
  | some w => rfl
  | none =>
    cases h : (e.cells.filter (·.row == row)).getLast? with
    | some c => rfl
    | none => exact absurd (List.getLast?_eq_none_iff.mp h) hf

/-- **Reconnect holds.** A row showing a foreign cell keeps what it shows through reaching the
deployment, going out of reach, a stale answer landing, another row's answer, and every event on
other rows: the reachability bit moves nothing, so no row renders an answer older than what it
showed (review 2, F5). -/
theorem reconnect_holds (row : Nat) : ∀ (es : List Ev) (e : End), (∀ ev ∈ es, Quiet row ev) →
    e.cells.filter (·.row == row) ≠ [] → (e.run es).render row = e.render row
  | [], _, _, _ => rfl
  | ev :: es, e, hq, hf => by
    have ⟨ho, hc⟩ := quiet_step row e ev (hq ev (by simp))
    have hf' : (e.step ev).cells.filter (·.row == row) ≠ [] := by rw [hc]; exact hf
    have ih := reconnect_holds row es (e.step ev) (fun x hx => hq x (by simp [hx])) hf'
    simp only [End.run, List.foldl_cons] at ih ⊢
    rw [ih]
    exact render_of row e _ ho hc hf

/-- **Switch lands.** The fresh answer for a row leaves no foreign cell on it, and the row renders
the answer under the end's own pending writes (queries/watches.yaml, OwnWrites). -/
theorem switch_lands (row : Nat) (e : End) (rows : List Nat) (ans : Nat → Nat) (hr : row ∈ rows)
    (ho : e.own.filter (·.1 == row) = []) :
    (e.step (.land true rows ans)).cells.filter (·.row == row) = [] ∧
      (e.step (.land true rows ans)).render row = ans row := by
  have hc : (e.step (.land true rows ans)).cells.filter (·.row == row) = [] := by
    simp only [End.step, ite_true, List.filter_filter]
    rw [List.filter_eq_nil_iff]
    intro c _
    by_cases h : c.row = row
    · simp [h, hr]
    · simp [h]
  refine ⟨hc, ?_⟩
  unfold End.render
  simp only [End.step, ite_true] at hc ⊢
  rw [ho, hc]
  simp [hr]

/-- **Switch once.** A row showing the room's value `v` keeps showing `v` through any run of
quiet events, and then shows the deployment's fresh answer: one move, from the room's value to the
copy, never through a stale answer or a value with the foreign cells taken out first. -/
theorem switch_once (row : Nat) (e : End) (es : List Ev) (hq : ∀ ev ∈ es, Quiet row ev)
    (hf : e.cells.filter (·.row == row) ≠ []) (ho : e.own.filter (·.1 == row) = [])
    (rows : List Nat) (ans : Nat → Nat) (hr : row ∈ rows) :
    (e.run es).render row = e.render row ∧
      ((e.run es).step (.land true rows ans)).render row = ans row := by
  refine ⟨reconnect_holds row es e hq hf, ?_⟩
  have ho' : (e.run es).own.filter (·.1 == row) = [] := by
    have : ∀ (es : List Ev) (e : End), (∀ ev ∈ es, Quiet row ev) →
        (e.run es).own.filter (·.1 == row) = e.own.filter (·.1 == row) := by
      intro es
      induction es with
      | nil => intro e _; rfl
      | cons ev es ih =>
        intro e hq
        simp only [End.run, List.foldl_cons] at ih ⊢
        rw [ih (e.step ev) (fun x hx => hq x (by simp [hx]))]
        exact (quiet_step row e ev (hq ev (by simp))).1
    rw [this es e hq, ho]
  exact (switch_lands row (e.run es) rows ans hr ho').2

/-- **Dropped stays.** A record the switch dropped is never placed again, through any later
events, going offline and a relayer sending its frame again included: a refused or never-pushed
write shows once, never at each going offline (review 2, F5). The end holds it decided, so its
body may go (review 2, F12). -/
theorem dropped_stays (r : Nat) : ∀ (es : List Ev) (e : End), r ∈ e.gone →
    r ∈ (e.run es).gone ∧ ∀ c ∈ (e.run es).cells, c.record = r → c ∈ e.cells
  | [], _, h => ⟨h, fun _ hc _ => hc⟩
  | ev :: es, e, h => by
    have hg : r ∈ (e.step ev).gone := by
      cases ev with
      | place c => simp only [End.step]; split <;> exact h
      | read _ => simp only [End.step]; split <;> exact h
      | land fresh _ _ =>
        cases fresh
        · exact h
        · simp only [End.step, ite_true, List.mem_append]; exact Or.inl h
      | _ => exact h
    have hc : ∀ c ∈ (e.step ev).cells, c.record = r → c ∈ e.cells := by
      intro c hc hcr
      cases ev with
      | place c' =>
        simp only [End.step] at hc
        split at hc
        · exact hc
        · rename_i hno
          rcases List.mem_append.mp hc with hc | hc
          · exact hc
          · simp only [List.mem_singleton] at hc
            subst hc
            exact absurd (Or.inr (hcr ▸ h)) hno
      | read _ => simp only [End.step] at hc; split at hc <;> exact hc
      | land fresh _ _ =>
        cases fresh
        · exact hc
        · simp only [End.step, ite_true, List.mem_filter] at hc; exact hc.1
      | _ => exact hc
    obtain ⟨h1, h2⟩ := dropped_stays r es (e.step ev) hg
    exact ⟨h1, fun c hc' hcr => hc c (h2 c hc' hcr) hcr⟩

/-- **Dropped gone.** The switch for a row drops each foreign record whose cell was on it: no
cell of it is placed again, whatever follows, so what shows of it after is what the switch left on
rows whose own answer has not landed yet, each of which its own landing drops. -/
theorem dropped_gone (e : End) (rows : List Nat) (ans : Nat → Nat) (c : Cell) (hc : c ∈ e.cells)
    (hr : c.row ∈ rows) (es : List Ev) :
    ∀ d ∈ ((e.step (.land true rows ans)).run es).cells, d.record = c.record →
      d ∈ (e.step (.land true rows ans)).cells := by
  apply (dropped_stays c.record es _ _).2
  simp only [End.step, ite_true, List.mem_append, List.mem_map, List.mem_filter]
  exact Or.inr ⟨c, ⟨hc, by simpa using hr⟩, rfl⟩

/-- **Waits end.** A fresh answer for every row a foreign record's cells are on ends every wait on
that record: the record then goes as it stands, and no member's silence holds it (review 2, F5's
hostage). -/
theorem waits_end (e : End) (rows : List Nat) (ans : Nat → Nat) (r : Nat)
    (hrows : ∀ c ∈ e.cells, c.record = r → c.row ∈ rows) :
    r ∉ (e.step (.land true rows ans)).waits := by
  simp only [End.step, ite_true, List.mem_filter, List.any_eq_true, List.mem_filter, beq_iff_eq,
    decide_eq_true_eq, not_and, not_exists]
  intro _ c hc hcr
  exact absurd (hrows c hc.1 hcr) hc.2

end RoomSwitch
end Embedded
