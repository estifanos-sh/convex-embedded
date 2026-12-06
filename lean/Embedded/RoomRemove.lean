/-!
# Removal: withholding, the end's own provisional generation, the keyless cleanup and the relay

The executable model of `docs/spec/sync/keys.yaml` (Added, Generation, Anchored, Appended) and
`docs/spec/sync/peers.yaml` (Room, Admitted) as revision 5 states removal (L08 as amended by the
owner's B5 ruling, R8, L12; review 4, B5, N3, N4).

* **Withheld** (`removal_withheld`, `writer_carries`): a frame names at most two frames and nothing
  waits on them; it carries every membership delete its author holds unordered, the remover's with
  the provisional's wraps and every later carrier's as its digest alone; a relayer streams a delete
  before the first frame carrying it to an end (named before namer), and crosses no frame to an
  account a delete it holds removed. Then no honest end ever delivers to a removed account a frame
  written after the delete reached its author, in any interleaving, over any relay path, offline,
  and an end that received any frame carrying a delete carries it in every frame it writes after,
  so a write derived from a frame cannot carry its value to the removed member.
* **The end's own generation** (`coalition_excludes`, `intersection_excludes`): an end holding two
  or more unordered deletes seals under a provisional generation of its own, wrapped only to the
  members every one of those deletes keeps; no coalition of the accounts they removed derives it,
  whatever wraps of other provisional generations each holds. Revision 4's HKDF merge was open to
  two removed accounts pooling their wraps (review 4, B5; `arch/rooms5-probe.lean`).
* **No loss at the fold** (`fold_no_loss`): every member that holds a provisional generation lists
  it in the `prev` of the next ordered `Key` it appends, so a member the newest ordered `Key` wraps
  opens every value sealed under any provisional generation some member listed (review 4, N4: not
  only its drawer).
* **Keyless cleanup** (`backdated_refused`, `r3_keyless_stands`).
* **Unlisted** (`unlisted_while_removed`, `relisted`).
-/

namespace Embedded
namespace RoomRemove

/-! ## Withholding -/

/-- A room frame: its author's account, the frames it names (at most two, never waited on), the
membership deletes it carries, and the account a membership delete in it removes, if any. -/
structure Frame where
  author : Nat
  refs : List Nat
  dels : List Nat
  del : Option Nat

structure Net where
  /-- Every frame written, by id. -/
  frame : Nat → Frame
  written : List Nat
  /-- The frames each account's end holds. -/
  held : Nat → List Nat

def upd {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α := fun k' => if k' = k then v else f k'

/-- The accounts an end's held deletes removed: rendered membership leaves them out. -/
def removed (n : Net) (k : Nat) : Nat → Prop := fun a => ∃ f ∈ n.held k, (n.frame f).del = some a

/-- The membership deletes an end holds: "took" is "received" (review 4, N3). -/
def deletesOf (n : Net) (k : Nat) : List Nat := (n.held k).filter fun g => (n.frame g).del.isSome

inductive Step : Net → Net → Prop where
  /-- An end writes a frame naming any frames, waiting on none, and carrying every delete it
  holds. -/
  | write (n : Net) (k f : Nat) (refs : List Nat) (d : Option Nat) (hf : f ∉ n.written) :
      Step n ⟨upd n.frame f ⟨k, refs, deletesOf n k, d⟩, f :: n.written, upd n.held k (f :: n.held k)⟩
  /-- An honest end relays a frame it holds to an account its rendered membership holds, having
  streamed it each delete the frame carries first (named before namer); what the frame names is
  never waited on. -/
  | send (n : Net) (j k f : Nat) (hj : f ∈ n.held j) (hk : ¬ removed n j k)
      (hd : ∀ d ∈ (n.frame f).dels, d ∈ n.held k) :
      Step n { n with held := upd n.held k (f :: n.held k) }

inductive Reach : Net → Prop where
  | init : Reach ⟨fun _ => ⟨0, [], [], none⟩, [], fun _ => []⟩
  | step {n m : Net} : Reach n → Step n m → Reach m

structure Inv (n : Net) : Prop where
  held_written : ∀ k f, f ∈ n.held k → f ∈ n.written
  closed : ∀ k f, f ∈ n.held k → ∀ d ∈ (n.frame f).dels, d ∈ n.held k
  deletes : ∀ k f, f ∈ n.held k → ∀ d ∈ (n.frame f).dels, (n.frame d).del.isSome
  self : ∀ k f, f ∈ n.held k → (n.frame f).del = some k → (n.frame f).author = k

theorem mem_held_upd {h : Nat → List Nat} {k k' f x : Nat} :
    x ∈ upd h k (f :: h k) k' ↔ (k' = k ∧ x = f) ∨ x ∈ h k' := by
  simp only [upd]
  by_cases hk : k' = k
  · subst hk; simp
  · simp [hk]

theorem frame_upd {fr : Nat → Frame} {f g : Nat} {v : Frame} :
    upd fr f v g = if g = f then v else fr g := rfl

theorem reach_inv {n : Net} (h : Reach n) : Inv n := by
  induction h with
  | init => exact ⟨fun _ _ h => by simp at h, fun _ _ h => by simp at h, fun _ _ h => by simp at h,
      fun _ _ h => by simp at h⟩
  | @step n m _ hs ih =>
    cases hs with
    | write k f refs d hf =>
      have hold : ∀ k' g, g ∈ n.held k' → g ≠ f := fun k' g hg he =>
        hf (he ▸ ih.held_written _ _ hg)
      refine ⟨fun k' g hg => ?_, fun k' g hg d' hd' => ?_, fun k' g hg d' hd' => ?_,
        fun k' g hg hdel => ?_⟩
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
        · simp only [↓reduceIte, deletesOf] at hd'
          have hm := List.mem_filter.1 hd'
          simp only [hold _ _ hm.1, ↓reduceIte]
          exact hm.2
        · simp only [hold _ _ hg, ↓reduceIte] at hd'
          simp only [hold _ _ (ih.closed _ _ hg d' hd'), ↓reduceIte]
          exact ih.deletes _ _ hg d' hd'
      · dsimp only at hg hdel ⊢
        rw [frame_upd] at hdel ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp only [↓reduceIte]
        · simp only [hold _ _ hg, ↓reduceIte] at hdel ⊢
          exact ih.self _ _ hg hdel
    | send j k f hj hk hd =>
      refine ⟨fun k' g hg => ?_, fun k' g hg d' hd' => ?_, fun k' g hg d' hd' => ?_,
        fun k' g hg hdel => ?_⟩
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
        · exact absurd ⟨g, hj, hdel⟩ hk
        · exact ih.self _ _ hg hdel

/-- **Removal withheld** (L08). In every reachable network, an account's end holds no frame
carrying a delete of that account, unless it wrote that delete itself: no honest end, over any
path of relays and in any order, delivers to a removed member a frame written after the delete
reached its author, and nothing waits on what a frame names. -/
theorem removal_withheld {n : Net} (h : Reach n) {r f d : Nat} (hf : f ∈ n.held r)
    (hd : d ∈ (n.frame f).dels) (hdel : (n.frame d).del = some r) : (n.frame d).author = r :=
  (reach_inv h).self r d ((reach_inv h).closed r f hf d hd) hdel

/-- **Writer carries** (review 4, N3). An end that holds any frame carrying a delete holds the
delete, so every frame it writes after carries it: a write derived from a frame written after a
removal is withheld from the removed member as that frame is. -/
theorem writer_carries {n : Net} (h : Reach n) {k f d : Nat} (hf : f ∈ n.held k)
    (hd : d ∈ (n.frame f).dels) : d ∈ deletesOf n k :=
  List.mem_filter.2 ⟨(reach_inv h).closed k f hf d hd, (reach_inv h).deletes k f hf d hd⟩

/-! ## The end's own provisional generation -/

/-- The terms of a removal's keys. -/
inductive K where
  | acct (a : Nat)
  /-- A provisional generation secret: a remover's, or an end's own over two or more deletes. -/
  | prov (p : Nat)
  /-- Provisional secret `p` wrapped to account `a`. -/
  | wrap (a p : Nat)
  /-- An ordered `Key`'s generation. -/
  | key (g : Nat)
  | wrapK (a g : Nat)
  /-- An older generation listed in ordered `Key` `g`'s `prev`, sealed under `g`. -/
  | prevK (g g' : Nat)
  /-- A provisional secret listed under ordered `Key` `g`, sealed under `g`. -/
  | prevP (g p : Nat)
deriving DecidableEq

inductive Derives (C : List K) : K → Prop where
  | known {t : K} : t ∈ C → Derives C t
  | open {a p : Nat} : Derives C (.wrap a p) → Derives C (.acct a) → Derives C (.prov p)
  | openK {a g : Nat} : Derives C (.wrapK a g) → Derives C (.acct a) → Derives C (.key g)
  | chain {g g' : Nat} : Derives C (.prevK g g') → Derives C (.key g) → Derives C (.key g')
  | listed {g p : Nat} : Derives C (.prevP g p) → Derives C (.key g) → Derives C (.prov p)

/-- **Coalition excludes** (B5). Any set `R` of accounts, holding every wrap and listing anyone was
sent of other secrets, derives no secret `q` that was wrapped to none of them and that no
generation they hold (`G`: those wrapped to one of them and every one they link back to) lists. -/
theorem coalition_excludes {C : List K} {R : Nat → Prop} {q : Nat} (G : Nat → Prop)
    (hacct : ∀ a, K.acct a ∈ C → R a) (hw : ∀ a, R a → K.wrap a q ∉ C)
    (hG0 : ∀ a g, R a → K.wrapK a g ∈ C → G g) (hGc : ∀ g g', G g → K.prevK g g' ∈ C → G g')
    (hk : ∀ g, G g → K.prevP g q ∉ C)
    (hsec : ∀ t ∈ C, (∀ p, t ≠ .prov p) ∧ (∀ g, t ≠ .key g)) :
    ¬ Derives C (.prov q) := by
  have key : ∀ t, Derives C t → t ≠ .prov q ∧ (∀ g, t = .key g → G g) ∧
      (∀ a, t = .acct a → R a) := by
    intro t h
    induction h with
    | known h =>
      refine ⟨fun he => (hsec _ h).1 q he, fun g he => absurd he ((hsec _ h).2 g),
        fun a he => hacct a (he ▸ h)⟩
    | @«open» a p hwp _ _ ih2 =>
      refine ⟨fun he => ?_, by simp, by simp⟩
      cases he
      have ha := ih2.2.2 a rfl
      cases hwp with
      | known h => exact hw a ha h
    | @openK a g hwk _ _ ih2 =>
      refine ⟨by simp, fun g' he => ?_, by simp⟩
      cases he
      have ha := ih2.2.2 a rfl
      cases hwk with
      | known h => exact hG0 a g ha h
    | @chain g g' hp _ _ ih2 =>
      refine ⟨by simp, fun g'' he => ?_, by simp⟩
      cases he
      cases hp with
      | known h => exact hGc g _ (ih2.2.1 g rfl) h
    | @listed g p hp _ _ ih2 =>
      refine ⟨fun he => ?_, by simp, by simp⟩
      cases he
      have hwk := ih2.2.1 g rfl
      cases hp with
      | known h => exact hk g hwk h
  intro h
  exact (key _ h).1 rfl

/-- The wraps of an end's own provisional generation: one to each member none of the deletes it
holds removed (keys.yaml, Added). -/
def wrapsOf (members removed : List Nat) (q : Nat) : List K :=
  (members.filter (· ∉ removed)).map (K.wrap · q)

/-- **Intersection excludes** (B5). An end holding deletes that removed `removed` seals under its
own `q`, wrapped to the members those deletes keep. No coalition of removed accounts derives it,
even holding every wrap of every other provisional generation (each remover's, wrapped to members
its remover knew, the other removed accounts among them). -/
theorem intersection_excludes (members removed coalition : List Nat) (q : Nat) (others : List K)
    (hc : ∀ a ∈ coalition, a ∈ removed) (ho : ∀ t ∈ others, ∃ a p, t = .wrap a p ∧ p ≠ q) :
    ¬ Derives (coalition.map K.acct ++ others ++ wrapsOf members removed q) (.prov q) := by
  apply coalition_excludes (R := fun a => a ∈ removed) (fun _ => False)
  · intro a ha
    simp only [List.mem_append, List.mem_map, wrapsOf] at ha
    rcases ha with (⟨b, hb, he⟩ | ha) | ⟨b, _, he⟩
    · injection he with he; rw [← he]; exact hc b hb
    · obtain ⟨a', p, he, _⟩ := ho _ ha; cases he
    · cases he
  · intro a ha hm
    simp only [List.mem_append, List.mem_map, wrapsOf, List.mem_filter] at hm
    rcases hm with (⟨b, _, he⟩ | hm) | ⟨b, ⟨_, hb⟩, he⟩
    · cases he
    · obtain ⟨a', p, he, hp⟩ := ho _ hm; cases he; exact hp rfl
    · injection he with he1 he2; rw [← he1] at ha; simp at hb; exact hb ha
  · intro a g _ hm
    simp only [List.mem_append, List.mem_map, wrapsOf] at hm
    rcases hm with (⟨b, _, he⟩ | hm) | ⟨b, _, he⟩
    · cases he
    · obtain ⟨a', p, he, _⟩ := ho _ hm; cases he
    · cases he
  · intro _ _ h; exact h.elim
  · intro _ h; exact h.elim
  · intro t ht
    simp only [List.mem_append, List.mem_map, wrapsOf] at ht
    rcases ht with (⟨b, _, rfl⟩ | ht) | ⟨b, _, rfl⟩
    · exact ⟨by simp, by simp⟩
    · obtain ⟨a', p, rfl, _⟩ := ho _ ht; exact ⟨by simp, by simp⟩
    · exact ⟨by simp, by simp⟩

/-- Generations reachable from `g` through `prev` links the ordered `Key`s carry. -/
inductive Chain (C : List K) : Nat → Nat → Prop where
  | refl (g : Nat) : Chain C g g
  | step {g g' g'' : Nat} : K.prevK g g' ∈ C → Chain C g' g'' → Chain C g g''

theorem chain_trans {C : List K} {a b c : Nat} (h1 : Chain C a b) (h2 : Chain C b c) :
    Chain C a c := by
  induction h1 with
  | refl => exact h2
  | step hp _ ih => exact .step hp (ih h2)

theorem chain_key {C : List K} {g g' : Nat} (hc : Chain C g g') (hk : Derives C (.key g)) :
    Derives C (.key g') := by
  induction hc with
  | refl => exact hk
  | step hp _ ih => exact ih (.chain (.known hp) hk)

/-- The listing rule (review 4, N4): a member that holds provisional secret `p` and appends ordered
generation `g` lists `p` in `g`'s `prev`, unless a `Key` `g` links back to already lists it. -/
def Lists (C : List K) (holds took : Nat → Nat → Prop) : Prop :=
  ∀ m p g, holds m p → took m g → ∃ g0, Chain C g g0 ∧ K.prevP g0 p ∈ C

/-- **No loss at the fold** (L08, N4). A member the newest ordered `Key` wraps opens every
provisional secret some member held as it took an ordered generation the newest links back to:
its drawer, a member it was wrapped to, or an end that drew its own. Only a secret every holder of
which left before taking an ordered `Key` is lost, to newcomers alone (residual 6). -/
theorem fold_no_loss {C : List K} {a g : Nat} {S : List Nat} {holds took : Nat → Nat → Prop}
    (hw : K.wrapK a g ∈ C) (ha : K.acct a ∈ C) (hL : Lists C holds took)
    (hS : ∀ p ∈ S, ∃ m g', holds m p ∧ took m g' ∧ Chain C g g') :
    ∀ p ∈ S, Derives C (.prov p) := by
  have hk : Derives C (.key g) := .openK (.known hw) (.known ha)
  intro p hp
  obtain ⟨m, g', hh, ht, hc⟩ := hS p hp
  obtain ⟨g0, hc0, hpp⟩ := hL m p g' hh ht
  exact .listed (.known hpp) (chain_key (chain_trans hc hc0) hk)

/-! ## The keyless cleanup (R8) -/

/-- An entry of a keyless audience's log: its author device and what it does. -/
inductive E where
  | root (d : Nat)
  | add (d x : Nat)
  /-- The remover's anchor of removed device `r`, appended in the act that removes it. -/
  | anchor (d r : Nat)
  | key (d : Nat)
deriving DecidableEq, Repr

def E.author : E → Nat
  | .root d | .add d _ | .anchor d _ | .key d => d

/-- Revision 4: an entry stands unless an anchor in the log names its author; the cleanup
covers every entry past the root, wherever the deployment ordered it. -/
def stands (L : List E) (e : E) : Bool :=
  (match e with | .root _ => true | _ => false) || !L.any (fun f => match f with
    | .anchor _ r => r == e.author | _ => false)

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
  simp only [stands, E.author, Bool.false_or, Bool.not_eq_false', List.any_eq_true]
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

/-! ## The relay's directory (L12, R1) -/

/-- The component's seats and directory rows, and the relay's live connections. -/
structure Dir where
  /-- `some joined` for a seated key. -/
  seat : Nat → Option Bool
  rows : List Nat
  conns : List Nat

inductive DStep : Dir → Dir → Prop where
  /-- An `Add` seats a key and lists it in the same transaction. -/
  | add (s : Dir) (k : Nat) : DStep s ⟨upd s.seat k (some true), k :: s.rows, s.conns⟩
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
      refine ⟨fun k' hk => ?_, fun k' hk => List.mem_cons_of_mem _ (h2 k' hk)⟩
      simp only [upd]
      rcases List.mem_cons.mp hk with rfl | hk
      · simp
      · split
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
lists or connects it again. -/
theorem unlisted_while_removed {s t : Dir} (hs : DStep s t) {k : Nat}
    (hseat : s.seat k ≠ some true) (hrow : k ∉ s.rows) (hc : k ∉ s.conns)
    (hn : ∀ k', t ≠ ⟨upd s.seat k' (some true), k' :: s.rows, s.conns⟩ ∨ k' ≠ k) :
    t.seat k ≠ some true ∧ k ∉ t.rows ∧ k ∉ t.conns := by
  cases hs with
  | add k' =>
    rcases hn k' with h | h
    · exact absurd rfl h
    · refine ⟨?_, ?_, hc⟩
      · simp only [upd, Ne.symm h, ↓reduceIte]; exact hseat
      · simp only [List.mem_cons, not_or]; exact ⟨Ne.symm h, hrow⟩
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

/-- **Relisted** (L12). From any state, a later `Add` of the key seats and lists it again,
and the relay admits it. -/
theorem relisted (s : Dir) (k : Nat) :
    ∃ t u, DStep s t ∧ DStep t u ∧ u.seat k = some true ∧ k ∈ u.rows ∧ k ∈ u.conns :=
  ⟨_, _, .add s k, .connect _ k List.mem_cons_self, by simp [upd], List.mem_cons_self,
    List.mem_cons_self⟩

end RoomRemove
end Embedded
