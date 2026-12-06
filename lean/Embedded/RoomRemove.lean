/-!
# Removal: causal withholding, the merged generation, the keyless cleanup and the relay

The executable model of `docs/spec/sync/keys.yaml` (Added, Generation, Anchored, Appended) and
`docs/spec/sync/peers.yaml` (Room, Admitted) as revision 4 states removal (L08, R8, L12).

* **Withheld** (`removal_withheld`): a member's end crosses frames only to accounts its rendered
  membership holds, its held deletes removed; a frame names every delete its author held; an end
  takes a frame only once it holds every frame it names. Then no honest end ever delivers to a
  removed account a frame written after the delete reached its author, in any interleaving, over
  any relay path, offline.
* **Merged generation** (`merged_excludes`, `merge_agree`): a delete draws a provisional
  generation wrapped to the members left; concurrent ones are sealed under the HKDF of their
  sorted secrets, which the same removals give every end in any arrival order, and which no
  account any of them removed derives, even holding the others' wraps.
* **No loss at the fold** (`fold_no_loss`): the ordered `Key` lists each provisional secret in its
  `prev`, so a member it wraps opens every value sealed under any merged generation before it.
* **Keyless cleanup** (`backdated_refused`, `r3_keyless_stands`): the remover's `Anchor{}` in a
  keyless audience makes every later entry of the removed device refused, where revision 3's
  rule (cleanup past the first `Key`, which a keyless audience lacks) left a backdated `Add`
  standing (R8).
* **Unlisted** (`unlisted_while_removed`, `relisted`): the `Remove` that unseats a device deletes
  its directory row in the same transaction, a directory write of an unseated key is refused, so
  under any serial order no row lists it until an `Add` seats it again (L12, R1).
-/

namespace Embedded
namespace RoomRemove

/-! ## Causal withholding -/

/-- A room frame: its author's account, the frames it names, and the account a membership
delete in it removes, if any. -/
structure Frame where
  author : Nat
  deps : List Nat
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

inductive Step : Net → Net → Prop where
  /-- An end writes a frame naming everything it holds (its chain and frontier, transitively),
  every delete it took among them. -/
  | write (n : Net) (k f : Nat) (d : Option Nat) (hf : f ∉ n.written) :
      Step n ⟨upd n.frame f ⟨k, n.held k, d⟩, f :: n.written, upd n.held k (f :: n.held k)⟩
  /-- An honest end relays a frame it holds to an account its rendered membership holds, which
  takes it once it holds every frame it names. -/
  | send (n : Net) (j k f : Nat) (hj : f ∈ n.held j) (hk : ¬ removed n j k)
      (hd : ∀ d ∈ (n.frame f).deps, d ∈ n.held k) :
      Step n { n with held := upd n.held k (f :: n.held k) }

inductive Reach : Net → Prop where
  | init : Reach ⟨fun _ => ⟨0, [], none⟩, [], fun _ => []⟩
  | step {n m : Net} : Reach n → Step n m → Reach m

structure Inv (n : Net) : Prop where
  held_written : ∀ k f, f ∈ n.held k → f ∈ n.written
  closed : ∀ k f, f ∈ n.held k → ∀ d ∈ (n.frame f).deps, d ∈ n.held k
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
  | init => exact ⟨fun _ _ h => by simp at h, fun _ _ h => by simp at h, fun _ _ h => by simp at h⟩
  | @step n m _ hs ih =>
    cases hs with
    | write k f d hf =>
      have hold : ∀ k' g, g ∈ n.held k' → g ≠ f := fun k' g hg he =>
        hf (he ▸ ih.held_written _ _ hg)
      refine ⟨fun k' g hg => ?_, fun k' g hg d' hd' => ?_, fun k' g hg hdel => ?_⟩
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨_, rfl⟩ | hg
        · exact List.mem_cons_self
        · exact List.mem_cons_of_mem _ (ih.held_written _ _ hg)
      · dsimp only at hg hd' ⊢
        rw [frame_upd] at hd'
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp only [↓reduceIte] at hd'
          exact mem_held_upd.mpr (Or.inr hd')
        · simp only [hold _ _ hg, ↓reduceIte] at hd'
          exact mem_held_upd.mpr (Or.inr (ih.closed _ _ hg d' hd'))
      · dsimp only at hg hdel ⊢
        rw [frame_upd] at hdel ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · simp only [↓reduceIte]
        · simp only [hold _ _ hg, ↓reduceIte] at hdel ⊢
          exact ih.self _ _ hg hdel
    | send j k f hj hk hd =>
      refine ⟨fun k' g hg => ?_, fun k' g hg d' hd' => ?_, fun k' g hg hdel => ?_⟩
      · dsimp only at hg ⊢
        rcases mem_held_upd.mp hg with ⟨_, rfl⟩ | hg
        · exact ih.held_written _ _ hj
        · exact ih.held_written _ _ hg
      · dsimp only at hg hd' ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact mem_held_upd.mpr (Or.inr (hd d' hd'))
        · exact mem_held_upd.mpr (Or.inr (ih.closed _ _ hg d' hd'))
      · dsimp only at hg hdel ⊢
        rcases mem_held_upd.mp hg with ⟨rfl, rfl⟩ | hg
        · exact absurd ⟨g, hj, hdel⟩ hk
        · exact ih.self _ _ hg hdel

/-- **Removal withheld** (L08). In every reachable network, an account's end holds no frame
naming a delete of that account, unless it wrote that delete itself: no honest end, over any
path of relays and in any order, delivers to a removed member a frame written after the delete
reached its author. -/
theorem removal_withheld {n : Net} (h : Reach n) {r f d : Nat} (hf : f ∈ n.held r)
    (hd : d ∈ (n.frame f).deps) (hdel : (n.frame d).del = some r) : (n.frame d).author = r :=
  (reach_inv h).self r d ((reach_inv h).closed r f hf d hd) hdel

/-! ## The merged generation -/

/-- The terms of a removal's keys. -/
inductive K where
  | acct (a : Nat)
  /-- A delete's provisional generation secret. -/
  | prov (p : Nat)
  /-- Provisional secret `p` wrapped to account `a`. -/
  | wrap (a p : Nat)
  /-- The generation concurrent provisional secrets merge to: HKDF of them sorted. -/
  | merged (S : List Nat)
  /-- An ordered `Key`'s generation. -/
  | key (g : Nat)
  | wrapK (a g : Nat)
  /-- An older generation listed in ordered `Key` `g`'s `prev`, sealed under `g`. -/
  | prevK (g g' : Nat)
  /-- A provisional secret listed in ordered `Key` `g`'s `prev`, sealed under `g`. -/
  | prevP (g p : Nat)

inductive Derives (C : List K) : K → Prop where
  | known {t : K} : t ∈ C → Derives C t
  | open {a p : Nat} : Derives C (.wrap a p) → Derives C (.acct a) → Derives C (.prov p)
  | merge {S : List Nat} : (∀ p ∈ S, Derives C (.prov p)) → Derives C (.merged S)
  | openK {a g : Nat} : Derives C (.wrapK a g) → Derives C (.acct a) → Derives C (.key g)
  | chain {g g' : Nat} : Derives C (.prevK g g') → Derives C (.key g) → Derives C (.key g')
  | listed {g p : Nat} : Derives C (.prevP g p) → Derives C (.key g) → Derives C (.prov p)

/-- **Merged excludes** (L08). A removed account `r` holds every wrap and listing anyone was
sent, but the delete's provisional secret `pr` was wrapped to the members left, and no
generation `r` holds (`G`: those wrapped to it and every one they link back to) lists it: then
`r` derives no merged generation that `pr` enters, whatever other removals, concurrent or not,
wrapped their secrets to it. -/
theorem merged_excludes {C : List K} {r pr : Nat} {S : List Nat} (G : Nat → Prop) (hS : pr ∈ S)
    (hacct : ∀ a, K.acct a ∈ C → a = r) (hw : K.wrap r pr ∉ C)
    (hG0 : ∀ g, K.wrapK r g ∈ C → G g) (hGc : ∀ g g', G g → K.prevK g g' ∈ C → G g')
    (hk : ∀ g, G g → K.prevP g pr ∉ C)
    (hsec : ∀ t ∈ C, (∀ p, t ≠ .prov p) ∧ (∀ g, t ≠ .key g) ∧ (∀ S, t ≠ .merged S)) :
    ¬ Derives C (.merged S) := by
  have key : ∀ t, Derives C t → t ≠ .prov pr ∧ (∀ g, t = .key g → G g) ∧
      (∀ a, t = .acct a → a = r) := by
    intro t h
    induction h with
    | known h =>
      refine ⟨fun he => (hsec _ h).1 pr he, fun g he => absurd he ((hsec _ h).2.1 g),
        fun a he => hacct a (he ▸ h)⟩
    | @«open» a p hwp _ _ ih2 =>
      refine ⟨fun he => ?_, by simp, by simp⟩
      cases he
      have ha := ih2.2.2 a rfl
      subst ha
      cases hwp with
      | known h => exact hw h
    | merge _ _ => exact ⟨by simp, by simp, by simp⟩
    | @openK a g hwk _ _ ih2 =>
      refine ⟨by simp, fun g' he => ?_, by simp⟩
      cases he
      have ha := ih2.2.2 a rfl
      subst ha
      cases hwk with
      | known h => exact hG0 g h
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
  cases h with
  | known h => exact (hsec _ h).2.2 S rfl
  | merge hall => exact (key _ (hall pr hS)).1 rfl

/-- **Merge agree** (L08). Every end seals under the HKDF of the concurrent removals' secrets in
sorted order: two ends that took the same removals, in any arrival order, name one generation. -/
theorem merge_agree {l₁ l₂ : List Nat} (d₁ : l₁.Nodup) (d₂ : l₂.Nodup) (h : ∀ p, p ∈ l₁ ↔ p ∈ l₂) :
    K.merged (l₁.mergeSort (· ≤ ·)) = K.merged (l₂.mergeSort (· ≤ ·)) := by
  have hp : List.Perm l₁ l₂ := (List.perm_ext_iff_of_nodup d₁ d₂).mpr h
  have hs : List.Perm (l₁.mergeSort (· ≤ ·)) (l₂.mergeSort (· ≤ ·)) :=
    (List.mergeSort_perm _ _).trans (hp.trans (List.mergeSort_perm _ _).symm)
  have tr : ∀ a b c : Nat, decide (a ≤ b) = true → decide (b ≤ c) = true → decide (a ≤ c) = true := by
    intro a b c h1 h2; simp at *; omega
  have to : ∀ a b : Nat, (decide (a ≤ b) || decide (b ≤ a)) = true := by
    intro a b; simp; omega
  rw [List.Perm.eq_of_pairwise (le := fun a b => decide (a ≤ b))
    (fun a b _ _ h1 h2 => by simp at h1 h2; omega)
    (List.pairwise_mergeSort tr to _) (List.pairwise_mergeSort tr to _) hs]

/-- Generations reachable from `g` through `prev` links the ordered `Key`s carry. -/
inductive Chain (C : List K) : Nat → Nat → Prop where
  | refl (g : Nat) : Chain C g g
  | step {g g' g'' : Nat} : K.prevK g g' ∈ C → Chain C g' g'' → Chain C g g''

theorem chain_key {C : List K} {g g' : Nat} (hc : Chain C g g') (hk : Derives C (.key g)) :
    Derives C (.key g') := by
  induction hc with
  | refl => exact hk
  | step hp _ ih => exact ih (.chain (.known hp) hk)

/-- **No loss at the fold** (L08). A provisional generation lands as its own `Key` or in a later
`Key`'s `prev` list, appended by its drawer; so a member the newest ordered `Key` wraps opens
every value sealed under any merged generation before it. -/
theorem fold_no_loss {C : List K} {a g : Nat} {S : List Nat} (hw : K.wrapK a g ∈ C)
    (ha : K.acct a ∈ C) (hl : ∀ p ∈ S, ∃ g', Chain C g g' ∧ K.prevP g' p ∈ C) :
    Derives C (.merged S) := by
  have hk : Derives C (.key g) := .openK (.known hw) (.known ha)
  refine .merge fun p hp => ?_
  obtain ⟨g', hc, hpp⟩ := hl p hp
  exact .listed (.known hpp) (chain_key hc hk)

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
