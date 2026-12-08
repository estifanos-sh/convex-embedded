/-!
# A room's store: the room's view as one function of stored facts

The executable model of `docs/spec/sync/peers.yaml` Ranked, Released and Departed over the facts
an end stores. A room holds no resident decision state: every input is an event that adds a fact
to the store, and the render reads the store. The facts are

* the frames the end holds (a set, keyed `(author, turn)`; a frame states its writes),
* the signed facts: verdicts (an author's `rejected`, and a lost mover's withdrawal, both naming a
  frame), ordered `Remove`s (by account), proofs (by author, their least cut),
* one landing per fold unit, the latest snapshot the end landed of it (the deployment's answer at
  a snapshot `ts`; the answer for a unit is a fixed function of `ts`, its marks only growing).

Every event's effect on the store commutes with every other's (`apply_comm`), so the store an end
reaches is one whatever order the events came in, and the view (`stands`, `here`) is a predicate
over the store's membership alone (`stands_same`, `presence_same`): order-independence by
construction, with no tombstone or "kept" record whose content depends on the order of decision.

A fold unit names no epoch (`Cell.unit`): a landing's marks decide a frame's writes in every epoch
of the row, and the row's decided move state is the epoch its latest landing states (Departed), so
no record of decided moves exists. The sum fold and agreement over one store are
`RoomOrder.lean`'s `view` and `agree`; this model is the store and the event layer above them.
-/

namespace Embedded
namespace RoomStore
/-- A cell: its fold unit (the row's plain fields, or one collaborative field), its field, and the
epoch of the row its write states. The unit names no epoch. -/
structure Cell where
  unit : Nat
  field : Nat
  epoch : Nat
deriving DecidableEq

inductive Act where
  | reset (v : Int)
  | sum (d : Int)
  | arrive (e : Nat)
  | depart (e : Nat)
deriving DecidableEq

/-- One write of a frame: its cell, what it does, its rank (the header's `(era, depth, author,
turn)` with the op index, encoded injectively as one number). -/
structure W where
  cell : Cell
  act : Act
  rank : Nat
deriving DecidableEq

structure Frame where
  id : Nat
  author : Nat
  account : Nat
  turn : Nat
  writes : List W
deriving DecidableEq

/-- What the deployment answered of a unit at a snapshot: its marks (one past the greatest turn of
each author the unit's render took in), each cell's source rank and content, and, for a row's plain
unit, the epoch the row stands in at the deployment. -/
structure Snap where
  marks : Nat → Nat
  floor : Cell → Option Nat
  content : Cell → Int
  epoch : Option Nat

/-- The store an end holds. `landed u` is the greatest snapshot it landed of unit `u` (0: none). -/
structure Store where
  frames : List Frame
  rejected : List Nat
  removed : List Nat
  cuts : List (Nat × Nat)
  landed : Nat → Nat

inductive Ev where
  | frame (f : Frame)
  | verdict (id : Nat)
  | remove (account : Nat)
  | proof (author cut : Nat)
  | land (unit ts : Nat)

def apply (s : Store) : Ev → Store
  | .frame f => { s with frames := f :: s.frames }
  | .verdict i => { s with rejected := i :: s.rejected }
  | .remove a => { s with removed := a :: s.removed }
  | .proof a t => { s with cuts := (a, t) :: s.cuts }
  | .land u ts => { s with landed := fun v => if v = u then max (s.landed v) ts else s.landed v }

/-- Two stores hold the same facts. -/
def Same (s t : Store) : Prop :=
  (∀ f, f ∈ s.frames ↔ f ∈ t.frames) ∧ (∀ i, i ∈ s.rejected ↔ i ∈ t.rejected) ∧
    (∀ a, a ∈ s.removed ↔ a ∈ t.removed) ∧ (∀ c, c ∈ s.cuts ↔ c ∈ t.cuts) ∧ s.landed = t.landed

theorem Same.refl (s : Store) : Same s s := ⟨fun _ => .rfl, fun _ => .rfl, fun _ => .rfl, fun _ => .rfl, rfl⟩

/-- **Events commute.** Whatever order two events reach an end in, it holds the same facts. -/
theorem apply_comm (s : Store) (e₁ e₂ : Ev) : Same (apply (apply s e₁) e₂) (apply (apply s e₂) e₁) := by
  cases e₁ <;> cases e₂ <;> refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;>
    (try intro x) <;> simp only [apply, List.mem_cons] <;> (try exact or_left_comm) <;>
    (try exact Iff.rfl) <;> (try rfl) <;> funext v <;> (repeat' split) <;> simp_all <;> omega

/-- `apply` respects `Same`: a store's future depends only on the facts it holds. -/
theorem apply_same {s t : Store} (h : Same s t) (e : Ev) : Same (apply s e) (apply t e) := by
  obtain ⟨hf, hr, hm, hc, hl⟩ := h
  cases e <;> refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> simp [apply, hf, hr, hm, hc, hl]

/-- Any two orders of one list of events reach the same facts. -/
theorem fold_perm (s : Store) {l₁ l₂ : List Ev} (p : l₁.Perm l₂) :
    Same (l₁.foldl apply s) (l₂.foldl apply s) := by
  induction p generalizing s with
  | nil => exact Same.refl s
  | cons e _ ih => exact ih (apply s e)
  | swap e₁ e₂ l =>
    simp only [List.foldl]
    have h := apply_comm s e₂ e₁
    -- fold the same tail over two stores holding the same facts
    suffices ∀ (l : List Ev) {a b : Store}, Same a b → Same (l.foldl apply a) (l.foldl apply b) from
      this l h
    intro l
    induction l with
    | nil => exact fun h => h
    | cons e l ih => exact fun h => ih (apply_same h e)
  | trans _ _ ih₁ ih₂ =>
    obtain ⟨a1, a2, a3, a4, a5⟩ := ih₁ s
    obtain ⟨b1, b2, b3, b4, b5⟩ := ih₂ s
    exact ⟨fun x => (a1 x).trans (b1 x), fun x => (a2 x).trans (b2 x), fun x => (a3 x).trans (b3 x),
      fun x => (a4 x).trans (b4 x), a5.trans b5⟩

/-! ## The decision rule: one function of stored facts -/

variable (answer : Nat → Nat → Snap)

/-- The snapshot a cell landed with: its unit's latest, in every epoch of the row. -/
def snap (s : Store) (c : Cell) : Snap := answer c.unit (s.landed c.unit)

def cutAt (s : Store) (f : Frame) : Prop := ∃ t, (f.author, t) ∈ s.cuts ∧ t ≤ f.turn

/-- **The decision rule.** A frame is decided at a cell by the marks of the snapshot that cell
landed with, by a verdict naming it, by its account's ordered `Remove`, or by a proof cutting its
author's chain at or below its turn. Nothing else: no end's history, no record of the order the
facts came in. -/
def decided (s : Store) (f : Frame) (c : Cell) : Prop :=
  f.turn < (snap answer s c).marks f.author ∨ f.id ∈ s.rejected ∨ f.account ∈ s.removed ∨ cutAt s f

/-- A write placed at a cell: held, undecided there. -/
def placed (s : Store) (c : Cell) (f : Frame) (w : W) : Prop :=
  f ∈ s.frames ∧ w ∈ f.writes ∧ w.cell = c ∧ ¬ decided answer s f c

def isReset : Act → Bool
  | .reset _ => true
  | _ => false

/-- The record floor: a frame a cell's source outranks, at a cell whose snapshot leaves it
undecided, is absorbed at every cell it resets. -/
def absorbed (s : Store) (f : Frame) : Prop :=
  ∃ w ∈ f.writes, isReset w.act ∧ ¬ decided answer s f w.cell ∧
    ∃ src, (snap answer s w.cell).floor w.cell = some src ∧ w.rank < src

/-- **The standing write** of a cell: a placed reset of an unabsorbed frame above the cell's floor
that no other such reset outranks. -/
def stands (s : Store) (c : Cell) (w : W) : Prop :=
  ∃ f, placed answer s c f w ∧ isReset w.act ∧ ¬ absorbed answer s f ∧
    (∀ src, (snap answer s c).floor c = some src → src < w.rank) ∧
    ∀ g w', placed answer s c g w' → isReset w'.act → ¬ absorbed answer s g →
      (∀ src, (snap answer s c).floor c = some src → src < w'.rank) → w'.rank ≤ w.rank

theorem cutAt_same {s t : Store} (h : Same s t) (f : Frame) : cutAt s f ↔ cutAt t f := by
  obtain ⟨_, _, _, hc, _⟩ := h
  exact ⟨fun ⟨x, hx, hle⟩ => ⟨x, (hc _).1 hx, hle⟩, fun ⟨x, hx, hle⟩ => ⟨x, (hc _).2 hx, hle⟩⟩

theorem decided_same {s t : Store} (h : Same s t) (f : Frame) (c : Cell) :
    decided answer s f c ↔ decided answer t f c := by
  have hcut := cutAt_same h f
  obtain ⟨_, hr, hm, _, hl⟩ := h
  simp only [decided, snap, hl, hr, hm, hcut]

theorem placed_same {s t : Store} (h : Same s t) (c : Cell) (f : Frame) (w : W) :
    placed answer s c f w ↔ placed answer t c f w := by
  have hd := decided_same answer h f c
  obtain ⟨hf, _, _, _, _⟩ := h
  simp only [placed, hf, hd]

theorem absorbed_same {s t : Store} (h : Same s t) (f : Frame) :
    absorbed answer s f ↔ absorbed answer t f := by
  have hl := h.2.2.2.2
  simp only [absorbed, snap, hl]
  constructor
  · rintro ⟨w, hw, hr, hd, rest⟩; exact ⟨w, hw, hr, fun hd' => hd ((decided_same answer h f w.cell).2 hd'), rest⟩
  · rintro ⟨w, hw, hr, hd, rest⟩; exact ⟨w, hw, hr, fun hd' => hd ((decided_same answer h f w.cell).1 hd'), rest⟩

/-- **Agreement.** Two ends holding the same facts, reached in any order, show one standing write
at every cell. -/
theorem stands_same {s t : Store} (h : Same s t) (c : Cell) (w : W) :
    stands answer s c w ↔ stands answer t c w := by
  have hl := h.2.2.2.2
  simp only [stands, snap, hl, placed_same answer h, absorbed_same answer h]

/-- Agreement over arrival orders: events in any order, one standing write. -/
theorem stands_order_free (s : Store) {l₁ l₂ : List Ev} (p : l₁.Perm l₂) (c : Cell) (w : W) :
    stands answer (l₁.foldl apply s) c w ↔ stands answer (l₂.foldl apply s) c w :=
  stands_same answer (fold_perm s p) c w

/-! ## Moves: presence from the landing and the undecided frames -/

/-- The row's own cell in an epoch: the plain unit `u`, field 0. -/
def rowCell (u e : Nat) : Cell := ⟨u, 0, e⟩

/-- An undecided arrival opening epoch `e` that no undecided departure of `e` left. -/
def standingArrival (s : Store) (u e : Nat) : Prop :=
  (∃ f w, placed answer s (rowCell u e) f w ∧ w.act = .arrive e) ∧
    ¬ ∃ f w, placed answer s (rowCell u e) f w ∧ w.act = .depart e

/-- **Presence.** The row is here in epoch `e`: the one standing undecided arrival, or, where none
stands, the epoch its latest landing states, unless an undecided departure of it stands. The
decided moves leave nothing but the landing: a frame the marks decided moved the row at the
deployment, whose answer states where it stands. -/
def here (s : Store) (u e : Nat) : Prop :=
  (standingArrival answer s u e ∧ ∀ e', standingArrival answer s u e' → e' = e) ∨
    ((∀ e', ¬ standingArrival answer s u e') ∧ (snap answer s (rowCell u e)).epoch = some e ∧
      ¬ ∃ f w, placed answer s (rowCell u e) f w ∧ w.act = .depart e)

theorem standingArrival_same {s t : Store} (h : Same s t) (u e : Nat) :
    standingArrival answer s u e ↔ standingArrival answer t u e := by
  simp only [standingArrival, placed_same answer h]

theorem presence_same {s t : Store} (h : Same s t) (u e : Nat) :
    here answer s u e ↔ here answer t u e := by
  have hl := h.2.2.2.2
  simp only [here, snap, rowCell, hl, standingArrival_same answer h, placed_same answer h]

theorem presence_order_free (s : Store) {l₁ l₂ : List Ev} (p : l₁.Perm l₂) (u e : Nat) :
    here answer (l₁.foldl apply s) u e ↔ here answer (l₂.foldl apply s) u e :=
  presence_same answer (fold_perm s p) u e

/-! ## A decided frame stays decided -/

/-- The deployment's marks only grow with its snapshots. -/
def Monotone : Prop := ∀ u t₁ t₂ a, t₁ ≤ t₂ → (answer u t₁).marks a ≤ (answer u t₂).marks a

/-- **Decided stays gone.** Whatever event comes next, a frame decided at a cell stays decided
there, so it never places again (peers.yaml Released, `decided_stays_gone`). -/
theorem decided_stays (hm : Monotone answer) (s : Store) (f : Frame) (c : Cell) (e : Ev)
    (h : decided answer s f c) : decided answer (apply s e) f c := by
  rcases h with h | h | h | ⟨t, ht, hle⟩
  · left
    cases e with
    | land u ts =>
      simp only [snap, apply] at h ⊢
      split
      · rename_i hu; subst hu
        exact Nat.lt_of_lt_of_le h (hm _ _ _ _ (Nat.le_max_left _ _))
      · exact h
    | _ => simpa [snap, apply] using h
  · right; left; cases e <;> simp [apply, h]
  · right; right; left; cases e <;> simp [apply, h]
  · right; right; right; refine ⟨t, ?_, hle⟩; cases e <;> simp [apply, ht]

end RoomStore
end Embedded
