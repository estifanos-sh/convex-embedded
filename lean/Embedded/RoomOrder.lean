import Embedded.Register

/-!
# A room's order: one chain an author, carried depth, a checked rank, the answer's sources

The executable model of `docs/spec/sync/peers.yaml` Ranked, Agreed, Whole, Checked, Forked and
Placed as revision 7
states them (review 6).

A room chain is one room author's frames: a store sends a room frame only once durable, no two
stores share a device key, and a restored or copied store holds none and writes as a new author. A
room frame is one record's room part. Its header names at most two frames (its chain's previous
room frame and the deepest frame its author knew), each by its own reference `(author, turn, digest,
removals, depth)`, the removal count and depth as the named header states them, or by a synthesized
source of the reserved author `synth`; its depth is one past the greatest depth it carries of its
own removal count, a reference of an earlier count counting 0, a function of the frame alone. Its
rank is `(era, depth, author, turn, op)`, its era `(successions, removals)` at its anchor. Wherever an end holds a named header, the reference
must be that header's own: a mismatch, two frames of one author at one turn, a reference to its own
author other than its previous turn, a reference of a later removal count than its own anchor, or a
depth past `B` is a proof that convicts the device. Nothing waits on a reference.

Each cell lands from one snapshot of the deployment: its content, its source's key, and its fold
unit's mark, one past the greatest turn of each author the unit's render took in, which the render
writes beside the cells and the answer carries with them (`counter_exact`, `fold_in_order`).
Offline a cell folds the frames this end places at it (undecided by
that cell's snapshot, unproven, unremoved) sorted by rank over the answer: a placed record a source
outranks at any cell it resets is absorbed whole, a reset ranked below the cell's floor is
absorbed, a sum always adds.

Every frame is its scope's (`Scope`): the account scope, the account's own devices, or an audience
scope, a room. A room author is unique within its scope alone, so marks, removals, forks and
convictions are keyed `(scope, author)` (`Frame.who`), and a rank leads with its scope's principal.

* **Agreement** (`agree`, `agree_hold`): two ends holding one answer and one set of frames render
  one value on every cell, in any arrival order, forks among them, frames of several scopes on one
  unit among them (`two_scopes_agree`). No arrival-order hypothesis.
* **Scopes** (`two_scopes_agree`, `roomed_floor_stands`): a fork convicts in every scope, the
  account scope included; a scope's floor blocks no other principal and needs no collection.
* **The residual** (`answers_split`).
* **Rank** (`depth_frame_only`, `named_above`, `knew_above`, `removal_restarts`).
* **Check** (`lie_convicts`, `malformed_convicts`, `suffix_stays`, `honest_unconvicted`,
  `synth_unconvicted`, `shared_key_forks`, `restore_new_device`).
* **Bound** (`honest_bounded`, `checked_depth_bounded`, `capped_window`, `capped_shown`).
* **The fold mark** (`fold_in_order`, `counter_exact`).
* **The count against a digest** (`honest_count_unrefuted`, `proof_not_split`); **eras**
  (`place_mono`).
* **The window is inherent** (`cap_inherent`, `cap_inherent_model`, `clamp_splits`,
  `grounded_reorders`).
* **Whole records** (`record_whole`, `record_floor`).
* **No wait** (`arrival_places`, `placed_stays`).
* **A record stands once** (`once_agree`, `stands_once`, `once_unrecorded`, `today_runs_twice`,
  `record_once`, `stander_removed`, `stander_cut`, `stander_decided`, `greater_decided_adds`).
* **The probes** of the core-verdict and review 3 probe files, re-run; those of
  reviews 4 to 6 are restated in the rooms 7 probe, and review 4's P2 and P4 are here
  (`p2_unconvicted`, `p4_history_free`, `p4_per_cell`).
-/

set_option linter.unusedSectionVars false

namespace Embedded
namespace RoomOrder

variable {V : Type}

/-! ## Scopes and the rank -/

/-- A scope of the one peer engine (docs/spec/sync/peers.yaml, Room): the account scope, named by
its account log's root, whose members are the devices that log seats; or an audience scope, named
by its audience row. A room author is a place in the scope's logs, unique within its scope alone,
so a frame is its scope's and its marks, removals and convictions are keyed `(scope, author)`. -/
inductive Scope where
  | account (root : Nat)
  | audience (row : Nat)
deriving DecidableEq, Repr

/-- The scope's ordinal, the principal every write of the scope ranks under (`Rank::roomed`). -/
def Scope.ord : Scope → Nat
  | .account r => 2 * r
  | .audience a => 2 * a + 1

theorem Scope.ord_inj {a b : Scope} (h : a.ord = b.ord) : a = b := by
  cases a <;> cases b <;> simp only [Scope.ord] at h <;> first | (congr 1; omega) | (exfalso; omega)

/-- The one audience scope most models below hold. -/
def r0 : Scope := .audience 0

/-- A write's rank: its scope's principal, removals at the anchor, depth, room author, room turn,
op index. -/
structure Key where
  sc : Nat
  rem : Nat
  dep : Nat
  author : Nat
  turn : Nat
  op : Nat
deriving DecidableEq, Repr

namespace Key

def lt (a b : Key) : Prop :=
  a.sc < b.sc ∨ (a.sc = b.sc ∧
  (a.rem < b.rem ∨ (a.rem = b.rem ∧ (a.dep < b.dep ∨ (a.dep = b.dep ∧ (a.author < b.author ∨
    (a.author = b.author ∧ (a.turn < b.turn ∨ (a.turn = b.turn ∧ a.op < b.op)))))))))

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
  | .sum d | .count _ d => { s with content := s.content.add d }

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

/-- The bound: an honest end names no frame of its own removal count at or past it, so honest
depth never passes it, and a header past it is a proof against its author. -/
def B : Nat := 2 ^ 62

/-- A reference: the named frame's room author, turn, digest, removal count and depth, as
the named header states them (review 4, B2: the count rides the reference, so a namer that knows a
frame only through the answer's source carries what its header says). -/
structure Ref where
  author : Nat
  turn : Nat
  id : Nat
  rem : Nat
  d : Nat
deriving DecidableEq, Repr

/-- A room frame as an end holds it once its signature verified: its scope, room author, room
turn, digest, removals at its anchor, its references (each to a frame of its own scope), its
writes in op order, each a cell and an act, and its signed `whole`: whether its record writes beyond
standing plain cells of existing rows, which the deployment can then never refuse as superseded. -/
structure Frame (V : Type) where
  scope : Scope
  author : Nat
  turn : Nat
  id : Nat
  rem : Nat
  refs : List Ref
  writes : List (Nat × Act V)
  whole : Bool := false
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

/-- What a reference counts toward a frame of removal count `rem`: its depth in that count, 0 for a
frame of another. -/
def Ref.eff (rem : Nat) (r : Ref) : Nat := if r.rem = rem then r.d else 0

/-- One past the greatest depth the frame carries in its own removal count: a function of the
frame alone. -/
def Frame.depth (f : Frame V) : Nat := 1 + maxL (f.refs.map (Ref.eff f.rem))

/-- The rank of the frame's `i`-th write. -/
def Frame.key (f : Frame V) (i : Nat) : Key := ⟨f.scope.ord, f.rem, f.depth, f.author, f.turn, i⟩

/-- Who wrote a frame: its room author within its scope, the key its marks, removals and
convictions read. -/
def Frame.who (f : Frame V) : Scope × Nat := (f.scope, f.author)

/-- **Depth, frame only.** A frame's depth and rank read its own signed header and nothing else:
no answer, no decided set, no other frame held. -/
theorem depth_frame_only (f : Frame V) (i : Nat) :
    f.depth = 1 + maxL (f.refs.map (Ref.eff f.rem)) ∧
      f.key i = ⟨f.scope.ord, f.rem, f.depth, f.author, f.turn, i⟩ :=
  ⟨rfl, rfl⟩

/-- The reference a header states of itself: what an honest namer copies, from the header or from
the answer's source, which the component reads from the header (peers.yaml, Headed). -/
def Frame.ref (g : Frame V) : Ref := ⟨g.author, g.turn, g.id, g.rem, g.depth⟩

/-- A reference is true of a header when it is that header's own reference. -/
def Ref.true (r : Ref) (g : Frame V) : Prop := r = g.ref

instance (r : Ref) (g : Frame V) : Decidable (r.true g) := by unfold Ref.true; infer_instance

/-- The writes a frame makes at a cell, each at its rank. -/
def ix {α : Type} : List α → Nat → List (Nat × α)
  | [], _ => []
  | a :: l, n => (n, a) :: ix l (n + 1)

def Frame.at (c : Nat) (f : Frame V) : List (W V) :=
  (ix f.writes 0).filterMap fun p => if p.2.1 = c then some ⟨f.key p.1, p.2.2⟩ else none

/-! ## The check: proofs that convict -/

variable [DecidableEq V]

/-- A frame's body writes a count. -/
def Frame.counts (f : Frame V) : Bool :=
  f.writes.any fun p => match p.2 with
    | .sum _ | .count _ _ => true
    | .reset _ => false

/-- Self-contained: past the bound, more than two references, a reference to its own chain other
than its previous turn, a reference of a later removal count than its own anchor, or a header
stating its record is not whole over a body that writes a count. -/
def Frame.malformed (f : Frame V) : Bool :=
  decide (B < f.depth) || decide (2 < f.refs.length) ||
    f.refs.any (fun r => r.author == f.author && r.turn + 1 != f.turn) ||
    f.refs.any (fun r => decide (f.rem < r.rem)) ||
    (!f.whole && f.counts)

/-- A proof against `f`'s chain at `f`'s turn: `f` is malformed, another frame of its chain holds
its turn (a fork), or it names a held header by digest with a reference that is not that header's
own. -/
def proof (S : List (Frame V)) (f : Frame V) : Bool :=
  f.malformed ||
    S.any (fun g => g.who == f.who && g.turn == f.turn && g != f) ||
    f.refs.any fun r => S.any fun g => r.id == g.id && !decide (r.true g)

/-- Fork-suffix conviction: author `a`'s frames from turn `t` on leave when a proof stands at or
below `t` on that chain; those below every proof are one copy at every end and stay. -/
def cut (S : List (Frame V)) (a : Scope × Nat) (t : Nat) : Bool :=
  S.any fun f => f.who == a && decide (f.turn ≤ t) && proof S f

/-- A proof on its chain convicts the device, in every scope, the account scope included (owner,
2026-12-10, Q1). -/
def convicted (S : List (Frame V)) (a : Scope × Nat) : Bool :=
  S.any fun f => f.who == a && proof S f

/-! ## The answer and the offline view -/

/-- One snapshot of the deployment as a cell landed it: each cell's content and source key, and
its fold unit's mark for every `(scope, author)` that wrote the unit, exclusive (review 4, B3:
never only the authors this end held frames of; review 6, F1: the mark the render that wrote the
content left; owner, 2026-12-10, Q4: a plain row's unit carries a mark for each principal's
account scope that wrote it). -/
structure Snap (V : Type) where
  cell : Nat → Cell V
  thru : Scope × Nat → Nat

/-- What an end holds besides frames: the snapshot each cell landed with, and the signed facts it
was told (authors' `rejected` verdicts by digest, the logs' removed authors, each of its scope). -/
structure Known (V : Type) where
  snap : Nat → Snap V
  rejected : Nat → Bool
  removed : Scope × Nat → Bool

/-- Every cell landed from one snapshot, no fact told. -/
def Known.one (s : Snap V) : Known V := ⟨fun _ => s, fun _ => false, fun _ => false⟩

def Known.cell (k : Known V) (c : Nat) : Cell V := (k.snap c).cell c

/-- A frame is decided at a cell by the mark of the snapshot that cell landed with, or by a signed
fact. -/
def Known.decides (k : Known V) (c : Nat) (f : Frame V) : Bool :=
  decide (f.turn < (k.snap c).thru f.who) || k.rejected f.id || k.removed f.who

/-- A source outranks a frame's reset at a cell whose snapshot leaves the frame undecided. -/
def Known.outranks (k : Known V) (f : Frame V) (p : Nat × (Nat × Act V)) : Bool :=
  match p.2.2 with
  | .reset _ => !k.decides p.2.1 f && (match (k.cell p.2.1).floor with
    | some src => decide (f.key p.1 < src)
    | none => false)
  | .sum _ | .count _ _ => false

/-- The record floor (review 4, B4): a placed record its header states is not whole, which some
cell's source outranks, is absorbed at every cell it resets; a whole record stands over its cells'
sources until decided, for the deployment commits it whole. -/
def Known.absorbed (k : Known V) (f : Frame V) : Bool :=
  !f.whole && (ix f.writes 0).any (k.outranks f)

def W.isSum (w : W V) : Bool :=
  match w.act with
  | .sum _ | .count _ _ => true
  | .reset _ => false

/-- The writes a placed frame folds at a cell: all of them, or only its sums once absorbed. -/
def Frame.live (k : Known V) (c : Nat) (f : Frame V) : List (W V) :=
  if k.absorbed f then (f.at c).filter W.isSum else f.at c

/-- The frames an end places at a cell: undecided by its snapshot, unproven, unremoved. Nothing
waits on a reference. -/
def placed (k : Known V) (S : List (Frame V)) (c : Nat) : List (Frame V) :=
  S.filter fun f => !k.decides c f && !cut S f.who f.turn

def writesAt (k : Known V) (c : Nat) (P : List (Frame V)) : List (W V) := P.flatMap (Frame.live k c)

def W.isReset (w : W V) : Bool := !w.isSum

/-- The answer a cell's placed writes fold over: its landed cell, its floor dropped where a placed
whole frame resets it, for the deployment commits a whole record after everything the answer
holds, so its reset stands over the source until decided, whatever its rank (`Cell::standing`). -/
def ground (k : Known V) (S : List (Frame V)) (c : Nat) : Cell V :=
  if (placed k S c).any (fun f => f.whole && (f.at c).any W.isReset) then
    { k.cell c with floor := none }
  else k.cell c

/-- The offline view of a cell: placed writes sorted by rank, folded over the answer. -/
def view (k : Known V) (S : List (Frame V)) (c : Nat) : Cell V :=
  (wsort (writesAt k c (placed k S c))).foldl step (ground k S c)

def Same (S T : List (Frame V)) : Prop := ∀ f, f ∈ S ↔ f ∈ T

theorem any_same {S T : List (Frame V)} (h : Same S T) (p : Frame V → Bool) :
    S.any p = T.any p := by
  apply Bool.eq_iff_iff.mpr
  simp only [List.any_eq_true]
  exact ⟨fun ⟨x, hx, hp⟩ => ⟨x, (h x).1 hx, hp⟩, fun ⟨x, hx, hp⟩ => ⟨x, (h x).2 hx, hp⟩⟩

theorem proof_same {S T : List (Frame V)} (h : Same S T) (f : Frame V) : proof S f = proof T f := by
  unfold proof
  simp only [any_same h]

theorem cut_same {S T : List (Frame V)} (h : Same S T) (a : Scope × Nat) (t : Nat) : cut S a t = cut T a t := by
  unfold cut
  simp only [proof_same h, any_same h]

theorem convicted_same {S T : List (Frame V)} (h : Same S T) (a : Scope × Nat) :
    convicted S a = convicted T a := by
  unfold convicted
  simp only [proof_same h, any_same h]

theorem cut_of {S : List (Frame V)} {f : Frame V} (hf : f ∈ S) (hp : proof S f = true) {t : Nat}
    (ht : f.turn ≤ t) : cut S f.who t = true :=
  List.any_eq_true.2 ⟨f, hf, by simp [hp, ht]⟩

theorem convicted_of {S : List (Frame V)} {f : Frame V} (hf : f ∈ S) (hp : proof S f = true) :
    convicted S f.who = true :=
  List.any_eq_true.2 ⟨f, hf, by simp [hp]⟩

theorem fork_proof {S : List (Frame V)} {f g : Frame V} (hg : g ∈ S) (ha : g.who = f.who)
    (ht : g.turn = f.turn) (hne : g ≠ f) : proof S f = true := by
  have : S.any (fun g => g.who == f.who && g.turn == f.turn && g != f) = true :=
    List.any_eq_true.2 ⟨g, hg, by simp [ha, ht, hne]⟩
  simp [proof, this]

theorem placed_ok {k : Known V} {S : List (Frame V)} {c : Nat} {f : Frame V}
    (hf : f ∈ placed k S c) :
    f ∈ S ∧ k.decides c f = false ∧ cut S f.who f.turn = false := by
  have h := List.mem_filter.1 hf
  simp only [Bool.and_eq_true, Bool.not_eq_true'] at h
  exact ⟨h.1, h.2.1, h.2.2⟩

theorem placed_perm {S T : List (Frame V)} (hs : S.Nodup) (ht : T.Nodup) (h : Same S T)
    (k : Known V) (c : Nat) : (placed k S c).Perm (placed k T c) := by
  have hp : S.Perm T := (List.perm_ext_iff_of_nodup hs ht).2 h
  unfold placed
  have : (fun f : Frame V => !k.decides c f && !cut S f.who f.turn) =
      (fun f => !k.decides c f && !cut T f.who f.turn) := by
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

theorem live_sublist (k : Known V) (c : Nat) (f : Frame V) : (f.live k c).Sublist (f.at c) := by
  unfold Frame.live
  split
  · exact List.filter_sublist
  · exact List.Sublist.refl _

theorem mem_live {k : Known V} {c : Nat} {f : Frame V} {w : W V} (h : w ∈ f.live k c) :
    w ∈ f.at c := (live_sublist k c f).subset h

theorem live_of {k : Known V} {c : Nat} {f : Frame V} (ha : k.absorbed f = false) :
    f.live k c = f.at c := by
  simp [Frame.live, ha]

theorem live_nil {k : Known V} {c : Nat} {f : Frame V} (h : f.at c = []) : f.live k c = [] := by
  unfold Frame.live; split <;> simp [h]

theorem placed_turns {k : Known V} {S : List (Frame V)} {c : Nat} {x y : Frame V}
    (hx : x ∈ placed k S c) (hy : y ∈ S) (hne : x ≠ y) :
    ¬ (x.who = y.who ∧ x.turn = y.turn) := by
  intro ⟨ha, ht⟩
  have hc := cut_of (placed_ok hx).1 (fork_proof hy ha.symm ht.symm (Ne.symm hne))
    (Nat.le_refl _)
  have := (placed_ok hx).2.2
  rw [hc] at this
  cases this

/-- Two frames of one key's scope ordinal and author are one `(scope, author)`. -/
theorem who_ord {x y : Frame V} (h : ¬ (x.who = y.who ∧ x.turn = y.turn)) :
    ¬ (x.scope.ord = y.scope.ord ∧ x.author = y.author ∧ x.turn = y.turn) :=
  fun ⟨h1, h2, h3⟩ => h ⟨by simp [Frame.who, Scope.ord_inj h1, h2], h3⟩

/-- Two placed frames' writes never tie: a tie is one `(scope, author)` at one turn, which
convicts it. -/
theorem placed_distinct {k : Known V} {S : List (Frame V)} (hs : S.Nodup) (c : Nat) :
    Distinct (writesAt k c (placed k S c)) := by
  unfold writesAt Distinct
  rw [List.pairwise_flatMap]
  have hn : (placed k S c).Nodup := List.Pairwise.filter _ hs
  refine ⟨fun f _ => (at_distinct c f).sublist (live_sublist k c f), ?_⟩
  apply hn.imp_of_mem
  intro f g hf hg hne x hx y hy heq
  obtain ⟨i, hxi, -⟩ := mem_at (mem_live hx)
  obtain ⟨j, hyj, -⟩ := mem_at (mem_live hy)
  rw [hxi, hyj] at heq
  simp only [Frame.key, Key.mk.injEq] at heq
  exact who_ord (placed_turns hf (placed_ok hg).1 hne) ⟨heq.1, heq.2.2.2.1, heq.2.2.2.2.1⟩

/-- **Agree.** Two ends holding one answer (each cell's snapshot) and one set of frames, an
equivocator's branches among them, render one value on every
cell, whatever order the frames arrived in. The decided set is each cell's snapshot's and the
signed facts', and a snapshot carries its unit's mark for every author, so neither end's landing,
read or arrival history enters; the record floor is a function of the answer and the frame; the
fold is sorted, so no arrival-order hypothesis is needed, sums and resets alike. -/
theorem agree (k : Known V) (S T : List (Frame V)) (hs : S.Nodup) (ht : T.Nodup)
    (h : Same S T) (c : Nat) : view k S c = view k T c := by
  have hg : ground k S c = ground k T c := by
    unfold ground
    rw [(placed_perm hs ht h k c).any_eq]
  unfold view writesAt
  rw [hg, wsort_perm ((placed_perm hs ht h k c).flatMap_right (Frame.live k c))
    (placed_distinct hs c)]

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

/-! ## A record stands once (docs/spec/sync/peers.yaml, Stands)

A frame's header names its record, `(writer, counter)`, and two authors can frame one: two accounts
may list one device key, under which both write as one writer. `rec` is that name, `none` where a
frame names no record. `placed` alone folds both. The rule: of the held frames of one scope naming
one record that no removal or proof took, the least `(author, turn)` stands, decided or not, and the
others place nothing while it is held. -/

def before (g f : Frame V) : Bool :=
  decide (g.author < f.author ∨ (g.author = f.author ∧ g.turn < f.turn))

def shadowed (rec : Frame V → Option Nat) (k : Known V) (S : List (Frame V)) (f : Frame V) : Bool :=
  (rec f).isSome && S.any fun g =>
    rec g == rec f && g.scope == f.scope && before g f && !k.removed g.who && !cut S g.who g.turn

def placedOnce (rec : Frame V → Option Nat) (k : Known V) (S : List (Frame V)) (c : Nat) :
    List (Frame V) :=
  (placed k S c).filter fun f => !shadowed rec k S f

def groundOnce (rec : Frame V → Option Nat) (k : Known V) (S : List (Frame V)) (c : Nat) : Cell V :=
  if (placedOnce rec k S c).any (fun f => f.whole && (f.at c).any W.isReset) then
    { k.cell c with floor := none }
  else k.cell c

/-- The offline view of a cell with each record folded once. -/
def viewOnce (rec : Frame V → Option Nat) (k : Known V) (S : List (Frame V)) (c : Nat) : Cell V :=
  (wsort (writesAt k c (placedOnce rec k S c))).foldl step (groundOnce rec k S c)

theorem shadowed_same {S T : List (Frame V)} (h : Same S T) (rec : Frame V → Option Nat)
    (k : Known V) (f : Frame V) : shadowed rec k S f = shadowed rec k T f := by
  unfold shadowed
  simp only [cut_same h, any_same h]

theorem flatMap_filter_sublist {α β : Type} (p : α → Bool) (g : α → List β) :
    ∀ l : List α, ((l.filter p).flatMap g).Sublist (l.flatMap g)
  | [] => by simp
  | a :: l => by
    simp only [List.filter_cons]
    split
    · simp only [List.flatMap_cons]
      exact (List.Sublist.refl _).append (flatMap_filter_sublist p g l)
    · rw [List.flatMap_cons]
      exact (flatMap_filter_sublist p g l).trans (List.sublist_append_right _ _)

/-- **Once, order free.** Two ends holding the same frames render one value, in any arrival order,
whichever of two frames of one record came first. -/
theorem once_agree (rec : Frame V → Option Nat) (k : Known V) (S T : List (Frame V))
    (hs : S.Nodup) (ht : T.Nodup) (h : Same S T) (c : Nat) :
    viewOnce rec k S c = viewOnce rec k T c := by
  have hfun : (fun f : Frame V => !shadowed rec k S f) = fun f => !shadowed rec k T f := by
    funext f; rw [shadowed_same h]
  have hp : (placedOnce rec k S c).Perm (placedOnce rec k T c) := by
    unfold placedOnce; rw [hfun]; exact (placed_perm hs ht h k c).filter _
  have hg : groundOnce rec k S c = groundOnce rec k T c := by
    unfold groundOnce; rw [hp.any_eq]
  have hd : Distinct (writesAt k c (placedOnce rec k S c)) :=
    (placed_distinct hs c).sublist (flatMap_filter_sublist _ _ _)
  unfold viewOnce writesAt at *
  rw [hg, wsort_perm (hp.flatMap_right (Frame.live k c)) hd]

/-- **A record stands once.** Of the frames a cell places, no two of one scope name one record. -/
theorem stands_once (rec : Frame V → Option Nat) (k : Known V) (S : List (Frame V)) (c : Nat)
    (x y : Frame V) (hx : x ∈ placedOnce rec k S c) (hy : y ∈ placedOnce rec k S c)
    (hs : x.scope = y.scope) (hr : rec x = rec y) (hn : (rec x).isSome = true) : x = y := by
  apply Classical.byContradiction
  intro hne
  have hx' := List.mem_filter.1 hx
  have hy' := List.mem_filter.1 hy
  have shadows : ∀ g f : Frame V, g ∈ placed k S c → g.scope = f.scope → rec g = rec f →
      (rec f).isSome = true → before g f = true → shadowed rec k S f = true := by
    intro g f hg hsc hrec hsome hb
    have ok := placed_ok hg
    have hrm : k.removed g.who = false := by
      have := ok.2.1
      simp only [Known.decides, Bool.or_eq_false_iff] at this
      exact this.2
    simp only [shadowed, hsome, Bool.true_and, List.any_eq_true]
    exact ⟨g, ok.1, by simp [hrec, hsc, hb, hrm, ok.2.2]⟩
  have hturn := placed_turns hx'.1 (placed_ok hy'.1).1 hne
  have order : before x y = true ∨ before y x = true := by
    simp only [before, decide_eq_true_eq]
    by_cases ha : x.author = y.author
    · have : x.turn ≠ y.turn := fun ht => hturn ⟨by simp [Frame.who, hs, ha], ht⟩
      omega
    · omega
  rcases order with h | h
  · have := shadows x y hx'.1 hs hr (hr ▸ hn) h
    simp [this] at hy'
  · have := shadows y x hy'.1 hs.symm hr.symm hn h
    simp [this] at hx'

/-- **No record, no change.** Frames naming no record fold as before, so every law above holds. -/
theorem once_unrecorded (rec : Frame V → Option Nat) (k : Known V) (S : List (Frame V)) (c : Nat)
    (h : ∀ f ∈ S, rec f = none) : viewOnce rec k S c = view k S c := by
  have : placedOnce rec k S c = placed k S c := by
    unfold placedOnce
    rw [List.filter_eq_self]
    intro f hf
    simp [shadowed, h f (placed_ok hf).1]
  unfold viewOnce view groundOnce ground
  rw [this]

/-- One record, `+5`, framed by authors 4 and 7, and a later record of author 4. -/
def on4 : Frame Nat := ⟨r0, 4, 0, 601, 0, [], [(0, .sum 5)], true⟩
def on7 : Frame Nat := ⟨r0, 7, 0, 602, 0, [], [(0, .sum 5)], true⟩
def on4' : Frame Nat := ⟨r0, 4, 0, 603, 0, [], [(0, .sum 1)], true⟩
def onRec (f : Frame Nat) : Option Nat := if f.id == 601 || f.id == 602 then some 1 else none
def onZero : Known Nat := Known.one ⟨fun _ => ⟨.count 0, none⟩, fun _ => 0⟩

/-- **The rule without records runs it twice.** -/
theorem today_runs_twice : (view onZero [on4, on7] 0).content = .count 10 := by decide

theorem record_once :
    (viewOnce onRec onZero [on4, on7] 0).content = .count 5 ∧
      viewOnce onRec onZero [on4, on7] 0 = viewOnce onRec onZero [on7, on4] 0 ∧
      placedOnce onRec onZero [on7, on4] 0 = [on4] := by
  decide

/-- The standing frame's author removed: the other stands. -/
theorem stander_removed :
    let k : Known Nat := { onZero with removed := fun a => a == on4.who }
    (viewOnce onRec k [on4, on7] 0).content = .count 5 ∧
      placedOnce onRec k [on7, on4] 0 = [on7] := by
  decide

/-- The standing frame's chain cut by a fork at its turn: the other stands. -/
theorem stander_cut :
    (viewOnce onRec onZero [on4, on7, on4'] 0).content = .count 5 ∧
      placedOnce onRec onZero [on4', on7, on4] 0 = [on7] := by
  decide

/-- The deployment took the standing frame's push: the cell lands its value, and the other stays
out. -/
theorem stander_decided :
    let k : Known Nat := Known.one ⟨fun _ => ⟨.count 5, none⟩, fun a => if a == on4.who then 1 else 0⟩
    (viewOnce onRec k [on4, on7] 0).content = .count 5 := by
  decide

/-- The residual: had it taken the greater frame's push, the lesser adds over the landed value
until its own author's mark passes it, as it did before. -/
theorem greater_decided_adds :
    let k : Known Nat := Known.one ⟨fun _ => ⟨.count 5, none⟩, fun a => if a == on7.who then 1 else 0⟩
    (viewOnce onRec k [on4, on7] 0).content = .count 10 := by
  decide

/-! ## The residual: different answers -/

/-- **Holds the answer.** An end whose answer decides, at a cell, every frame it holds renders the
answer there. -/
theorem holds_answer (k : Known V) (S : List (Frame V)) (c : Nat)
    (h : ∀ f ∈ S, k.decides c f = true) : view k S c = k.cell c := by
  have : placed k S c = [] := by
    unfold placed
    rw [List.filter_eq_nil_iff]
    intro f hf
    simp [h f hf]
  simp [view, ground, this, writesAt, wsort]

/-- No answer: nothing decided, nothing landed. -/
def none0 : Known Nat := Known.one ⟨fun _ => {}, fun _ => 0⟩

def c9 : Frame Nat := ⟨r0, 9, 0, 40, 0, [], [(0, .reset (.val 1))], false⟩
def c2 : Frame Nat := ⟨r0, 7, 0, 50, 0, [], [(0, .reset (.val 2))], false⟩

/-- World 1: the deployment committed `c9`, then `c2`; both authors decided through turn 0. -/
def w1 : Known Nat :=
  Known.one ⟨fun _ => ⟨.val 2, some (c2.key 0)⟩, fun a => if a.2 == 9 || a.2 == 7 then 1 else 0⟩
/-- World 2: the deployment committed `c2`, then `c9`. -/
def w2 : Known Nat :=
  Known.one ⟨fun _ => ⟨.val 1, some (c9.key 0)⟩, fun a => if a.2 == 9 || a.2 == 7 then 1 else 0⟩

/-- **Answers split.** A holds the answer, B none; both hold `c9` and `c2`, concurrent. A renders
the answer (`holds_answer`), which differs between the two commit orders. B's input is the same in
both worlds, so whatever rule B renders by, it differs from A in one of them: under design A,
agreement across different answers is impossible, not a defect of the rank. -/
theorem answers_split (renderB : List (Frame Nat) → Content Nat) :
    (view w1 [c9, c2] 0).content ≠ renderB [c9, c2] ∨
      (view w2 [c9, c2] 0).content ≠ renderB [c9, c2] := by
  have h1 : (view w1 [c9, c2] 0).content = .val 2 := by
    rw [holds_answer w1 _ 0 (by decide)]; rfl
  have h2 : (view w2 [c9, c2] 0).content = .val 1 := by
    rw [holds_answer w2 _ 0 (by decide)]; rfl
  rw [h1, h2]
  by_cases hb : renderB [c9, c2] = .val 2
  · right; rw [hb]; decide
  · left; exact fun e => hb e.symm

/-! ## Rank: what a reference buys -/

theorem key_lt_of_prefix {f g : Frame V} (hs : g.scope = f.scope) (i j : Nat)
    (h : g.rem < f.rem ∨ (g.rem = f.rem ∧ g.depth < f.depth)) : g.key i < f.key j := by
  show Key.lt _ _
  simp only [Key.lt, Frame.key]
  rw [hs]
  omega

theorem named_deeper (f g : Frame V) (r : Ref) (hr : r ∈ f.refs) (ht : r.true g)
    (he : g.rem = f.rem) : g.depth < f.depth := by
  have h1 : r.eff f.rem ≤ maxL (f.refs.map (Ref.eff f.rem)) :=
    le_maxL (List.mem_map.mpr ⟨r, hr, rfl⟩)
  have h2 : r.eff f.rem = g.depth := by
    rw [ht]; simp [Ref.eff, Frame.ref, he]
  have hf : f.depth = 1 + maxL (f.refs.map (Ref.eff f.rem)) := rfl
  omega

/-- A well-formed frame names no frame of a later removal count than its own anchor. -/
theorem refs_rem_le {f : Frame V} (hw : f.malformed = false) : ∀ r ∈ f.refs, r.rem ≤ f.rem := by
  intro r hr
  simp only [Frame.malformed, Bool.or_eq_false_iff] at hw
  have h := List.any_eq_false.1 hw.1.2 r hr
  simp only [decide_eq_true_eq] at h
  omega

/-- **Named above.** A well-formed frame stands above every frame it truly names, at every end and
in every arrival order: in one removal count by depth, across a `Remove` by the count. The count
rides the reference, so its namer needs no header to state it (review 4, B2). -/
theorem named_above (f g : Frame V) (r : Ref) (hr : r ∈ f.refs) (ht : r.true g) (hs : g.scope = f.scope)
    (hw : f.malformed = false) (i j : Nat) : g.key i < f.key j := by
  apply key_lt_of_prefix hs
  have hle : g.rem ≤ f.rem := by
    have := refs_rem_le hw r hr
    rw [ht] at this; exact this
  by_cases he : g.rem = f.rem
  · exact Or.inr ⟨he, named_deeper f g r hr ht he⟩
  · left; omega

/-- **Knew above.** An honest author names, as its top, the deepest frame of its removal count it
knew (placed, its own, or an answer's source, whose reference carries its count): its write
outranks every frame it knew, so a write made after another's never ranks below it. -/
theorem knew_above (f top : Frame V) (knew : List (Frame V)) (r : Ref) (hr : r ∈ f.refs)
    (ht : r.true top) (htop : top.rem = f.rem) (hs : ∀ g ∈ knew, g.scope = f.scope)
    (hdeep : ∀ g ∈ knew, g.rem < f.rem ∨ (g.rem = f.rem ∧ g.depth ≤ top.depth)) :
    ∀ g ∈ knew, ∀ i j, g.key i < f.key j := by
  intro g hg i j
  have hd := named_deeper f top r hr ht htop
  apply key_lt_of_prefix (hs g hg)
  rcases hdeep g hg with h | ⟨h1, h2⟩
  · exact Or.inl h
  · exact Or.inr ⟨h1, by omega⟩

/-- **Removal restarts.** A frame anchored after a `Remove` outranks every frame anchored before it,
whatever depth those reached, and one naming only frames before it starts at depth 1: an inflated
depth ends at the liar's removal. -/
theorem removal_restarts (f g : Frame V) (hs : g.scope = f.scope) (h : g.rem < f.rem) (i j : Nat) :
    g.key i < f.key j ∧ ((∀ r ∈ f.refs, r.rem ≠ f.rem) → f.depth = 1) := by
  refine ⟨key_lt_of_prefix hs i j (Or.inl h), fun hall => ?_⟩
  have : maxL (f.refs.map (Ref.eff f.rem)) = 0 := by
    apply Nat.le_antisymm _ (Nat.zero_le _)
    apply maxL_le
    intro x hx
    obtain ⟨r, hr, rfl⟩ := List.mem_map.1 hx
    simp [Ref.eff, hall r hr]
  simp [Frame.depth, this]

/-! ## The check -/

theorem proof_cuts (k : Known V) (S : List (Frame V)) (f : Frame V) (hf : f ∈ S)
    (hp : proof S f = true) :
    convicted S f.who = true ∧ ∀ h ∈ S, h.who = f.who →
      f.turn ≤ h.turn → ∀ c, h ∉ placed k S c := by
  refine ⟨convicted_of hf hp, fun h _ ha ht c hpl => ?_⟩
  have := (placed_ok hpl).2.2
  rw [ha, cut_of hf hp ht] at this
  cases this

/-- **Lie convicts.** An end holding a frame and a header it names by digest, where the reference
is not that header's own, convicts the device, and the chain's frames from that turn on leave, at
this end and at every end the two headers reach: a proof needing no one's word. -/
theorem lie_convicts (k : Known V) (S : List (Frame V)) (f g : Frame V) (r : Ref) (hf : f ∈ S)
    (hg : g ∈ S) (hr : r ∈ f.refs) (hid : r.id = g.id) (hn : ¬ r.true g) :
    convicted S f.who = true ∧ ∀ h ∈ S, h.who = f.who →
      f.turn ≤ h.turn → ∀ c, h ∉ placed k S c := by
  apply proof_cuts k S f hf
  have : f.refs.any (fun r => S.any fun g => r.id == g.id && !decide (r.true g)) = true :=
    List.any_eq_true.2 ⟨r, hr, List.any_eq_true.2 ⟨g, hg, by simp [hid, hn]⟩⟩
  simp [proof, this]

/-- **Malformed convicts.** A header past the bound, with more than two references, naming its own
chain other than its previous turn, naming a later removal count than its anchor, or stating its
record is not whole over a body that writes a count, is a proof by itself. -/
theorem malformed_convicts (k : Known V) (S : List (Frame V)) (f : Frame V) (hf : f ∈ S)
    (hm : f.malformed = true) :
    convicted S f.who = true ∧ ∀ h ∈ S, h.who = f.who →
      f.turn ≤ h.turn → ∀ c, h ∉ placed k S c :=
  proof_cuts k S f hf (by simp [proof, hm])

/-- **Unwhole convicts.** A header stating its record is not whole, so that the record floor could
absorb it, over a body that writes a count, which the deployment commits whole, convicts. -/
theorem unwhole_convicts (k : Known V) (S : List (Frame V)) (f : Frame V) (hf : f ∈ S)
    (hw : f.whole = false) (hc : f.counts = true) : convicted S f.who = true :=
  (malformed_convicts k S f hf (by simp [Frame.malformed, hw, hc])).1

/-- The reserved room author of a synthesized source, the deployment's reference to a write no
room frame made: no member's room author, whose places start at 1 (review 5, N3). -/
def synth : Nat := 0

/-- An honest author: one frame a turn, every reference a sent header's own (copied from the
header or from the answer's source) or a synthesized source, whose digest, under a domain of its
own, is no frame's, and no malformed header. Its room frames go only once durable, and no other
store holds its device key, so a cut or a restore makes no second frame at a turn. -/
def Honest (sent : List (Frame V)) (a : Scope × Nat) : Prop :=
  (∀ f ∈ sent, ∀ g ∈ sent, f.who = a → g.who = a → f.turn = g.turn → f = g) ∧
  (∀ f ∈ sent, f.who = a → ∀ r ∈ f.refs,
    (∃ g ∈ sent, r.true g) ∨ (r.author = synth ∧ ∀ g ∈ sent, g.id ≠ r.id)) ∧
  (∀ f ∈ sent, f.who = a → f.malformed = false)

/-- Collision resistance: two frames held with one digest are one frame. -/
def Inj (S : List (Frame V)) : Prop := ∀ f ∈ S, ∀ g ∈ S, f.id = g.id → f = g

/-- **Honest unconvicted.** An end holds only frames their authors signed, so an honest author is
convicted nowhere, whatever the other members send: no fork, no reference a held header refutes,
no malformed header. An answer-only source is copied with its removal count, so the reference is
the header's own (review 4, B2), and a synthesized source names no frame's digest (review 5,
N3). -/
theorem honest_unconvicted (sent S : List (Frame V)) (a : Scope × Nat) (hsub : ∀ f ∈ S, f ∈ sent)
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
  · rcases h2 f (hsub f hf) hfa r hr with ⟨g0, hg0, ht⟩ | ⟨-, hs⟩
    · have hid0 : g0.id = g.id := by
        have : r.id = g0.id := by rw [ht]; rfl
        rw [← this, hid]
      have : g0 = g := hi g0 hg0 g (hsub g hg) hid0
      exact hn (this ▸ ht)
    · exact hs g (hsub g hg) hid.symm

/-- **Suffix stays** (L05). A fork at turn 1 of author 4's chain convicts it; its turn-0 frame, one
copy at every end, stays placed, and both turn-1 branches leave, once, never swapped. -/
def s0 : Frame Nat := ⟨r0, 4, 0, 81, 0, [], [(0, .reset (.val 1))], false⟩
def s1a : Frame Nat := ⟨r0, 4, 1, 82, 0, [s0.ref], [(1, .reset (.val 2))], false⟩
def s1b : Frame Nat := ⟨r0, 4, 1, 83, 0, [s0.ref], [(1, .reset (.val 3))], false⟩

theorem suffix_stays :
    convicted [s0, s1a, s1b] (r0, 4) = true ∧ placed none0 [s0, s1a, s1b] 0 = [s0] ∧
      placed none0 [s1b, s0, s1a] 0 = [s0] := by
  decide

/-! ## One chain an author (review 5; owner, 2026-12-06)

A room chain is one room author's frames. A store sends a room frame only once its fence holds it,
so a cut takes back no frame another end holds; no two stores share a device key; and a restored
or copied store holds none, so it is a new device and a new author. What is left at one author's
turn is one device running twice, which convicts. -/

def c1 : Frame Nat := ⟨r0, 1, 0, 10, 0, [], [(0, .reset (.val 1))], false⟩

/-- Two stores sharing one device key (revision 5's app and share extension) would write two
frames at one author's turn: a fork. So the device slot is named by its store, and no two stores
share a key (keys.yaml, Slot). A memory clone resumed twice is the same pair, and convicts. -/
def chA : Frame Nat := ⟨r0, 4, 6, 201, 0, [c1.ref], [(0, .reset (.val 1))], false⟩
def chB : Frame Nat := ⟨r0, 4, 6, 202, 0, [c1.ref], [(0, .reset (.val 2))], false⟩

theorem shared_key_forks :
    convicted [c1, chA, chB] (r0, 4) = true ∧ placed none0 [c1, chA, chB] 0 = [c1] := by
  decide

/-- A store restored from a backup taken after `o0`: the original goes on (`o1`, `o2`); the
restore holds no device key, opens as a new device unlocked by the recovery key, and writes as a
new author, 5, whose first frame names `o0`, the last frame it holds of the device before. -/
def o0 : Frame Nat := ⟨r0, 4, 0, 20, 0, [], [(0, .reset (.val 1))], false⟩
def o1 : Frame Nat := ⟨r0, 4, 1, 21, 0, [o0.ref], [(0, .reset (.val 2))], false⟩
def o2 : Frame Nat := ⟨r0, 4, 2, 22, 0, [o1.ref], [(0, .reset (.val 3))], false⟩
def rs0 : Frame Nat := ⟨r0, 5, 0, 23, 0, [o0.ref], [(0, .reset (.val 9))], false⟩

/-- **Restore is a new device.** Nothing convicts either device, both render alike in any arrival
order, and the original's later write, deeper, outranks the restore's first: what the backup
lacked ranks by its own depth. -/
theorem restore_new_device :
    convicted [o0, o1, o2, rs0] (r0, 4) = false ∧ convicted [o0, o1, o2, rs0] (r0, 5) = false ∧
      rs0.malformed = false ∧ rs0.key 0 < o2.key 0 ∧
      view none0 [o0, o1, o2, rs0] 0 = view none0 [rs0, o2, o1, o0] 0 ∧
      (view none0 [o0, o1, o2, rs0] 0).content = .val 3 := by
  decide

/-- A frame whose `top` is a synthesized source (the deployment's reference to a write no room
frame made, author `synth`), held beside every frame: no proof (review 5, N3). -/
def sy : Frame Nat := ⟨r0, 2, 0, 24, 0, [⟨synth, 7, 777, 0, 3⟩], [(0, .reset (.val 4))], false⟩

theorem synth_unconvicted : convicted [c1, sy] (r0, 2) = false ∧ sy.malformed = false ∧ sy.depth = 4 := by
  decide

/-! ## The bound -/

/-- **Honest bounded.** A frame whose references each count below `B` in its removal count (an
honest end names no frame of its count at or past it) is not past the bound: honest depth never
passes `B`, and the u64 never fills. -/
theorem honest_bounded (f : Frame V) (h : ∀ r ∈ f.refs, r.eff f.rem < B) : ¬ B < f.depth := by
  have : maxL (f.refs.map (Ref.eff f.rem)) ≤ B - 1 := maxL_le (fun x hx => by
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

/-- Checked: every reference of every frame held is a held header's own. -/
def Checked (S : List (Frame V)) : Prop := ∀ f ∈ S, ∀ r ∈ f.refs, ∃ g ∈ S, r.true g

theorem depth_counted (S : List (Frame V)) (hc : Checked S) :
    ∀ n, ∀ f ∈ S, f.depth = n → n ≤ (S.filter (fun h => decide (h.depth ≤ n))).length := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro f hf hn
    have base : n = 1 → n ≤ (S.filter (fun h => decide (h.depth ≤ n))).length := by
      intro h1
      subst h1
      have : f ∈ S.filter (fun h => decide (h.depth ≤ 1)) := List.mem_filter.2 ⟨hf, by simp [hn]⟩
      exact List.length_pos_of_mem this
    rcases maxL_mem (f.refs.map (Ref.eff f.rem)) with hm | hm
    · exact base (by rw [← hn]; simp [Frame.depth, hm])
    · obtain ⟨r, hr, hrd⟩ := List.mem_map.1 hm
      have hdep : f.depth = 1 + r.eff f.rem := by simp [Frame.depth, hrd]
      by_cases he : r.rem = f.rem
      · obtain ⟨g, hg, ht⟩ := hc f hf r hr
        have hgd : r.eff f.rem = g.depth := by simp only [Ref.eff, he, ite_true]; rw [ht]; rfl
        have hgn : g.depth < n := by omega
        have ihg := ih g.depth hgn g hg rfl
        have hlt := count_lt S (fun h => decide (h.depth ≤ g.depth)) (fun h => decide (h.depth ≤ n))
          (fun x _ hx => by simp only [decide_eq_true_eq] at hx ⊢; omega)
          ⟨f, hf, by simp [hn], by simp only [decide_eq_false_iff_not]; omega⟩
        omega
      · exact base (by simp [Ref.eff, he] at hdep; omega)

/-- **Checked depth bounded.** Where every reference of every frame an end holds is checked
against a held header, no depth passes the number of frames held: a depth is a chain of real,
signed frames, one a level. So a depth past `B` needs `B` signed frames or a reference no end
holds the header of (`capped_window`). -/
theorem checked_depth_bounded (S : List (Frame V)) (hc : Checked S) (f : Frame V) (hf : f ∈ S) :
    f.depth ≤ S.length :=
  Nat.le_trans (depth_counted S hc f.depth f hf rfl) (List.length_filter_le _ _)

/-- A frame `f` whose reference to `g` is unchecked: no end holds a header it is true of. -/
def liarL : Frame Nat := ⟨r0, 3, 0, 70, 0, [⟨5, 0, 999, 0, B - 2⟩], [(1, .reset (.val 7))], false⟩
/-- Honest `h1` named the liar's frame, the deepest it knew below `B`: depth `B`. -/
def h1 : Frame Nat := ⟨r0, 11, 0, 71, 0, [liarL.ref], [(0, .reset (.val 1))], false⟩
/-- Honest `h2` knew `h1`, but `h1`'s depth is `B`, which no honest end names. -/
def h2 : Frame Nat := ⟨r0, 10, 0, 72, 0, [liarL.ref], [(0, .reset (.val 2))], false⟩
/-- After the liar's removal, `h3` (anchored past the `Remove`, its chain's next turn) names `h2`
and `h1` across it: their references carry count 0, which counts 0 in count 1. -/
def h3 : Frame Nat := ⟨r0, 10, 1, 73, 1, [h2.ref, h1.ref], [(0, .reset (.val 3))], false⟩

/-- **Capped window.** The stated residual of the bound. A reference no end holds the header of is
its author's word: a liar can carry a depth just below `B`, and an honest frame that names it
reaches `B`, which no honest frame names. So `h2`, written after its author knew `h1`, ranks below
`h1` until the liar is removed; no end is convicted, nothing is lost, and online the commit order
rules. The removal restarts the rank space: `h3` outranks both at depth 1. A depth past `B` itself
is a proof (`malformed_convicts`). Its scope is the room's (review 4, N1): every honest frame that
knows the liar's frame sits at `B` and orders by author id among the others there. -/
theorem capped_window :
    h1.depth = B ∧ h1.malformed = false ∧ h2.key 0 < h1.key 0 ∧
      convicted [liarL, h1, h2] (r0, 3) = false ∧
      (view none0 [liarL, h1, h2] 0).content = .val 1 ∧
      h3.depth = 1 ∧ h3.malformed = false ∧ (view none0 [liarL, h1, h2, h3] 0).content = .val 3 := by
  decide

/-- The reference of greatest depth an end holds whose header it does not hold, which the `peers`
report names (peers.yaml, Observed; review 4, N1): the one way an application sees the window. -/
def deepestUnheld (S : List (Frame V)) : Option Ref :=
  (S.flatMap (·.refs)).foldl (fun acc r =>
    if S.any (·.id == r.id) then acc else match acc with
      | some a => if a.d < r.d then some r else acc
      | none => some r) none

/-- Whom the `peers` report blames for the deepest unheld reference (review 5, N2): the reference's
own author where an answer carried it as a cell's source, for the deployment holds the header that
author signed; else the author of the first held frame carrying it, which, honest, streams the
referent before its own frame (peers.yaml, Forked). The named member may be one step from the liar:
once the referent's header arrives, the next unheld reference below it is the deepest. -/
def blamed (k : Known V) (cells : List Nat) (S : List (Frame V)) : Option Nat :=
  match deepestUnheld S with
  | none => none
  | some r =>
    if cells.any (fun c => match (k.cell c).floor with
        | some f => f.rem == r.rem && f.dep == r.d && f.author == r.author && f.turn == r.turn
        | none => false)
    then some r.author
    else (S.find? (fun f => f.refs.contains r)).map (·.author)

theorem capped_shown :
    deepestUnheld [liarL, h1, h2] = some ⟨5, 0, 999, 0, B - 2⟩ ∧
      blamed none0 [0, 1] [liarL, h1, h2] = some 3 := by
  decide

/-- Review 5's Q6: the liar's `lF` names a fabricated reference and is pushed; the deployment
holds its header and gives its reference as cell 1's source. Bob copies that source as his `top`,
honestly. An end holding Bob's frame and the answer, not `lF`'s header, blames `lF`'s author, not
Bob. -/
def lF : Frame Nat := ⟨r0, 3, 0, 90, 0, [⟨5, 0, 999, 0, B - 2⟩], [(1, .reset (.val 7))], false⟩
def bobF : Frame Nat := ⟨r0, 2, 0, 91, 0, [lF.ref], [(0, .reset (.val 1))], false⟩
def ansL : Known Nat :=
  Known.one ⟨fun c => if c == 1 then ⟨.val 7, some (lF.key 0)⟩ else {}, fun _ => 0⟩

/-- **Blames the source's author** (review 5, N2). -/
theorem blames_source_author :
    deepestUnheld [bobF] = some lF.ref ∧ convicted [bobF] (r0, 2) = false ∧
      blamed ansL [0, 1] [bobF] = some 3 ∧ blamed none0 [0, 1] [bobF] = some 2 := by
  decide

/-! ## The fold mark rides the row (review 6, F1, F3)

Each fold unit of a row, its plain fields, which its push renders, or one collaborative field,
which its fold renders, keeps beside its cells' sources one mark a room author: one past the
greatest turn of that author's records its render took in, applied or refused, 0 for none
(exclusive, as `Known.decides` reads it). The transaction that renders the unit writes the mark, so
a cell's content and its mark are functions of one set of folded records, landed in one snapshot:
no cursor, no subscription of its own, no document the render does not already write. A deferred
record's push leaves the mark where it was, and the settle that renders it moves both together, so
a committed, unrendered `+1` stays undecided and still adds (`s1_fold_lag_hides` negated). -/

/-- The mark of a unit whose render took in `D`. -/
def mark (D : List (Frame V)) (a : Scope × Nat) : Nat := maxL ((D.filter (·.who == a)).map (·.turn + 1))

/-- A unit's render takes each author's records in turn order, for a store pushes them in order and
a unit folds its log in the order of its pushes: of the frames `U` that write the unit, one is folded
exactly when its turn is below its author's mark. -/
def InOrder (U D : List (Frame V)) : Prop := ∀ f ∈ U, f ∈ D ↔ f.turn < mark D f.who

theorem maxL_cons (x : Nat) (l : List Nat) : maxL (x :: l) = max x (maxL l) := by
  apply Nat.le_antisymm
  · apply maxL_le
    intro y hy
    rcases List.mem_cons.1 hy with rfl | hy
    · exact Nat.le_max_left _ _
    · exact Nat.le_trans (le_maxL hy) (Nat.le_max_right _ _)
  · exact Nat.max_le.2 ⟨le_maxL (by simp), maxL_le fun y hy => le_maxL (List.mem_cons_of_mem _ hy)⟩

theorem mark_cons (f : Frame V) (D : List (Frame V)) (a : Scope × Nat) :
    mark (f :: D) a = if f.who = a then max (f.turn + 1) (mark D a) else mark D a := by
  unfold mark
  by_cases h : f.who = a
  · simp [h, maxL_cons]
  · simp [h]

theorem lt_mark {D : List (Frame V)} {g : Frame V} (hg : g ∈ D) : g.turn < mark D g.who :=
  Nat.lt_of_lt_of_le (Nat.lt_succ_self _)
    (le_maxL (List.mem_map.2 ⟨g, List.mem_filter.2 ⟨hg, by simp⟩, rfl⟩))

/-- **Fold in order.** Rendering the next record of an author, every earlier one of its that writes
the unit already folded, keeps the mark exact: the deployment's fold needs no other state. -/
theorem fold_in_order (U D : List (Frame V)) (f : Frame V) (ho : InOrder U D) (hf : f ∈ U)
    (hone : ∀ g ∈ U, g.who = f.who → g.turn = f.turn → g = f)
    (hprev : ∀ g ∈ U, g.who = f.who → g.turn < f.turn → g ∈ D) : InOrder U (f :: D) := by
  intro g hg
  rw [mark_cons]
  by_cases ha : f.who = g.who
  · simp only [ha, ite_true, List.mem_cons]
    constructor
    · rintro (rfl | h)
      · omega
      · have := lt_mark h; omega
    · intro h
      by_cases hm : g.turn < mark D g.who
      · exact Or.inr ((ho g hg).2 hm)
      · have hle : g.turn ≤ f.turn := by omega
        rcases Nat.lt_or_eq_of_le hle with hl | he
        · exact Or.inr (hprev g hg ha.symm hl)
        · exact Or.inl (hone g hg ha.symm he)
  · simp only [ha, ite_false, List.mem_cons]
    constructor
    · rintro (rfl | h)
      · exact absurd rfl ha
      · exact (ho g hg).1 h
    · exact fun h => Or.inr ((ho g hg).2 h)

/-- What a sum adds; a reset, nothing. -/
def W.d (w : W V) : Int :=
  match w.act with
  | .sum d | .count _ d => d
  | .reset _ => 0

/-- The sums frames write at a cell, each frame once. -/
def tot (c : Nat) (P : List (Frame V)) : Int := (P.map fun f => ((f.at c).map W.d).sum).sum

theorem perm_sum {l m : List Int} (h : l.Perm m) : l.sum = m.sum := by
  induction h with
  | nil => rfl
  | cons x _ ih => simp [ih]
  | swap x y l => simp only [List.sum_cons]; omega
  | trans _ _ ih1 ih2 => exact ih1.trans ih2

theorem fold_sums : ∀ (l : List (W V)) (s : Cell V) (x : Int), s.content = .count x →
    (∀ w ∈ l, w.isSum = true) → (l.foldl step s).content = .count (x + (l.map W.d).sum)
  | [], s, x, h, _ => by simp [h]
  | w :: ws, s, x, h, hw => by
    have hs := hw w (by simp)
    cases ha : w.act with
    | reset c => simp [W.isSum, ha] at hs
    | sum d =>
      have hstep : (step s w).content = .count (x + d) := by
        simp [step, ha, h, Content.add]
      simp only [List.foldl_cons, List.map_cons, List.sum_cons]
      rw [fold_sums ws _ _ hstep (fun y hy => hw y (by simp [hy]))]
      simp only [W.d, ha, Content.count.injEq]
      omega
    | count g d =>
      have hstep : (step s w).content = .count (x + d) := by
        simp [step, ha, h, Content.add]
      simp only [List.foldl_cons, List.map_cons, List.sum_cons]
      rw [fold_sums ws _ _ hstep (fun y hy => hw y (by simp [hy]))]
      simp only [W.d, ha, Content.count.injEq]
      omega

theorem tot_flat (k : Known V) (c : Nat) : ∀ (P : List (Frame V)),
    (∀ f ∈ P, ∀ w ∈ f.at c, w.isSum = true) → ((writesAt k c P).map W.d).sum = tot c P
  | [], _ => by simp [writesAt, tot]
  | f :: P, h => by
    have hl : f.live k c = f.at c := by
      unfold Frame.live
      split
      · exact List.filter_eq_self.2 (h f (by simp))
      · rfl
    have ih := tot_flat k c P (fun g hg => h g (by simp [hg]))
    simp only [writesAt, tot] at ih ⊢
    simp only [List.flatMap_cons, List.map_append, List.sum_append, hl, List.map_cons,
      List.sum_cons, ih]

/-- The snapshot a unit's render leaves: its content, the base and every folded sum, and its mark,
both of one `D`. -/
def folded (base : Int) (fl : Option Key) (D : List (Frame V)) : Snap V :=
  ⟨fun _ => ⟨.count (base + tot 0 D), fl⟩, mark D⟩

theorem placed_mark (U D S : List (Frame V)) (c : Nat) (s : Snap V) (hm : s.thru = mark D)
    (hSU : ∀ f ∈ S, f ∈ U) (ho : InOrder U D) (hcut : ∀ f ∈ S, cut S f.who f.turn = false) :
    placed (Known.one s) S c = S.filter (fun f => !decide (f ∈ D)) := by
  unfold placed
  apply List.filter_congr
  intro f hf
  simp [Known.decides, Known.one, hm, hcut f hf, (ho f (hSU f hf)).symm]

/-- **Counters exact** (review 6, F1, F3). A counter cell landed with its unit's mark shows, offline,
every record the unit folded once, in its content, and every frame the end holds that the unit did
not fold once, over it: none hidden, none counted twice, whatever the end landed before and in
whatever order its frames came. The theorem's only premise on the deployment is that a unit folds
each author's records in turn order (`InOrder`, kept by `fold_in_order`). -/
theorem counter_exact (U D S : List (Frame V)) (base : Int) (fl : Option Key)
    (hSU : ∀ f ∈ S, f ∈ U) (ho : InOrder U D) (hsum : ∀ f ∈ S, ∀ w ∈ f.at 0, w.isSum = true)
    (hcut : ∀ f ∈ S, cut S f.who f.turn = false) :
    (view (Known.one (folded base fl D)) S 0).content =
      .count (base + tot 0 D + tot 0 (S.filter (fun f => !decide (f ∈ D)))) := by
  have hg : ground (Known.one (folded base fl D)) S 0 = (Known.one (folded base fl D)).cell 0 := by
    unfold ground
    rw [if_neg]
    simp only [List.any_eq_true, Bool.and_eq_true, not_exists, not_and]
    intro f hf _ w hw
    simp [W.isReset, hsum f (List.mem_filter.1 hf).1 w hw]
  unfold view
  rw [hg]
  rw [placed_mark U D S 0 _ rfl hSU ho hcut]
  have hP : ∀ f ∈ S.filter (fun f => !decide (f ∈ D)), ∀ w ∈ f.at 0, w.isSum = true :=
    fun f hf => hsum f (List.mem_filter.1 hf).1
  have hall : ∀ w ∈ wsort (writesAt (Known.one (folded base fl D)) 0
      (S.filter (fun f => !decide (f ∈ D)))), w.isSum = true := by
    intro w hw
    obtain ⟨f, hf, hwf⟩ := List.mem_flatMap.1 ((perm_wsort _).subset hw)
    exact hP f hf w (mem_live hwf)
  rw [fold_sums _ _ (base + tot 0 D) rfl hall, perm_sum ((perm_wsort _).map W.d),
    tot_flat _ 0 _ hP]

/-! ## Moved here from the probes (review 6, N7) -/

/-- Review 4, P2: `cOld` was written before a `Remove` (count 0, depth 50) and committed after it;
`cNew` is the world where it is in count 1. The 56 B reference carries the count; Bob copies the
source's reference and no end holding either header convicts him. -/
def cOld : Frame Nat := ⟨r0, 3, 0, 300, 0, [⟨9, 0, 900, 0, 49⟩], [(0, .reset (.val 1))], false⟩
def cNew : Frame Nat := ⟨r0, 3, 0, 300, 1, [⟨9, 0, 900, 1, 49⟩], [(0, .reset (.val 1))], false⟩
def bobOf (r : Ref) : Frame Nat := ⟨r0, 2, 0, 301, 1, [r], [(0, .reset (.val 5))], false⟩

theorem p2_unconvicted :
    cOld.ref ≠ cNew.ref ∧ proof [cOld, bobOf cOld.ref] (bobOf cOld.ref) = false ∧
      proof [cNew, bobOf cNew.ref] (bobOf cNew.ref) = false := by
  decide

/-- **History free** (review 4, P4). Two ends whose cells landed from the same snapshots, told the
same facts, are one input, whatever each landed before. -/
theorem p4_history_free (kA kB : Known V) (hs : kA.snap = kB.snap) (hr : kA.rejected = kB.rejected)
    (hm : kA.removed = kB.removed) (S : List (Frame V)) (c : Nat) : view kA S c = view kB S c := by
  cases kA; cases kB; simp only at hs hr hm; subst hs hr hm; rfl

def x2 : Frame Nat := ⟨r0, 8, 1, 501, 0, [], [(0, .sum 1)], true⟩
def oldS : Snap Nat := ⟨fun _ => ⟨.count 10, none⟩, fun a => if a.2 == 8 then 1 else 0⟩
def newS : Snap Nat := ⟨fun _ => ⟨.count 11, none⟩, fun a => if a.2 == 8 then 2 else 0⟩
def mixed : Known Nat := ⟨fun c => if c == 0 then oldS else newS, fun _ => false, fun _ => false⟩

/-- **Per cell** (review 4, P4): two cells landed from two snapshots each judge `x2` by their own
mark, so each counts it once. -/
theorem p4_per_cell :
    (view mixed [x2] 0).content = .count 11 ∧ (view mixed [x2] 1).content = .count 11 := by
  decide

/-! ## Two scopes on one unit (owner, 2026-12-10, Q1 and Q4)

A plain row two principals wrote is a unit of two account scopes; `agree`, `agree_hold`,
`p4_history_free` and `counter_exact` quantify over frames of any scopes, so they hold there as in
one room. Here they are run on such a unit: author 3 of account 5 and author 3 of account 6, one
turn each, the first folded by the unit's render. -/

def xA : Frame Nat := ⟨.account 5, 3, 0, 601, 0, [], [(0, .sum 1)], true⟩
def xB : Frame Nat := ⟨.account 6, 3, 0, 602, 0, [], [(0, .sum 1)], true⟩
/-- A second frame of `xA`'s device at its turn: a fork in the account scope. -/
def xA' : Frame Nat := ⟨.account 5, 3, 0, 603, 0, [], [(0, .sum 2)], true⟩
def scopedS : Snap Nat :=
  ⟨fun _ => ⟨.count 11, none⟩, fun a => if a == (.account 5, 3) then 1 else 0⟩
/-- What `scopedS` was before the render took `xA` in. -/
def scopedS0 : Snap Nat := ⟨fun _ => ⟨.count 10, none⟩, fun _ => 0⟩
def scopedK : Known Nat := Known.one scopedS
/-- An end that landed `scopedS0` first, then `scopedS`. -/
def scopedK' : Known Nat := ⟨fun _ => scopedS, fun _ => false, fun _ => false⟩

/-- **Two scopes, one unit.** The same author place at the same turn in two account scopes is no
fork; each frame is decided by its own scope's mark, so the unit counts `xA` once and `xB` over it,
in either arrival order and whatever each end landed before; a fork in the account scope convicts
its device there, as in an audience scope, and takes its frames at the turn back. -/
theorem two_scopes_agree :
    convicted [xA, xB] (.account 5, 3) = false ∧ convicted [xA, xB] (.account 6, 3) = false ∧
      (view scopedK [xA, xB] 0).content = .count 12 ∧
      view scopedK [xA, xB] 0 = view scopedK [xB, xA] 0 ∧
      view scopedK [xA, xB] 0 = view scopedK' [xB, xA] 0 ∧
      convicted [xA, xA', xB] (.account 5, 3) = true ∧
      placed (Known.one scopedS0) [xA, xA', xB] 0 = [xB] := by
  decide

/-! ## A roomed floor stands (design 1210-peers, R2)

A session principal's framed resets rank by a Lamport stamp, so a floor it left blocks its own
later frames stamped below it, and Front collected such floors below every replica's admitted
low. A scope's frames rank by the room order under the scope's principal (`Rank::roomed`): its own
later frames, which knew the floor's write, rank above it (`named_above`, `knew_above`), and a
concurrent one ranked below it is absorbed whole at every end (`record_floor`), as the deployment
skips it. Another principal's op, framed or plain, meets the floor as before. -/

/-- **Roomed floor stands.** A floor the principal `R` left blocks no op of another principal and
no plain op, and collecting it changes nothing a put, take or bare difference of theirs shows: no
roomed floor needs collecting. A count is excepted: it starts again only where no other principal's
floor stands (`counted`). -/
theorem roomed_floor_stands (R F : Nat) (s : Slot V) (f : Rank) (hf : s.floor = some (R, f))
    (e : Eff V) (he : ∀ r, e.who ≠ .framed R r) (ha : ∀ g d, e.act ≠ .count g d) :
    blocks s.floor e.who = false ∧
      (Embedded.step s e).content = (Embedded.step (collect R F s) e).content := by
  obtain ⟨sc, sf, ss⟩ := s
  simp only at hf
  subst hf
  obtain ⟨w, a, i⟩ := e
  cases w with
  | framed p r =>
    have hp : R ≠ p := fun h => he r (by simp [h])
    cases a with
    | count g d => exact absurd rfl (ha g d)
    | reset c => by_cases hl : f.L ≤ F <;> simp [collect, hl, Embedded.step, blocks, hp]
    | sum d => by_cases hl : f.L ≤ F <;> simp [collect, hl, Embedded.step, blocks, hp]
  | plain =>
    cases a with
    | count g d => exact absurd rfl (ha g d)
    | reset c => by_cases hl : f.L ≤ F <;> simp [collect, hl, Embedded.step, blocks]
    | sum d => by_cases hl : f.L ≤ F <;> simp [collect, hl, Embedded.step, blocks]

/-! ## A removal count against the log's digest (review 6, F7)

A header states its anchor's length, the audience log's chain digest there (32 B) and its removal
count. A count is a proof only against a log whose digest at the anchor is the header's: the end and
the author then hold one log there, so the count is the author's own lie. A digest that differs is
a split (keys.yaml, Split), the deployment's word against the author's, raised and never a
conviction. -/

/-- An audience log as an end holds it, `true` at each `Remove`; its digest at a length is its prefix
there (collision resistance idealised). -/
def remsAt (L : List Bool) (n : Nat) : Nat := ((L.take n).filter id).length

structure Anchor where
  len : Nat
  dig : List Bool
  rem : Nat
deriving DecidableEq, Repr

/-- The anchor an honest author states from the log it holds. -/
def Anchor.of (L : List Bool) (n : Nat) : Anchor := ⟨n, L.take n, remsAt L n⟩

/-- A proof against the count: the held log's digest at the anchor is the header's, its count is
not. -/
def remProof (L : List Bool) (a : Anchor) : Bool :=
  decide (L.take a.len = a.dig) && decide (remsAt L a.len ≠ a.rem)

/-- A split: the held log reaches the anchor with another digest there. -/
def splitAt (L : List Bool) (a : Anchor) : Bool :=
  decide (a.len ≤ L.length) && decide (L.take a.len ≠ a.dig)

/-- **Honest count unrefuted.** Whatever log the deployment serves an end, an honest author's count
is never a proof against it there: a log that refutes it differs at the anchor, a split. -/
theorem honest_count_unrefuted (LA L : List Bool) (n : Nat) : remProof L (Anchor.of LA n) = false := by
  unfold remProof Anchor.of
  by_cases h : L.take n = LA.take n
  · simp [remsAt, h]
  · simp [h]

theorem proof_not_split (L : List Bool) (a : Anchor) (h : remProof L a = true) :
    splitAt L a = false := by
  simp only [remProof, Bool.and_eq_true, decide_eq_true_eq] at h
  simp [splitAt, h.1]

/-! ## Succession ranks above removals (review 6, F8)

A frame's era is `(successions, removals)`: the audience's successions (keys.yaml, Succeeded)
before its anchor, then the `Remove`s of the log its anchor is on, which a succession starts again.
Eras compare lexicographically, so a frame after a succession outranks every frame before it, and an
honest frame names a pre-succession frame of a greater count without refuting itself. The model's
`rem` is an era's place among the eras its room passed through (`Era.place`), which the order embeds
strictly (`place_mono`), so every theorem over `rem` holds over eras. -/

structure Era where
  succ : Nat
  rem : Nat
deriving DecidableEq, Repr

def Era.lt (a b : Era) : Prop := a.succ < b.succ ∨ (a.succ = b.succ ∧ a.rem < b.rem)

instance : LT Era := ⟨Era.lt⟩

instance (a b : Era) : Decidable (a < b) := by
  show Decidable (Era.lt a b); unfold Era.lt; infer_instance

theorem Era.lt_irrefl (a : Era) : ¬ a < a := by
  show ¬ Era.lt a a; unfold Era.lt; omega

theorem Era.lt_trans {a b c : Era} : a < b → b < c → a < c := by
  show Era.lt a b → Era.lt b c → Era.lt a c; unfold Era.lt; omega

theorem Era.lt_total (a b : Era) (h : a ≠ b) : a < b ∨ b < a := by
  cases a; cases b
  show Era.lt _ _ ∨ Era.lt _ _
  simp only [ne_eq, Era.mk.injEq] at h
  simp only [Era.lt]; omega

/-- An era's place among the eras a room passed through. -/
def Era.place (hist : List Era) (e : Era) : Nat := (hist.filter (fun x => decide (x < e))).length

/-- **Place monotone.** The place strictly embeds the era order, so `rem` stands for an era. -/
theorem place_mono (hist : List Era) (a b : Era) (ha : a ∈ hist) (h : a < b) :
    Era.place hist a < Era.place hist b :=
  count_lt hist _ _ (fun x _ hx => by
    simp only [decide_eq_true_eq] at hx ⊢; exact Era.lt_trans hx h)
    ⟨a, ha, by simp [h], by simp [Era.lt_irrefl]⟩

/-! ## Why the window stays: every way out is refuted

`capped_window` is not an artefact of `B` or of `+1`. A frame's rank is read from its header alone
(`depth_frame_only`), so a reference no end holds the header of is taken at its word, and a header
states its rank in finitely many bytes: the ranks a header may state without refuting itself are a
finite linear order, which `0 … b` stands for, however the bound is placed. An honest frame must
take a rank above the one it names (`named_above`), by any step rule `next`. Then one word suffices
(`cap_inherent`). The two ways out of "taken at its word" are refuted next: counting an unheld
reference against what this end verified makes the rank an end's history (`clamp_splits`), and
naming only frames whose depth this end grounded inverts honest writes with no liar at all
(`grounded_reorders`). The third, waiting for the named header, is revision 3's stall
(`rev3_waits_now_places`). That unchecked claims are admitted at all follows from two premises,
which `cap_inherent` does not prove (review 4, N2): an answer carries a source's reference, not its
signed header (the 52 B source ruling), and naming only grounded frames reorders
(`grounded_reorders`). -/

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
  ⟨f.scope.ord, f.rem, clampDepth verified held f, f.author, f.turn, i⟩

/-- `f` names author 5's frame by a header neither end holds, carrying 9; `e` is concurrent, at
depth 3, naming a header both ends hold. End A verified author 5 through depth 5 (that header
since decided and dropped); end B never held one of author 5's. -/
def clampF : Frame Nat := ⟨r0, 2, 0, 110, 0, [⟨5, 3, 111, 0, 9⟩], [(0, .reset (.val 1))], false⟩
def clampE : Frame Nat := ⟨r0, 1, 0, 112, 0, [⟨4, 0, 113, 0, 2⟩], [(0, .reset (.val 2))], false⟩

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
def h7 : Frame Nat := ⟨r0, 6, 0, 120, 0, [⟨16, 0, 121, 0, 6⟩], [(0, .reset (.val 1))], false⟩
def g3 : Frame Nat := ⟨r0, 8, 0, 122, 0, [⟨18, 0, 123, 0, 2⟩], [(0, .reset (.val 2))], false⟩
/-- The writer's later write, naming the deepest grounded frame. -/
def wG : Frame Nat := ⟨r0, 7, 0, 124, 0, [g3.ref], [(0, .reset (.val 3))], false⟩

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
  | count _ d => exact ⟨f, hf, hb⟩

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

theorem mem_fold {k : Known V} {S : List (Frame V)} {c : Nat} {f : Frame V} {w : W V}
    (hf : f ∈ placed k S c) (ha : k.absorbed f = false) (hw : w ∈ f.at c) :
    w ∈ wsort (writesAt k c (placed k S c)) :=
  (perm_wsort _).symm.subset (List.mem_flatMap.2 ⟨f, hf, by rw [live_of ha]; exact hw⟩)

/-- **Record whole.** Two placed, unabsorbed records that both reset cells `s` and `t` never split
them, one shown on each: each cell's floor is the greatest reset among its source and the placed
writes, so each cell shows the serial run of whole records in rank order (review 3, S4; R10 places
a record's parts together by its id). -/
theorem record_whole (k : Known V) (S : List (Frame V)) (s t : Nat) (x y : Frame V)
    (hx : x ∈ placed k S t) (hy : y ∈ placed k S s) (hxa : k.absorbed x = false)
    (hya : k.absorbed y = false) (yxs : Resets s y) (xt : Resets t x)
    (i j : Nat) (hsx : (view k S s).floor = some (x.key i))
    (hty : (view k S t).floor = some (y.key j)) : x = y := by
  apply Classical.byContradiction
  intro hne
  have hpre := who_ord (placed_turns hx (placed_ok hy).1 hne)
  obtain ⟨wy, hwy, vy, hay⟩ := yxs
  obtain ⟨wx, hwx, vx, hax⟩ := xt
  obtain ⟨fs, hfs, hns⟩ := fold_above _ (ground k S s) wy vy (mem_fold hy hya hwy) hay
  obtain ⟨ft, hft, hnt⟩ := fold_above _ (ground k S t) wx vx (mem_fold hx hxa hwx) hax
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

/-- **Record floor** (review 4, B4). A placed record that resets cells `s` and `t` enters both
folds or neither: a source outranking it at any cell it resets, whose snapshot leaves it undecided,
absorbs it whole, and otherwise each cell's floor stands at or above it. So no answer's source
tears a record, one cell showing it and another the source below it. -/
theorem record_floor (k : Known V) (S : List (Frame V)) (x : Frame V) (s t : Nat)
    (hs : x ∈ placed k S s) (ht : x ∈ placed k S t) (ws wt : W V) (hws : ws ∈ x.at s)
    (hwt : wt ∈ x.at t) (vs vt : Content V) (has : ws.act = .reset vs) (hat : wt.act = .reset vt) :
    (ws ∈ writesAt k s (placed k S s) ∧ wt ∈ writesAt k t (placed k S t) ∧
      Above (view k S s).floor ws.k ∧ Above (view k S t).floor wt.k) ∨
    (ws ∉ writesAt k s (placed k S s) ∧ wt ∉ writesAt k t (placed k S t)) := by
  cases ha : k.absorbed x with
  | false =>
    left
    have m1 : ws ∈ writesAt k s (placed k S s) := List.mem_flatMap.2 ⟨x, hs, by rw [live_of ha]; exact hws⟩
    have m2 : wt ∈ writesAt k t (placed k S t) := List.mem_flatMap.2 ⟨x, ht, by rw [live_of ha]; exact hwt⟩
    exact ⟨m1, m2, fold_above _ _ ws vs ((perm_wsort _).symm.subset m1) has,
      fold_above _ _ wt vt ((perm_wsort _).symm.subset m2) hat⟩
  | true =>
    right
    have out : ∀ (c : Nat) (w : W V) (v : Content V), x ∈ placed k S c → w ∈ x.at c →
        w.act = .reset v → w ∉ writesAt k c (placed k S c) := by
      intro c w v hx hw hv hm
      obtain ⟨g, hg, hwg⟩ := List.mem_flatMap.1 hm
      obtain ⟨i, hi, -⟩ := mem_at (mem_live hwg)
      obtain ⟨i', hi', -⟩ := mem_at hw
      have hgx : g = x := by
        apply Classical.byContradiction
        intro hne
        rw [hi] at hi'
        simp only [Frame.key, Key.mk.injEq] at hi'
        exact who_ord (placed_turns hg (placed_ok hx).1 hne) ⟨hi'.1, hi'.2.2.2.1, hi'.2.2.2.2.1⟩
      subst hgx
      simp only [Frame.live, ha, ite_true, List.mem_filter] at hwg
      have := hwg.2
      simp [W.isSum, hv] at this
    exact ⟨out s ws vs hs hws has, out t wt vt ht hwt hat⟩

/-! ## Nothing waits on a reference -/

/-- Revision 3's take: a frame waits until each frame it names is held or decided. -/
def take3 (dec : Nat → Bool) (S : List (Frame V)) (f : Frame V) : List (Frame V) :=
  if f.refs.all (fun r => dec r.id || S.any (·.id == r.id)) then S ++ [f] else S

/-- **Arrival places.** A frame that arrives places at a cell in the commit that takes it exactly
when that cell's snapshot and the signed facts leave it undecided and no proof convicts its chain:
what it names, held or not, decided or not, a removed author's or a convicted one's, never enters.
Revision 3's take left the same frame waiting for the whole offline session (review 3, R2, R4). -/
theorem arrival_places (k : Known V) (S : List (Frame V)) (f : Frame V) (c : Nat) :
    f ∈ placed k (S ++ [f]) c ↔
      k.decides c f = false ∧ cut (S ++ [f]) f.who f.turn = false := by
  constructor
  · intro h
    exact ⟨(placed_ok h).2.1, (placed_ok h).2.2⟩
  · intro ⟨hd, hc⟩
    exact List.mem_filter.2 ⟨by simp, by simp [hd, hc]⟩

/-- `e1`, of author 2, names a frame of author 9 no end holds and no answer decides. -/
def e1 : Frame Nat := ⟨r0, 2, 0, 30, 0, [⟨9, 0, 31, 0, 1⟩], [(0, .reset (.val 3))], false⟩

theorem rev3_waits_now_places :
    take3 (fun _ => false) [] e1 = [] ∧ e1 ∈ placed none0 ([] ++ [e1]) 0 := by
  decide

/-- **Placed stays.** A placed frame stays placed through every later arrival that carries no
proof against its chain, and through every fact and snapshot that does not decide it. -/
theorem placed_stays (k k' : Known V) (S extra : List (Frame V)) (f : Frame V) (c c' : Nat)
    (hf : f ∈ placed k S c) (hd : k'.decides c' f = false)
    (hc : cut (S ++ extra) f.who f.turn = false) : f ∈ placed k' (S ++ extra) c' :=
  List.mem_filter.2 ⟨List.mem_append_left _ (placed_ok hf).1, by simp [hd, hc]⟩

/-! ## The probes, re-run

Every counterexample of the core-verdict and review 3 probe files, restated in
this model. `RoomSwitch` re-runs the ones about the switch; the rooms 7 probe restates
review 4's. -/

/-- review 3, R1: `c1` committed; A's answer carries it at its source rank, B's nothing. `d1`
named `c1`; `e1'` is concurrent and ranks above `d1` by author but not by depth. -/
def d1 : Frame Nat := ⟨r0, 5, 0, 20, 0, [c1.ref], [(0, .reset (.val 2))], false⟩
def e1' : Frame Nat := ⟨r0, 7, 0, 30, 0, [], [(0, .reset (.val 3))], false⟩
def ansA : Known Nat :=
  Known.one ⟨fun _ => ⟨.val 1, some (c1.key 0)⟩, fun a => if a.2 == 1 then 1 else 0⟩

/-- **R1 heals** (`review3-probe.lean`: A rendered `e1`, B `d1`). -/
theorem r1_heals :
    (view ansA [c1, d1, e1'] 0).content = .val 2 ∧ (view none0 [e1', d1, c1] 0).content = .val 2 := by
  decide

/-- `core-verdict-probe` A1, `answer_only_splits`: A received the online commit `c9'` only through
the answer, B holds its frame; concurrent `e7` ranks below it. Both render `c9'`'s value, for the
answer carries its source rank. -/
def c9' : Frame Nat := ⟨r0, 9, 0, 40, 0, [], [(0, .reset (.val 1))], false⟩
def e7 : Frame Nat := ⟨r0, 7, 0, 31, 0, [], [(0, .reset (.val 3))], false⟩
def ans9 : Known Nat :=
  Known.one ⟨fun _ => ⟨.val 1, some (c9'.key 0)⟩, fun a => if a.2 == 9 then 1 else 0⟩

theorem answer_only_agrees :
    (view ans9 [e7] 0).content = .val 1 ∧ (view none0 [c9', e7] 0).content = .val 1 := by
  decide

/-- A3, `unchecked_inflates`: author 4's `inflated` carries a depth for its own previous frame
`priv` that `priv`'s header refutes. Any end holding both convicts author 4, so neither places and
`c9'` renders. -/
def priv : Frame Nat := ⟨r0, 4, 0, 61, 0, [], [], false⟩
def inflated : Frame Nat := ⟨r0, 4, 1, 62, 0, [⟨4, 0, 61, 0, 1000000⟩], [(0, .reset (.val 9))], false⟩

theorem inflated_convicted :
    convicted [c9', e7, priv, inflated] (r0, 4) = true ∧
      (view none0 [c9', e7, priv, inflated] 0).content = .val 1 := by
  decide

/-- repair P1, `fabricated_depth_wins`: the liar names its own chain's turn 9 from its turn 0,
which no honest frame does: malformed, a proof by itself, so `d1` renders. -/
def liar : Frame Nat := ⟨r0, 2, 0, 70, 0, [⟨2, 9, 999, 0, 1000000⟩], [(0, .reset (.val 8))], false⟩

theorem fabricated_refused :
    liar.malformed = true ∧ (view none0 [c1, d1, liar] 0).content = .val 2 := by
  decide

/-- repair P2, `cap_reached`: a carried depth of `2^63 - 2` puts the frame past `B`, a proof, so
no honest frame names it and no honest successor is malformed. -/
def capped : Frame Nat := ⟨r0, 2, 0, 71, 0, [⟨3, 0, 999, 0, 2 ^ 63 - 2⟩], [(0, .reset (.val 8))], false⟩

theorem cap_refused :
    capped.malformed = true ∧ (view none0 [c1, d1, capped] 0).content = .val 2 := by
  decide

/-- repair, `sum_under_floor_blocked`: an undecided increment ranked below the answer's source
adds, since under design A it commits after everything the answer holds. -/
def s1 : Frame Nat := ⟨r0, 7, 0, 80, 0, [], [(0, .sum 5)], true⟩
def ansCount : Known Nat :=
  Known.one ⟨fun _ => ⟨.count 1, some (c9'.key 0)⟩, fun a => if a.2 == 9 then 1 else 0⟩

theorem sum_adds : (view ansCount [s1] 0).content = .count 6 := by decide

/-- A whole record's reset ranked beneath the answer's source stands over it until decided, as
`Cell::standing` takes it; the same reset under a header stating its record is not whole is
absorbed by the record floor. -/
def ansVal : Known Nat :=
  Known.one ⟨fun _ => ⟨.val 9, some (c9'.key 0)⟩, fun a => if a.2 == 9 then 1 else 0⟩
def wUnder : Frame Nat := ⟨r0, 7, 0, 81, 0, [], [(0, .reset (.val 4))], true⟩
def pUnder : Frame Nat := ⟨r0, 7, 0, 82, 0, [], [(0, .reset (.val 4))], false⟩

theorem whole_under_source :
    (view ansVal [wUnder] 0).content = .val 4 ∧ (view ansVal [pUnder] 0).content = .val 9 := by
  decide

/-- minimal M1, `saturated_reverts`: Ana's "review" stands at a stamp's cap (`2^53 - 1`, here a
depth); Ben places it and writes "done" naming it. The depth is unbounded below `B`, so "done"
stands one above, at every end. -/
def anaR : Frame Nat := ⟨r0, 9, 0, 90, 0, [⟨3, 0, 998, 0, 2 ^ 53 - 2⟩], [(0, .reset (.val 1))], false⟩
def benD : Frame Nat := ⟨r0, 2, 0, 91, 0, [anaR.ref], [(0, .reset (.val 2))], false⟩

theorem saturated_closed :
    (view none0 [anaR, benD] 0).content = .val 2 ∧ (view none0 [benD, anaR] 0).content = .val 2 := by
  decide

/-- minimal M2, `decided_sinks`: A's answer shows `c2`'s value at `c2`'s rank; A holds `e3`, below
it, undecided. A renders `c2`, as B, which holds both undecided, does. -/
def e3 : Frame Nat := ⟨r0, 3, 0, 33, 0, [], [(0, .reset (.val 3))], false⟩
def ans2 : Known Nat :=
  Known.one ⟨fun _ => ⟨.val 2, some (c2.key 0)⟩, fun a => if a.2 == 7 then 1 else 0⟩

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
def a1 : Frame Nat := ⟨r0, 2, 0, 60, 0, [], [(0, .reset (.val 4))], false⟩

theorem history_free :
    (view none0 [a1] 0).content = .val 4 ∧ view none0 (hold [a1, a1]) 0 = view none0 [a1] 0 := by
  decide

/-! ## Held entries on a room row (docs/spec/sync/peers.yaml, Folded)

A held field's keyed entry on a room row is folded by the held engine in the order its records
arrive, each reset admitted only above the floor its own principal left
(`crates/sequence/src/chunk/rank.rs`, `admits`): on a room row every write ranks under the room's
one principal by the room's order, so that fold is `step` in arrival order. Two resets of distinct
ranks commute under it, so the entry stands at the reset `view`'s sorted fold stands at, whatever
order its records reach an end in. -/

theorem step_resets_comm (s : Cell V) (a b : W V) {ca cb : Content V}
    (ha : a.act = .reset ca) (hb : b.act = .reset cb) (hne : a.k ≠ b.k) :
    step (step s a) b = step (step s b) a := by
  obtain ⟨content, floor⟩ := s
  have hab := Key.lt_total a.k b.k hne
  cases floor with
  | none =>
    rcases hab with h | h
    · simp [step, ha, hb, h, Key.lt_asymm h]
    · simp [step, ha, hb, h, Key.lt_asymm h]
  | some f =>
    by_cases h1 : f < a.k <;> by_cases h2 : f < b.k <;> rcases hab with h | h <;>
      simp [step, ha, hb, h1, h2, h, Key.lt_asymm h]
    all_goals first
      | exact absurd (Key.lt_trans h1 h) h2
      | exact absurd (Key.lt_trans h2 h) h1

/-- Three room writes of one keyed entry, two of them concurrent moves by two authors at one depth,
folded as the held engine folds them in two arrival orders, and as `view` sorts them: one entry. -/
theorem held_agree :
    let w := fun (d a t v : Nat) => (⟨⟨0, 0, d, a, t, 0⟩, .reset (.val v)⟩ : W Nat)
    let xs := [w 1 2 0 1, w 2 2 1 2, w 2 3 0 3]
    let ys := [w 1 2 0 1, w 2 3 0 3, w 2 2 1 2]
    xs.foldl step ({} : Cell Nat) = ys.foldl step {} ∧
      xs.foldl step ({} : Cell Nat) = (wsort xs).foldl step {} := by
  decide

end RoomOrder
end Embedded
