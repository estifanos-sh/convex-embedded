import Embedded.Register

/-!
# A room's order: carried depth, a checked rank, the answer's source and decided-through

The executable model of `docs/spec/sync/peers.yaml` Ranked, Checked and Placed as revision 4
states them (`arch/core-verdict.md` §3: repair's core, causal's rank check, a bounded rank).

A room frame is one record's room part. Its header names at most two frames (its author's
previous room frame and the deepest frame its author knew), each by `(author, turn, digest,
depth)`; its depth is one past the greatest depth it carries, a function of the frame alone. Its
rank is `(removals, depth, author, turn, op)`, `removals` the audience log's `Remove`s at its
anchor; a reference to a frame of an earlier removal count carries depth 0, so a `Remove`
restarts the rank space. Wherever an end holds a named header, the carried depth must be that
header's: a mismatch, two frames at one turn, a reference to the author's own frame other than its
previous, or a depth past `B` is a proof that convicts the author. Nothing waits on a reference.

The deployment's answer brings, per cell, the content and the key of the record whose write it
is (its source), and per room author the turn through which its frames are decided. Offline, a
cell folds the frames this end places (undecided by the answer, unproven, unremoved) sorted by
rank over the answer: a reset ranked below the cell's source is absorbed, a sum always adds.

* **Agreement** (`agree`, `agree_hold`): two ends holding one answer and one set of frames render
  one value on every cell, in any arrival order, with any fork among them; the decided set is the
  answer's, so no end's history enters. No arrival-order hypothesis.
* **The residual** (`answers_split`): ends holding different answers split where one answer holds
  a commit order the other never saw, under every render rule.
* **Rank** (`depth_frame_only`, `named_above`, `knew_above`, `removal_restarts`).
* **Check** (`lie_convicts`, `malformed_convicts`, `suffix_stays`, `honest_unconvicted`): a carried
  depth that differs from a held header's, a fork, or a malformed header convicts its author, whose
  frames from the proof's turn on leave and whose frames below every proof stay (fork-suffix
  conviction); no honest author is convicted.
* **Bound** (`honest_bounded`, `checked_depth_bounded`, `capped_window`): an honest frame never
  passes `B`, a depth past `B` needs an unchecked lie, and what such a lie still buys is stated.
* **The window is inherent** (`cap_inherent`, `cap_inherent_model`, `clamp_splits`,
  `grounded_reorders`): under any bound and step rule one unchecked claim reaches it; counting an
  unheld reference against an end's history splits ends holding the same frames; naming only
  grounded frames inverts honest writes with no liar; waiting is revision 3's stall.
* **Whole records** (`record_whole`).
* **No wait** (`arrival_places`, `placed_stays`): a frame places in the commit that takes it,
  whatever it names, and stays placed until a fact decides it or a proof convicts its author.
* **Moves** (`epoch_agree`, `departed_unrendered`, `moved_own_wins`).
* **The probes** of `arch/core-verdict-probe.lean` and `arch/review3-probe.lean`, re-run.
-/

set_option linter.unusedSectionVars false

namespace Embedded
namespace RoomOrder

variable {V : Type}

/-! ## The rank -/

/-- A write's rank: removals at the anchor, depth, room author, room turn, op index. -/
structure Key where
  rem : Nat
  dep : Nat
  author : Nat
  turn : Nat
  op : Nat
deriving DecidableEq, Repr

namespace Key

def lt (a b : Key) : Prop :=
  a.rem < b.rem ∨ (a.rem = b.rem ∧ (a.dep < b.dep ∨ (a.dep = b.dep ∧ (a.author < b.author ∨
    (a.author = b.author ∧ (a.turn < b.turn ∨ (a.turn = b.turn ∧ a.op < b.op)))))))

instance : LT Key := ⟨lt⟩

instance (a b : Key) : Decidable (a < b) := by
  show Decidable (lt a b); unfold lt; infer_instance

theorem lt_irrefl (a : Key) : ¬ a < a := by
  show ¬ lt a a; unfold lt; omega

theorem lt_trans {a b c : Key} : a < b → b < c → a < c := by
  show lt a b → lt b c → lt a c; unfold lt; omega

theorem lt_asymm {a b : Key} (h : a < b) : ¬ b < a := fun h' => lt_irrefl a (lt_trans h h')

theorem lt_total (a b : Key) (h : a ≠ b) : a < b ∨ b < a := by
  cases a; cases b
  show lt _ _ ∨ lt _ _
  simp only [ne_eq, Key.mk.injEq] at h
  simp only [lt]; omega

end Key

/-- One write as it reaches one cell: its rank and what it does there. -/
structure W (V : Type) where
  k : Key
  act : Act V
deriving DecidableEq, Repr

/-- A cell as an end renders it: its content and its floor, the key of the reset that stands. -/
structure Cell (V : Type) where
  content : Content V := .none
  floor : Option Key := none
deriving DecidableEq, Repr

/-- A reset applies only above the floor and becomes it; a sum always adds. -/
def step (s : Cell V) (w : W V) : Cell V :=
  match w.act with
  | .reset c =>
    match s.floor with
    | some f => if f < w.k then { content := c, floor := some w.k } else s
    | none => { content := c, floor := some w.k }
  | .sum d => { s with content := s.content.add d }

/-! ## Sorting by rank -/

def ins (w : W V) : List (W V) → List (W V)
  | [] => [w]
  | x :: xs => if w.k < x.k then w :: x :: xs else x :: ins w xs

def wsort : List (W V) → List (W V)
  | [] => []
  | w :: ws => ins w (wsort ws)

def Sorted (l : List (W V)) : Prop := l.Pairwise (fun a b => a.k < b.k)

theorem mem_ins {w y : W V} : ∀ {m : List (W V)}, y ∈ ins w m ↔ y = w ∨ y ∈ m
  | [] => by simp [ins]
  | x :: xs => by
    simp only [ins]
    split
    · simp
    · simp only [List.mem_cons, mem_ins]
      constructor
      · rintro (h | h | h) <;> simp [h]
      · rintro (h | h | h) <;> simp [h]

theorem perm_ins (w : W V) : ∀ (m : List (W V)), (ins w m).Perm (w :: m)
  | [] => List.Perm.refl _
  | x :: xs => by
    simp only [ins]
    split
    · exact List.Perm.refl _
    · exact ((perm_ins w xs).cons x).trans (List.Perm.swap w x xs)

theorem perm_wsort : ∀ (l : List (W V)), (wsort l).Perm l
  | [] => List.Perm.refl _
  | w :: ws => (perm_ins w _).trans ((perm_wsort ws).cons w)

theorem sorted_ins (w : W V) : ∀ {m : List (W V)}, Sorted m → (∀ y ∈ m, y.k ≠ w.k) →
    Sorted (ins w m)
  | [], _, _ => by simp [ins, Sorted]
  | x :: xs, hs, hd => by
    simp only [Sorted, List.pairwise_cons] at hs
    simp only [ins]
    split
    · rename_i hwx
      simp only [Sorted, List.pairwise_cons, List.mem_cons]
      refine ⟨?_, hs.1, hs.2⟩
      intro y hy
      rcases hy with rfl | hy
      · exact hwx
      · exact Key.lt_trans hwx (hs.1 y hy)
    · rename_i hwx
      have hxw : x.k < w.k := by
        rcases Key.lt_total w.k x.k (fun e => hd x (by simp) e.symm) with h | h
        · exact absurd h hwx
        · exact h
      simp only [Sorted, List.pairwise_cons]
      refine ⟨?_, sorted_ins w hs.2 (fun y hy => hd y (by simp [hy]))⟩
      intro y hy
      rcases mem_ins.1 hy with rfl | hy
      · exact hxw
      · exact hs.1 y hy

/-- Distinct keys: no two writes of a list share a rank. -/
def Distinct (l : List (W V)) : Prop := l.Pairwise (fun a b => a.k ≠ b.k)

theorem sorted_wsort : ∀ (l : List (W V)), Distinct l → Sorted (wsort l)
  | [], _ => by simp [wsort, Sorted]
  | w :: ws, hd => by
    simp only [Distinct, List.pairwise_cons] at hd
    exact sorted_ins w (sorted_wsort ws hd.2)
      (fun y hy => fun e => hd.1 y ((perm_wsort ws).subset hy) e.symm)

theorem eq_of_perm_sorted : ∀ {l1 l2 : List (W V)}, l1.Perm l2 → Sorted l1 → Sorted l2 → l1 = l2
  | [], _, h, _, _ => h.nil_eq
  | _ :: _, [], h, _, _ => absurd h.length_eq (by simp)
  | a :: l1, b :: l2, h, h1, h2 => by
    simp only [Sorted, List.pairwise_cons] at h1 h2
    have hab : a = b := Classical.byContradiction fun hne => by
      have hb : b ∈ a :: l1 := h.symm.subset (by simp)
      have ha : a ∈ b :: l2 := h.subset (by simp)
      rcases List.mem_cons.1 hb with hb | hb
      · exact hne hb.symm
      rcases List.mem_cons.1 ha with ha | ha
      · exact hne ha
      exact Key.lt_asymm (h1.1 b hb) (h2.1 a ha)
    subst hab
    rw [eq_of_perm_sorted ((List.perm_cons a).1 h) h1.2 h2.2]

/-- Two lists holding the same writes with distinct ranks sort to one list. -/
theorem wsort_perm {l1 l2 : List (W V)} (hp : l1.Perm l2) (hd : Distinct l1) :
    wsort l1 = wsort l2 := by
  have hd2 : Distinct l2 := hp.pairwise hd (fun h => Ne.symm h)
  exact eq_of_perm_sorted (((perm_wsort l1).trans hp).trans (perm_wsort l2).symm)
    (sorted_wsort l1 hd) (sorted_wsort l2 hd2)

/-! ## Frames -/

/-- The bound: an honest end never names a frame at or past it, so honest depth never passes it,
and a header past it is a proof against its author. -/
def B : Nat := 2 ^ 62

/-- A reference: the named frame's room author, turn, digest, and the depth the naming frame
carries for it (0 for a frame of an earlier removal count). -/
structure Ref where
  author : Nat
  turn : Nat
  id : Nat
  d : Nat
deriving DecidableEq, Repr

/-- A room frame as an end holds it once its signature verified: room author, room turn, digest,
removals at its anchor, its references, and its writes in op order, each a cell and an act. -/
structure Frame (V : Type) where
  author : Nat
  turn : Nat
  id : Nat
  rem : Nat
  refs : List Ref
  writes : List (Nat × Act V)
deriving DecidableEq, Repr

def maxL (l : List Nat) : Nat := l.foldl max 0

theorem maxL_ge_acc : ∀ (l : List Nat) (a : Nat), a ≤ l.foldl max a
  | [], _ => Nat.le_refl _
  | x :: xs, a => Nat.le_trans (Nat.le_max_left a x) (maxL_ge_acc xs (max a x))

theorem le_maxL_acc : ∀ (l : List Nat) (a x : Nat), x ∈ l → x ≤ l.foldl max a
  | [], _, _, h => by simp at h
  | y :: ys, a, x, h => by
    rcases List.mem_cons.mp h with rfl | h
    · exact Nat.le_trans (Nat.le_max_right a x) (maxL_ge_acc ys _)
    · exact le_maxL_acc ys _ x h

theorem le_maxL {l : List Nat} {x : Nat} (h : x ∈ l) : x ≤ maxL l := le_maxL_acc l 0 x h

theorem maxL_le_acc : ∀ (l : List Nat) (a n : Nat), a ≤ n → (∀ x ∈ l, x ≤ n) → l.foldl max a ≤ n
  | [], _, _, ha, _ => ha
  | y :: ys, a, n, ha, h =>
    maxL_le_acc ys _ n (Nat.max_le.mpr ⟨ha, h y (by simp)⟩) (fun x hx => h x (by simp [hx]))

theorem maxL_le {l : List Nat} {n : Nat} (h : ∀ x ∈ l, x ≤ n) : maxL l ≤ n :=
  maxL_le_acc l 0 n (Nat.zero_le _) h

theorem maxL_mem_acc : ∀ (l : List Nat) (a : Nat), l.foldl max a = a ∨ l.foldl max a ∈ l
  | [], _ => Or.inl rfl
  | x :: xs, a => by
    simp only [List.foldl]
    rcases maxL_mem_acc xs (max a x) with h | h
    · rw [h]
      rcases Nat.le_total a x with hax | hax
      · exact Or.inr (by rw [Nat.max_eq_right hax]; simp)
      · exact Or.inl (Nat.max_eq_left hax)
    · exact Or.inr (List.mem_cons_of_mem _ h)

theorem maxL_mem (l : List Nat) : maxL l = 0 ∨ maxL l ∈ l := maxL_mem_acc l 0

/-- One past the greatest depth the frame carries: a function of the frame alone. -/
def Frame.depth (f : Frame V) : Nat := 1 + maxL (f.refs.map Ref.d)

/-- The rank of the frame's `i`-th write. -/
def Frame.key (f : Frame V) (i : Nat) : Key := ⟨f.rem, f.depth, f.author, f.turn, i⟩

/-- **Depth, frame only.** A frame's depth and rank read its own signed header and nothing else:
no answer, no decided set, no other frame held. -/
theorem depth_frame_only (f : Frame V) (i : Nat) :
    f.depth = 1 + maxL (f.refs.map Ref.d) ∧ f.key i = ⟨f.rem, f.depth, f.author, f.turn, i⟩ :=
  ⟨rfl, rfl⟩

/-- What a naming frame `f` must carry for `g`: its depth in one removal count, 0 across a
`Remove` (the rank space restarts). -/
def carry (f g : Frame V) : Nat := if g.rem = f.rem then g.depth else 0

/-- A reference is true of a header when it names its author, turn and digest and carries what
`carry` says. -/
def Ref.true (r : Ref) (f g : Frame V) : Prop :=
  r.author = g.author ∧ r.turn = g.turn ∧ r.id = g.id ∧ r.d = carry f g

instance (r : Ref) (f g : Frame V) : Decidable (r.true f g) := by unfold Ref.true; infer_instance

/-- The writes a frame makes at a cell, each at its rank. -/
def ix {α : Type} : List α → Nat → List (Nat × α)
  | [], _ => []
  | a :: l, n => (n, a) :: ix l (n + 1)

def Frame.at (c : Nat) (f : Frame V) : List (W V) :=
  (ix f.writes 0).filterMap fun p => if p.2.1 = c then some ⟨f.key p.1, p.2.2⟩ else none

/-! ## The check: proofs that convict -/

variable [DecidableEq V]

/-- Self-contained: past the bound, more than two references, or a reference to its author's
own frame other than its previous. -/
def Frame.malformed (f : Frame V) : Bool :=
  decide (B < f.depth) || decide (2 < f.refs.length) ||
    f.refs.any (fun r => r.author == f.author && r.turn + 1 != f.turn)

/-- A proof against `f`'s author at `f`'s turn: `f` is malformed, another frame of its author holds
its turn (a fork), or it names a held header by digest and carries what that header refutes. -/
def proof (S : List (Frame V)) (f : Frame V) : Bool :=
  f.malformed || S.any (fun g => g.author == f.author && g.turn == f.turn && g != f) ||
    f.refs.any fun r => S.any fun g => r.id == g.id && !decide (r.true f g)

/-- Fork-suffix conviction: author `a`'s frames from turn `t` on leave when a proof stands at or
below `t`; those below every proof are one copy at every end and stay. -/
def cut (S : List (Frame V)) (a t : Nat) : Bool :=
  S.any fun f => f.author == a && decide (f.turn ≤ t) && proof S f

def convicted (S : List (Frame V)) (a : Nat) : Bool := S.any fun f => f.author == a && proof S f

/-! ## The answer and the offline view -/

/-- What an end holds besides frames: the deployment's answer (each cell's content and source
key, each room author's decided-through turn) and the signed facts it was told (authors' `rejected`
verdicts by digest, the logs' removed authors). -/
structure Known (V : Type) where
  cell : Nat → Cell V
  thru : Nat → Nat
  rejected : Nat → Bool
  removed : Nat → Bool

def Known.decides (k : Known V) (f : Frame V) : Bool :=
  decide (f.turn < k.thru f.author) || k.rejected f.id || k.removed f.author

/-- The frames an end places: undecided, unproven, unremoved. Nothing waits on a reference. -/
def placed (k : Known V) (S : List (Frame V)) : List (Frame V) :=
  S.filter fun f => !k.decides f && !cut S f.author f.turn

def writesAt (c : Nat) (P : List (Frame V)) : List (W V) := P.flatMap (Frame.at c)

/-- The offline view of a cell: placed writes sorted by rank, folded over the answer. -/
def view (k : Known V) (S : List (Frame V)) (c : Nat) : Cell V :=
  (wsort (writesAt c (placed k S))).foldl step (k.cell c)

def Same (S T : List (Frame V)) : Prop := ∀ f, f ∈ S ↔ f ∈ T

theorem any_same {S T : List (Frame V)} (h : Same S T) (p : Frame V → Bool) :
    S.any p = T.any p := by
  apply Bool.eq_iff_iff.mpr
  simp only [List.any_eq_true]
  exact ⟨fun ⟨x, hx, hp⟩ => ⟨x, (h x).1 hx, hp⟩, fun ⟨x, hx, hp⟩ => ⟨x, (h x).2 hx, hp⟩⟩

theorem proof_same {S T : List (Frame V)} (h : Same S T) (f : Frame V) : proof S f = proof T f := by
  unfold proof
  simp only [any_same h]

theorem cut_same {S T : List (Frame V)} (h : Same S T) (a t : Nat) : cut S a t = cut T a t := by
  unfold cut
  simp only [proof_same h, any_same h]

theorem convicted_same {S T : List (Frame V)} (h : Same S T) (a : Nat) :
    convicted S a = convicted T a := by
  unfold convicted
  simp only [proof_same h, any_same h]

theorem cut_of {S : List (Frame V)} {f : Frame V} (hf : f ∈ S) (hp : proof S f = true) {t : Nat}
    (ht : f.turn ≤ t) : cut S f.author t = true :=
  List.any_eq_true.2 ⟨f, hf, by simp [hp, ht]⟩

theorem convicted_of {S : List (Frame V)} {f : Frame V} (hf : f ∈ S) (hp : proof S f = true) :
    convicted S f.author = true :=
  List.any_eq_true.2 ⟨f, hf, by simp [hp]⟩

theorem fork_proof {S : List (Frame V)} {f g : Frame V} (hg : g ∈ S) (ha : g.author = f.author)
    (ht : g.turn = f.turn) (hne : g ≠ f) : proof S f = true := by
  have : S.any (fun g => g.author == f.author && g.turn == f.turn && g != f) = true :=
    List.any_eq_true.2 ⟨g, hg, by simp [ha, ht, hne]⟩
  simp [proof, this]

theorem placed_ok {k : Known V} {S : List (Frame V)} {f : Frame V} (hf : f ∈ placed k S) :
    f ∈ S ∧ k.decides f = false ∧ cut S f.author f.turn = false := by
  have h := List.mem_filter.1 hf
  simp only [Bool.and_eq_true, Bool.not_eq_true'] at h
  exact ⟨h.1, h.2.1, h.2.2⟩

theorem placed_perm {S T : List (Frame V)} (hs : S.Nodup) (ht : T.Nodup) (h : Same S T)
    (k : Known V) : (placed k S).Perm (placed k T) := by
  have hp : S.Perm T := (List.perm_ext_iff_of_nodup hs ht).2 h
  unfold placed
  have : (fun f : Frame V => !k.decides f && !cut S f.author f.turn) =
      (fun f => !k.decides f && !cut T f.author f.turn) := by
    funext f; rw [cut_same h]
  rw [this]
  exact hp.filter _

theorem ix_ge {α : Type} : ∀ (l : List α) (n : Nat), ∀ p ∈ ix l n, n ≤ p.1
  | [], _, p, h => by simp [ix] at h
  | a :: l, n, p, h => by
    simp only [ix, List.mem_cons] at h
    rcases h with rfl | h
    · exact Nat.le_refl _
    · exact Nat.le_of_succ_le (ix_ge l (n + 1) p h)

theorem ix_nodup {α : Type} : ∀ (l : List α) (n : Nat), (ix l n).Pairwise (fun p q => p.1 ≠ q.1)
  | [], _ => List.Pairwise.nil
  | a :: l, n => by
    simp only [ix, List.pairwise_cons]
    exact ⟨fun p hp => by have := ix_ge l (n + 1) p hp; omega, ix_nodup l (n + 1)⟩

theorem mem_at {c : Nat} {f : Frame V} {w : W V} (h : w ∈ f.at c) :
    ∃ i, w.k = f.key i ∧ ∃ a, (i, (c, a)) ∈ ix f.writes 0 ∧ w.act = a := by
  simp only [Frame.at, List.mem_filterMap] at h
  obtain ⟨p, hp, he⟩ := h
  split at he
  · cases he
    rename_i hc
    exact ⟨p.1, rfl, p.2.2, by rw [← hc]; exact hp, rfl⟩
  · cases he

theorem at_distinct (c : Nat) (f : Frame V) : Distinct (f.at c) := by
  unfold Frame.at Distinct
  rw [List.pairwise_filterMap]
  apply (ix_nodup f.writes 0).imp
  intro p q hpq a ha b hb
  split at ha
  · split at hb
    · simp only [Option.some.injEq] at ha hb
      subst ha hb
      simp [Frame.key, hpq]
    · cases hb
  · cases ha

/-- Two placed frames' writes never tie: a tie is one author at one turn, which convicts it. -/
theorem placed_distinct {k : Known V} {S : List (Frame V)} (hs : S.Nodup) (c : Nat) :
    Distinct (writesAt c (placed k S)) := by
  unfold writesAt Distinct
  rw [List.pairwise_flatMap]
  have hn : (placed k S).Nodup := List.Pairwise.filter _ hs
  refine ⟨fun f _ => at_distinct c f, ?_⟩
  apply hn.imp_of_mem
  intro f g hf hg hne x hx y hy heq
  obtain ⟨i, hxi, -⟩ := mem_at hx
  obtain ⟨j, hyj, -⟩ := mem_at hy
  rw [hxi, hyj] at heq
  simp only [Frame.key, Key.mk.injEq] at heq
  have hc := cut_of (placed_ok hf).1
    (fork_proof (placed_ok hg).1 heq.2.2.1.symm heq.2.2.2.1.symm (Ne.symm hne)) (Nat.le_refl _)
  have := (placed_ok hf).2.2
  rw [hc] at this
  cases this

/-- **Agree.** Two ends holding one answer and one set of frames, an equivocator's branches among
them, render one value on every cell, whatever order the frames arrived in. The decided set is the
answer's and the signed facts', so neither end's landing or arrival history enters, and the fold is
sorted, so no arrival-order hypothesis is needed, sums and resets alike. -/
theorem agree (k : Known V) (S T : List (Frame V)) (hs : S.Nodup) (ht : T.Nodup)
    (h : Same S T) (c : Nat) : view k S c = view k T c := by
  unfold view writesAt
  rw [wsort_perm ((placed_perm hs ht h k).flatMap_right (Frame.at c)) (placed_distinct hs c)]

/-- What an end holds after frames arrive in a given order, each held once. -/
def hold (fs : List (Frame V)) : List (Frame V) :=
  fs.foldl (fun h f => if f ∈ h then h else h ++ [f]) []

theorem hold_spec : ∀ (fs : List (Frame V)) (h : List (Frame V)), h.Nodup →
    (fs.foldl (fun h f => if f ∈ h then h else h ++ [f]) h).Nodup ∧
      ∀ x, x ∈ fs.foldl (fun h f => if f ∈ h then h else h ++ [f]) h ↔ x ∈ h ∨ x ∈ fs
  | [], h, hn => ⟨hn, fun x => by simp⟩
  | f :: fs, h, hn => by
    simp only [List.foldl_cons]
    by_cases hf : f ∈ h
    · simp only [hf, ite_true]
      obtain ⟨h1, h2⟩ := hold_spec fs h hn
      refine ⟨h1, fun x => ?_⟩
      rw [h2]
      constructor
      · rintro (hx | hx)
        · exact Or.inl hx
        · exact Or.inr (List.mem_cons_of_mem _ hx)
      · rintro (hx | hx)
        · exact Or.inl hx
        · rcases List.mem_cons.1 hx with rfl | hx
          · exact Or.inl hf
          · exact Or.inr hx
    · simp only [hf, ite_false]
      have hn' : (h ++ [f]).Nodup :=
        List.nodup_append.2 ⟨hn, by simp, fun a ha b hb => by
          simp only [List.mem_singleton] at hb; subst hb; exact fun e => hf (e ▸ ha)⟩
      obtain ⟨h1, h2⟩ := hold_spec fs (h ++ [f]) hn'
      refine ⟨h1, fun x => ?_⟩
      rw [h2]
      simp only [List.mem_append, List.mem_cons, List.not_mem_nil, or_false]
      constructor
      · rintro ((hx | hx) | hx)
        · exact Or.inl hx
        · exact Or.inr (Or.inl hx)
        · exact Or.inr (Or.inr hx)
      · rintro (hx | hx | hx)
        · exact Or.inl (Or.inl hx)
        · exact Or.inl (Or.inr hx)
        · exact Or.inr hx

/-- **Agree, any arrival.** Two ends that received the same frames, in any two orders and with
any repeats, render one value on every cell. -/
theorem agree_hold (k : Known V) (A C : List (Frame V)) (h : ∀ f, f ∈ A ↔ f ∈ C) (c : Nat) :
    view k (hold A) c = view k (hold C) c := by
  obtain ⟨hA, mA⟩ := hold_spec A [] List.nodup_nil
  obtain ⟨hC, mC⟩ := hold_spec C [] List.nodup_nil
  apply agree k _ _ hA hC
  intro f
  rw [mA, mC]
  simp [h f]

/-! ## The residual: different answers -/

/-- **Holds the answer.** An end whose answer decides every frame it holds renders the answer. -/
theorem holds_answer (k : Known V) (S : List (Frame V)) (h : ∀ f ∈ S, k.decides f = true)
    (c : Nat) : view k S c = k.cell c := by
  have : placed k S = [] := by
    unfold placed
    rw [List.filter_eq_nil_iff]
    intro f hf
    simp [h f hf]
  simp [view, this, writesAt, wsort]

/-- No answer: nothing decided, nothing landed. -/
def none0 : Known Nat := ⟨fun _ => {}, fun _ => 0, fun _ => false, fun _ => false⟩

def c9 : Frame Nat := ⟨9, 0, 40, 0, [], [(0, .reset (.val 1))]⟩
def c2 : Frame Nat := ⟨7, 0, 50, 0, [], [(0, .reset (.val 2))]⟩

/-- World 1: the deployment committed `c9`, then `c2`; both authors decided through turn 0. -/
def w1 : Known Nat :=
  ⟨fun _ => ⟨.val 2, some (c2.key 0)⟩, fun a => if a == 9 || a == 7 then 1 else 0,
    fun _ => false, fun _ => false⟩
/-- World 2: the deployment committed `c2`, then `c9`. -/
def w2 : Known Nat :=
  ⟨fun _ => ⟨.val 1, some (c9.key 0)⟩, fun a => if a == 9 || a == 7 then 1 else 0,
    fun _ => false, fun _ => false⟩

/-- **Answers split.** A holds the answer, B none; both hold `c9` and `c2`, concurrent. A renders
the answer (`holds_answer`), which differs between the two commit orders. B's input is the same in
both worlds, so whatever rule B renders by, it differs from A in one of them: under design A,
agreement across different answers is impossible, not a defect of the rank. -/
theorem answers_split (renderB : List (Frame Nat) → Content Nat) :
    (view w1 [c9, c2] 0).content ≠ renderB [c9, c2] ∨
      (view w2 [c9, c2] 0).content ≠ renderB [c9, c2] := by
  have h1 : (view w1 [c9, c2] 0).content = .val 2 := by
    rw [holds_answer w1 _ (by decide)]; rfl
  have h2 : (view w2 [c9, c2] 0).content = .val 1 := by
    rw [holds_answer w2 _ (by decide)]; rfl
  rw [h1, h2]
  by_cases hb : renderB [c9, c2] = .val 2
  · right; rw [hb]; decide
  · left; exact fun e => hb e.symm

/-! ## Rank: what a reference buys -/

theorem key_lt_of_prefix {f g : Frame V} (i j : Nat)
    (h : g.rem < f.rem ∨ (g.rem = f.rem ∧ g.depth < f.depth)) : g.key i < f.key j := by
  show Key.lt _ _
  simp only [Key.lt, Frame.key]
  omega

theorem named_deeper (f g : Frame V) (r : Ref) (hr : r ∈ f.refs) (ht : r.true f g)
    (he : g.rem = f.rem) : g.depth < f.depth := by
  have h1 : r.d ≤ maxL (f.refs.map Ref.d) := le_maxL (List.mem_map.mpr ⟨r, hr, rfl⟩)
  have h2 := ht.2.2.2
  simp only [carry, he, ite_true] at h2
  have hf : f.depth = 1 + maxL (f.refs.map Ref.d) := rfl
  omega

/-- **Named above.** A frame stands above every frame it truly names, at every end and in every
arrival order: in one removal count by depth, across a `Remove` by the count. A frame's anchor is
past the anchor of every frame its author placed (peers.yaml, Room), so `g.rem ≤ f.rem`. -/
theorem named_above (f g : Frame V) (r : Ref) (hr : r ∈ f.refs) (ht : r.true f g)
    (hrem : g.rem ≤ f.rem) (i j : Nat) : g.key i < f.key j := by
  apply key_lt_of_prefix
  by_cases he : g.rem = f.rem
  · exact Or.inr ⟨he, named_deeper f g r hr ht he⟩
  · left; omega

/-- **Knew above.** An honest author names, as its top, the deepest frame of its removal count it
knew (placed, its own, or an answer's source): its write outranks every frame it knew, so a write
made after another's never ranks below it. -/
theorem knew_above (f top : Frame V) (knew : List (Frame V)) (r : Ref) (hr : r ∈ f.refs)
    (ht : r.true f top) (htop : top.rem = f.rem)
    (hdeep : ∀ g ∈ knew, g.rem < f.rem ∨ (g.rem = f.rem ∧ g.depth ≤ top.depth)) :
    ∀ g ∈ knew, ∀ i j, g.key i < f.key j := by
  intro g hg i j
  have hd := named_deeper f top r hr ht htop
  apply key_lt_of_prefix
  rcases hdeep g hg with h | ⟨h1, h2⟩
  · exact Or.inl h
  · exact Or.inr ⟨h1, by omega⟩

/-- **Removal restarts.** A frame anchored after a `Remove` outranks every frame anchored before it,
whatever depth those reached, and one naming only frames before it carries 0 for each and starts
at depth 1: an inflated depth ends at the liar's removal. -/
theorem removal_restarts (f g : Frame V) (h : g.rem < f.rem) (i j : Nat) :
    g.key i < f.key j ∧
      ((∀ r ∈ f.refs, ∃ g' : Frame V, r.true f g' ∧ g'.rem < f.rem) → f.depth = 1) := by
  refine ⟨key_lt_of_prefix i j (Or.inl h), fun hall => ?_⟩
  have : maxL (f.refs.map Ref.d) = 0 := by
    apply Nat.le_antisymm _ (Nat.zero_le _)
    apply maxL_le
    intro x hx
    obtain ⟨r, hr, rfl⟩ := List.mem_map.1 hx
    obtain ⟨g', ht, hlt⟩ := hall r hr
    have := ht.2.2.2
    simp only [carry, show g'.rem ≠ f.rem by omega, ite_false] at this
    omega
  simp [Frame.depth, this]

/-! ## The check -/

theorem proof_cuts (k : Known V) (S : List (Frame V)) (f : Frame V) (hf : f ∈ S)
    (hp : proof S f = true) :
    convicted S f.author = true ∧ ∀ h ∈ S, h.author = f.author → f.turn ≤ h.turn → h ∉ placed k S := by
  refine ⟨convicted_of hf hp, fun h _ ha ht hpl => ?_⟩
  have := (placed_ok hpl).2.2
  rw [ha, cut_of hf hp ht] at this
  cases this

/-- **Lie convicts.** An end holding a frame and a header it names by digest, where the reference
is not true of the header, convicts the frame's author, and its frames from that turn on leave, at
this end and at every end the two headers reach: a proof needing no one's word. -/
theorem lie_convicts (k : Known V) (S : List (Frame V)) (f g : Frame V) (r : Ref) (hf : f ∈ S)
    (hg : g ∈ S) (hr : r ∈ f.refs) (hid : r.id = g.id) (hn : ¬ r.true f g) :
    convicted S f.author = true ∧ ∀ h ∈ S, h.author = f.author → f.turn ≤ h.turn → h ∉ placed k S := by
  apply proof_cuts k S f hf
  have : f.refs.any (fun r => S.any fun g => r.id == g.id && !decide (r.true f g)) = true :=
    List.any_eq_true.2 ⟨r, hr, List.any_eq_true.2 ⟨g, hg, by simp [hid, hn]⟩⟩
  simp [proof, this]

/-- **Malformed convicts.** A header past the bound, with more than two references, or naming its
author's own frame other than its previous, is a proof by itself. -/
theorem malformed_convicts (k : Known V) (S : List (Frame V)) (f : Frame V) (hf : f ∈ S)
    (hm : f.malformed = true) :
    convicted S f.author = true ∧ ∀ h ∈ S, h.author = f.author → f.turn ≤ h.turn → h ∉ placed k S :=
  proof_cuts k S f hf (by simp [proof, hm])

/-- An honest author: one frame a turn, every reference true of the frame it names, by digest,
and no malformed header. -/
def Honest (sent : List (Frame V)) (a : Nat) : Prop :=
  (∀ f ∈ sent, ∀ g ∈ sent, f.author = a → g.author = a → f.turn = g.turn → f = g) ∧
  (∀ f ∈ sent, f.author = a → ∀ r ∈ f.refs, ∃ g ∈ sent, r.true f g) ∧
  (∀ f ∈ sent, f.author = a → f.malformed = false)

/-- Collision resistance: two frames held with one digest are one frame. -/
def Inj (S : List (Frame V)) : Prop := ∀ f ∈ S, ∀ g ∈ S, f.id = g.id → f = g

/-- **Honest unconvicted.** An end holds only frames their authors signed, so an honest author is
convicted nowhere, whatever the other members send: no fork, no lie a held header refutes, no
malformed header. Frames are sent only once durable and every writing open draws a fresh writer
(L07), so a cut or a restore makes no fork. -/
theorem honest_unconvicted (sent S : List (Frame V)) (a : Nat) (hsub : ∀ f ∈ S, f ∈ sent)
    (hi : Inj sent) (hon : Honest sent a) : convicted S a = false := by
  obtain ⟨h1, h2, h3⟩ := hon
  rw [Bool.eq_false_iff]
  intro hc
  obtain ⟨f, hf, hp⟩ := List.any_eq_true.1 hc
  simp only [Bool.and_eq_true, beq_iff_eq] at hp
  obtain ⟨hfa, hp⟩ := hp
  simp only [proof, Bool.or_eq_true, List.any_eq_true, Bool.and_eq_true, beq_iff_eq, bne_iff_ne,
    Bool.not_eq_true', decide_eq_false_iff_not] at hp
  rcases hp with (hm | ⟨g, hg, ⟨hga, hgt⟩, hne⟩) | ⟨r, hr, g, hg, hid, hn⟩
  · rw [h3 f (hsub f hf) hfa] at hm; cases hm
  · exact hne (h1 g (hsub g hg) f (hsub f hf) (hga.trans hfa) hfa hgt)
  · obtain ⟨g0, hg0, ht⟩ := h2 f (hsub f hf) hfa r hr
    have : g0 = g := hi g0 hg0 g (hsub g hg) (ht.2.2.1.symm.trans hid)
    exact hn (this ▸ ht)

/-- **Suffix stays** (L05). A fork at turn 1 of author 4 convicts it; its turn-0 frame, one copy at
every end, stays placed, and both turn-1 branches leave, once, never swapped. -/
def s0 : Frame Nat := ⟨4, 0, 81, 0, [], [(0, .reset (.val 1))]⟩
def s1a : Frame Nat := ⟨4, 1, 82, 0, [⟨4, 0, 81, 1⟩], [(1, .reset (.val 2))]⟩
def s1b : Frame Nat := ⟨4, 1, 83, 0, [⟨4, 0, 81, 1⟩], [(1, .reset (.val 3))]⟩

theorem suffix_stays :
    convicted [s0, s1a, s1b] 4 = true ∧ placed none0 [s0, s1a, s1b] = [s0] ∧
      placed none0 [s1b, s0, s1a] = [s0] := by
  decide

/-! ## The bound -/

/-- **Honest bounded.** A frame whose references each carry a depth below `B` (an honest end names
no frame at or past it) is not past the bound: honest depth never passes `B`, and the u64 never
fills. -/
theorem honest_bounded (f : Frame V) (h : ∀ r ∈ f.refs, r.d < B) : ¬ B < f.depth := by
  have : maxL (f.refs.map Ref.d) ≤ B - 1 := maxL_le (fun x hx => by
    obtain ⟨r, hr, rfl⟩ := List.mem_map.1 hx
    have := h r hr; omega)
  unfold Frame.depth
  have : 0 < B := by unfold B; exact Nat.two_pow_pos 62
  omega

theorem count_lt {α : Type} : ∀ (l : List α) (p q : α → Bool), (∀ x ∈ l, p x = true → q x = true) →
    (∃ x ∈ l, q x = true ∧ p x = false) → (l.filter p).length < (l.filter q).length
  | [], _, _, _, ⟨_, hx, _⟩ => by simp at hx
  | y :: ys, p, q, hpq, ⟨x, hx, hqx, hpx⟩ => by
    have hle : (ys.filter p).length ≤ (ys.filter q).length := by
      have : ∀ (l : List α), (∀ x ∈ l, p x = true → q x = true) →
          (l.filter p).length ≤ (l.filter q).length := by
        intro l
        induction l with
        | nil => simp
        | cons z zs ih =>
          intro h
          have ih' := ih (fun x hx => h x (List.mem_cons_of_mem _ hx))
          simp only [List.filter_cons]
          cases hp : p z <;> cases hq : q z <;> simp only [ite_true, ite_false, List.length_cons,
            Bool.false_eq_true]
          · exact ih'
          · omega
          · rw [h z (by simp) hp] at hq; cases hq
          · omega
      exact this ys (fun x hx => hpq x (List.mem_cons_of_mem _ hx))
    simp only [List.filter_cons]
    rcases List.mem_cons.1 hx with rfl | hx
    · simp only [hqx, hpx, ite_true, Bool.false_eq_true, ite_false, List.length_cons]
      omega
    · have ih := count_lt ys p q (fun x hx => hpq x (List.mem_cons_of_mem _ hx)) ⟨x, hx, hqx, hpx⟩
      cases hp : p y <;> cases hq : q y <;> simp only [ite_true, ite_false, List.length_cons,
        Bool.false_eq_true]
      · exact ih
      · omega
      · rw [hpq y (by simp) hp] at hq; cases hq
      · omega

/-- Checked: every reference of every frame held is true of a frame held. -/
def Checked (S : List (Frame V)) : Prop := ∀ f ∈ S, ∀ r ∈ f.refs, ∃ g ∈ S, r.true f g

theorem depth_counted (S : List (Frame V)) (hc : Checked S) :
    ∀ n, ∀ f ∈ S, f.depth = n → n ≤ (S.filter (fun h => decide (h.depth ≤ n))).length := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro f hf hn
    rcases maxL_mem (f.refs.map Ref.d) with hm | hm
    · have : n = 1 := by rw [← hn]; simp [Frame.depth, hm]
      subst this
      have : f ∈ S.filter (fun h => decide (h.depth ≤ 1)) := List.mem_filter.2 ⟨hf, by simp [hn]⟩
      exact List.length_pos_of_mem this
    · obtain ⟨r, hr, hrd⟩ := List.mem_map.1 hm
      obtain ⟨g, hg, ht⟩ := hc f hf r hr
      have hd := ht.2.2.2
      have hdep : f.depth = 1 + r.d := by simp [Frame.depth, hrd]
      by_cases he : g.rem = f.rem
      · simp only [carry, he, ite_true] at hd
        have hgn : g.depth < n := by omega
        have ihg := ih g.depth hgn g hg rfl
        have hlt := count_lt S (fun h => decide (h.depth ≤ g.depth)) (fun h => decide (h.depth ≤ n))
          (fun x _ hx => by simp only [decide_eq_true_eq] at hx ⊢; omega)
          ⟨f, hf, by simp [hn], by simp only [decide_eq_false_iff_not]; omega⟩
        omega
      · simp only [carry, he, ite_false] at hd
        have : n = 1 := by omega
        subst this
        have : f ∈ S.filter (fun h => decide (h.depth ≤ 1)) := List.mem_filter.2 ⟨hf, by simp [hn]⟩
        exact List.length_pos_of_mem this

/-- **Checked depth bounded.** Where every reference of every frame an end holds is checked
against a held header, no depth passes the number of frames held: a depth is a chain of real,
signed frames, one a level. So a depth past `B` needs `B` signed frames or a reference no end
holds the header of (`capped_window`). -/
theorem checked_depth_bounded (S : List (Frame V)) (hc : Checked S) (f : Frame V) (hf : f ∈ S) :
    f.depth ≤ S.length :=
  Nat.le_trans (depth_counted S hc f.depth f hf rfl) (List.length_filter_le _ _)

/-- A frame `f` whose reference to `g` is unchecked: no end holds a header it is true of. -/
def liarL : Frame Nat := ⟨3, 0, 70, 0, [⟨5, 0, 999, B - 2⟩], [(1, .reset (.val 7))]⟩
/-- Honest `h1` named the liar's frame, the deepest it knew below `B`: depth `B`. -/
def h1 : Frame Nat := ⟨1, 0, 71, 0, [⟨3, 0, 70, B - 1⟩], [(0, .reset (.val 1))]⟩
/-- Honest `h2` knew `h1`, but `h1`'s depth is `B`, which no honest end names. -/
def h2 : Frame Nat := ⟨0, 0, 72, 0, [⟨3, 0, 70, B - 1⟩], [(0, .reset (.val 2))]⟩
/-- After the liar's removal, `h3` (anchored past the `Remove`) names `h1` across it, carrying 0. -/
def h3 : Frame Nat := ⟨0, 1, 73, 1, [⟨0, 0, 72, 0⟩, ⟨1, 0, 71, 0⟩], [(0, .reset (.val 3))]⟩

/-- **Capped window.** The stated residual of the bound. A reference no end holds the header of is
its author's word: a liar can carry a depth just below `B`, and an honest frame that names it
reaches `B`, which no honest frame names. So `h2`, written after its author knew `h1`, ranks below
`h1` until the liar is removed; no end is convicted, nothing is lost, and online the commit order
rules. The removal restarts the rank space: `h3` outranks both at depth 1. A depth past `B` itself
is a proof (`malformed_convicts`). -/
theorem capped_window :
    h1.depth = B ∧ h1.malformed = false ∧ h2.key 0 < h1.key 0 ∧
      convicted [liarL, h1, h2] 3 = false ∧
      (view none0 [liarL, h1, h2] 0).content = .val 1 ∧
      h3.depth = 1 ∧ (view none0 [liarL, h1, h2, h3] 0).content = .val 3 := by
  decide

/-! ## Why the window stays: every way out is refuted

`capped_window` is not an artefact of `B` or of `+1`. A frame's rank is read from its header alone
(`depth_frame_only`), so a reference no end holds the header of is taken at its word, and a header
states its rank in finitely many bytes: the ranks a header may state without refuting itself are a
finite linear order, which `0 … b` stands for, however the bound is placed (one counter, a second
one behind it, a bound for each author). An honest frame must take a rank above the one it names
(`named_above`), by any step rule `next`. Then one word suffices: whatever `next` and `b`, there is a
rank the liar may claim from which an honest frame naming it is well formed and an honest frame
naming that one is not (`cap_inherent`). The two ways out of "taken at its word" are refuted next:
counting an unheld reference against what this end verified makes the rank an end's history, so
two ends holding the same frames render differently (`clamp_splits`, revision 3's R1 again); and
naming only frames whose depth this end grounded keeps honest frames below the bound but makes an
honest frame known through the answer alone unnameable, so a later honest write ranks below it
with no liar at all (`grounded_reorders`). The third, waiting for the named header, is revision 3's
stall (`rev3_waits_now_places`). -/

theorem cap_step (next : Nat → Nat) (up : ∀ r, r < next r) (b : Nat) :
    ∀ n c, b - c = n → next (next c) ≤ b →
      ∃ c', c' ≤ b ∧ next (next c') ≤ b ∧ b < next (next (next c')) := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro c hn hc
    have h1 := up c
    have h2 := up (next c)
    by_cases hn' : next (next (next c)) ≤ b
    · have h3 := up (next (next c))
      exact ih (b - next c) (by omega) (next c) rfl hn'
    · exact ⟨c, by omega, hc, by omega⟩

/-- **The window is inherent.** For any step rule an honest frame ranks by (`next r` above `r`)
and any bound `b` on what a header states, with room for two honest steps, there is a claim `c`
within the bound, which a reference no end holds the header of may carry, such that an honest
frame naming the liar's frame (rank `next (next c)`) is well formed and an honest frame naming that
one is not: the second, written knowing the first, cannot stand above it. -/
theorem cap_inherent (next : Nat → Nat) (up : ∀ r, r < next r) (b : Nat)
    (h0 : next (next 0) ≤ b) :
    ∃ c, c ≤ b ∧ next (next c) ≤ b ∧ b < next (next (next c)) :=
  cap_step next up b (b - 0) 0 rfl h0

/-- The model's own rule is one instance: `next` is `+1` and the bound `B`, the claim `B - 2`. -/
theorem cap_inherent_model :
    ∃ c, c ≤ B ∧ c + 1 + 1 ≤ B ∧ B < c + 1 + 1 + 1 :=
  cap_inherent (· + 1) (fun r => Nat.lt_succ_self r) B (by unfold B; omega)

/-- The way out by counting: a reference whose header this end holds carries its depth, and one it
does not counts at most one above the greatest depth this end verified of that author. -/
def clampDepth (verified : Nat → Nat) (held : Nat → Option Nat) (f : Frame V) : Nat :=
  1 + maxL (f.refs.map fun r => match held r.id with
    | some d => d
    | none => min r.d (verified r.author + 1))

def clampKey (verified : Nat → Nat) (held : Nat → Option Nat) (f : Frame V) (i : Nat) : Key :=
  ⟨f.rem, clampDepth verified held f, f.author, f.turn, i⟩

/-- `f` names author 5's frame by a header neither end holds, carrying 9; `e` is concurrent, at
depth 3, naming a header both ends hold. End A verified author 5 through depth 5 (that header
since decided and dropped); end B never held one of author 5's. -/
def clampF : Frame Nat := ⟨2, 0, 110, 0, [⟨5, 3, 111, 9⟩], [(0, .reset (.val 1))]⟩
def clampE : Frame Nat := ⟨1, 0, 112, 0, [⟨4, 0, 113, 2⟩], [(0, .reset (.val 2))]⟩

/-- **Counting splits.** Both ends hold `f` and `e` and the same headers; only what each verified
before differs. A ranks `f` above `e`, B below it, so the cell shows one write at A and the other
at B, with every frame exchanged: the rank is an end's history again (review 3's R1). -/
theorem clamp_splits :
    let held : Nat → Option Nat := fun i => if i == 113 then some 2 else none
    clampKey (V := Nat) (fun a => if a == 5 then 5 else 0) held clampE 0 <
        clampKey (fun a => if a == 5 then 5 else 0) held clampF 0 ∧
      clampKey (V := Nat) (fun _ => 0) held clampF 0 < clampKey (fun _ => 0) held clampE 0 := by
  decide

/-- The way out by grounding: a writer names as `top` only a frame whose depth it grounded, every
reference below it held. `h7` is honest, at depth 7, known at this writer through the answer's
source alone (its chain never reached it); the deepest frame it grounded is at depth 3. -/
def h7 : Frame Nat := ⟨6, 0, 120, 0, [⟨6, 0, 121, 6⟩], [(0, .reset (.val 1))]⟩
def g3 : Frame Nat := ⟨8, 0, 122, 0, [⟨8, 0, 123, 2⟩], [(0, .reset (.val 2))]⟩
/-- The writer's later write, naming the deepest grounded frame. -/
def wG : Frame Nat := ⟨7, 0, 124, 0, [⟨8, 0, 122, 3⟩], [(0, .reset (.val 3))]⟩

/-- **Grounding reorders honest writes.** No liar is present: `wG`, written after its author knew
`h7`, ranks below it, so the floor `h7`'s source sets absorbs it offline at every end. Grounding
keeps honest frames below `B`, but buys it with the honest-honest inversion `capped_window` costs
only beside a liar. -/
theorem grounded_reorders : wG.depth = 4 ∧ wG.key 0 < h7.key 0 := by decide

/-! ## Whole records -/

/-- `f` writes a reset at cell `c`. -/
def Resets (c : Nat) (f : Frame V) : Prop := ∃ w ∈ f.at c, ∃ v, w.act = .reset v

/-- The floor stands at or above `b`. -/
def Above (o : Option Key) (b : Key) : Prop := ∃ f, o = some f ∧ ¬ f < b

theorem step_above {s : Cell V} {b : Key} (w : W V) (h : Above s.floor b) :
    Above (step s w).floor b := by
  obtain ⟨f, hf, hb⟩ := h
  unfold step
  cases w.act with
  | reset c =>
    simp only [hf]
    split
    · rename_i hlt
      exact ⟨w.k, rfl, fun h => hb (Key.lt_trans hlt h)⟩
    · exact ⟨f, hf, hb⟩
  | sum d => exact ⟨f, hf, hb⟩

theorem step_reset_above (s : Cell V) (w : W V) (v : Content V) (hw : w.act = .reset v) :
    Above (step s w).floor w.k := by
  unfold step
  rw [hw]
  cases hs : s.floor with
  | none => exact ⟨w.k, rfl, Key.lt_irrefl _⟩
  | some f =>
    simp only
    split
    · exact ⟨w.k, rfl, Key.lt_irrefl _⟩
    · rename_i h; exact ⟨f, hs, h⟩

theorem fold_above : ∀ (l : List (W V)) (s : Cell V) (w : W V) (v : Content V), w ∈ l →
    w.act = .reset v → Above (l.foldl step s).floor w.k
  | [], _, _, _, h, _ => by simp at h
  | x :: xs, s, w, v, h, hw => by
    simp only [List.foldl_cons]
    rcases List.mem_cons.1 h with rfl | h
    · have : ∀ (l : List (W V)) (t : Cell V), Above t.floor w.k → Above (l.foldl step t).floor w.k := by
        intro l
        induction l with
        | nil => intro t ht; exact ht
        | cons y ys ih => intro t ht; exact ih _ (step_above y ht)
      exact this xs _ (step_reset_above s w v hw)
    · exact fold_above xs _ w v h hw

theorem placed_turns {k : Known V} {S : List (Frame V)} {x y : Frame V} (hx : x ∈ placed k S)
    (hy : y ∈ placed k S) (hne : x ≠ y) : ¬ (x.author = y.author ∧ x.turn = y.turn) := by
  intro ⟨ha, ht⟩
  have hc := cut_of (placed_ok hx).1
    (fork_proof (placed_ok hy).1 ha.symm ht.symm (Ne.symm hne)) (Nat.le_refl _)
  have := (placed_ok hx).2.2
  rw [hc] at this
  cases this

/-- **Record whole.** Two placed records that both reset cells `s` and `t` never split them, one
shown on each: the floor is the greatest reset among the answer's source and the placed writes, so
each cell shows the serial run of whole records in rank order, the source as one more ranked write
(review 3, S4; review 3's R10 places a record's parts together by its id). -/
theorem record_whole (k : Known V) (S : List (Frame V)) (s t : Nat) (x y : Frame V)
    (hx : x ∈ placed k S) (hy : y ∈ placed k S) (yxs : Resets s y) (xt : Resets t x)
    (i j : Nat) (hsx : (view k S s).floor = some (x.key i))
    (hty : (view k S t).floor = some (y.key j)) : x = y := by
  apply Classical.byContradiction
  intro hne
  have hpre := placed_turns hx hy hne
  obtain ⟨wy, hwy, vy, hay⟩ := yxs
  obtain ⟨wx, hwx, vx, hax⟩ := xt
  have memw : ∀ (c : Nat) (f : Frame V) (w : W V), f ∈ placed k S → w ∈ f.at c →
      w ∈ wsort (writesAt c (placed k S)) := fun c f w hf hw =>
    (perm_wsort _).symm.subset (List.mem_flatMap.2 ⟨f, hf, hw⟩)
  obtain ⟨fs, hfs, hns⟩ := fold_above _ (k.cell s) wy vy (memw s y wy hy hwy) hay
  obtain ⟨ft, hft, hnt⟩ := fold_above _ (k.cell t) wx vx (memw t x wx hx hwx) hax
  unfold view at hsx hty
  rw [hsx] at hfs
  rw [hty] at hft
  cases hfs; cases hft
  obtain ⟨iy, hiy, -⟩ := mem_at hwy
  obtain ⟨ix', hix, -⟩ := mem_at hwx
  rw [hiy] at hns
  rw [hix] at hnt
  change ¬ Key.lt _ _ at hns
  change ¬ Key.lt _ _ at hnt
  simp only [Key.lt, Frame.key] at hns hnt
  omega

/-! ## Nothing waits on a reference -/

/-- Revision 3's take: a frame waits until each frame it names is held or decided. -/
def take3 (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V) : List (Frame V) :=
  if f.refs.all (fun r => dec r.id || S.any (·.id == r.id)) then S ++ [f] else S

/-- **Arrival places.** A frame that arrives places in the commit that takes it exactly when the
answer and the signed facts leave it undecided and no proof convicts its author: what it names,
held or not, decided or not, a removed author's or a convicted one's, never enters. Revision 3's
take left the same frame waiting for the whole offline session (review 3, R2, R4). -/
theorem arrival_places (k : Known V) (S : List (Frame V)) (f : Frame V) :
    f ∈ placed k (S ++ [f]) ↔ k.decides f = false ∧ cut (S ++ [f]) f.author f.turn = false := by
  constructor
  · intro h
    exact ⟨(placed_ok h).2.1, (placed_ok h).2.2⟩
  · intro ⟨hd, hc⟩
    exact List.mem_filter.2 ⟨by simp, by simp [hd, hc]⟩

/-- `e1`, of author 2, names a frame of author 9 no end holds and no answer decides. -/
def e1 : Frame Nat := ⟨2, 0, 30, 0, [⟨9, 0, 31, 1⟩], [(0, .reset (.val 3))]⟩

theorem rev3_waits_now_places :
    take3 (fun _ => false) [] e1 = [] ∧ e1 ∈ placed none0 ([] ++ [e1]) := by
  decide

/-- **Placed stays.** A placed frame stays placed through every later arrival that carries no
proof against its author, and through every fact that does not decide it. -/
theorem placed_stays (k k' : Known V) (S extra : List (Frame V)) (f : Frame V)
    (hf : f ∈ placed k S) (hd : k'.decides f = false)
    (hc : cut (S ++ extra) f.author f.turn = false) : f ∈ placed k' (S ++ extra) :=
  List.mem_filter.2 ⟨List.mem_append_left _ (placed_ok hf).1, by simp [hd, hc]⟩

/-! ## Moves: departure, arrival, epoch -/

/-- A cell of a row with an undecided move is spelled with its epoch, `(cell, epoch)`: the
arrival's frame opens epoch `e`, and ends render `(c, e)` alone. -/
def cellIn (c e : Nat) : Nat := (c + e) * (c + e + 1) / 2 + e

/-- **Departed unrendered.** Writes of a departed epoch, relayed and pushed, never move the
current epoch's render: a cell's view reads that cell's writes alone. -/
theorem departed_unrendered (k : Known V) (S : List (Frame V)) (c : Nat)
    (gone : List (Frame V)) (hg : ∀ f ∈ gone, f.at c = [])
    (hc : ∀ a t, cut (S ++ gone) a t = cut S a t) :
    view k (S ++ gone) c = view k S c := by
  unfold view writesAt placed
  rw [List.filter_append, List.flatMap_append]
  have : (List.filter (fun f => !k.decides f && !cut (S ++ gone) f.author f.turn) gone).flatMap
      (Frame.at c) = [] := by
    rw [List.flatMap_eq_nil_iff]
    intro f hf
    exact hg f (List.mem_filter.1 hf).1
  rw [this, List.append_nil]
  simp only [hc]

/-- **Epoch agree.** Ends holding one arrival base and one set of the epoch's writes render one
value, in any arrival order: an epoch is one room's rank space, so `agree` holds in it. -/
theorem epoch_agree (k : Known V) (A C : List (Frame V)) (h : ∀ f, f ∈ A ↔ f ∈ C) (c e : Nat) :
    view k (hold A) (cellIn c e) = view k (hold C) (cellIn c e) :=
  agree_hold k A C h _

/-- **Moved own wins.** The mover's later edit names its arrival frame, so it stands above the
arrival's reset of the cell at every end: its earlier edits are inside the arrival's whole state,
and its later ones rank above it (review 2, F4). -/
theorem moved_own_wins (k : Known V) (S : List (Frame V)) (arr ed : Frame V) (r : Ref)
    (hr : r ∈ ed.refs) (ht : r.true ed arr) (hrem : arr.rem ≤ ed.rem) (ce : Nat)
    (hed : ed ∈ placed k S) (hre : Resets ce ed) (i : Nat) :
    (view k S ce).floor ≠ some (arr.key i) := by
  intro hv
  obtain ⟨w, hw, v, ha⟩ := hre
  have hm : w ∈ wsort (writesAt ce (placed k S)) :=
    (perm_wsort _).symm.subset (List.mem_flatMap.2 ⟨ed, hed, hw⟩)
  obtain ⟨fl, hfl, hn⟩ := fold_above _ (k.cell ce) w v hm ha
  unfold view at hv
  rw [hv] at hfl
  cases hfl
  obtain ⟨j, hj, -⟩ := mem_at hw
  rw [hj] at hn
  exact hn (named_above ed arr r hr ht hrem i j)

/-! ## The probes, re-run

Every counterexample of `arch/core-verdict-probe.lean` and `arch/review3-probe.lean`, restated in
this model. `RoomSwitch` re-runs the ones about the switch. -/

/-- review 3, R1: `c1` committed; A's answer carries it at its source rank, B's nothing. `d1`
named `c1`; `e1'` is concurrent and ranks above `d1` by author but not by depth. -/
def c1 : Frame Nat := ⟨1, 0, 10, 0, [], [(0, .reset (.val 1))]⟩
def d1 : Frame Nat := ⟨5, 0, 20, 0, [⟨1, 0, 10, 1⟩], [(0, .reset (.val 2))]⟩
def e1' : Frame Nat := ⟨7, 0, 30, 0, [], [(0, .reset (.val 3))]⟩
def ansA : Known Nat :=
  ⟨fun _ => ⟨.val 1, some (c1.key 0)⟩, fun a => if a == 1 then 1 else 0,
    fun _ => false, fun _ => false⟩

/-- **R1 heals** (`review3-probe.lean`: A rendered `e1`, B `d1`). -/
theorem r1_heals :
    (view ansA [c1, d1, e1'] 0).content = .val 2 ∧ (view none0 [e1', d1, c1] 0).content = .val 2 := by
  decide

/-- `core-verdict-probe` A1, `answer_only_splits`: A received the online commit `c9'` only through
the answer, B holds its frame; concurrent `e7` ranks below it. Both render `c9'`'s value, for the
answer carries its source rank. -/
def c9' : Frame Nat := ⟨9, 0, 40, 0, [], [(0, .reset (.val 1))]⟩
def e7 : Frame Nat := ⟨7, 0, 31, 0, [], [(0, .reset (.val 3))]⟩
def ans9 : Known Nat :=
  ⟨fun _ => ⟨.val 1, some (c9'.key 0)⟩, fun a => if a == 9 then 1 else 0,
    fun _ => false, fun _ => false⟩

theorem answer_only_agrees :
    (view ans9 [e7] 0).content = .val 1 ∧ (view none0 [c9', e7] 0).content = .val 1 := by
  decide

/-- A3, `unchecked_inflates`: author 4's `inflated` carries a depth for its own previous frame
`priv` that `priv`'s header refutes. Any end holding both convicts author 4, so neither places and
`c9'` renders; there is no private chain a room member cannot check, since every frame a room frame
names is a room frame its relayer streams first (peers.yaml, Streamed). -/
def priv : Frame Nat := ⟨4, 0, 61, 0, [], []⟩
def inflated : Frame Nat := ⟨4, 1, 62, 0, [⟨4, 0, 61, 1000000⟩], [(0, .reset (.val 9))]⟩

theorem inflated_convicted :
    convicted [c9', e7, priv, inflated] 4 = true ∧
      (view none0 [c9', e7, priv, inflated] 0).content = .val 1 := by
  decide

/-- repair P1, `fabricated_depth_wins`: the liar names its own turn 9 from its turn 0, which no
honest frame does: malformed, a proof by itself, so `d1` renders. -/
def liar : Frame Nat := ⟨2, 0, 70, 0, [⟨2, 9, 999, 1000000⟩], [(0, .reset (.val 8))]⟩

theorem fabricated_refused :
    liar.malformed = true ∧ (view none0 [c1, d1, liar] 0).content = .val 2 := by
  decide

/-- repair P2, `cap_reached`: a carried depth of `2^63 - 2` puts the frame past `B`, a proof, so
no honest frame names it and no honest successor is malformed. -/
def capped : Frame Nat := ⟨2, 0, 71, 0, [⟨3, 0, 999, 2 ^ 63 - 2⟩], [(0, .reset (.val 8))]⟩

theorem cap_refused :
    capped.malformed = true ∧ (view none0 [c1, d1, capped] 0).content = .val 2 := by
  decide

/-- repair, `sum_under_floor_blocked`: an undecided increment ranked below the answer's source
adds, since under design A it commits after everything the answer holds. -/
def s1 : Frame Nat := ⟨7, 0, 80, 0, [], [(0, .sum 5)]⟩
def ansCount : Known Nat :=
  ⟨fun _ => ⟨.count 1, some (c9'.key 0)⟩, fun a => if a == 9 then 1 else 0,
    fun _ => false, fun _ => false⟩

theorem sum_adds : (view ansCount [s1] 0).content = .count 6 := by decide

/-- minimal M1, `saturated_reverts`: Ana's "review" stands at a stamp's cap (`2^53 - 1`, here a
depth); Ben places it and writes "done" naming it. The depth is unbounded below `B`, so "done"
stands one above, at every end. -/
def anaR : Frame Nat := ⟨9, 0, 90, 0, [⟨3, 0, 998, 2 ^ 53 - 2⟩], [(0, .reset (.val 1))]⟩
def benD : Frame Nat := ⟨2, 0, 91, 0, [⟨9, 0, 90, 2 ^ 53 - 1⟩], [(0, .reset (.val 2))]⟩

theorem saturated_closed :
    (view none0 [anaR, benD] 0).content = .val 2 ∧ (view none0 [benD, anaR] 0).content = .val 2 := by
  decide

/-- minimal M2, `decided_sinks`: A's answer shows `c2`'s value at `c2`'s rank; A holds `e3`, below
it, undecided. A renders `c2`, as B, which holds both undecided, does. -/
def e3 : Frame Nat := ⟨3, 0, 33, 0, [], [(0, .reset (.val 3))]⟩
def ans2 : Known Nat :=
  ⟨fun _ => ⟨.val 2, some (c2.key 0)⟩, fun a => if a == 7 then 1 else 0,
    fun _ => false, fun _ => false⟩

theorem decided_holds :
    (view ans2 [e3] 0).content = .val 2 ∧ (view none0 [c2, e3] 0).content = .val 2 := by
  decide

/-- minimal M3, `verdicts_dont_heal_order`, and causal A2, `causal_answers_split`, are both
`answers_split`: different commit orders behind two answers, which no render rule of design A
removes. -/
theorem order_split_inherent (renderB : List (Frame Nat) → Content Nat) :
    (view w1 [c9, c2] 0).content ≠ renderB [c9, c2] ∨
      (view w2 [c9, c2] 0).content ≠ renderB [c9, c2] :=
  answers_split renderB

/-- repair, `header_decides_splits` and `dropped_splits`: a decided set from an end's history (a
header taken, a record dropped at its switch) split two ends holding one answer. Here the decided
set is the answer's and the signed facts' alone, so the two ends are one input: `a1` places at
both. -/
def a1 : Frame Nat := ⟨2, 0, 60, 0, [], [(0, .reset (.val 4))]⟩

theorem history_free :
    (view none0 [a1] 0).content = .val 4 ∧ view none0 (hold [a1, a1]) 0 = view none0 [a1] 0 := by
  decide

end RoomOrder
end Embedded
