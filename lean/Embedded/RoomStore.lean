import Embedded.RoomOrder

/-!
# A room's store: the room's view as one function of stored facts

The executable model of `docs/spec/sync/peers.yaml` Ranked, Released and Departed over the facts
an end stores. A room holds no resident decision state: every input is an event that adds a fact
to the store, and the render reads the store. Every frame and fact is its scope's
(`RoomOrder.Scope`), the account's own devices or an audience, and a room author is unique within
its scope alone, so every key below is `(scope, author)`. The facts are

* the frames the end holds (a set, keyed `(scope, author, turn)`; a frame states its writes),
* the signed facts: verdicts (an author's `rejected`, and a lost mover's withdrawal, both naming a
  frame), ordered `Remove`s (by scope and account), proofs (by scope and author, their least cut),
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

open RoomOrder (Scope)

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
  scope : Scope
  id : Nat
  author : Nat
  account : Nat
  turn : Nat
  writes : List W
deriving DecidableEq

/-- What the deployment answered of a unit at a snapshot: its marks (one past the greatest turn of
each `(scope, author)` the unit's render took in), each cell's source rank and content, and, for a
row's plain unit, the epoch the row stands in at the deployment. -/
structure Snap where
  marks : Scope × Nat → Nat
  floor : Cell → Option Nat
  content : Cell → Int
  epoch : Option Nat

/-- The store an end holds. `landed u` is the greatest snapshot it landed of unit `u` (0: none). -/
structure Store where
  frames : List Frame
  rejected : List Nat
  removed : List (Scope × Nat)
  cuts : List (Scope × Nat × Nat)
  landed : Nat → Nat

inductive Ev where
  | frame (f : Frame)
  | verdict (id : Nat)
  | remove (scope : Scope) (account : Nat)
  | proof (scope : Scope) (author cut : Nat)
  | land (unit ts : Nat)

def apply (s : Store) : Ev → Store
  | .frame f => { s with frames := f :: s.frames }
  | .verdict i => { s with rejected := i :: s.rejected }
  | .remove sc a => { s with removed := (sc, a) :: s.removed }
  | .proof sc a t => { s with cuts := (sc, a, t) :: s.cuts }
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

def cutAt (s : Store) (f : Frame) : Prop := ∃ t, (f.scope, f.author, t) ∈ s.cuts ∧ t ≤ f.turn

/-- **The decision rule.** A frame is decided at a cell by the marks of the snapshot that cell
landed with, by a verdict naming it, by its account's ordered `Remove`, or by a proof cutting its
author's chain at or below its turn. Nothing else: no end's history, no record of the order the
facts came in. -/
def decided (s : Store) (f : Frame) (c : Cell) : Prop :=
  f.turn < (snap answer s c).marks (f.scope, f.author) ∨ f.id ∈ s.rejected ∨
    (f.scope, f.account) ∈ s.removed ∨ cutAt s f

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

/-! ## Moves: presence from the landing and the end's own undecided frames -/

variable (me : Nat)

/-- The row's own cell in an epoch: the plain unit `u`, field 0. -/
def rowCell (u e : Nat) : Cell := ⟨u, 0, e⟩

/-- A write of this end's own author placed at a cell. Another author's move is its word alone,
which the deployment has not verified; only the landing that states it moves the row. -/
def ownPlaced (s : Store) (c : Cell) (f : Frame) (w : W) : Prop :=
  placed answer s c f w ∧ f.author = me

/-- An own undecided arrival opening epoch `e` that no own undecided departure of `e` left. -/
def standingArrival (s : Store) (u e : Nat) : Prop :=
  (∃ f w, ownPlaced answer me s (rowCell u e) f w ∧ w.act = .arrive e) ∧
    ¬ ∃ f w, ownPlaced answer me s (rowCell u e) f w ∧ w.act = .depart e

/-- **Presence.** The row is here in epoch `e`: this end's one standing own undecided arrival, or,
where none stands, the epoch its latest landing states, unless an own undecided departure of it
stands. A move is verified only by the landing: the deployment committed it, and its answer
states where the row stands. Another author's undecided move moves nothing here. -/
def here (s : Store) (u e : Nat) : Prop :=
  (standingArrival answer me s u e ∧ ∀ e', standingArrival answer me s u e' → e' = e) ∨
    ((∀ e', ¬ standingArrival answer me s u e') ∧ (snap answer s (rowCell u e)).epoch = some e ∧
      ¬ ∃ f w, ownPlaced answer me s (rowCell u e) f w ∧ w.act = .depart e)

theorem ownPlaced_same {s t : Store} (h : Same s t) (c : Cell) (f : Frame) (w : W) :
    ownPlaced answer me s c f w ↔ ownPlaced answer me t c f w := by
  simp only [ownPlaced, placed_same answer h]

theorem standingArrival_same {s t : Store} (h : Same s t) (u e : Nat) :
    standingArrival answer me s u e ↔ standingArrival answer me t u e := by
  simp only [standingArrival, ownPlaced_same answer me h]

theorem presence_same {s t : Store} (h : Same s t) (u e : Nat) :
    here answer me s u e ↔ here answer me t u e := by
  have hl := h.2.2.2.2
  simp only [here, snap, rowCell, hl, standingArrival_same answer me h, ownPlaced_same answer me h]

theorem presence_order_free (s : Store) {l₁ l₂ : List Ev} (p : l₁.Perm l₂) (u e : Nat) :
    here answer me (l₁.foldl apply s) u e ↔ here answer me (l₂.foldl apply s) u e :=
  presence_same answer me (fold_perm s p) u e

/-! ## A claimed move hides nothing until the deployment verifies it -/

theorem decided_frame (s : Store) (f g : Frame) (c : Cell) :
    decided answer (apply s (.frame f)) g c ↔ decided answer s g c := by
  simp only [decided, snap, apply, cutAt]

theorem placed_frame (s : Store) (f g : Frame) (c : Cell) (w : W) :
    placed answer (apply s (.frame f)) c g w ↔
      (g = f ∧ w ∈ f.writes ∧ w.cell = c ∧ ¬ decided answer s f c) ∨ placed answer s c g w := by
  simp only [placed, decided_frame]
  simp only [apply, List.mem_cons]
  constructor
  · rintro ⟨hg | hg, hw, hc, hd⟩
    · subst hg; exact .inl ⟨rfl, hw, hc, hd⟩
    · exact .inr ⟨hg, hw, hc, hd⟩
  · rintro (⟨rfl, hw, hc, hd⟩ | ⟨hg, hw, hc, hd⟩)
    · exact ⟨.inl rfl, hw, hc, hd⟩
    · exact ⟨.inr hg, hw, hc, hd⟩

theorem ownPlaced_frame (s : Store) {f : Frame} (hf : f.author ≠ me) (g : Frame) (c : Cell)
    (w : W) : ownPlaced answer me (apply s (.frame f)) c g w ↔ ownPlaced answer me s c g w := by
  simp only [ownPlaced, placed_frame]
  constructor
  · rintro ⟨⟨rfl, -⟩ | h, hm⟩
    · exact absurd hm hf
    · exact ⟨h, hm⟩
  · rintro ⟨h, hm⟩
    exact ⟨.inr h, hm⟩

/-- **A claim hides nothing.** A frame another author holds out as a move, arrival or departure,
whatever it names, leaves the row where this end's facts had it: only the landing that states the
move, or this end's own move, moves the row (peers.yaml Departed). -/
theorem claim_hides_nothing (s : Store) {f : Frame} (hf : f.author ≠ me) (u e : Nat) :
    here answer me (apply s (.frame f)) u e ↔ here answer me s u e := by
  have hs : ∀ e', standingArrival answer me (apply s (.frame f)) u e' ↔
      standingArrival answer me s u e' := fun e' => by
    simp only [standingArrival, ownPlaced_frame answer me s hf]
  have hn : snap answer (apply s (.frame f)) (rowCell u e) = snap answer s (rowCell u e) := by
    simp only [snap, apply]
  simp only [here, hs, hn, ownPlaced_frame answer me s hf]

/-- A write that moves a row writes no value. -/
def moves : Act → Bool
  | .arrive _ => true
  | .depart _ => true
  | _ => false

theorem moves_not_reset {a : Act} (h : moves a = true) : isReset a = false := by
  cases a <;> simp_all [moves, isReset]

theorem absorbed_frame (s : Store) (f g : Frame) :
    absorbed answer (apply s (.frame f)) g ↔ absorbed answer s g := by
  simp only [absorbed, decided_frame]
  simp only [snap, apply]

/-- **A claim covers no write.** A frame whose writes only move rows, whoever's, changes no cell's
standing write: a co-member's edit of the row stands as it stood. -/
theorem claim_covers_nothing (s : Store) {f : Frame} (hm : ∀ w ∈ f.writes, moves w.act = true)
    (c : Cell) (w : W) : stands answer (apply s (.frame f)) c w ↔ stands answer s c w := by
  have hr : ∀ g w', placed answer (apply s (.frame f)) c g w' → isReset w'.act = true →
      placed answer s c g w' := by
    intro g w' hp hr
    rcases (placed_frame answer s f g c w').1 hp with ⟨rfl, hw, -, -⟩ | hp
    · rw [moves_not_reset (hm w' hw)] at hr; exact absurd hr (by decide)
    · exact hp
  have hfl : (snap answer (apply s (.frame f)) c) = snap answer s c := by simp only [snap, apply]
  simp only [stands, hfl, absorbed_frame]
  constructor
  · rintro ⟨g, hp, hrs, hab, hfloor, hmax⟩
    exact ⟨g, hr g w hp hrs, hrs, hab, hfloor, fun g' w' hp' => hmax g' w'
      ((placed_frame answer s f g' c w').2 (.inr hp'))⟩
  · rintro ⟨g, hp, hrs, hab, hfloor, hmax⟩
    exact ⟨g, (placed_frame answer s f g c w).2 (.inr hp), hrs, hab, hfloor,
      fun g' w' hp' hrs' => hmax g' w' (hr g' w' hp' hrs') hrs'⟩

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

/-! ## Scopes: marks keyed `(scope, author)`, custody in the account scope alone

A row's write is its scope's: the room its audience field names, else its writer's account scope,
so a plain row two principals wrote is a unit of two account scopes, whose marks the deployment's
render keeps for each `(scope, author)` that wrote it (owner, 2026-12-10, Q4). -/

/-- **Marks scoped.** A frame's decision reads its own scope's marks alone: two answers that agree
on the marks of `(f.scope, f.author)` decide it alike, whatever marks another scope's authors hold
on the same unit, an author of the same place in another principal's account log among them. -/
theorem marks_scoped (other : Nat → Nat → Snap) (s : Store) (f : Frame) (c : Cell)
    (hm : ∀ u t, (other u t).marks (f.scope, f.author) = (answer u t).marks (f.scope, f.author)) :
    decided other s f c ↔ decided answer s f c := by
  simp only [decided, snap, hm]

/-- Two principals' frames on one plain row's unit, each its account log's device 1 at turn 0. -/
def onA : Frame := ⟨.account 3, 70, 1, 1, 0, [⟨⟨0, 0, 0⟩, .sum 1, 0⟩]⟩
def onB : Frame := ⟨.account 4, 71, 1, 1, 0, [⟨⟨0, 0, 0⟩, .sum 1, 1⟩]⟩

/-- The unit's render took in `onA` alone. -/
def twoMarks : Snap := ⟨fun a => if a = (.account 3, 1) then 1 else 0, fun _ => none, fun _ => 10,
  none⟩

/-- The same marks keyed by author alone. -/
def byAuthor : Snap := ⟨fun a => if a.2 = 1 then 1 else 0, fun _ => none, fun _ => 10, none⟩

/-- **Two scopes on one unit.** The landing decides `onA` and leaves `onB` placed, in this arrival
order and so in every one (`fold_perm`, `decided_same`); keyed by author alone, the mark `onA`'s
render left would decide `onB` too, which the render never took in, and hide its write. -/
theorem two_scopes_one_unit :
    let s := (([.frame onB, .frame onA, .land 0 1] : List Ev).foldl apply ⟨[], [], [], [], fun _ => 0⟩)
    decided (fun _ _ => twoMarks) s onA ⟨0, 0, 0⟩ ∧ ¬ decided (fun _ _ => twoMarks) s onB ⟨0, 0, 0⟩ ∧
      decided (fun _ _ => byAuthor) s onB ⟨0, 0, 0⟩ := by
  refine ⟨Or.inl (by decide), ?_, Or.inl (by decide)⟩
  simp [decided, snap, cutAt, twoMarks, List.foldl, apply, onB]

/-- A device as a scope seats it: its principal (account) and its place in that account's log. -/
structure Member where
  principal : Nat
  device : Nat
deriving DecidableEq

/-- A scope as an end seats it, with the members its verified logs name. -/
structure Seated where
  scope : Scope
  members : List Member

/-- The account scope of the account rooted at `root`, seated from its account log: the devices
the log names, and no other (owner, 2026-12-10, Q2: a device is seated only once its account log
names it; never from the deployment's directory). -/
def Seated.account (root : Nat) (log : List Nat) : Seated :=
  ⟨.account root, log.map fun d => ⟨root, d⟩⟩

theorem account_seats_named (root : Nat) (log : List Nat) (m : Member) :
    m ∈ (Seated.account root log).members ↔ m.principal = root ∧ m.device ∈ log := by
  obtain ⟨p, d⟩ := m
  simp only [Seated.account, List.mem_map, Member.mk.injEq]
  constructor
  · rintro ⟨d', hd, rfl, rfl⟩; exact ⟨rfl, hd⟩
  · rintro ⟨rfl, hd⟩; exact ⟨d, hd, rfl, rfl⟩

/-- **The scope rule** (peers.yaml, Carried): a stream carries records by custody or by need in
the account scope alone, whose members are one principal. -/
def Seated.carries (s : Seated) : Bool :=
  match s.scope with
  | .account _ => true
  | .audience _ => false

/-- A record handed over a scope's stream: from one member to another, its author a member. -/
structure Carry where
  sender : Member
  taker : Member
  author : Member

def Seated.admits (s : Seated) (c : Carry) : Prop :=
  s.carries = true ∧ c.sender ∈ s.members ∧ c.taker ∈ s.members ∧ c.author ∈ s.members

/-- **Carry stays within a principal.** A carried record's sender, taker and author are of one
principal, every member of the scope that carries it the same principal: an account scope seated
from its log seats no other, and an audience scope, whose members may be of any principal, carries
nothing. -/
theorem carry_principal (root : Nat) (log : List Nat) (sc : Seated) (c : Carry)
    (hs : sc = Seated.account root log ∨ sc.carries = false) (h : sc.admits c) :
    c.sender.principal = c.author.principal ∧ c.taker.principal = c.author.principal ∧
      ∀ m ∈ sc.members, m.principal = c.author.principal := by
  obtain ⟨hc, hf, ht, ha⟩ := h
  rcases hs with rfl | hs
  · have one : ∀ m ∈ (Seated.account root log).members, m.principal = root :=
      fun m hm => ((account_seats_named root log m).1 hm).1
    rw [one _ hf, one _ ht, one _ ha]
    exact ⟨rfl, rfl, one⟩
  · rw [hs] at hc; cases hc

theorem audience_carries_none (a : Nat) (ms : List Member) (c : Carry) :
    ¬ (Seated.mk (.audience a) ms).admits c := fun ⟨h, _⟩ => by cases h

end RoomStore
end Embedded
