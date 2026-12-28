/-!
# Removal: withholding, ordering, the re-key, the keyless cleanup and the relay

The executable model of `docs/spec/sync/keys.yaml` (Added, Generation, Anchored, Appended) and
`docs/spec/sync/peers.yaml` (Room, Admitted) as revision 7 states removal: L08 as the owner's
ruling of 2026-12-06 simplified it (a held delete withholds at once; the re-key waits for the
deployment's order; no provisional generation), R8 and L12.

* **Withheld, unordered** (`removal_withheld`, `writer_carries`): a frame names at most two frames
  and nothing waits on them; it carries every membership delete its author holds that its anchor's
  log does not order, the remover's whole and every later carrier's as its digest alone; a relayer
  streams a delete before the first frame carrying it to an end (named before namer), and crosses
  no frame to an account a delete it holds removed.
* **Withheld, ordered** (`ordered_withheld`, `writes_withheld`; review 5, N7): once the log an
  author holds orders a `Remove`, its frames stop carrying the delete and their anchor does: a
  relayer streams the log to a frame's anchor before the frame, and crosses no frame to an account
  the log it holds removed. So in every reachable network, over any relay path and in any order, a
  removed account receives no frame written after its removal reached the frame's author, by a
  delete or by the log, save its own.
* **The re-key** (`removed_excluded`, `newest_opens`): the deployment orders a `Remove` and its
  `Key`, wrapped to the remaining members and naming the generation it replaces as its one `prev`;
  no coalition of removed accounts derives a generation keyed past its removal, whatever earlier
  generations each holds, and a member the newest `Key` wraps opens every earlier one.
* **Keyless cleanup** (`backdated_refused`, `invited_refused`, `r3_keyless_stands`).
* **The owed `Anchor{}`** (`anchor_owed`, `early_anchor_lost`, `busy_anchor_lost`): the remover owes
  its removal an anchor until the room's log holds one past it.
* **The owed `Remove`** (`owed_survives`; review 6, F6): every holder owes it, so no remover's
  conviction strands a held delete.
* **Scope** (review 6, N3): one log, never split, never re-adding an account, with every frame held
  at or below its holder's log (`Inv.anchor_le`), which Room's rule that an end relays no frame
  anchored past the log it holds keeps. A split is raised, never a proof
  (`RoomOrder.honest_count_unrefuted`); a re-added account is a new room author.
* **Unlisted** (`unlisted_while_removed`, `relisted`, `refused_once`).
-/

namespace Embedded
namespace RoomRemove

/-! ## Withholding -/

/-- A room frame: its author's account, the frames it names (at most two, never waited on), the
membership deletes it carries, the account a membership delete in it removes, if any, and its
anchor, the length of the log of ordered removals its author held. -/
structure Frame where
  author : Nat
  refs : List Nat
  dels : List Nat
  del : Option Nat
  anchor : Nat

structure Net where
  /-- Every frame written, by id. -/
  frame : Nat → Frame
  written : List Nat
  /-- The frames each account's end holds. -/
  held : Nat → List Nat
  /-- The deployment's ordered `Remove`s: the account each removed, in order. -/
  log : List Nat
  /-- How far each account's end holds that log. -/
  len : Nat → Nat

def upd {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α := fun k' => if k' = k then v else f k'

/-- The accounts an end leaves out of its rendered membership: those a delete it holds removed, and
those the log it holds removed. -/
def removed (n : Net) (k : Nat) : Nat → Prop :=
  fun a => (∃ f ∈ n.held k, (n.frame f).del = some a) ∨ a ∈ n.log.take (n.len k)

/-- The membership deletes an end carries: those it holds ("took" is "received", review 4, N3)
whose removal the log it holds does not order. -/
def deletesOf (n : Net) (k : Nat) : List Nat :=
  (n.held k).filter fun g => match (n.frame g).del with
    | some a => !(n.log.take (n.len k)).contains a
    | none => false

inductive Step : Net → Net → Prop where
  /-- An end writes a frame naming any frames, waiting on none, carrying every unordered delete it
  holds, anchored at the log it holds. -/
  | write (n : Net) (k f : Nat) (refs : List Nat) (d : Option Nat) (hf : f ∉ n.written) :
      Step n { n with frame := upd n.frame f ⟨k, refs, deletesOf n k, d, n.len k⟩,
                      written := f :: n.written, held := upd n.held k (f :: n.held k) }
  /-- An honest end relays a frame it holds to an account its rendered membership holds, having
  streamed it each delete the frame carries and the log to the frame's anchor first (named before
  namer); what the frame names is never waited on. -/
  | send (n : Net) (j k f : Nat) (hj : f ∈ n.held j) (hk : ¬ removed n j k)
      (hd : ∀ d ∈ (n.frame f).dels, d ∈ n.held k) (ha : (n.frame f).anchor ≤ n.len k) :
      Step n { n with held := upd n.held k (f :: n.held k) }
  /-- The deployment orders a `Remove`. -/
  | order (n : Net) (a : Nat) : Step n { n with log := n.log ++ [a] }
  /-- An end takes the log's next entry, from the deployment or a link. -/
  | learn (n : Net) (k : Nat) (h : n.len k < n.log.length) :
      Step n { n with len := upd n.len k (n.len k + 1) }

inductive Reach : Net → Prop where
  | init : Reach ⟨fun _ => ⟨0, [], [], none, 0⟩, [], fun _ => [], [], fun _ => 0⟩
  | step {n m : Net} : Reach n → Step n m → Reach m

structure Inv (n : Net) : Prop where
  held_written : ∀ k f, f ∈ n.held k → f ∈ n.written
  closed : ∀ k f, f ∈ n.held k → ∀ d ∈ (n.frame f).dels, d ∈ n.held k
  deletes : ∀ k f, f ∈ n.held k → ∀ d ∈ (n.frame f).dels, (n.frame d).del.isSome
  self : ∀ k f, f ∈ n.held k → (n.frame f).del = some k → (n.frame f).author = k
  anchor_le : ∀ k f, f ∈ n.held k → (n.frame f).anchor ≤ n.len k
  len_le : ∀ k, n.len k ≤ n.log.length
  ordered : ∀ k f, f ∈ n.held k → k ∈ n.log.take (n.frame f).anchor → (n.frame f).author = k

theorem mem_held_upd {h : Nat → List Nat} {k k' f x : Nat} :
    x ∈ upd h k (f :: h k) k' ↔ (k' = k ∧ x = f) ∨ x ∈ h k' := by
  simp only [upd]
  by_cases hk : k' = k
  · subst hk; simp
  · simp [hk]

theorem frame_upd {fr : Nat → Frame} {f g : Nat} {v : Frame} :
    upd fr f v g = if g = f then v else fr g := rfl

theorem take_mono {l : List Nat} {m n a : Nat} (h : m ≤ n) (ha : a ∈ l.take m) : a ∈ l.take n := by
  have : l.take m = (l.take n).take m := by rw [List.take_take, Nat.min_eq_left h]
  rw [this] at ha
  exact List.mem_of_mem_take ha

theorem take_append_le {l : List Nat} {m a : Nat} (h : m ≤ l.length) :
    (l ++ [a]).take m = l.take m := List.take_append_of_le_length h

theorem dels_some {n : Net} {k d : Nat} (h : d ∈ deletesOf n k) : (n.frame d).del.isSome := by
  have := (List.mem_filter.1 h).2
  revert this
  cases (n.frame d).del <;> simp

theorem reach_inv {n : Net} (h : Reach n) : Inv n := by
  induction h with
  | init => exact ⟨fun _ _ h => by simp at h, fun _ _ h => by simp at h, fun _ _ h => by simp at h,
      fun _ _ h => by simp at h, fun _ _ h => by simp at h, fun _ => Nat.le_refl _,
      fun _ _ h => by simp at h⟩
  | @step n m _ hs ih =>
    cases hs with
    | write k f refs d hf =>
      have hold : ∀ k' g, g ∈ n.held k' → g ≠ f := fun k' g hg he =>
        hf (he ▸ ih.held_written _ _ hg)
      refine ⟨fun k' g hg => ?_, fun k' g hg d' hd' => ?_, fun k' g hg d' hd' => ?_,
        fun k' g hg hdel => ?_, fun k' g hg => ?_, ih.len_le, fun k' g hg hk => ?_⟩
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨_, rfl⟩ | hg
        · exact List.mem_cons_self
        · exact List.mem_cons_of_mem _ (ih.held_written _ _ hg)
      · dsimp only at hg hd' ⊢
        rw [frame_upd] at hd'
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp only [↓reduceIte, deletesOf] at hd'
          exact mem_held_upd.mpr (Or.inr (List.mem_filter.1 hd').1)
        · simp only [hold _ _ hg, ↓reduceIte] at hd'
          exact mem_held_upd.mpr (Or.inr (ih.closed _ _ hg d' hd'))
      · dsimp only at hg hd' ⊢
        rw [frame_upd] at hd' ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp only [↓reduceIte] at hd'
          simp only [hold _ _ (List.mem_filter.1 hd').1, ↓reduceIte]
          exact dels_some hd'
        · simp only [hold _ _ hg, ↓reduceIte] at hd'
          simp only [hold _ _ (ih.closed _ _ hg d' hd'), ↓reduceIte]
          exact ih.deletes _ _ hg d' hd'
      · dsimp only at hg hdel ⊢
        rw [frame_upd] at hdel ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp only [↓reduceIte]
        · simp only [hold _ _ hg, ↓reduceIte] at hdel ⊢
          exact ih.self _ _ hg hdel
      · dsimp only at hg ⊢
        rw [frame_upd]
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp
        · simp only [hold _ _ hg, ↓reduceIte]; exact ih.anchor_le _ _ hg
      · dsimp only at hg hk ⊢
        rw [frame_upd] at hk ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp
        · simp only [hold _ _ hg, ↓reduceIte] at hk ⊢; exact ih.ordered _ _ hg hk
    | send j k f hj hk hd ha =>
      refine ⟨fun k' g hg => ?_, fun k' g hg d' hd' => ?_, fun k' g hg d' hd' => ?_,
        fun k' g hg hdel => ?_, fun k' g hg => ?_, ih.len_le, fun k' g hg hk' => ?_⟩
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨_, rfl⟩ | hg
        · exact ih.held_written _ _ hj
        · exact ih.held_written _ _ hg
      · dsimp only at hg hd' ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact mem_held_upd.mpr (Or.inr (hd d' hd'))
        · exact mem_held_upd.mpr (Or.inr (ih.closed _ _ hg d' hd'))
      · dsimp only at hg hd' ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact ih.deletes _ _ hj d' hd'
        · exact ih.deletes _ _ hg d' hd'
      · dsimp only at hg hdel ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact absurd (Or.inl ⟨g, hj, hdel⟩) hk
        · exact ih.self _ _ hg hdel
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact ha
        · exact ih.anchor_le _ _ hg
      · dsimp only at hg hk' ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact absurd (Or.inr (take_mono (ih.anchor_le _ _ hj) hk')) hk
        · exact ih.ordered _ _ hg hk'
    | order a =>
      refine ⟨ih.held_written, ih.closed, ih.deletes, ih.self, ih.anchor_le,
        fun k => Nat.le_trans (ih.len_le k) (by simp), fun k g hg hk => ?_⟩
      dsimp only at hg hk ⊢
      rw [take_append_le (Nat.le_trans (ih.anchor_le _ _ hg) (ih.len_le k))] at hk
      exact ih.ordered _ _ hg hk
    | learn k hl =>
      refine ⟨ih.held_written, ih.closed, ih.deletes, ih.self, fun k' g hg => ?_, fun k' => ?_,
        ih.ordered⟩
      · dsimp only [upd]
        split
        · subst_vars; exact Nat.le_succ_of_le (ih.anchor_le _ _ hg)
        · exact ih.anchor_le _ _ hg
      · dsimp only [upd]
        split
        · subst_vars; exact hl
        · exact ih.len_le k'

/-- **Removal withheld** (L08). In every reachable network, an account's end holds no frame
carrying a delete of that account, unless it wrote that delete itself: no honest end, over any
path of relays and in any order, delivers to a removed member a frame written after the delete
reached its author, and nothing waits on what a frame names. -/
theorem removal_withheld {n : Net} (h : Reach n) {r f d : Nat} (hf : f ∈ n.held r)
    (hd : d ∈ (n.frame f).dels) (hdel : (n.frame d).del = some r) : (n.frame d).author = r :=
  (reach_inv h).self r d ((reach_inv h).closed r f hf d hd) hdel

/-- **Ordered withheld** (review 5, N7). In every reachable network, an account's end holds no
frame anchored past the log entry that removed it, save its own: once the deployment orders a
`Remove`, the anchor carries what the delete carried, for a relayer streams the log to a frame's
anchor first and crosses nothing to an account its log removed. -/
theorem ordered_withheld {n : Net} (h : Reach n) {r f : Nat} (hf : f ∈ n.held r)
    (ho : r ∈ n.log.take (n.frame f).anchor) : (n.frame f).author = r :=
  (reach_inv h).ordered r f hf ho

/-- **Writes withheld.** A delete an end holds rides its next frame or is ordered in the log the
frame is anchored at: either way `removal_withheld` or `ordered_withheld` keeps that frame from the
removed account. -/
theorem writes_withheld (n : Net) {k d r : Nat} (hd : d ∈ n.held k) (hdel : (n.frame d).del = some r) :
    d ∈ deletesOf n k ∨ r ∈ n.log.take (n.len k) := by
  by_cases ho : r ∈ n.log.take (n.len k)
  · exact Or.inr ho
  · left
    refine List.mem_filter.2 ⟨hd, ?_⟩
    rw [hdel]
    simpa using ho

/-- **Writer carries** (review 4, N3). An end that holds any frame carrying a delete holds the
delete, so every frame it writes after carries it until the log it holds orders it: a write derived
from a frame written after a removal is withheld from the removed member as that frame is. -/
theorem writer_carries {n : Net} (h : Reach n) {k f d : Nat} (hf : f ∈ n.held k)
    (hd : d ∈ (n.frame f).dels) :
    d ∈ deletesOf n k ∨ ∃ r, (n.frame d).del = some r ∧ r ∈ n.log.take (n.len k) := by
  have hk := (reach_inv h).closed k f hf d hd
  obtain ⟨r, hr⟩ := Option.isSome_iff_exists.1 ((reach_inv h).deletes k f hf d hd)
  rcases writes_withheld n hk hr with h1 | h1
  · exact Or.inl h1
  · exact Or.inr ⟨r, hr, h1⟩

/-! ## The re-key at the deployment's order -/

/-- The terms of a removal's keys: an account's own secret, an ordered `Key`'s generation, its wrap
to an account, and its one `prev`, the generation it replaces sealed under it. -/
inductive K where
  | acct (a : Nat)
  | key (g : Nat)
  | wrapK (a g : Nat)
  | prevK (g g' : Nat)
deriving DecidableEq

inductive Derives (C : List K) : K → Prop where
  | known {t : K} : t ∈ C → Derives C t
  | openK {a g : Nat} : Derives C (.wrapK a g) → Derives C (.acct a) → Derives C (.key g)
  | chain {g g' : Nat} : Derives C (.prevK g g') → Derives C (.key g) → Derives C (.key g')

/-- **Removed excluded.** Any set `R` of accounts, holding every wrap and `prev` anyone was sent,
derives only generations in `G`: those wrapped to one of them and every one those link back to. So
a generation the deployment keyed past their removal, wrapped to the remaining members alone and
linking back only to earlier ones, is out of their reach, however many of them pool what they hold
(review 4, B5; review 5, N9: the ordered `Key`s and their `prev` in the context). -/
theorem removed_excluded {C : List K} {R : Nat → Prop} (G : Nat → Prop) {q : Nat}
    (hacct : ∀ a, K.acct a ∈ C → R a) (hG0 : ∀ a g, R a → K.wrapK a g ∈ C → G g)
    (hGc : ∀ g g', G g → K.prevK g g' ∈ C → G g') (hq : ¬ G q)
    (hsec : ∀ g, K.key g ∉ C) : ¬ Derives C (.key q) := by
  have key : ∀ t, Derives C t → (∀ g, t = .key g → G g) ∧ (∀ a, t = .acct a → R a) := by
    intro t h
    induction h with
    | known h => exact ⟨fun g he => absurd (he ▸ h) (hsec g), fun a he => hacct a (he ▸ h)⟩
    | @openK a g hwk _ _ ih2 =>
      refine ⟨fun g' he => ?_, by simp⟩
      cases he
      cases hwk with
      | known h => exact hG0 a g (ih2.2 a rfl) h
    | @chain g g' hp _ _ ih2 =>
      refine ⟨fun g'' he => ?_, by simp⟩
      cases he
      cases hp with
      | known h => exact hGc g _ (ih2.1 g rfl) h
  intro h
  exact hq ((key _ h).1 q rfl)

/-- Generations reachable from `g` through the `prev` links the ordered `Key`s carry. -/
inductive Chain (C : List K) : Nat → Nat → Prop where
  | refl (g : Nat) : Chain C g g
  | step {g g' g'' : Nat} : K.prevK g g' ∈ C → Chain C g' g'' → Chain C g g''

theorem chain_trans {C : List K} {a b c : Nat} (h1 : Chain C a b) (h2 : Chain C b c) :
    Chain C a c := by
  induction h1 with
  | refl => exact h2
  | step hp _ ih => exact .step hp (ih h2)

/-- **Newest opens.** A member the newest ordered `Key` wraps opens every generation it links back
to: one wrap of the newest opens the whole history, as before L08. -/
theorem newest_opens {C : List K} {a g g' : Nat} (hw : K.wrapK a g ∈ C) (ha : K.acct a ∈ C)
    (hc : Chain C g g') : Derives C (.key g') := by
  have hk : Derives C (.key g) := .openK (.known hw) (.known ha)
  clear hw ha
  induction hc with
  | refl => exact hk
  | step hp _ ih => exact ih (.chain (.known hp) hk)

/-! ## The keyless cleanup (R8) -/

/-- An entry of a keyless audience's log: its author device and what it does. -/
inductive E where
  | root (d : Nat)
  | add (d x : Nat)
  /-- Account `x`'s `Invited`, signed by its device `d` under an `Invite` device `i` signed. -/
  | invited (d i x : Nat)
  /-- The remover's anchor of removed device `r`, appended in the act that removes it. -/
  | anchor (d r : Nat)
  | key (d : Nat)
deriving DecidableEq, Repr

def E.author : E → Nat
  | .root d | .add d _ | .invited d _ _ | .anchor d _ | .key d => d

/-- The devices an entry stands on: its author, and for an `Invited` its `Invite`'s signer. -/
def E.rests : E → List Nat
  | .invited d i _ => [d, i]
  | e => [e.author]

/-- Revision 4: an entry stands unless an anchor in the log names a device it stands on; the cleanup
covers every entry past the root, wherever the deployment ordered it. -/
def stands (L : List E) (e : E) : Bool :=
  (match e with | .root _ => true | _ => false) || !L.any (fun f => match f with
    | .anchor _ r => e.rests.contains r | _ => false)

/-- Revision 3: a removed device's entries are voided past the first `Key` after its removal. -/
def stands3 (L : List E) (r : Nat) (i : Nat) : Bool :=
  match L[i]? with
  | none => false
  | some e => e.author != r || !((L.take i).any fun f => match f with | .key _ => true | _ => false)

/-- **Backdated refused** (R8). Once the remover's anchor is in a keyless audience, no entry of
the removed device past the root stands, in any position the deployment places it: a backdated
`Add` included. -/
theorem backdated_refused (L : List E) (d r x : Nat) (h : E.anchor d r ∈ L) :
    stands L (.add r x) = false := by
  simp only [stands, E.rests, E.author, Bool.false_or, Bool.not_eq_false', List.any_eq_true]
  exact ⟨_, h, by simp⟩

/-- **No invite outlives its signer** (R8). The same anchor voids an `Invited` under an `Invite`
the removed device signed, whoever joined, and an `Invited` the removed device itself signed. -/
theorem invited_refused (L : List E) (d r x other : Nat) (h : E.anchor d r ∈ L) :
    stands L (.invited other r x) = false ∧ stands L (.invited r other x) = false := by
  constructor <;>
  · simp only [stands, E.rests, Bool.false_or, Bool.not_eq_false', List.any_eq_true]
    exact ⟨_, h, by simp⟩

/-- **Order-free** (R8). Whether an entry stands depends on which entries the log holds, not on
their order: a deployment that reorders or rolls back a keyless log changes no verdict on a
prefix it serves whole. -/
theorem stands_perm {L L' : List E} (hp : List.Perm L L') (e : E) : stands L e = stands L' e := by
  simp only [stands, hp.any_eq]

/-- **Revision 3 left it standing.** Under revision 3's rule a keyless audience holds no `Key`,
so a thief's `Add` the deployment places after the removal stands; revision 4 refuses it. -/
theorem r3_keyless_stands :
    stands3 [.root 1, .anchor 1 2, .add 2 9] 2 2 = true ∧
    stands [.root 1, .anchor 1 2, .add 2 9] (.add 2 9) = false := by
  decide

/-! ## The owed `Anchor{}` -/

/-- One remover and one keyless room: the account log's length, the places of the removals ordered in
it, the length a removal was last signed at, the debt's `past`, the anchor in flight, and the longest
anchor the room's log holds, which covers every removal placed before it. -/
structure Debt where
  len : Nat
  removed : List Nat
  revoke : Option Nat
  past : Option Nat
  flight : Option Nat
  covered : Nat

inductive Ev where
  /-- A removal signed on the account log's tip, and the debt taken with it. -/
  | remove
  /-- The deployment orders it, on the tip it was signed on or never. -/
  | ordered
  /-- Another entry takes the account log's tip. -/
  | other
  /-- A turn of the device: an anchor is signed only where it is owed, none is in flight and the
  account log holds the removal. -/
  | sign
  /-- The room's log orders the anchor in flight. -/
  | landed
  /-- The anchor in flight is refused or forgotten. -/
  | lost
  /-- The device finds the room's log covering the removal. -/
  | pay

def debt (s : Debt) : Ev → Debt
  | .remove => { s with revoke := some s.len, past := some s.len }
  | .ordered =>
      if s.revoke = some s.len then
        { s with len := s.len + 1, removed := s.len :: s.removed, revoke := none }
      else s
  | .other => { s with len := s.len + 1 }
  | .sign =>
      match s.past, s.flight with
      | some p, none => if p < s.len then { s with flight := some s.len } else s
      | _, _ => s
  | .landed =>
      match s.flight with
      | some a => { s with flight := none, covered := max s.covered a }
      | none => s
  | .lost => { s with flight := none }
  | .pay =>
      match s.past with
      | some p => if p < s.covered then { s with past := none } else s
      | none => s

def Debt.init : Debt := ⟨0, [], none, none, none, 0⟩

structure Sound (s : Debt) : Prop where
  covered_le : s.covered ≤ s.len
  flight_le : ∀ a, s.flight = some a → a ≤ s.len
  revoke_le : ∀ q, s.revoke = some q → q ≤ s.len
  past_le : ∀ p, s.past = some p → p ≤ s.len
  tip : s.revoke = some s.len → s.past = some s.len
  held : ∀ r ∈ s.removed, r < s.covered ∨ ∃ p, s.past = some p ∧ r ≤ p

theorem debt_sound {s : Debt} (h : Sound s) (e : Ev) : Sound (debt s e) := by
  obtain ⟨hc, hf, hr, hp, ht, hh⟩ := h
  cases e with
  | remove =>
    refine ⟨hc, hf, fun q hq => ?_, fun p hq => ?_, fun _ => rfl, fun r hm => ?_⟩
    · simp [debt] at hq ⊢; omega
    · simp [debt] at hq ⊢; omega
    · rcases hh r hm with h | ⟨p, hq, hle⟩
      · exact .inl h
      · exact .inr ⟨s.len, rfl, Nat.le_trans hle (hp p hq)⟩
  | ordered =>
    simp only [debt]
    split
    · rename_i hq
      refine ⟨Nat.le_succ_of_le hc, fun a ha => Nat.le_succ_of_le (hf a ha), by simp,
        fun p hq' => Nat.le_succ_of_le (hp p hq'), by simp, fun r hm => ?_⟩
      rcases List.mem_cons.mp hm with rfl | hm
      · exact .inr ⟨s.len, ht hq, Nat.le_refl _⟩
      · exact hh r hm
    · exact ⟨hc, hf, hr, hp, ht, hh⟩
  | other =>
    refine ⟨Nat.le_succ_of_le hc, fun a ha => Nat.le_succ_of_le (hf a ha),
      fun q hq => Nat.le_succ_of_le (hr q hq), fun p hq => Nat.le_succ_of_le (hp p hq),
      fun hq => ?_, hh⟩
    have := hr _ hq
    simp [debt] at this
    omega
  | sign =>
    simp only [debt]
    split
    · split
      · exact ⟨hc, fun a ha => by simp at ha; simp; omega, hr, hp, ht, hh⟩
      · exact ⟨hc, hf, hr, hp, ht, hh⟩
    · exact ⟨hc, hf, hr, hp, ht, hh⟩
  | landed =>
    simp only [debt]
    split
    · rename_i a ha
      refine ⟨Nat.max_le.mpr ⟨hc, hf a ha⟩, by simp, hr, hp, ht, fun r hm => ?_⟩
      rcases hh r hm with h | h
      · exact .inl (Nat.lt_of_lt_of_le h (Nat.le_max_left _ _))
      · exact .inr h
    · exact ⟨hc, hf, hr, hp, ht, hh⟩
  | lost => exact ⟨hc, by simp [debt], hr, hp, ht, hh⟩
  | pay =>
    simp only [debt]
    split
    · rename_i p hq
      split
      · rename_i hlt
        refine ⟨hc, hf, hr, by simp, fun hv => ?_, fun r hm => .inl ?_⟩
        · have := ht hv
          rw [hq] at this
          simp at this
          omega
        · rcases hh r hm with h | ⟨p', hq', hle⟩
          · exact h
          · rw [hq] at hq'
            simp at hq'
            show r < s.covered
            omega
      · exact ⟨hc, hf, hr, hp, ht, hh⟩
    · exact ⟨hc, hf, hr, hp, ht, hh⟩

/-- **No removal is forgotten.** Over any events, a removal ordered is covered by the room's log or
still owed, so a device that owes nothing has every removal covered. -/
theorem anchor_owed (es : List Ev) : Sound (es.foldl debt Debt.init) := by
  suffices ∀ s, Sound s → Sound (es.foldl debt s) from
    this _ ⟨Nat.le_refl _, by simp [Debt.init], by simp [Debt.init], by simp [Debt.init],
      by simp [Debt.init], by simp [Debt.init]⟩
  induction es with
  | nil => exact fun _ h => h
  | cons e es ih => exact fun _ h => ih _ (debt_sound h e)

/-- The rule this replaces: signed on any tip, the debt dropped by the turn that signs, or that finds
an append in flight. -/
def dropped (s : Debt) : Ev → Debt
  | .sign =>
      match s.past with
      | some _ => { s with flight := some (s.flight.getD s.len), past := none }
      | none => s
  | e => debt s e

/-- Signed before its removal was ordered, the anchor covers nothing and nothing is owed. -/
theorem early_anchor_lost :
    let s := [Ev.remove, .sign, .ordered, .landed].foldl dropped Debt.init
    s.removed = [0] ∧ s.covered = 0 ∧ s.past = none := by
  decide

/-- A second removal while the first anchor flies is never covered. -/
theorem busy_anchor_lost :
    let s := [Ev.remove, .ordered, .sign, .remove, .ordered, .sign, .landed].foldl dropped Debt.init
    s.removed = [1, 0] ∧ s.covered = 1 ∧ s.past = none := by
  decide

/-! ## The relay's directory (L12, R1) -/

/-- The component's seats and directory rows, and the relay's live connections. -/
structure Dir where
  /-- `some joined` for a seated key. -/
  seat : Nat → Option Bool
  rows : List Nat
  conns : List Nat

inductive DStep : Dir → Dir → Prop where
  /-- An `Add` seats a key and lists nothing: the device writes its own row. -/
  | add (s : Dir) (k : Nat) : DStep s ⟨upd s.seat k (some true), s.rows, s.conns⟩
  /-- A `Remove` keeps the seat as `joined: false` and deletes the row in the same transaction;
  the relay's subscription to `listed(k)` fires and disconnects it. -/
  | remove (s : Dir) (k : Nat) :
      DStep s ⟨upd s.seat k (some false), s.rows.filter (· != k), s.conns.filter (· != k)⟩
  /-- A device's directory write, refused `EMBEDDED_PEER_REFUSED` for an unseated key. -/
  | write (s : Dir) (k : Nat) (h : s.seat k = some true) : DStep s ⟨s.seat, k :: s.rows, s.conns⟩
  /-- The relay's `on_connect` admits a key `listed(k)` answers true for. -/
  | connect (s : Dir) (k : Nat) (h : k ∈ s.rows) : DStep s ⟨s.seat, s.rows, k :: s.conns⟩

inductive DReach : Dir → Prop where
  | init : DReach ⟨fun _ => none, [], []⟩
  | step {s t : Dir} : DReach s → DStep s t → DReach t

/-- **Listed only while seated, connected only while listed** (L12). In every reachable state
under any serial order of the component's transactions, a listed key holds a joined seat and a
relay connection belongs to a listed key: a `Remove` cuts the device off the relay in the event
that commits it. -/
theorem listed_seated {s : Dir} (h : DReach s) :
    (∀ k ∈ s.rows, s.seat k = some true) ∧ ∀ k ∈ s.conns, k ∈ s.rows := by
  induction h with
  | init => simp
  | @step s t _ hs ih =>
    obtain ⟨h1, h2⟩ := ih
    cases hs with
    | add k =>
      refine ⟨fun k' hk => ?_, h2⟩
      simp only [upd]
      split
      · rfl
      · exact h1 k' hk
    | remove k =>
      refine ⟨fun k' hk => ?_, fun k' hk => ?_⟩
      · simp only [List.mem_filter, bne_iff_ne, ne_eq] at hk
        simp only [upd, hk.2, ↓reduceIte]; exact h1 k' hk.1
      · simp only [List.mem_filter, bne_iff_ne, ne_eq] at hk ⊢
        exact ⟨h2 k' hk.1, hk.2⟩
    | write k hk =>
      refine ⟨fun k' hk' => ?_, fun k' hc => List.mem_cons_of_mem _ (h2 k' hc)⟩
      rcases List.mem_cons.mp hk' with rfl | hk'
      · exact hk
      · exact h1 k' hk'
    | connect k hk =>
      refine ⟨h1, fun k' hc => ?_⟩
      rcases List.mem_cons.mp hc with rfl | hc
      · exact hk
      · exact h2 k' hc

/-- **Unlisted while removed** (R1). After a key's `Remove`, no step but an `Add` of that key
seats it, and none lists or connects it before. -/
theorem unlisted_while_removed {s t : Dir} (hs : DStep s t) {k : Nat}
    (hseat : s.seat k ≠ some true) (hrow : k ∉ s.rows) (hc : k ∉ s.conns)
    (hn : ∀ k', t ≠ ⟨upd s.seat k' (some true), s.rows, s.conns⟩ ∨ k' ≠ k) :
    t.seat k ≠ some true ∧ k ∉ t.rows ∧ k ∉ t.conns := by
  cases hs with
  | add k' =>
    rcases hn k' with h | h
    · exact absurd rfl h
    · refine ⟨?_, hrow, hc⟩
      simp only [upd, Ne.symm h, ↓reduceIte]; exact hseat
  | remove k' =>
    refine ⟨?_, ?_, ?_⟩
    · simp only [upd]; split <;> simp_all
    · simp only [List.mem_filter, not_and]; exact fun h => absurd h hrow
    · simp only [List.mem_filter, not_and]; exact fun h => absurd h hc
  | write k' h =>
    refine ⟨hseat, ?_, hc⟩
    simp only [List.mem_cons, not_or]
    exact ⟨fun he => hseat (he ▸ h), hrow⟩
  | connect k' h =>
    refine ⟨hseat, hrow, ?_⟩
    simp only [List.mem_cons, not_or]
    exact ⟨fun he => hrow (he ▸ h), hc⟩

/-- Whether a device whose log last added it at `added` writes the row the directory lacks:
`refused` is the `Add` its last refused write was made under, none while no refusal stands. -/
def relists (refused : Option Nat) (added : Nat) : Bool := refused != some added

/-- **Relisted** (L12). From any state, whatever refusal the device holds from before it, a later
`Add` of the key (`before < again`, its place in the log) has the device write its row, which the
component takes, and the relay admits it. -/
theorem relisted (s : Dir) (k before again : Nat) (later : before < again) :
    relists (some before) again = true ∧
      ∃ t u v, DStep s t ∧ DStep t u ∧ DStep u v ∧
        v.seat k = some true ∧ k ∈ v.rows ∧ k ∈ v.conns := by
  refine ⟨by simp [relists]; omega, _, _, _, .add s k, .write _ k (by simp [upd]),
    .connect _ k List.mem_cons_self, by simp [upd], List.mem_cons_self, List.mem_cons_self⟩

/-- **Refused once.** While the log adds the device no later, the refusal stands and it writes no
row again: its `Remove` moves the seat and not the `Add`. -/
theorem refused_once (added : Nat) : relists (some added) added = false := by simp [relists]

/-! ## The owed `Remove` (review 6, F6)

Every device holding a membership delete its log does not order owes the user's `Remove`, as
Inherited
owes one for an `Add` ordered after a held delete, the component keeping the first. So a remover
convicted or removed before it appended strands nothing: the hold ends once any holder its account
keeps appends. -/

/-- The devices that owe a held delete's `Remove`: every holder its account has not removed. -/
def owers (holders : List Nat) (gone : Nat → Bool) : List Nat := holders.filter (fun h => !gone h)

/-- The log orders the `Remove` once an owing device appended it. -/
def owedOrdered (holders : List Nat) (gone appends : Nat → Bool) : Bool :=
  (owers holders gone).any appends

/-- **Owed survives its remover.** Whichever holders leave, one that stays and appends orders the
`Remove`. -/
theorem owed_survives (holders : List Nat) (gone appends : Nat → Bool) (h : Nat) (hh : h ∈ holders)
    (hg : gone h = false) (ha : appends h = true) : owedOrdered holders gone appends = true :=
  List.any_eq_true.2 ⟨h, List.mem_filter.2 ⟨hh, by simp [hg]⟩, ha⟩

end RoomRemove
end Embedded
