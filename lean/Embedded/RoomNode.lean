import Embedded.RoomStanding

/-!
# A standing rests on a node, and a judgement asks a constant

`RoomStanding` keeps a path of devices, each once (`Path.push`, `push_once`). Keeping a device once
is a question about the whole path: is this device on it? Landing L forbids a judgement that
reads what another party sizes, so the two cannot both hold. This file drops the first.

A **node** is a device's signature under a standing: the account, the device, the anchor, and the
node its account stood on. Every word that adds, removes or invites rests on its signer's node
(`standEach`); nothing asks whether the device signed further down. What is proved:

- nobody's standing changes: `standEach` answers what `stand` answers of every account and every
  invite, on every lawful log and at every later log (`each_now`, `each_live`, `each_admits`,
  `lets_each`);
- a node is reused while its device has not been dismissed since it was made (`reuse_same`);
- every chain of a lawful log is real, so it settles by claims as before (`each_real`,
  `each_settles`);
- a judgement is a program of asks, written against no row at all: it asks at most `judged`
  times whatever the rows answer, and two stores that answer those asks alike are judged alike
  (`judge_within`, `judge_frame`); against the rows of a lawful log it answers `lets`
  (`judge_lets`); where the marks it asks are settled it answers (`judge_answers`); finding the
  node a word rests on asks three more (`enterP_within`); a claim reads two marks and writes one
  (`claim_frame`, `claim_writes_one`);
- the walk that kept a device once asks one row a hop (`once_walks`);
- what the choice costs: a chain is as long as the admissions it came through, and two members
  who add each other back lengthen it (`chain_follows_admissions`), where once a device kept it
  at two; kept once, the fold's chains are still not bounded by the devices (`once_keeps_more`);
- the designs that need no path: closure over accounts keeps a guest's guest (`RoomStanding`,
  `account_closure_bypassed`, `newest_admission_launders`); a cut by time drops members the
  dismissed device never vouched for (`cut_drops_the_unvouched`);
- a successor's question of the old log is answered by a mark that names the length it fell at,
  and no later kill of the old log changes the answer (`Fell`, `prefix_answer`,
  `prefix_answer_holds`).

Not proved here: that the fold which reuses a node by its key, as the code keeps it, answers as
`standEach` does. `reuse_same` is that for one hop; the whole fold is explored
(`explore-node.lean`). The truth of marks that name a length is assumed (`Fells.Ok`), not shown
of a claim. That no mark of constant size can keep a device once is argued, not proved.
-/

namespace Embedded
namespace RoomNode

open RoomStanding

/-! ## Every word a hop -/

/-- The fold of nodes: a word that adds, removes or invites rests on its signer's device at its
anchor, on top of what its signer's account rests on. `stand` with `Path.push` taken out. -/
def standEach : List Entry → Stand
  | [] => ⟨[], [], 0⟩
  | e :: es =>
    let s := standEach es
    let via : Path := match s.of e.account with
      | some v => (e.account, e.device, e.len) :: v.2
      | none => [(e.account, e.device, e.len)]
    match e.op with
    | .root => ⟨s.set e.account (true, []), s.open_, s.cut⟩
    | .add m _ => ⟨s.set m (true, via), s.open_, s.cut⟩
    | .remove m => ⟨s.set m (false, via), s.open_, es.length⟩
    | .invite => ⟨s.said, (es.length, via) :: s.open_, s.cut⟩
    | .invited i =>
      match s.open_.find? (·.1 == i) with
      | some v => ⟨s.set e.account (true, v.2), s.open_.filter (·.1 != i), s.cut⟩
      | none => s
    | .key | .anchor _ => s

/-- A chain with each device kept once, at its oldest anchor. -/
def once : Path → Path
  | [] => []
  | q :: t => (once t).push q.1 q.2.1 q.2.2

def onceAll (s : Stand) : Stand :=
  ⟨s.said.map fun x => (x.1, x.2.1, once x.2.2), s.open_.map fun x => (x.1, once x.2), s.cut⟩

theorem of_onceAll (s : Stand) (a : Nat) :
    (onceAll s).of a = (s.of a).map fun v => (v.1, once v.2) := by
  simp only [Stand.of, onceAll, List.find?_map, Option.map_map]
  rfl

theorem set_onceAll (s : Stand) (m : Nat) (b : Bool) (p : Path) :
    (onceAll s).set m (b, once p) = (s.set m (b, p)).map fun x => (x.1, x.2.1, once x.2.2) := by
  simp only [Stand.set, onceAll, List.map_cons, List.filter_map]
  rfl

theorem set_once (s : Stand) (m : Nat) (b : Bool) (p : Path) (cut : Nat) :
    (⟨(onceAll s).set m (b, once p), (onceAll s).open_, cut⟩ : Stand) =
      onceAll ⟨s.set m (b, p), s.open_, cut⟩ := by
  have h := set_onceAll s m b p
  simp only [onceAll] at h ⊢
  rw [h]

/-- **`stand` is `standEach` with each chain's devices kept once.** The fold the branch proved
is a function of this one; nothing in it is lost. -/
theorem stand_once : ∀ es : List Entry, stand es = onceAll (standEach es)
  | [] => rfl
  | e :: es => by
    have ih := stand_once es
    have hof := of_onceAll (standEach es) e.account
    simp only [stand, standEach]
    cases hop : e.op with
    | root =>
      simp only
      rw [ih]
      exact set_once _ _ _ [] _
    | add m seen =>
      simp only
      rw [ih, hof]
      cases (standEach es).of e.account with
      | none => exact set_once _ _ _ [(e.account, e.device, e.len)] _
      | some v => exact set_once _ _ _ ((e.account, e.device, e.len) :: v.2) _
    | remove m =>
      simp only
      rw [ih, hof]
      cases (standEach es).of e.account with
      | none => exact set_once _ _ _ [(e.account, e.device, e.len)] _
      | some v => exact set_once _ _ _ ((e.account, e.device, e.len) :: v.2) _
    | invite =>
      simp only
      rw [ih, hof]
      cases (standEach es).of e.account with
      | none => rfl
      | some v => rfl
    | invited i =>
      simp only
      rw [ih]
      have hfind : (onceAll (standEach es)).open_.find? (·.1 == i) =
          ((standEach es).open_.find? (·.1 == i)).map fun x => (x.1, once x.2) := by
        simp only [onceAll, List.find?_map]
        rfl
      rw [hfind]
      cases (standEach es).open_.find? (·.1 == i) with
      | none => rfl
      | some v =>
        simp only [Option.map_some]
        have h := set_onceAll (standEach es) e.account true v.2
        simp only [onceAll, List.filter_map] at h ⊢
        rw [h]
        rfl
    | key => simp only; exact ih
    | anchor seen => simp only; exact ih

/-! ## Nobody's standing changes -/

/-- A chain whose later hops of an account are anchored no earlier than its older ones. -/
def ascends : Path → Prop
  | [] => True
  | q :: t => (∀ x ∈ t, x.1 = q.1 → x.2.2 ≤ q.2.2) ∧ ascends t

theorem once_sub : ∀ (p : Path) (x : Nat × Nat × Nat), x ∈ once p → x ∈ p
  | [], _, h => by simp [once] at h
  | q :: t, x, h => by
    simp only [once, Path.push] at h
    split at h
    · exact List.mem_cons_of_mem _ (once_sub t x h)
    · rcases List.mem_cons.mp h with rfl | h
      · exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (once_sub t x h)

/-- A hop for a device already on the chain, anchored later, changes no answer of `dead`. The
worker's `again_dead` (`keys-local/walk/Again.lean`). -/
theorem again_dead (logs : Nat → List AOp) (es : List Entry) (p : Path) (a d old new : Nat)
    (hon : (a, d, old) ∈ p) (hle : old ≤ new) :
    Path.dead logs es ((a, d, new) :: p) = Path.dead logs es p := by
  simp only [Path.dead, List.any_cons]
  cases h : dismissedIn (logs a) new (place es a) d with
  | false => simp
  | true =>
    have was : dismissedIn (logs a) old (place es a) d = true := by
      obtain ⟨i, op, hlo, hhi, hop, hd⟩ := dismissedIn_index h
      exact dismissedIn_at (Nat.le_trans hle hlo) hhi hop hd
    have hp : (p.any fun q => dismissedIn (logs q.1) q.2.2 (place es q.1) q.2.1) = true :=
      List.any_eq_true.mpr ⟨(a, d, old), hon, was⟩
    simp [hp]

/-- **Keeping a device once changes no answer**: a chain that ascends is dead exactly when the chain
with each device once is. -/
theorem once_dead (logs : Nat → List AOp) (es : List Entry) :
    ∀ p : Path, ascends p → Path.dead logs es (once p) = Path.dead logs es p
  | [], _ => rfl
  | q :: t, h => by
    obtain ⟨hq, ht⟩ := h
    have ih := once_dead logs es t ht
    simp only [once, Path.push]
    split
    · rename_i hon
      rw [ih]
      simp only [Path.on, List.any_eq_true, Bool.and_eq_true, beq_iff_eq] at hon
      obtain ⟨x, hx, h1, h2⟩ := hon
      have hmem : (q.1, q.2.1, x.2.2) ∈ t := by
        have := once_sub t x hx
        rw [← h1, ← h2]
        exact this
      exact (again_dead logs es t q.1 q.2.1 x.2.2 q.2.2 hmem (hq x (once_sub t x hx) h1)).symm
    · simp only [Path.dead, List.any_cons] at ih ⊢
      rw [ih]

/-- What a lawful log keeps true of every chain of the fold. -/
structure Kept (logs : Nat → List AOp) (es : List Entry) (p : Path) : Prop where
  rises : ascends p
  placed : ∀ x ∈ p, x.2.2 ≤ place es x.1
  real : p.real logs es = true

def Stand.kept (logs : Nat → List AOp) (es : List Entry) (s : Stand) : Prop :=
  (∀ x ∈ s.said, Kept logs es x.2.2) ∧ (∀ x ∈ s.open_, Kept logs es x.2)

theorem Kept.next {logs : Nat → List AOp} {es : List Entry} {p : Path} (e : Entry)
    (h : Kept logs es p) : Kept logs (e :: es) p :=
  ⟨h.rises, fun x hx => Nat.le_trans (h.placed x hx) (place_mono e es x.1), real_mono e h.real⟩

theorem Kept.nil (logs : Nat → List AOp) (es : List Entry) : Kept logs es [] :=
  ⟨trivial, fun _ h => by simp at h, rfl⟩

theorem lets_placed {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : lets logs es e = true) : place es e.account ≤ e.len := by
  simp only [lets, Bool.and_eq_true, decide_eq_true_eq] at h
  exact h.1.2

/-- The chain a signing entry's word rests on is kept. -/
theorem via_kept {logs : Nat → List AOp} {es : List Entry} {e : Entry}
    (h : Stand.kept logs es (standEach es)) (hl : lets logs es e = true)
    (hn : e.signsNode = true) :
    Kept logs (e :: es) (match (standEach es).of e.account with
      | some v => (e.account, e.device, e.len) :: v.2
      | none => [(e.account, e.device, e.len)]) := by
  have hown : (hasNode (e :: es) e.account && seated (logs e.account) e.len e.device) = true := by
    simp [hasNode, hn, lets_seated hl]
  have hlen : e.len ≤ place (e :: es) e.account := len_le_place e es
  cases hof : (standEach es).of e.account with
  | none =>
    refine ⟨⟨fun _ h => by simp at h, trivial⟩, ?_, ?_⟩
    · intro x hx
      simp only [List.mem_singleton] at hx
      rw [hx]
      exact hlen
    · simp only [Path.real, List.all_cons, List.all_nil, Bool.and_true]
      exact hown
  | some v =>
    have hv := h.1 (e.account, v) (of_mem hof)
    refine ⟨⟨?_, hv.rises⟩, ?_, ?_⟩
    · intro x hx h1
      have := hv.placed x hx
      rw [h1] at this
      exact Nat.le_trans this (lets_placed hl)
    · intro x hx
      rcases List.mem_cons.mp hx with rfl | hx
      · exact hlen
      · exact Nat.le_trans (hv.placed x hx) (place_mono e es x.1)
    · have hr := real_mono e hv.real
      simp only [Path.real, List.all_cons, Bool.and_eq_true] at hr ⊢
      exact ⟨by simpa using hown, hr⟩

theorem set_kept {logs : Nat → List AOp} {es : List Entry} {s : Stand} (e : Entry)
    (h : Stand.kept logs es s) (a : Nat) (v : Bool × Path) (hv : Kept logs (e :: es) v.2) :
    ∀ x ∈ s.set a v, Kept logs (e :: es) x.2.2 := by
  intro x hx
  simp only [Stand.set, List.mem_cons, List.mem_filter] at hx
  rcases hx with rfl | hin
  · exact hv
  · exact (h.1 x hin.1).next e

/-- **Every chain of a lawful log rises, is placed and is real.** -/
theorem each_kept (logs : Nat → List AOp) :
    ∀ es : List Entry, lawful logs es = true → Stand.kept logs es (standEach es)
  | [], _ => ⟨fun _ h => by simp [standEach] at h, fun _ h => by simp [standEach] at h⟩
  | e :: es, h => by
    simp only [lawful, Bool.and_eq_true] at h
    obtain ⟨hl, hr⟩ := h
    have ih := each_kept logs es hr
    have keep : ∀ x ∈ (standEach es).open_, Kept logs (e :: es) x.2 :=
      fun x hx => (ih.2 x hx).next e
    have same : ∀ x ∈ (standEach es).said, Kept logs (e :: es) x.2.2 :=
      fun x hx => (ih.1 x hx).next e
    simp only [standEach]
    cases hop : e.op with
    | root => exact ⟨set_kept e ih _ _ (Kept.nil logs _), keep⟩
    | add m seen =>
      exact ⟨set_kept e ih _ _ (via_kept ih hl (by simp [Entry.signsNode, hop])), keep⟩
    | remove m =>
      exact ⟨set_kept e ih _ _ (via_kept ih hl (by simp [Entry.signsNode, hop])), keep⟩
    | invite =>
      refine ⟨same, ?_⟩
      intro x hx
      rcases List.mem_cons.mp hx with rfl | hin
      · exact via_kept ih hl (by simp [Entry.signsNode, hop])
      · exact keep x hin
    | invited i =>
      simp only
      split
      · rename_i v hfind
        have hv := keep v (List.mem_of_find?_eq_some hfind)
        exact ⟨set_kept e ih _ _ hv, fun x hx => keep x (List.mem_filter.mp hx).1⟩
      · exact ⟨same, keep⟩
    | key => exact ⟨same, keep⟩
    | anchor seen => exact ⟨same, keep⟩

/-- **Nobody's standing changes**: on a lawful log the fold of nodes says of every account, at
that log and at every log after it, what the fold of paths says. -/
theorem each_now (logs : Nat → List AOp) {es : List Entry} (hl : lawful logs es = true)
    (later : List Entry) (m : Nat) :
    (standEach es).now logs later m = (stand es).now logs later m := by
  have hk := each_kept logs es hl
  rw [stand_once]
  simp only [Stand.now, of_onceAll, Option.map_map]
  cases hof : (standEach es).of m with
  | none => rfl
  | some v =>
    simp only [Option.map_some, Function.comp]
    rw [once_dead logs later v.2 (hk.1 (m, v) (of_mem hof)).rises]

/-- And of every invite. -/
theorem each_live (logs : Nat → List AOp) {es : List Entry} (hl : lawful logs es = true)
    (later : List Entry) (i : Nat) :
    (standEach es).live logs later i = (stand es).live logs later i := by
  have hk := each_kept logs es hl
  rw [stand_once]
  have hfind : (onceAll (standEach es)).open_.find? (·.1 == i) =
      ((standEach es).open_.find? (·.1 == i)).map fun x => (x.1, once x.2) := by
    simp only [onceAll, List.find?_map]
    rfl
  simp only [Stand.live, hfind]
  cases hf : (standEach es).open_.find? (·.1 == i) with
  | none => rfl
  | some v =>
    simp only [Option.map_some]
    rw [once_dead logs later v.2 (hk.2 v (List.mem_of_find?_eq_some hf)).rises]
    rfl

/-- The accounts a last word admits, the accounts with a word, and the count are the same lists. -/
theorem each_admits (es : List Entry) : (standEach es).admits = (stand es).admits := by
  rw [stand_once]
  simp only [Stand.admits, onceAll, List.filter_map, List.map_map]
  rfl

theorem each_of (es : List Entry) (a : Nat) :
    ((standEach es).of a).isSome = ((stand es).of a).isSome := by
  rw [stand_once, of_onceAll]
  cases (standEach es).of a <;> rfl

/-- Stands, by the fold of nodes. -/
def stoodEach (logs : Nat → List AOp) (es : List Entry) (a : Nat) : Bool :=
  (standEach es).now logs es a == some .member

theorem each_stood (logs : Nat → List AOp) {es : List Entry} (hl : lawful logs es = true)
    (a : Nat) : stoodEach logs es a = stood logs es a := by
  simp only [stoodEach, stood, each_now logs hl]

/-- What the rule asks of each kind of entry, over the fold of nodes. -/
def opEach (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  match e.op with
  | .root => es.isEmpty
  | .anchor seen => stoodEach logs es e.account &&
      seen.all fun p => ((standEach es).of p.1).isSome && decide (place es p.1 ≤ p.2)
  | .add m seen => !died logs es e && stoodEach logs es e.account && !stoodEach logs es m &&
      decide (place es m ≤ seen)
  | .remove m => !died logs es e && stoodEach logs es e.account &&
      (standEach es).admits.contains m
  | .invite => !died logs es e && stoodEach logs es e.account
  | .invited i => !died logs es e && !stoodEach logs es e.account &&
      (standEach es).live logs es i
  | .key => stoodEach logs es e.account && decide (e.len ≤ place es e.account)

/-- **The rule, over the fold of nodes.** `lets` with `stand` read as `standEach`. -/
def letsEach (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  e.once && seated (logs e.account) e.len e.device &&
    decide (place es e.account ≤ e.len) && opEach logs es e

/-- **The rule admits the same entries**: every log lawful by one fold is lawful by the other,
entry for entry. -/
theorem lets_each (logs : Nat → List AOp) {es : List Entry} (hl : lawful logs es = true)
    (e : Entry) : letsEach logs es e = lets logs es e := by
  simp only [letsEach, opEach, lets]
  cases e.op <;> simp only [each_stood logs hl, each_admits, each_of, each_live logs hl]

/-- **Every chain settles**, in one claim a hop: alive when the fold says alive, fallen when it
says dead, whatever marks there were. `establish_decides` asks only that the chain is real. -/
theorem each_settles {logs : Nat → List AOp} {es : List Entry} {ms : Marks}
    (hl : lawful logs es = true) (hok : ms.Ok logs es) {a : Nat} {v : Bool × Path}
    (hof : (standEach es).of a = some v) :
    (v.2.dead logs es = false → (establish logs es ms v.2).alive logs es v.2 = true) ∧
      (v.2.dead logs es = true → (establish logs es ms v.2).fell v.2 = true) :=
  establish_decides hok v.2 ((each_kept logs es hl).1 (a, v) (of_mem hof)).real

/-- **A node is reused while its device has not been dismissed since it was made**: a hop kept
at the anchor of the device's first word under this standing answers `dead` as a hop at the
later word's own anchor does, at every place. So one node serves every word a device signs under
one standing, and a device seated again after a dismissal gets a new one. -/
theorem reuse_same (log : List AOp) (first new place d : Nat) (hle : first ≤ new)
    (hq : dismissedIn log first new d = false) :
    dismissedIn log first place d = dismissedIn log new place d := by
  cases h : dismissedIn log new place d with
  | true =>
    obtain ⟨i, op, hlo, hhi, hop, hd⟩ := dismissedIn_index h
    exact dismissedIn_at (Nat.le_trans hle hlo) hhi hop hd
  | false =>
    cases h' : dismissedIn log first place d with
    | false => rfl
    | true =>
      obtain ⟨i, op, hlo, hhi, hop, hd⟩ := dismissedIn_index h'
      by_cases hi : i < new
      · rw [dismissedIn_at hlo hi hop hd] at hq
        exact absurd hq (by simp)
      · rw [dismissedIn_at (Nat.le_of_not_lt hi) hhi hop hd] at h
        exact absurd h (by simp)

/-- A log each of whose entries the rule over nodes let in. -/
def lawfulEach (logs : Nat → List AOp) : List Entry → Bool
  | [] => true
  | e :: es => letsEach logs es e && lawfulEach logs es

/-- **The two rules let in the same logs.** -/
theorem lawful_each (logs : Nat → List AOp) : ∀ es : List Entry, lawfulEach logs es = lawful logs es
  | [] => rfl
  | e :: es => by
    simp only [lawfulEach, lawful, lawful_each logs es]
    cases h : lawful logs es with
    | false => simp
    | true => rw [lets_each logs h]

/-! ## A judgement is a program of asks

The deployment's fold reads rows it is lent. Here a judgement is written against no rows at all:
it is a program that asks, and is answered. `ι` names a node, and the program is the same for
every `ι`, so it cannot look inside a name: it learns of a node only what it asks. -/

/-- What a judgement may ask. Each is one row, or one index range, that the entry names or that
an answer named. -/
inductive Ask (ι : Type) where
  /-- The head: whether the log is empty. -/
  | first
  /-- The signer's tenure at its anchor. -/
  | seated (a len d : Nat)
  /-- An account's standing row: its place. -/
  | place (a : Nat)
  /-- The same row: its last word, and the node the word rests on. -/
  | word (a : Nat)
  /-- A node's mark, read against the head's `killed`. -/
  | settled (n : ι)
  /-- Whether the account ever signed a node. -/
  | hasNode (a : Nat)
  /-- Whether a stretch of an account's log closes a seated device's tenure. -/
  | closes (a lo hi : Nat)
  /-- An invite neither spent nor ended: the node it rests on. -/
  | invite (i : Nat)
  /-- A node's own row: its device, and the node under it. Only the walk asks this. -/
  | node (n : ι)
  /-- The node a device made under a standing: its name and the anchor it was made at. -/
  | signed (a d : Nat) (under : ι)
  /-- Whether a stretch of an account's log dismisses one device. -/
  | dismissed (a d lo hi : Nat)

inductive Val (ι : Type) where
  | no
  | yes
  | num (n : Nat)
  | word (admits : Bool) (rests : ι)
  | rests (n : ι)
  | alive
  | fallen
  | unsettled
  | hop (a d : Nat) (under : Option ι)
  | made (n : ι) (first : Nat)

inductive Prog (ι α : Type) where
  | done (a : α)
  | ask (q : Ask ι) (k : Val ι → Prog ι α)

namespace Prog

variable {ι α β : Type}

/-- What a program answers against rows, and what it asked, in order. -/
def run (rows : Ask ι → Val ι) : Prog ι α → α × List (Ask ι)
  | .done a => (a, [])
  | .ask q k => ((run rows (k (rows q))).1, q :: (run rows (k (rows q))).2)

def bind : Prog ι α → (α → Prog ι β) → Prog ι β
  | .done a, f => f a
  | .ask q k, f => .ask q fun v => bind (k v) f

/-- A program that asks at most `n` times, whatever it is answered. -/
inductive Within : Nat → Prog ι α → Prop
  | done (n : Nat) (a : α) : Within n (.done a)
  | ask (n : Nat) (q : Ask ι) (k : Val ι → Prog ι α) : (∀ v, Within n (k v)) → Within (n + 1) (.ask q k)

theorem Within.mono {p : Prog ι α} {n : Nat} (h : Within n p) : ∀ {m : Nat}, n ≤ m → Within m p := by
  induction h with
  | done n a => exact fun _ => Within.done _ a
  | ask n q k _ ih =>
    intro m hm
    cases m with
    | zero => exact absurd hm (by omega)
    | succ m => exact Within.ask m q k fun v => ih v (by omega)

theorem Within.bind {p : Prog ι α} {n m : Nat} {f : α → Prog ι β} (h : Within n p)
    (hf : ∀ a, Within m (f a)) : Within (n + m) (p.bind f) := by
  induction h with
  | done n a => exact (hf a).mono (by omega)
  | ask n q k _ ih =>
    have : n + 1 + m = (n + m) + 1 := by omega
    rw [this]
    exact Within.ask (n + m) q _ fun v => ih v

/-- **A program within `n` asks at most `n` rows, against any rows.** -/
theorem run_within {p : Prog ι α} {n : Nat} (h : Within n p) (rows : Ask ι → Val ι) :
    (p.run rows).2.length ≤ n := by
  induction h with
  | done n a => simp [run]
  | ask n q k _ ih =>
    simp only [run, List.length_cons]
    exact Nat.succ_le_succ (ih (rows q))

/-- **A program is judged by what it asked and nothing else**: rows that answer those asks
alike give the same answer and the same asks. -/
theorem run_frame (rows rows' : Ask ι → Val ι) :
    ∀ p : Prog ι α, (∀ q ∈ (p.run rows).2, rows' q = rows q) → p.run rows' = p.run rows
  | .done a, _ => rfl
  | .ask q k, h => by
    have hq : rows' q = rows q := h q (by simp [run])
    have ih := run_frame rows rows' (k (rows q)) fun x hx => h x (by simp [run, hx])
    simp only [run, hq, ih]

theorem run_bind (rows : Ask ι → Val ι) (f : α → Prog ι β) :
    ∀ p : Prog ι α, ((p.bind f).run rows).1 = ((f (p.run rows).1).run rows).1
  | .done a => rfl
  | .ask q k => by
    simp only [bind, run]
    exact run_bind rows f (k (rows q))

end Prog

open Prog

variable {ι : Type}

def Val.isYes : Val ι → Bool
  | .yes => true
  | _ => false

def Val.toNat : Val ι → Nat
  | .num n => n
  | _ => 0

/-- A mark's answer of node `n`: stands, fell, or `n` itself where it is unsettled. -/
def Val.settle (n : ι) : Val ι → Except ι Bool
  | .alive => .ok true
  | .fallen => .ok false
  | _ => .error n

def askYes (q : Ask ι) : Prog ι Bool := .ask q fun v => .done v.isYes

def askNum (q : Ask ι) : Prog ι Nat := .ask q fun v => .done v.toNat

/-- Whether an account stands: its word, and where the word admits, the mark of the node it
rests on. Where that mark is neither alive nor fallen the answer is the node. -/
def stoodP (a : Nat) : Prog ι (Except ι Bool) :=
  .ask (.word a) fun v =>
    match v with
    | .word true n => .ask (.settled n) fun w => .done (w.settle n)
    | _ => .done (.ok false)

/-- Whether an account's last word admits it. -/
def admitsP (a : Nat) : Prog ι Bool :=
  .ask (.word a) fun v => .done (match v with | .word b _ => b | _ => false)

/-- Whether the log has a word of an account. -/
def wordP (a : Nat) : Prog ι Bool :=
  .ask (.word a) fun v => .done (match v with | .word _ _ => true | _ => false)

/-- Whether an invite is live. -/
def liveP (i : Nat) : Prog ι (Except ι Bool) :=
  .ask (.invite i) fun v =>
    match v with
    | .rests n => .ask (.settled n) fun w => .done (w.settle n)
    | _ => .done (.ok false)

/-- Whether the entry's lengths would kill: three asks a length it names, and it names two at
most. -/
def diedP : List (Nat × Nat) → Prog ι Bool
  | [] => .done false
  | p :: ps => (askYes (.hasNode p.1)).bind fun has => (askNum (.place p.1)).bind fun at_ =>
      (askYes (.closes p.1 at_ p.2)).bind fun cl => (diedP ps).bind fun rest =>
        .done (has && cl || rest)

/-- Goes on where a standing is settled; answers the unsettled node where it is not. -/
def settledP (x : Except ι Bool) (f : Bool → Prog ι (Except ι Bool)) : Prog ι (Except ι Bool) :=
  match x with
  | .ok b => f b
  | .error n => .done (.error n)

def opP (e : Entry) (at_ : Nat) : Prog ι (Except ι Bool) :=
  match e.op with
  | .root => (askYes .first).bind fun b => .done (.ok b)
  | .anchor seen => (stoodP e.account).bind fun s => settledP s fun s =>
      match seen with
      | none => .done (.ok s)
      | some p => (wordP p.1).bind fun has => (askNum (.place p.1)).bind fun pl =>
          .done (.ok (s && (has && decide (pl ≤ p.2))))
  | .add m seen => (diedP e.lengths).bind fun dd => (stoodP e.account).bind fun s =>
      settledP s fun s => (stoodP m).bind fun t => settledP t fun t =>
        (askNum (.place m)).bind fun pl => .done (.ok (!dd && s && !t && decide (pl ≤ seen)))
  | .remove m => (diedP e.lengths).bind fun dd => (stoodP e.account).bind fun s =>
      settledP s fun s => (admitsP m).bind fun ad => .done (.ok (!dd && s && ad))
  | .invite => (diedP e.lengths).bind fun dd => (stoodP e.account).bind fun s =>
      settledP s fun s => .done (.ok (!dd && s))
  | .invited i => (diedP e.lengths).bind fun dd => (stoodP e.account).bind fun s =>
      settledP s fun s => (liveP i).bind fun l => settledP l fun l => .done (.ok (!dd && !s && l))
  | .key => (stoodP e.account).bind fun s => settledP s fun s =>
      .done (.ok (s && decide (e.len ≤ at_)))

/-- **The judgement.** `.ok b`: the rule lets the entry in, or does not. `.error n`: node `n` is
unsettled, and its claims come first. -/
def judgeP (e : Entry) : Prog ι (Except ι Bool) :=
  (askYes (.seated e.account e.len e.device)).bind fun st =>
    (askNum (.place e.account)).bind fun at_ => (opP e at_).bind fun r =>
      .done (r.map fun b => e.once && st && decide (at_ ≤ e.len) && b)

/-- The most a judgement asks. -/
def judged : Nat := 13

theorem askYes_within (q : Ask ι) : Within 1 (askYes q) :=
  Within.ask 0 q _ fun _ => Within.done 0 _

theorem askNum_within (q : Ask ι) : Within 1 (askNum q) :=
  Within.ask 0 q _ fun _ => Within.done 0 _

/-- **Where a signing entry's word rests**: on the node its device made under its account's
standing, while that device has not been dismissed since (`reuse_same`); else on a new one
(`none`). Three asks, and none of what is under the standing. -/
def enterP (e : Entry) : Prog ι (Option ι) :=
  .ask (.word e.account) fun v =>
    match v with
    | .word _ n => .ask (.signed e.account e.device n) fun w =>
        match w with
        | .made m first => (askYes (.dismissed e.account e.device first e.len)).bind fun gone =>
            .done (if gone then none else some m)
        | _ => .done none
    | _ => .done none

theorem enterP_within (e : Entry) : Within 3 (enterP (ι := ι) e) := by
  refine Within.ask 2 _ _ fun v => ?_
  split
  · refine Within.ask 1 _ _ fun w => ?_
    split
    · exact (askYes_within _).bind fun _ => Within.done 0 _
    · exact Within.done 1 _
  · exact Within.done 2 _

theorem admitsP_within (a : Nat) : Within 1 (admitsP (ι := ι) a) :=
  Within.ask 0 _ _ fun _ => Within.done 0 _

theorem wordP_within (a : Nat) : Within 1 (wordP (ι := ι) a) :=
  Within.ask 0 _ _ fun _ => Within.done 0 _

theorem stoodP_within (a : Nat) : Within 2 (stoodP (ι := ι) a) := by
  refine Within.ask 1 _ _ fun v => ?_
  split
  · exact Within.ask 0 _ _ fun _ => Within.done 0 _
  · exact Within.done 1 _

theorem liveP_within (i : Nat) : Within 2 (liveP (ι := ι) i) := by
  refine Within.ask 1 _ _ fun v => ?_
  split
  · exact Within.ask 0 _ _ fun _ => Within.done 0 _
  · exact Within.done 1 _

theorem diedP_within : ∀ l : List (Nat × Nat), Within (3 * l.length) (diedP (ι := ι) l)
  | [] => Within.done 0 _
  | p :: ps => by
    have ih : Within (3 * ps.length) (diedP (ι := ι) ps) := diedP_within ps
    simp only [diedP]
    exact ((askYes_within _).bind fun _ => (askNum_within _).bind fun _ =>
      (askYes_within _).bind fun _ => ih.bind fun _ => Within.done 0 _).mono
        (by simp only [List.length_cons]; omega)

theorem settledP_within {n : Nat} (x : Except ι Bool) {f : Bool → Prog ι (Except ι Bool)}
    (hf : ∀ b, Within n (f b)) : Within n (settledP x f) := by
  cases x with
  | ok b => exact hf b
  | error n => exact Within.done _ _

theorem lengths_two (e : Entry) : e.lengths.length ≤ 2 := by
  simp only [Entry.lengths]
  cases e.op with
  | anchor seen => cases seen <;> simp
  | _ => simp

theorem opP_within (e : Entry) (at_ : Nat) : Within 11 (opP (ι := ι) e at_) := by
  have hd : Within 6 (diedP (ι := ι) e.lengths) :=
    (diedP_within e.lengths).mono (by have := lengths_two e; omega)
  simp only [opP]
  cases e.op with
  | root => exact ((askYes_within _).bind fun _ => Within.done 0 _).mono (by omega)
  | anchor seen =>
    refine ((stoodP_within _).bind fun s => settledP_within s fun _ => ?_).mono
      (show 2 + 2 ≤ 11 by omega)
    cases seen with
    | none => exact Within.done _ _
    | some p => exact (wordP_within _).bind fun _ => (askNum_within _).bind fun _ => Within.done 0 _
  | add m seen =>
    exact (hd.bind fun _ => (stoodP_within _).bind fun s => settledP_within s fun _ =>
      (stoodP_within _).bind fun t => settledP_within t fun _ =>
        (askNum_within _).bind fun _ => Within.done 0 _).mono (by omega)
  | remove m =>
    exact (hd.bind fun _ => (stoodP_within _).bind fun s => settledP_within s fun _ =>
      (admitsP_within _).bind fun _ => Within.done 0 _).mono (by omega)
  | invite =>
    exact (hd.bind fun _ => (stoodP_within _).bind fun s => settledP_within s fun _ =>
      Within.done 0 _).mono (by omega)
  | invited i =>
    exact (hd.bind fun _ => (stoodP_within _).bind fun s => settledP_within s fun _ =>
      (liveP_within _).bind fun l => settledP_within l fun _ => Within.done 0 _).mono (by omega)
  | key =>
    exact ((stoodP_within _).bind fun s => settledP_within s fun _ => Within.done 0 _).mono
      (by omega)

/-- **A judgement asks at most `judged` rows**, whatever it is answered: whatever the length of
any chain, of the log, of any account's log, and whoever else is a member. -/
theorem judge_within (e : Entry) : Within judged (judgeP (ι := ι) e) :=
  (askYes_within _).bind fun _ => (askNum_within _).bind fun _ =>
    (opP_within e _).bind fun _ => Within.done 0 _

theorem judge_asks (e : Entry) (rows : Ask ι → Val ι) :
    ((judgeP e).run rows).2.length ≤ judged :=
  run_within (judge_within e) rows

/-- **Two stores that answer a judgement's asks alike are judged alike.** -/
theorem judge_frame (e : Entry) (rows rows' : Ask ι → Val ι)
    (h : ∀ q ∈ ((judgeP e).run rows).2, rows' q = rows q) :
    (judgeP e).run rows' = (judgeP e).run rows :=
  run_frame rows rows' _ h

/-! ## Against the rows of a log, the judgement answers the rule -/

/-- The rows the deployment holds of a log: what the fold of nodes says, and the marks. A node's
name is its chain; the judgement never looks inside one. -/
def rowsOf (logs : Nat → List AOp) (es : List Entry) (ms : Marks) : Ask Path → Val Path
  | .first => if es.isEmpty then .yes else .no
  | .seated a len d => if seated (logs a) len d then .yes else .no
  | .place a => .num (place es a)
  | .word a => match (standEach es).of a with
    | some v => .word v.1 v.2
    | none => .no
  | .settled p => if ms.alive logs es p then .alive else if ms.fell p then .fallen else .unsettled
  | .hasNode a => if hasNode es a then .yes else .no
  | .closes a lo hi => if closes (logs a) lo hi then .yes else .no
  | .invite i => match (standEach es).open_.find? (·.1 == i) with
    | some v => if (standEach es).cut ≤ i then .rests v.2 else .no
    | none => .no
  | .node p => match p with
    | [] => .no
    | q :: t => .hop q.1 q.2.1 (some t)
  | .signed _ _ _ => .no
  | .dismissed a d lo hi => if dismissedIn (logs a) lo hi d then .yes else .no

theorem yes_of (c : Bool) : (if c = true then Val.yes else Val.no : Val Path).isYes = c := by
  cases c <;> rfl

/-- A node's mark, as the rows answer it, says nothing false. -/
theorem settled_ok {logs : Nat → List AOp} {es : List Entry} {ms : Marks} (hok : ms.Ok logs es)
    (p : Path) {b : Bool}
    (h : (rowsOf logs es ms (.settled p)).settle p = .ok b) : b = !p.dead logs es := by
  simp only [rowsOf] at h
  cases ha : ms.alive logs es p with
  | true =>
    rw [ha] at h
    cases h
    simp [alive_sound hok ha]
  | false =>
    rw [ha] at h
    cases hf : ms.fell p with
    | true =>
      rw [hf] at h
      cases h
      simp [fell_sound hok hf]
    | false =>
      rw [hf] at h
      cases h

theorem stoodP_ok {logs : Nat → List AOp} {es : List Entry} {ms : Marks} (hok : ms.Ok logs es)
    {a : Nat} {b : Bool} (h : ((stoodP a).run (rowsOf logs es ms)).1 = .ok b) :
    b = stoodEach logs es a := by
  simp only [stoodP, run, rowsOf] at h
  simp only [stoodEach, Stand.now]
  cases hof : (standEach es).of a with
  | none =>
    rw [hof] at h
    cases h
    rfl
  | some v =>
    obtain ⟨adm, p⟩ := v
    rw [hof] at h
    cases adm with
    | false =>
      cases h
      simp only [Option.map_some]
      split <;> rfl
    | true =>
      simp only [run] at h
      rw [settled_ok hok p h]
      simp only [Option.map_some]
      cases hd : p.dead logs es <;> simp

theorem liveP_ok {logs : Nat → List AOp} {es : List Entry} {ms : Marks} (hok : ms.Ok logs es)
    {i : Nat} {b : Bool} (h : ((liveP i).run (rowsOf logs es ms)).1 = .ok b) :
    b = (standEach es).live logs es i := by
  simp only [liveP, run, rowsOf] at h
  simp only [Stand.live]
  cases hf : (standEach es).open_.find? (·.1 == i) with
  | none =>
    rw [hf] at h
    cases h
    rfl
  | some v =>
    rw [hf] at h
    by_cases hc : (standEach es).cut ≤ i
    · simp only [hc, ↓reduceIte, run] at h
      rw [settled_ok hok v.2 h]
      simp [hc]
    · simp only [hc, ↓reduceIte, run] at h
      cases h
      simp [hc]

theorem diedP_eq (logs : Nat → List AOp) (es : List Entry) (ms : Marks) :
    ∀ l : List (Nat × Nat), ((diedP l).run (rowsOf logs es ms)).1 =
      l.any fun p => hasNode es p.1 && closes (logs p.1) (place es p.1) p.2
  | [] => rfl
  | p :: ps => by
    simp only [diedP, run_bind, List.any_cons, diedP_eq logs es ms ps]
    simp only [askYes, askNum, run, rowsOf, yes_of, Val.toNat]

/-- An account's last word admits it exactly when the list of admitted accounts holds it: the
count the head keeps and the row a `Remove` reads say one thing. -/
theorem admits_word : ∀ (l : List (Nat × Bool × Path)) (m : Nat), (l.map (·.1)).Nodup →
    ((l.filter (·.2.1)).map (·.1)).contains m =
      (match (l.find? (·.1 == m)).map (·.2) with | some v => v.1 | none => false)
  | [], _, _ => rfl
  | x :: xs, m, h => by
    simp only [List.map_cons, List.nodup_cons] at h
    obtain ⟨hx, hxs⟩ := h
    have ih := admits_word xs m hxs
    by_cases hm : x.1 = m
    · have hfind : (x :: xs).find? (·.1 == m) = some x := by simp [hm]
      rw [hfind]
      simp only [Option.map_some]
      cases hb : x.2.1 with
      | true => simp [hb, hm]
      | false =>
        simp only [List.filter_cons, hb, Bool.false_eq_true, ↓reduceIte]
        cases hc : ((xs.filter (·.2.1)).map (·.1)).contains m with
        | false => rfl
        | true =>
          have hin : m ∈ (xs.filter (·.2.1)).map (·.1) := List.contains_iff_mem.mp hc
          obtain ⟨y, hy, hym⟩ := List.mem_map.mp hin
          exact absurd (List.mem_map.mpr ⟨y, (List.mem_filter.mp hy).1, hym.trans hm.symm⟩) hx
    · have hfind : (x :: xs).find? (·.1 == m) = xs.find? (·.1 == m) := by
        simp [hm]
      rw [hfind, ← ih]
      cases hb : x.2.1 with
      | true =>
        simp only [List.filter_cons, hb, ↓reduceIte, List.map_cons, List.contains_cons]
        have : (m == x.1) = false := by simp [Ne.symm hm]
        simp [this]
      | false => simp [hb]

theorem each_keys (es : List Entry) : ((standEach es).said.map (·.1)).Nodup := by
  have h := said_keys es
  rw [stand_once] at h
  simpa [onceAll, List.map_map, Function.comp_def] using h

theorem admitsP_eq (logs : Nat → List AOp) (es : List Entry) (ms : Marks) (m : Nat) :
    ((admitsP m).run (rowsOf logs es ms)).1 = (standEach es).admits.contains m := by
  simp only [admitsP, run, rowsOf, Stand.admits]
  rw [admits_word _ m (each_keys es)]
  simp only [Stand.of]
  cases ((standEach es).said.find? (·.1 == m)) <;> rfl

theorem wordP_eq (logs : Nat → List AOp) (es : List Entry) (ms : Marks) (a : Nat) :
    ((wordP a).run (rowsOf logs es ms)).1 = ((standEach es).of a).isSome := by
  simp only [wordP, run, rowsOf]
  cases (standEach es).of a <;> rfl

theorem settledP_ok {rows : Ask ι → Val ι} {x : Except ι Bool}
    {f : Bool → Prog ι (Except ι Bool)} {b : Bool}
    (h : ((settledP x f).run rows).1 = .ok b) : ∃ s, x = .ok s ∧ ((f s).run rows).1 = .ok b := by
  cases x with
  | ok s => exact ⟨s, rfl, h⟩
  | error n => cases h

theorem opP_ok {logs : Nat → List AOp} {es : List Entry} {ms : Marks} (hok : ms.Ok logs es)
    {e : Entry} {b : Bool}
    (h : ((opP e (place es e.account)).run (rowsOf logs es ms)).1 = .ok b) :
    b = opEach logs es e := by
  have hd := diedP_eq logs es ms e.lengths
  simp only [opP] at h
  simp only [opEach, died]
  cases hop : e.op with
  | root =>
    simp only [hop, run_bind] at h
    simp only [askYes, run, rowsOf, yes_of] at h
    cases h
    simp
  | anchor seen =>
    simp only [hop, run_bind] at h
    obtain ⟨s, hs, h⟩ := settledP_ok h
    have := stoodP_ok hok hs
    cases seen with
    | none =>
      simp only [run] at h
      cases h
      simp [this]
    | some p =>
      simp only [run_bind, wordP_eq] at h
      simp only [askNum, run, rowsOf, Val.toNat] at h
      cases h
      simp [this]
  | add m seen =>
    simp only [hop, run_bind, hd] at h
    obtain ⟨s, hs, h⟩ := settledP_ok h
    simp only [run_bind] at h
    obtain ⟨t, ht, h⟩ := settledP_ok h
    simp only [run_bind] at h
    simp only [askNum, run, rowsOf, Val.toNat] at h
    cases h
    rw [stoodP_ok hok hs, stoodP_ok hok ht]
  | remove m =>
    simp only [hop, run_bind, hd] at h
    obtain ⟨s, hs, h⟩ := settledP_ok h
    simp only [run_bind, admitsP_eq] at h
    simp only [run] at h
    cases h
    rw [stoodP_ok hok hs]
  | invite =>
    simp only [hop, run_bind, hd] at h
    obtain ⟨s, hs, h⟩ := settledP_ok h
    simp only [run] at h
    cases h
    rw [stoodP_ok hok hs]
  | invited i =>
    simp only [hop, run_bind, hd] at h
    obtain ⟨s, hs, h⟩ := settledP_ok h
    simp only [run_bind] at h
    obtain ⟨l, hl, h⟩ := settledP_ok h
    simp only [run] at h
    cases h
    rw [stoodP_ok hok hs, liveP_ok hok hl]
  | key =>
    simp only [hop, run_bind] at h
    obtain ⟨s, hs, h⟩ := settledP_ok h
    simp only [run] at h
    cases h
    rw [stoodP_ok hok hs]

/-- **Against the rows of a log the judgement answers the rule**: where it answers at all, it
answers what the fold of nodes says, with marks that say nothing false. -/
theorem judge_each {logs : Nat → List AOp} {es : List Entry} {ms : Marks} (hok : ms.Ok logs es)
    {e : Entry} {b : Bool} (h : ((judgeP e).run (rowsOf logs es ms)).1 = .ok b) :
    b = letsEach logs es e := by
  simp only [judgeP, run_bind] at h
  simp only [askYes, askNum, run, rowsOf, yes_of, Val.toNat] at h
  cases hr : ((opP e (place es e.account)).run (rowsOf logs es ms)).1 with
  | error n =>
    rw [hr] at h
    cases h
  | ok b' =>
    rw [hr] at h
    simp only [Except.map, Except.ok.injEq] at h
    rw [← h, opP_ok hok hr]
    rfl

/-- **And so what `lets` says**, on a lawful log. -/
theorem judge_lets {logs : Nat → List AOp} {es : List Entry} {ms : Marks}
    (hl : lawful logs es = true) (hok : ms.Ok logs es) {e : Entry} {b : Bool}
    (h : ((judgeP e).run (rowsOf logs es ms)).1 = .ok b) : b = lets logs es e := by
  rw [judge_each hok h, lets_each logs hl]

/-- Every mark a program could ask is settled. -/
def Settled (rows : Ask ι → Val ι) : Prop :=
  ∀ n, rows (.settled n) = .alive ∨ rows (.settled n) = .fallen

theorem stoodP_answers {rows : Ask ι → Val ι} (hs : Settled rows) (a : Nat) :
    ∃ b, ((stoodP a).run rows).1 = .ok b := by
  simp only [stoodP, run]
  split
  · rename_i n _
    simp only [run]
    rcases hs n with h | h <;> rw [h] <;> exact ⟨_, rfl⟩
  · exact ⟨false, rfl⟩

theorem liveP_answers {rows : Ask ι → Val ι} (hs : Settled rows) (i : Nat) :
    ∃ b, ((liveP i).run rows).1 = .ok b := by
  simp only [liveP, run]
  split
  · rename_i n _
    simp only [run]
    rcases hs n with h | h <;> rw [h] <;> exact ⟨_, rfl⟩
  · exact ⟨false, rfl⟩

theorem opP_answers {rows : Ask ι → Val ι} (hs : Settled rows) (e : Entry) (at_ : Nat) :
    ∃ b, ((opP e at_).run rows).1 = .ok b := by
  obtain ⟨s, h1⟩ := stoodP_answers hs e.account
  simp only [opP]
  cases e.op with
  | root => exact ⟨_, by simp only [run_bind]; rfl⟩
  | anchor seen =>
    simp only [run_bind, h1, settledP]
    cases seen with
    | none => exact ⟨_, rfl⟩
    | some p => exact ⟨_, by simp only [run_bind]; rfl⟩
  | add m seen =>
    obtain ⟨t, h2⟩ := stoodP_answers hs m
    exact ⟨_, by simp only [run_bind, h1, h2, settledP]; rfl⟩
  | remove m => exact ⟨_, by simp only [run_bind, h1, settledP]; rfl⟩
  | invite => exact ⟨_, by simp only [run_bind, h1, settledP]; rfl⟩
  | invited i =>
    obtain ⟨l, h2⟩ := liveP_answers hs i
    exact ⟨_, by simp only [run_bind, h1, h2, settledP]; rfl⟩
  | key => exact ⟨_, by simp only [run_bind, h1, settledP]; rfl⟩

/-- **Once the marks are settled the judgement answers**: `Unsettled` is said only of a node whose
mark is neither alive nor fallen, and a chain's claims settle it (`each_settles`). -/
theorem judge_answers {rows : Ask ι → Val ι} (hs : Settled rows) (e : Entry) :
    ∃ b, ((judgeP e).run rows).1 = .ok b := by
  simp only [judgeP, run_bind]
  obtain ⟨b, hb⟩ := opP_answers hs e (askNum (.place e.account) |>.run rows).1
  rw [hb]
  exact ⟨_, rfl⟩

/-! ## What keeping a device once costs a judgement -/

/-- The walk that kept a device once: is this device on the chain under node `n`? -/
def onP (a d : Nat) : Nat → ι → Prog ι Bool
  | 0, _ => .done false
  | fuel + 1, n => .ask (.node n) fun v =>
      match v with
      | .hop a' d' under =>
        if a' == a && d' == d then .done true
        else match under with
          | some u => onP a d fuel u
          | none => .done false
      | _ => .done false

/-- **The walk asks a row a hop**: on a chain that does not hold the device, as every first
word of a device under a standing finds it, the walk reads the whole chain. No number bounds it:
the chain is as long as whoever built it made it. The worker counted 7, 14, 104 and 504 rounds at
3, 10, 100 and 500 devices (`keys-local/walk/asks-as-built.jsonl`). -/
theorem once_walks (logs : Nat → List AOp) (es : List Entry) (ms : Marks) (a d : Nat) :
    ∀ (p : Path) (fuel : Nat), p.on a d = false → p.length < fuel →
      ((onP a d fuel p).run (rowsOf logs es ms)).2.length = p.length + 1
  | [], fuel, _, hf => by
    cases fuel with
    | zero => exact absurd hf (by simp)
    | succ fuel => rfl
  | q :: t, fuel, hon, hf => by
    cases fuel with
    | zero => exact absurd hf (by simp)
    | succ fuel =>
      simp only [Path.on, List.any_cons, Bool.or_eq_false_iff] at hon
      have ih := once_walks logs es ms a d t fuel (by simpa [Path.on] using hon.2)
        (by simpa using hf)
      simp only [onP, run, rowsOf, hon.1, Bool.false_eq_true, ↓reduceIte, List.length_cons]
      rw [ih]

/-! ## What the choice costs, and what once a device did not buy -/

/-- Two members removing and adding each other back, `n` times over (the worker's `cycles`). -/
def cycles : Nat → List Entry
  | 0 => [⟨0, 0, 2, .add 5 1⟩, root]
  | n + 1 => [⟨0, 0, 2, .add 5 1⟩, ⟨0, 0, 2, .remove 5⟩, ⟨5, 0, 1, .add 0 2⟩,
      ⟨5, 0, 1, .remove 0⟩] ++ cycles n

/-- One member removing and adding another back, `n` times over. -/
def churn : Nat → List Entry
  | 0 => [⟨0, 0, 2, .add 5 1⟩, root]
  | n + 1 => [⟨0, 0, 2, .add 5 1⟩, ⟨0, 0, 2, .remove 5⟩] ++ churn n

def longest (s : Stand) : Nat := (s.said.map (·.2.2.length)).foldl max 0

/-- A chain and every chain under it. -/
def under : Path → List Path
  | [] => []
  | q :: t => (q :: t) :: under t

/-- The nodes a fold keeps in use: every chain something rests on, and every chain under it. -/
def nodes (s : Stand) : List Path :=
  ((s.said.map (·.2.2) ++ s.open_.map (·.2)).flatMap under).eraseDups

/-- **A chain is as long as the admissions it came through.** Two members who add each other
back lengthen it by a hop a turn, where a device kept once held it at two: the cost of asking
nothing about the chain. One member who removes and adds another back, however often, makes no
node: its device signs under one standing, and that node is reused. -/
theorem chain_follows_admissions :
    lawful world (cycles 2) = true ∧
    [2, 4, 8, 16].map (fun n => longest (standEach (cycles n))) = [5, 9, 17, 33] ∧
    [2, 4, 8, 16].map (fun n => longest (stand (cycles n))) = [2, 2, 2, 2] ∧
    [2, 4, 8].map (fun n => (nodes (standEach (cycles n))).length) = [5, 9, 17] ∧
    [1, 8, 32].map (fun n => (nodes (standEach (churn n))).length) = [1, 1, 1] := by decide

/-- Three accounts, one device each, and two more that only stand: 1 adds 2 who adds 3; Ann
removes 2 and adds it back; 2 removes 1 and adds it back; 1 adds 4. -/
def rotated : List Entry :=
  [⟨1, 0, 1, .add 4 1⟩, ⟨2, 0, 1, .add 1 1⟩, ⟨2, 0, 1, .remove 1⟩, ⟨0, 0, 2, .add 2 1⟩,
   ⟨0, 0, 2, .remove 2⟩, ⟨2, 0, 1, .add 3 1⟩, ⟨1, 0, 1, .add 2 1⟩, ⟨0, 0, 2, .add 1 1⟩, root]

/-- **Kept once, the fold's chains are still not bounded by its devices**: three devices sign,
and five chains are in use, one for each order the devices were passed through. What once a
device bounded was a chain's length, never the state. -/
theorem once_keeps_more :
    lawful world rotated = true ∧
    (nodes (stand rotated)).length = 5 ∧
    ((rotated.filter Entry.signsNode).map fun e => (e.account, e.device)).eraseDups.length = 3 ∧
    (nodes (standEach rotated)).length = 5 := by decide

/-! ## The folds that need no path

Closure over accounts keeps a guest's guest (`account_closure_bypassed`,
`newest_admission_launders`). The other fold with no path is a cut by time: every word ordered
at or after the first word of a device since dismissed is void. It keeps nobody a dismissed
device vouched for, and it drops members that device never vouched for. -/

/-- The index of the oldest entry a since-dismissed device signed a node with. -/
def cutFrom (logs : Nat → List AOp) (es : List Entry) : Option Nat :=
  (List.range es.length).find? fun i =>
    match es[es.length - 1 - i]? with
    | some e => e.signsNode && dismissedIn (logs e.account) e.len (place es e.account) e.device
    | none => false

/-- The index of the newest entry that speaks of an account, and whether it admits. -/
def wordAt : List Entry → Nat → Option (Bool × Nat)
  | [], _ => none
  | e :: es, m =>
    if e.speaksOf = some m then some (e.op != .remove m, es.length) else wordAt es m

def cutNow (logs : Nat → List AOp) (es : List Entry) (m : Nat) : Option Now :=
  (wordAt es m).map fun w =>
    if (cutFrom logs es).any (· ≤ w.2) then .dropped else if w.1 then .member else .gone

/-- **A cut by time drops the unvouched**: D2 adds G, then Ann's own device adds B. The cleanup
by paths drops G and keeps B; the cut drops both, and B must be scanned again though no
dismissed device ever signed for it. -/
theorem cut_drops_the_unvouched :
    let es := [past, ⟨0, 0, 2, .add 5 1⟩, addG, root]
    cutNow world es 1 = some .dropped ∧ cutNow world es 5 = some .dropped ∧
    (stand es).now world es 1 = some .dropped ∧ (stand es).now world es 5 = some .member ∧
    (standEach es).now world es 5 = some .member := by decide

/-! ## A successor's question of the old log

A successor's first `Key` claims, of each account the old log's prefix admits, that it is
carried, left or fell (`Heal.ordered`). Whether an account's chain was dead at the prefix was
walked (`Heir::fell`). It is one mark instead: a mark names the length it speaks of, and is read
against the prefix, never against the old head's `killed`. -/

/-- A mark that names its length: sound as of a length of the log, or fallen at one. -/
inductive Fell where
  | sound (at_ : Nat)
  | fallen (at_ : Nat)
deriving DecidableEq, Repr

abbrev Fells := Path → Option Fell

/-- What every such mark says is so. -/
structure Fells.Ok (logs : Nat → List AOp) (es : List Entry) (fm : Fells) : Prop where
  fallen : ∀ p k, fm p = some (.fallen k) → k ≤ es.length ∧ p.dead logs (upTo es k) = true ∧
    ∀ j, j < k → p.dead logs (upTo es j) = false
  sound : ∀ p i, fm p = some (.sound i) → i ≤ es.length ∧ p.dead logs (upTo es i) = false

/-- Whether a chain was dead at the prefix `k`, by its mark alone: `none` where the mark does
not reach the prefix, and one claim at the log's present length makes it reach. -/
def prefixAnswer (fm : Fells) (k : Nat) (p : Path) : Option Bool :=
  if p.isEmpty then some false
  else match fm p with
    | some (.fallen a) => some (decide (a ≤ k))
    | some (.sound i) => if k ≤ i then some false else none
    | none => none

theorem upTo_succ {es : List Entry} {k : Nat} (h : k < es.length) :
    ∃ e, upTo es (k + 1) = e :: upTo es k := by
  have hlt : es.length - (k + 1) < es.length := by omega
  refine ⟨es[es.length - (k + 1)], ?_⟩
  simp only [upTo]
  rw [List.drop_eq_getElem_cons hlt]
  have : es.length - (k + 1) + 1 = es.length - k := by omega
  rw [this]

theorem dead_upTo {logs : Nat → List AOp} {es : List Entry} {p : Path} {j : Nat} :
    ∀ d : Nat, j + d ≤ es.length → p.dead logs (upTo es j) = true →
      p.dead logs (upTo es (j + d)) = true
  | 0, _, h => h
  | d + 1, hle, h => by
    obtain ⟨e, he⟩ := upTo_succ (es := es) (k := j + d) (by omega)
    have : j + (d + 1) = j + d + 1 := by omega
    rw [this, he]
    exact dead_mono e (dead_upTo d (by omega) h)

theorem dead_upTo_le {logs : Nat → List AOp} {es : List Entry} {p : Path} {j k : Nat}
    (hjk : j ≤ k) (hk : k ≤ es.length) (h : p.dead logs (upTo es j) = true) :
    p.dead logs (upTo es k) = true := by
  have := dead_upTo (logs := logs) (p := p) (k - j) (by omega : j + (k - j) ≤ es.length) h
  rwa [show j + (k - j) = k by omega] at this

/-- **The mark answers the prefix**: what it says of a chain at the prefix is what the fold of
the prefix says. -/
theorem prefix_answer {logs : Nat → List AOp} {es : List Entry} {fm : Fells}
    (hok : fm.Ok logs es) {k : Nat} (hk : k ≤ es.length) {p : Path} {b : Bool}
    (h : prefixAnswer fm k p = some b) : b = p.dead logs (upTo es k) := by
  simp only [prefixAnswer] at h
  split at h
  · rename_i he
    cases p with
    | nil => cases h; rfl
    | cons q t => simp at he
  · split at h
    · rename_i a hm
      obtain ⟨_, hdead, hmin⟩ := hok.fallen p a hm
      simp only [Option.some.injEq] at h
      by_cases hak : a ≤ k
      · rw [← h, dead_upTo_le hak hk hdead]
        simp [hak]
      · rw [← h, hmin k (by omega)]
        simp [hak]
    · rename_i i hm
      obtain ⟨hi, halive⟩ := hok.sound p i hm
      split at h
      · rename_i hki
        simp only [Option.some.injEq] at h
        rw [← h]
        cases hd : p.dead logs (upTo es k) with
        | false => rfl
        | true => rw [dead_upTo_le hki hi hd] at halive; exact absurd halive (by simp)
      · cases h
    · cases h

theorem upTo_append (later es : List Entry) {k : Nat} (hk : k ≤ es.length) :
    upTo (later ++ es) k = upTo es k := by
  simp only [upTo, List.length_append]
  have : later.length + es.length - k = later.length + (es.length - k) := by omega
  rw [this, List.drop_append, List.drop_eq_nil_of_le (by omega), List.nil_append,
    Nat.add_sub_cancel_left]

/-- **No later entry of the old log changes the answer**: whatever the old log orders past the
prefix, a kill among it, a mark that answers the prefix then answers as a mark did before. So a
successor's stager settles an old node once, and nobody can unsettle it. -/
theorem prefix_answer_holds {logs : Nat → List AOp} {es later : List Entry} {fm fm' : Fells}
    (hok : fm.Ok logs es) (hok' : fm'.Ok logs (later ++ es)) {k : Nat} (hk : k ≤ es.length)
    {p : Path} {b b' : Bool} (h : prefixAnswer fm k p = some b)
    (h' : prefixAnswer fm' k p = some b') : b = b' := by
  rw [prefix_answer hok hk h,
    prefix_answer hok' (by simp only [List.length_append]; omega) h', upTo_append later es hk]

/-- A claim at the log's present length makes the mark reach every prefix: it writes sound as of
that length, or fallen. -/
theorem claimed_answers (fm : Fells) (k : Nat) (p : Path) :
    (∀ a, fm p = some (.fallen a) → (prefixAnswer fm k p).isSome) ∧
    (∀ i, fm p = some (.sound i) → k ≤ i → (prefixAnswer fm k p).isSome) := by
  refine ⟨fun a h => ?_, fun i h hki => ?_⟩ <;> simp only [prefixAnswer, h] <;> split <;> simp [*]

/-! ## A claim is as local as an entry -/

/-- **A claim writes one mark.** -/
theorem claim_writes_one (logs : Nat → List AOp) (es : List Entry) (ms : Marks) (p x : Path)
    (hx : x ≠ p) : claim logs es ms p x = ms x := by
  cases p with
  | nil => rfl
  | cons q t =>
    simp only [claim]
    split
    · rfl
    · split
      · simp [Marks.set, hx]
      · split
        · simp [Marks.set, hx]
        · rfl

/-- **And reads two**: its node's and the one under it. Marks that agree on those two give the
node the same mark, whatever they hold of every other node, however long the chain under it. -/
theorem claim_frame (logs : Nat → List AOp) (es : List Entry) (ms ms' : Marks)
    (q : Nat × Nat × Nat) (t : Path) (h1 : ms t = ms' t) (h2 : ms (q :: t) = ms' (q :: t)) :
    claim logs es ms (q :: t) (q :: t) = claim logs es ms' (q :: t) (q :: t) := by
  simp only [claim, Marks.fell, Marks.alive, h1]
  repeat' split
  all_goals simp_all [Marks.set]

end RoomNode
end Embedded
