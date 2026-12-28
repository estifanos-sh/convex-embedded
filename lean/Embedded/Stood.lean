import Embedded.RoomOrder

/-!
# A count against a reset, in every commit order

One name of a keyed container on a room row, every framed write of it ranked under the room's one
principal (`docs/spec/sync/peers.yaml, Folded`). It models `docs/spec/fields/conflicts.yaml,
Framed` and `Keyed`, `docs/spec/fields/log.yaml, Prepared` and `Reseeded`, and
`docs/spec/sync/peers.yaml, Waited`, for a count's name, whose only resets are unsets, at the name
or at a name above it (`crates/sequence/src/chunk/keyed.rs`, `spots`): a strip at a prefix is a
reset of every name under it (`lean/Embedded/Register.lean`, `State.at_fold`), so one name is the
whole model.

* **A sum that states nothing** (`now`): a framed difference stands past the floor, adds and
  records no rank. `lost`, `lost_register`, `lost_room_step` and `six_orders` are the failure;
  `raised_refuses` is the repair that fails.
* **Stood** (`stood`), the fold `crates/sequence/src/chunk/fold/keyed.rs` runs: a framed count
  states the floor it stood on. `stood_comm`: any two framed writes commute from any state, so
  every commit order is the room order's fold (`stood_room_order`) and a device's fold of its
  pending records over any head is the deployment's (`stood_view`); `stood_causal`, `stood_seen`,
  `stood_unseen`, `stood_limit`, `stood_over_refused`.
* **Commit order** (`Entry`, `run`): every count no frame ranked sums in commit order and leaves
  the floor; `framed_between`: the framed writes between two such entries commit in any order.
* **A replaced push**: a correction read as a framed count stating no floor is dropped
  (`correction_dropped`, `unset_correction_dropped`), and judging it by rank or stating the floor
  it meets each lose a write (`by_rank_off`, `stated_under_floor`). `push` is what stands:
  `replaced_stands`, the run's write from any state; `pushed_stands`, the correction folded in
  commit order and the write again give it; `replaced_then`, what commits after it.
* **A re-seed**: a count keyed again with the floor it had loses the outside write
  (`reseed_lost`); `stated_adds`, `reseed_kept` and `reseed_pending_unset` state it again;
  `reseed_copy_apart` is why a co-member's placed copy goes.
* **Rank and edges**: a rank is `(frame, op index)`. `same_frame_count_lost` and
  `same_frame_assign_lost` are two records of one field at one room rank, which no end frames;
  `one_record_a_frame` and `own_writes_in_turn` are the invariant and what it gives;
  `record_before_op` what would mend the state were it reachable; `above_own_rank`, `zero_writes`.
* **Wait** (`wait_keeps_limit`): a wait for the reset a count saw orders only what it saw.

Not modelled: a strip's flag and map heads past the per-name projection, another principal's floor
at the name, sums past 2^53, registers and merged content other than counts in a replaced push,
and what a device shows between a push's answer and its landing.
-/

set_option linter.unusedSectionVars false
set_option linter.unusedVariables false

namespace Embedded
namespace Stood

open RoomOrder

variable {V : Type}

/-! ## A sum that states nothing -/

/-- A rank passes a floor it stands above, and no floor (`Rank::admits`). -/
def admits (f : Option Key) (k : Key) : Bool :=
  match f with
  | none => true
  | some f => decide (f < k)

/-- A framed write stands only past the floor; a reset becomes the floor; a sum adds and leaves
it, stating nothing of the floor its author saw. -/
def now (s : Cell V) (w : W V) : Cell V :=
  if admits s.floor w.k then
    match w.act with
    | .reset c => ⟨c, some w.k⟩
    | .sum d | .count _ d => { s with content := s.content.add d }
  else s

def at_ (d : Nat) : Key := ⟨0, 0, d, 1, 1, 0⟩
def cnt (d : Nat) (n : Int) : W Nat := ⟨at_ d, .sum n⟩
def uns (d : Nat) : W Nat := ⟨at_ d, .reset .none⟩

/-- The room order's result: `RoomOrder.step` folded in rank order. -/
def room (l : List (W V)) : Cell V := (wsort l).foldl RoomOrder.step {}

/-- **Lost.** A count of 5 ranked 9 that commits before an unset ranked 1 ends absent; the other
commit order, and the room's order, end at 5. -/
theorem lost :
    ([cnt 9 5, uns 1].foldl now {}).content = .none ∧
    ([uns 1, cnt 9 5].foldl now {}).content = .count 5 ∧
    (room [cnt 9 5, uns 1]).content = .count 5 := by decide

/-- The same in the tracked register (`lean/Embedded/Register.lean`, `step`). -/
theorem lost_register :
    (fold [(⟨.framed 0 ⟨9, 0, 0⟩, .sum 5, 1⟩ : Eff Nat), ⟨.framed 0 ⟨1, 0, 0⟩, .reset .none, 2⟩]
      {}).content = .none ∧
    (fold [(⟨.framed 0 ⟨1, 0, 0⟩, .reset .none, 2⟩ : Eff Nat), ⟨.framed 0 ⟨9, 0, 0⟩, .sum 5, 1⟩]
      {}).content = .count 5 := by decide

/-- And in `RoomOrder.step`, which `held_agree` folds in arrival order: it agrees for resets alone. -/
theorem lost_room_step :
    ([cnt 9 5, uns 1].foldl RoomOrder.step {}).content = .none ∧
    ([uns 1, cnt 9 5].foldl RoomOrder.step {}).content = .count 5 := by decide

/-- **Six orders.** Counts of 5 ranked 8 and 3 ranked 9 around an unset ranked 1: the room's order
gives 8; the six commit orders give 3, absent, 8, 8, absent and 5. -/
theorem six_orders :
    (room [cnt 8 5, uns 1, cnt 9 3]).content = .count 8 ∧
    [[cnt 8 5, uns 1, cnt 9 3], [cnt 8 5, cnt 9 3, uns 1], [uns 1, cnt 8 5, cnt 9 3],
     [uns 1, cnt 9 3, cnt 8 5], [cnt 9 3, cnt 8 5, uns 1], [cnt 9 3, uns 1, cnt 8 5]].map
        (fun l => (l.foldl now {}).content) =
      [.count 3, .none, .count 8, .count 8, .none, .count 5] := by decide

/-- The repair that fails: a sum raises the floor to its own rank. -/
def raised (s : Cell V) (w : W V) : Cell V :=
  if admits s.floor w.k then
    match w.act with
    | .reset c => ⟨c, some w.k⟩
    | .sum d | .count _ d => ⟨s.content.add d, some w.k⟩
  else s

/-- **Raised refuses.** It keeps the count over the later unset, and refuses a lower count that
commits after a higher one. -/
theorem raised_refuses :
    ([cnt 9 5, uns 1].foldl raised {}).content = .count 5 ∧
    ([cnt 9 3, cnt 8 5].foldl raised {}).content = .count 3 ∧
    (room [cnt 9 3, cnt 8 5]).content = .count 8 := by decide

/-! ## Stood: a count states the floor it stood on -/

/-- A write of a count's name: an unset, at it or above it, or a count difference stating the
floor its author's view held there, none where none stood. -/
inductive Op where
  | unset
  | count (over : Option Key) (d : Int)
deriving DecidableEq, Repr

structure CW where
  k : Key
  op : Op
deriving DecidableEq, Repr

/-- Floors in order, none below every rank. -/
def olt : Option Key → Option Key → Prop
  | none, none => False
  | none, some _ => True
  | some _, none => False
  | some a, some b => a < b

instance (a b : Option Key) : Decidable (olt a b) := by
  cases a <;> cases b <;> simp only [olt] <;> infer_instance

theorem olt_irrefl (a : Option Key) : ¬ olt a a := by
  cases a <;> simp [olt, Key.lt_irrefl]

theorem olt_trans {a b c : Option Key} : olt a b → olt b c → olt a c := by
  cases a <;> cases b <;> cases c <;> simp [olt] <;> exact Key.lt_trans

theorem olt_total (a b : Option Key) : a = b ∨ olt a b ∨ olt b a := by
  cases a <;> cases b <;> simp [olt]
  rename_i x y
  by_cases h : x = y
  · exact Or.inl h
  · exact Or.inr (Key.lt_total x y h)

/-- The fold. An unset stands only past the floor and becomes it, as today. A count sums onto the
floor it states: where that floor is the name's it adds; where it ranks above the name's it becomes
the name's floor and the count starts the sum again, as the unset it stood on leaves the name;
where it ranks below, the count is no work. A count stands above what its author saw, another's
writes (`RoomOrder.knew_above`) and its own (`one_record_a_frame`), so one stating a floor above its
own rank is malformed and no work: a stated floor reaches no rank its author's own unset could not.
The count's rank is read for nothing else. -/
def stood (s : Cell V) (w : CW) : Cell V :=
  match w.op with
  | .unset => if olt s.floor (some w.k) then ⟨.none, some w.k⟩ else s
  | .count g d =>
    if olt (some w.k) g then s
    else if g = s.floor then { s with content := s.content.add d }
    else if olt s.floor g then ⟨.count d, g⟩
    else s

/-- **Any two writes commute**, from any state, with no hypothesis: not distinct ranks, not
`Register.RBS`, not an author's turn order. -/
theorem stood_comm (s : Cell V) (a b : CW) : stood (stood s a) b = stood (stood s b) a := by
  obtain ⟨c, f⟩ := s
  obtain ⟨ka, oa⟩ := a
  obtain ⟨kb, ob⟩ := b
  cases oa <;> cases ob <;> simp only [stood] <;>
    grind [olt_irrefl, olt_trans, olt_total, Content.add_comm, Content.add]

/-- **Every commit order.** Two orders of the same writes leave one cell, from any state: the
head a device folds its pending records over is any such state. -/
theorem stood_any_order {l m : List CW} (h : l.Perm m) :
    ∀ s : Cell V, l.foldl stood s = m.foldl stood s := by
  induction h with
  | nil => intro s; rfl
  | cons x _ ih => intro s; exact ih (stood s x)
  | swap x y l => intro s; simp only [List.foldl_cons]; rw [stood_comm]
  | trans _ _ ih1 ih2 => intro s; exact (ih1 s).trans (ih2 s)

/-- Insertion into rank order. -/
def cins (w : CW) : List CW → List CW
  | [] => [w]
  | x :: xs => if w.k < x.k then w :: x :: xs else x :: cins w xs

def csort : List CW → List CW
  | [] => []
  | w :: ws => cins w (csort ws)

theorem perm_cins (w : CW) : ∀ m : List CW, (cins w m).Perm (w :: m)
  | [] => List.Perm.refl _
  | x :: xs => by
    simp only [cins]
    split
    · exact List.Perm.refl _
    · exact ((perm_cins w xs).cons x).trans (List.Perm.swap w x xs)

theorem perm_csort : ∀ l : List CW, (csort l).Perm l
  | [] => List.Perm.refl _
  | w :: ws => (perm_cins w _).trans ((perm_csort ws).cons w)

/-- **The room order's result.** Every commit order leaves what the same writes folded in the
room's order leave. -/
theorem stood_room_order (l : List CW) (s : Cell V) :
    l.foldl stood s = (csort l).foldl stood s :=
  stood_any_order (perm_csort l).symm s

/-- **A device's view.** Pending records folded in any order over a head are the deployment's
fold once they commit in any order after it. -/
theorem stood_view (head pending later : List CW) (h : pending.Perm later) (s : Cell V) :
    pending.foldl stood (head.foldl stood s) = (head ++ later).foldl stood s := by
  rw [List.foldl_append]
  exact stood_any_order h _

/-- **Re-ranked.** A count's outcome reads its rank only to stand above the floor it states, so
a record whose rank moves, as every frame's does only upward of what it saw, leaves its counts as
they stood. -/
theorem stood_rank_free (s : Cell V) (k k' : Key) (g : Option Key) (d : Int)
    (h : ¬ olt (some k) g) (h' : ¬ olt (some k') g) :
    stood s ⟨k, .count g d⟩ = stood s ⟨k', .count g d⟩ := by
  simp [stood, h, h']

/-- **Seen.** Wherever it commits, a count that stood on the floor the others leave adds its
difference to what they leave. -/
theorem stood_seen (l m : List CW) (s : Cell V) (k : Key) (g : Option Key) (d : Int)
    (hk : ¬ olt (some k) g) (h : g = ((l ++ m).foldl stood s).floor) :
    (l ++ ⟨k, .count g d⟩ :: m).foldl stood s =
      { (l ++ m).foldl stood s with content := ((l ++ m).foldl stood s).content.add d } := by
  have hp : (l ++ ⟨k, .count g d⟩ :: m).Perm ((l ++ m) ++ [⟨k, .count g d⟩]) := by
    simpa using (List.perm_middle (a := (⟨k, .count g d⟩ : CW)) (l₁ := l) (l₂ := m)).trans
      (List.perm_append_singleton _ _).symm
  rw [stood_any_order hp s, List.foldl_append]
  subst h
  rw [List.foldl_append] at hk
  simp [stood, hk]

/-- **Unseen.** Wherever it commits, a count that stood on a floor below the one the others
leave is no work, whatever its rank. -/
theorem stood_unseen (l m : List CW) (s : Cell V) (k : Key) (g : Option Key) (d : Int)
    (h : olt g ((l ++ m).foldl stood s).floor) :
    (l ++ ⟨k, .count g d⟩ :: m).foldl stood s = (l ++ m).foldl stood s := by
  have hp : (l ++ ⟨k, .count g d⟩ :: m).Perm ((l ++ m) ++ [⟨k, .count g d⟩]) := by
    simpa using (List.perm_middle (a := (⟨k, .count g d⟩ : CW)) (l₁ := l) (l₂ := m)).trans
      (List.perm_append_singleton _ _).symm
  rw [stood_any_order hp s, List.foldl_append]
  have h1 : g ≠ ((l ++ m).foldl stood s).floor := fun e => olt_irrefl _ (e ▸ h)
  have h2 : ¬ olt ((l ++ m).foldl stood s).floor g := fun e => olt_irrefl _ (olt_trans h e)
  by_cases hk : olt (some k) g <;>
    simp only [List.foldl_cons, List.foldl_nil, stood, hk, h1, h2, ↓reduceIte]

/-! ### Against `RoomOrder.step` -/

/-- The write `RoomOrder.step` folds: an unset is a reset to absent, a count a sum. -/
def CW.w (w : CW) : W V :=
  match w.op with
  | .unset => ⟨w.k, .reset .none⟩
  | .count _ d => ⟨w.k, .sum d⟩

def CSorted (l : List CW) : Prop := l.Pairwise (fun a b => a.k < b.k)

/-- In the room's order, every count stood on the unset standing just below it: its author saw
every unset the room ranks below its count. -/
def Causal : List CW → Option Key → Prop
  | [], _ => True
  | w :: ws, f =>
    match w.op with
    | .unset => Causal ws (some w.k)
    | .count g _ => g = f ∧ Causal ws f

theorem stood_sorted : ∀ (l : List CW) (s : Cell V), CSorted l → Causal l s.floor →
    (∀ w ∈ l, olt s.floor (some w.k)) →
    l.foldl stood s = (l.map CW.w).foldl RoomOrder.step s
  | [], _, _, _, _ => rfl
  | w :: ws, s, hs, hc, ha => by
    obtain ⟨c, f⟩ := s
    obtain ⟨k, op⟩ := w
    have hs' := hs
    simp only [CSorted, List.pairwise_cons] at hs'
    have hk : olt f (some k) := ha ⟨k, op⟩ (by simp)
    cases op with
    | unset =>
      simp only [Causal] at hc
      have hstep : stood (⟨c, f⟩ : Cell V) ⟨k, .unset⟩ = ⟨.none, some k⟩ := by simp [stood, hk]
      have hroom : RoomOrder.step (⟨c, f⟩ : Cell V) (CW.w ⟨k, .unset⟩) = ⟨.none, some k⟩ := by
        cases f with
        | none => simp [RoomOrder.step, CW.w]
        | some f0 => simp only [olt] at hk; simp [RoomOrder.step, CW.w, hk]
      simp only [List.foldl_cons, List.map_cons, hstep, hroom]
      exact stood_sorted ws _ hs'.2 hc (fun y hy => by simpa [olt] using hs'.1 y hy)
    | count g d =>
      simp only [Causal] at hc
      have hnk : ¬ olt (some k) f := fun e => olt_irrefl _ (olt_trans hk e)
      have hstep : stood (⟨c, f⟩ : Cell V) ⟨k, .count g d⟩ = ⟨c.add d, f⟩ := by
        simp [stood, hc.1, hnk]
      have hroom : RoomOrder.step (⟨c, f⟩ : Cell V) (CW.w ⟨k, .count g d⟩) = ⟨c.add d, f⟩ := by
        simp [RoomOrder.step, CW.w]
      simp only [List.foldl_cons, List.map_cons, hstep, hroom]
      exact stood_sorted ws _ hs'.2 hc.2 (fun y hy => ha y (by simp [hy]))

/-- **Causal.** Where every count stood on the unset the room ranks below it, every commit order
gives `RoomOrder.step`'s result in the room's order: the second case, with no wait. -/
theorem stood_causal (l ls : List CW) (hp : l.Perm ls) (hs : CSorted ls) (hc : Causal ls none) :
    l.foldl stood ({} : Cell V) = (ls.map CW.w).foldl RoomOrder.step {} := by
  rw [stood_any_order hp]
  exact stood_sorted ls {} hs hc (fun w _ => by simp [olt])

def unsC (d : Nat) : CW := ⟨at_ d, .unset⟩
def cntC (d : Nat) (over : Option Nat) (n : Int) : CW := ⟨at_ d, .count (over.map at_) n⟩

/-- The second case: B counted after it placed the unset. Both commit orders give 5, and the
unset that commits second is no work. -/
theorem stood_second_case :
    ([cntC 9 (some 1) 5, unsC 1].foldl stood ({} : Cell Nat)) = ⟨.count 5, some (at_ 1)⟩ ∧
    ([unsC 1, cntC 9 (some 1) 5].foldl stood ({} : Cell Nat)) = ⟨.count 5, some (at_ 1)⟩ := by
  decide

/-- Two counts made over the unset, in all six commit orders: 8, the room order's result. -/
theorem stood_six :
    [[cntC 8 (some 1) 5, unsC 1, cntC 9 (some 1) 3], [cntC 8 (some 1) 5, cntC 9 (some 1) 3, unsC 1],
     [unsC 1, cntC 8 (some 1) 5, cntC 9 (some 1) 3], [unsC 1, cntC 9 (some 1) 3, cntC 8 (some 1) 5],
     [cntC 9 (some 1) 3, cntC 8 (some 1) 5, unsC 1], [cntC 9 (some 1) 3, unsC 1, cntC 8 (some 1) 5]].map
        (fun l => (l.foldl stood ({} : Cell Nat)).content) = List.replicate 6 (.count 8) := by decide

/-- **The limit.** A count whose author had not seen the unset is no work in both commit orders,
though the room ranks it above: `RoomOrder.step` in rank order would keep it. -/
theorem stood_limit :
    ([cntC 9 none 5, unsC 1].foldl stood ({} : Cell Nat)).content = .none ∧
    ([unsC 1, cntC 9 none 5].foldl stood ({} : Cell Nat)).content = .none ∧
    (room [cnt 9 5, uns 1]).content = .count 5 := by decide

/-- Two resets, a count over each: the one over the greater stands, in every order. -/
theorem stood_two_resets (l : List CW)
    (h : l.Perm [unsC 1, cntC 2 (some 1) 5, unsC 3, cntC 4 (some 3) 7]) :
    l.foldl stood ({} : Cell Nat) = ⟨.count 7, some (at_ 3)⟩ := by
  rw [stood_any_order h]; decide

/-- **Over a reset that never commits.** A count made over an unset its author placed, which the
deployment then refuses, still starts the sum again: its author was shown an empty name and wrote
5 over it (`docs/spec/principles.yaml`, NoLoss). -/
theorem stood_over_refused :
    stood (⟨.count 100, none⟩ : Cell Nat) (cntC 9 (some 1) 5) = ⟨.count 5, some (at_ 1)⟩ := by
  decide

/-! ## Commit order: what no frame ranked

Every count but a framed one sums in commit order and leaves the floor: an unframed record's, a
correction's, a hosted write's, a write-again's, an adoption's. A re-seed forgets every floor
(`docs/spec/fields/log.yaml`, Reseeded). -/

/-- One entry of a name's log at the deployment, in commit order. -/
inductive Entry (V : Type) where
  | framed (w : CW)
  | own (d : Int)
  | clear
  | seed (c : Content V)

def plus (s : Cell V) (d : Int) : Cell V := { s with content := s.content.add d }

def enter (s : Cell V) : Entry V → Cell V
  | .framed w => stood s w
  | .own d => plus s d
  | .clear => { s with content := .none }
  | .seed c => ⟨c, none⟩

def run (l : List (Entry V)) (s : Cell V) : Cell V := l.foldl enter s

theorem run_framed (l : List CW) (s : Cell V) :
    run (l.map Entry.framed) s = l.foldl stood s := by
  simp [run, List.foldl_map, enter]

/-- **Framed writes between commit-ordered ones.** The framed writes between any two entries the
deployment orders by commit (its own counts, unframed unsets, re-seeds) commit in any order. -/
theorem framed_between (p q : List (Entry V)) {l m : List CW} (h : l.Perm m) (s : Cell V) :
    run (p ++ l.map Entry.framed ++ q) s = run (p ++ m.map Entry.framed ++ q) s := by
  simp only [run, List.foldl_append]
  have := run_framed l (List.foldl enter s p)
  have hm := run_framed m (List.foldl enter s p)
  simp only [run] at this hm
  rw [this, hm, stood_any_order h]

/-- An unframed count against a framed unset keeps commit order. -/
theorem own_commit_order :
    (run [.own 5, .framed (unsC 1)] ({} : Cell Nat)).content = .none ∧
    (run [.framed (unsC 1), .own 5] ({} : Cell Nat)).content = .count 5 := by decide

/-! ## A replaced push: the handler wrote another value

`docs/spec/fields/log.yaml`, Prepared: the push admits the record's ops with no rank, the handler
writes `w`, and the correction is the difference from that render; the record's ops and the
correction then fold together at the record's rank
(`packages/embedded/src/component/chunked/head.ts`, `verdict`;
`packages/embedded/src/component/fieldwrite.ts`, `write`). -/

def val : Content V → Int
  | .count c => c
  | _ => 0

/-- The unranked admit: every op in commit order, no floor read or moved. -/
def loose (s : Cell V) (w : CW) : Cell V :=
  match w.op with
  | .unset => { s with content := .none }
  | .count _ d => plus s d

def ato (d o : Nat) : Key := ⟨0, 0, d, 1, 1, o⟩

/-- The correction read as a framed count stating no floor, ranked `top`. -/
def built (s : Cell V) (ops : List CW) (top : Key) (w : Int) : Cell V :=
  stood (ops.foldl stood s) ⟨top, .count none (w - val (ops.foldl loose s).content)⟩

/-- **A corrected count, dropped.** A's unset ranked 1 stands; B counts 5 over it, ranked 2, and
B's handler writes 3. The correction states no floor, so it is no work: 5 stands. -/
theorem correction_dropped :
    (built (⟨.none, some (at_ 1)⟩ : Cell Nat) [cntC 2 (some 1) 5] (ato 2 1) 3).content
      = .count 5 := by decide

/-- **A corrected unset, dropped.** A's handler writes 3 where its record unset the name: the
record's own unset is the floor the correction does not state. -/
theorem unset_correction_dropped :
    (built (⟨.count 0, none⟩ : Cell Nat) [unsC 1] (ato 1 1) 3).content = .none := by decide

/-- A correction's count judged by rank, as `now` judges a sum. -/
def byRank (s : Cell V) (ops : List CW) (top : Key) (w : Int) : Cell V :=
  let t := ops.foldl stood s
  if admits t.floor top then plus t (w - val (ops.foldl loose s).content) else t

/-- **By rank is off by the record's difference** where the record's own count is no work: 4 stands
over an unset ranked 3 that B did not see, B counts 5 ranked 9 and its handler writes 10. -/
theorem by_rank_off :
    (byRank (⟨.count 4, some (at_ 3)⟩ : Cell Nat) [cntC 9 none 5] (ato 9 1) 10).content
      = .count 5 := by decide

/-- The ops admitted at their rank, the correction stating the floor it met. -/
def statedTop (s : Cell V) (ops : List CW) (top : Key) (w : Int) : Cell V :=
  let t := ops.foldl stood s
  stood t ⟨top, .count t.floor (w - val t.content)⟩

/-- **Stated, it loses the run's write under a floor above the record**: the floor it must state is
above its own rank. -/
theorem stated_under_floor :
    (statedTop (⟨.count 4, some (at_ 9)⟩ : Cell Nat) [cntC 5 none 5] (ato 5 1) 10).content
      = .count 4 := by decide

/-- A replaced count is the deployment's own: what the run wrote less what the
fold of the record's ops left, in commit order. -/
def push (s : Cell V) (ops : List CW) (ran : Option Int) : Cell V :=
  let t := ops.foldl stood s
  match ran with
  | none => t
  | some w => plus t (w - val t.content)

theorem plus_fix (t : Cell V) (w : Int) : plus t (w - val t.content) = ⟨.count w, t.floor⟩ := by
  obtain ⟨c, f⟩ := t
  cases c <;> simp [plus, val, Content.add] <;> omega

/-- **The run's write stands**, whatever stood, whatever the record's ops did and whatever floor
the name holds; the floor is the one the record's ops left. -/
theorem replaced_stands (s : Cell V) (ops : List CW) (w : Int) :
    push s ops (some w) = ⟨.count w, (ops.foldl stood s).floor⟩ := plus_fix _ w

/-- How it is written: the correction, diffed from the unranked render, folds with the record in
commit order, and the deployment writes the count again where that fold left another. -/
def pushed (s : Cell V) (ops : List CW) (w : Int) : Cell V :=
  let t := plus (ops.foldl stood s) (w - val (ops.foldl loose s).content)
  plus t (w - val t.content)

/-- **Written so, it is `push`**, whatever the unranked render held. -/
theorem pushed_stands (s : Cell V) (ops : List CW) (w : Int) :
    pushed s ops w = push s ops (some w) := by
  simp only [pushed, plus_fix, replaced_stands]
  simp [plus]

/-- Where the unranked render is what the ranked fold left, the correction alone is `push` and
there is no write again. -/
theorem correction_alone (s : Cell V) (ops : List CW) (w : Int)
    (h : (ops.foldl loose s).content = (ops.foldl stood s).content) :
    plus (ops.foldl stood s) (w - val (ops.foldl loose s).content) = push s ops (some w) := by
  rw [h]; rfl

/-- The cases above, under `push`. -/
theorem replaced_cases :
    (push (⟨.none, some (at_ 1)⟩ : Cell Nat) [cntC 2 (some 1) 5] (some 3)).content = .count 3 ∧
    (push (⟨.count 0, none⟩ : Cell Nat) [unsC 1] (some 3)) = ⟨.count 3, some (at_ 1)⟩ ∧
    (push (⟨.count 4, some (at_ 3)⟩ : Cell Nat) [cntC 9 none 5] (some 10)).content = .count 10 ∧
    (push (⟨.count 4, some (at_ 9)⟩ : Cell Nat) [cntC 5 none 5] (some 10)).content = .count 10 := by
  decide

/-- **After a replaced push**, a count made over the floor it left adds to what the run wrote,
and the writes that commit after it commit in any order. -/
theorem replaced_then (s : Cell V) (ops : List CW) (w : Int) (k : Key) (d : Int)
    (hk : ¬ olt (some k) (ops.foldl stood s).floor) :
    stood (push s ops (some w)) ⟨k, .count (ops.foldl stood s).floor d⟩
      = ⟨.count (w + d), (ops.foldl stood s).floor⟩ := by
  rw [replaced_stands]
  simp [stood, hk, Content.add]

/-! ## A re-seed: an outside write forgets the floors -/

/-- The floor a count states on the view it is keyed on: the view's, where that is not above
its rank (`crates/storage/src/held/containers/peer.rs`, `stated`). -/
def stated (s : Cell V) (k : Key) : Option Key :=
  if olt (some k) s.floor then none else s.floor

/-- **Stated on its view, a count adds there**, where no reset the room ranks above it stands. -/
theorem stated_adds (s : Cell V) (k : Key) (d : Int) (h : ¬ olt (some k) s.floor) :
    stood s ⟨k, .count (stated s k) d⟩ = plus s d := by
  simp [stood, stated, h, plus]

/-- **The floor kept.** A's unset ranked 1 landed and 2 stands; B counts 5 over it, ranked 9. An outside
write of 7 re-seeds the field, and B's record is keyed again with its ops as they were
(`crates/storage/src/held/containers/rekey.rs`, `Lane::op`): the floor it states is one the re-seed forgot, so the
sum starts again and the outside write's 7 is gone. -/
theorem reseed_lost :
    (run [.seed (.count 7), .framed (cntC 9 (some 1) 5)] (⟨.count 2, some (at_ 1)⟩ : Cell Nat))
      = ⟨.count 5, some (at_ 1)⟩ := by decide

/-- **Keyed again, a count states its floor again**: on the re-seeded view it adds. -/
theorem reseed_kept (c : Content V) (k : Key) (d : Int) :
    stood (enter (⟨.count 2, some (at_ 1)⟩ : Cell V) (.seed c)) ⟨k, .count (stated (⟨c, none⟩ : Cell V) k) d⟩
      = ⟨c.add d, none⟩ := by
  simp [enter, stood, stated, olt]

/-- A pending unset the view still holds is stated again, and the two commit in either order. -/
theorem reseed_pending_unset :
    stated (stood (⟨.count 7, none⟩ : Cell Nat) (unsC 1)) (at_ 9) = some (at_ 1) ∧
    run [.seed (.count 7), .framed (unsC 1), .framed (cntC 9 (some 1) 5)] ({} : Cell Nat)
      = ⟨.count 5, some (at_ 1)⟩ ∧
    run [.seed (.count 7), .framed (cntC 9 (some 1) 5), .framed (unsC 1)] ({} : Cell Nat)
      = ⟨.count 5, some (at_ 1)⟩ := by decide

/-- A co-member's placed copy still states the forgotten floor and would show 5 where the
deployment will hold 12, so the landing that moves the field's floor forgets it. -/
theorem reseed_copy_apart :
    (stood (⟨.count 7, none⟩ : Cell Nat) (cntC 9 (some 1) 5)).content = .count 5 ∧
    (stood (⟨.count 7, none⟩ : Cell Nat) ⟨at_ 9, .count (stated (⟨.count 7, none⟩ : Cell Nat) (at_ 9)) 5⟩).content
      = .count 12 := by decide

/-! ## A rank is a frame's room rank and then the op's index in its record

A record's ops rank at `(frame, op index)` (`crates/sequence/src/chunk/rank.rs`, `order`), so two
records of one field framed at one room rank do not share a rank: their ops interleave by index
alone, whatever order the records were written in. -/

/-- **Two records at one room rank.** The first record's second op unsets
the name; the next record's first op counts it. The count ranks below the unset it was written
after: stating that unset's floor it states one above its own rank, stating none it states one
below the name's, and either way it is no work in both commit orders. -/
theorem same_frame_count_lost :
    ([⟨ato 5 1, .unset⟩, ⟨ato 5 0, .count (some (ato 5 1)) 5⟩].foldl stood ({} : Cell Nat)).content
      = .none ∧
    ([⟨ato 5 0, .count (some (ato 5 1)) 5⟩, ⟨ato 5 1, .unset⟩].foldl stood ({} : Cell Nat)).content
      = .none ∧
    ([⟨ato 5 1, .unset⟩, ⟨ato 5 0, .count none 5⟩].foldl stood ({} : Cell Nat)).content = .none ∧
    ([⟨ato 5 0, .count none 5⟩, ⟨ato 5 1, .unset⟩].foldl stood ({} : Cell Nat)).content = .none := by
  decide

/-- The same for a register: the later record's assign is refused under the floor
of the unset written before it, or overwritten by it. -/
theorem same_frame_assign_lost :
    ([⟨ato 5 1, .reset .none⟩, ⟨ato 5 0, .reset (.count 5)⟩].foldl RoomOrder.step
      ({} : Cell Nat)).content = .none ∧
    ([⟨ato 5 0, .reset (.count 5)⟩, ⟨ato 5 1, .reset .none⟩].foldl RoomOrder.step
      ({} : Cell Nat)).content = .none := by decide

/-- What would mend that state were it reachable: the record's place in its frame ranked before
the op's index (here in the key's fifth word). Not the design: no end frames two records of one
field at one room rank (`one_record_a_frame`). -/
theorem record_before_op :
    [⟨⟨0, 0, 5, 1, 0, 1⟩, .unset⟩, ⟨⟨0, 0, 5, 1, 1, 0⟩, .count (some ⟨0, 0, 5, 1, 0, 1⟩) 5⟩].foldl stood
      ({} : Cell Nat) = ⟨.count 5, some ⟨0, 0, 5, 1, 0, 1⟩⟩ ∧
    [⟨⟨0, 0, 5, 1, 1, 0⟩, .count (some ⟨0, 0, 5, 1, 0, 1⟩) 5⟩, ⟨⟨0, 0, 5, 1, 0, 1⟩, .unset⟩].foldl stood
      ({} : Cell Nat) = ⟨.count 5, some ⟨0, 0, 5, 1, 0, 1⟩⟩ := by decide

theorem ato_lt_op (d : Nat) {i j : Nat} (h : i < j) : ato d i < ato d j :=
  show Key.lt _ _ from
    Or.inr ⟨rfl, Or.inr ⟨rfl, Or.inr ⟨rfl, Or.inr ⟨rfl, Or.inr ⟨rfl, h⟩⟩⟩⟩⟩

theorem ato_lt_frame {d e : Nat} (i j : Nat) (h : d < e) : ato d i < ato e j :=
  show Key.lt _ _ from Or.inr ⟨rfl, Or.inr ⟨rfl, Or.inl h⟩⟩

/-- One record's ops at its frame's room rank, numbered from `i`. -/
def record (d : Nat) : Nat → List Op → List CW
  | _, [] => []
  | i, o :: os => ⟨ato d i, o⟩ :: record d (i + 1) os

/-- One author's records of a field in the order it wrote them: one record a frame, each frame
one turn and one depth past the last (`crates/storage/src/store/room/state.rs`, `compose`). -/
def frames : Nat → List (List Op) → List CW
  | _, [] => []
  | d, r :: rs => record d 0 r ++ frames (d + 1) rs

theorem record_key (d : Nat) : ∀ (os : List Op) (i : Nat) (w : CW), w ∈ record d i os →
    ∃ j, i ≤ j ∧ w.k = ato d j
  | [], _, _, h => by simp [record] at h
  | o :: os, i, w, h => by
    simp only [record, List.mem_cons] at h
    rcases h with rfl | h
    · exact ⟨i, Nat.le_refl i, rfl⟩
    · obtain ⟨j, hj, hk⟩ := record_key d os (i + 1) w h
      exact ⟨j, by omega, hk⟩

theorem record_sorted (d : Nat) : ∀ (os : List Op) (i : Nat), CSorted (record d i os)
  | [], _ => by simp [record, CSorted]
  | o :: os, i => by
    simp only [record, CSorted, List.pairwise_cons]
    refine ⟨?_, record_sorted d os (i + 1)⟩
    intro w hw
    obtain ⟨j, hj, hk⟩ := record_key d os (i + 1) w hw
    rw [hk]
    exact ato_lt_op d (by omega)

theorem frames_key : ∀ (rs : List (List Op)) (d : Nat) (w : CW), w ∈ frames d rs →
    ∃ e j, d ≤ e ∧ w.k = ato e j
  | [], _, _, h => by simp [frames] at h
  | r :: rs, d, w, h => by
    simp only [frames, List.mem_append] at h
    rcases h with h | h
    · obtain ⟨j, _, hk⟩ := record_key d r 0 w h
      exact ⟨d, j, Nat.le_refl d, hk⟩
    · obtain ⟨e, j, he, hk⟩ := frames_key rs (d + 1) w h
      exact ⟨e, j, by omega, hk⟩

/-- **One record a frame.** An author's writes of a name, one record of the field a frame, rank in
the order the author made them: across records by the frame, inside one by the op's index. -/
theorem one_record_a_frame : ∀ (rs : List (List Op)) (d : Nat), CSorted (frames d rs)
  | [], _ => by simp [frames, CSorted]
  | r :: rs, d => by
    simp only [frames, CSorted, List.pairwise_append]
    refine ⟨record_sorted d r 0, one_record_a_frame rs (d + 1), ?_⟩
    intro a ha b hb
    obtain ⟨i, _, hka⟩ := record_key d r 0 a ha
    obtain ⟨e, j, he, hkb⟩ := frames_key rs (d + 1) b hb
    rw [hka, hkb]
    exact ato_lt_frame i j (by omega)

/-- So where each of its counts states the floor its own writes before it left, every commit
order of those writes gives what the author wrote in turn (`stood_causal`). -/
theorem own_writes_in_turn (rs : List (List Op)) (d : Nat) (l : List CW)
    (hp : l.Perm (frames d rs)) (hc : Causal (frames d rs) none) :
    l.foldl stood ({} : Cell V) = ((frames d rs).map CW.w).foldl RoomOrder.step {} :=
  stood_causal l (frames d rs) hp (one_record_a_frame rs d) hc

/-- The unset and then the count in one record, or in two records of two frames: 5 either way,
in both commit orders. -/
theorem one_record_kept :
    [⟨ato 5 0, .unset⟩, ⟨ato 5 1, .count (some (ato 5 0)) 5⟩].foldl stood ({} : Cell Nat)
      = ⟨.count 5, some (ato 5 0)⟩ ∧
    [⟨ato 5 1, .count (some (ato 5 0)) 5⟩, ⟨ato 5 0, .unset⟩].foldl stood ({} : Cell Nat)
      = ⟨.count 5, some (ato 5 0)⟩ ∧
    [⟨ato 5 1, .unset⟩, ⟨ato 6 0, .count (some (ato 5 1)) 5⟩].foldl stood ({} : Cell Nat)
      = ⟨.count 5, some (ato 5 1)⟩ ∧
    [⟨ato 6 0, .count (some (ato 5 1)) 5⟩, ⟨ato 5 1, .unset⟩].foldl stood ({} : Cell Nat)
      = ⟨.count 5, some (ato 5 1)⟩ := by decide

/-- A count stating a floor above its own rank is no work. -/
theorem above_own_rank (s : Cell V) (k g : Key) (d : Int) (h : k < g) :
    stood s ⟨k, .count (some g) d⟩ = s := by
  simp [stood, olt, h]

/-- **A count of 0 is a write.** Over an unset it renders 0 where the name was absent, so a count
key's first write of 0 states its floor as any count does. -/
theorem zero_writes :
    stood (⟨.none, some (at_ 1)⟩ : Cell Nat) (cntC 9 (some 1) 0) = ⟨.count 0, some (at_ 1)⟩ ∧
    stood (⟨.none, some (at_ 1)⟩ : Cell Nat) (cntC 9 none 0) = ⟨.none, some (at_ 1)⟩ := by decide

/-! ## Wait: what `Waited` asks for -/

/-- **The wait keeps the limit.** A wait holds a count back until the reset its author saw
commits, so it orders only that pair. A count whose author saw no reset waits on nothing, and
`lost` is that pair: the wait leaves it as it is. -/
theorem wait_keeps_limit :
    ([cnt 9 5, uns 1].foldl now {}).content ≠ ([uns 1, cnt 9 5].foldl now {}).content := by decide

end Stood
end Embedded
