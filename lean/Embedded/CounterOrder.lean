import Embedded.Register

/-!
# A device's own records fold in counter order

The executable model of `docs/spec/fields/merge.yaml, Last` and `docs/spec/sync/peers.yaml,
Ranked` for a device's own records in one room's fold, whatever their rank. A record is framed in a
room at a rank, or alone: committed while its device stood no room for it (a relaunch before the
key slot's read answered, a launch whose slot read was refused, a room not yet come into being). An
alone record pushes plain and no member holds a frame of it.

Today an alone record ranks after every framed one (`today`), so a device that commits one alone and
then one framed folds them in the reverse of the order it made them: a keyed reset made first stands
over the one made after it (`relaunched_today`, the `seen.stamp` of a relaunched keystroke, which
refuses the next split `MOVED`).

The rule, for one room's fold: a framed record folds at its own rank, as today; an alone record
borrows the least rank its store framed in that room at or after its counter (`borrow`) and folds
there as the plain write it is, its sort position the device's own, on no wire; one with nothing to
borrow folds after every ranked record, as today. Ties fall to writer, then counter. A store's
counter runs across its writer and author rotations, which `prev` links within a room, so a store
is one writer here (`Chain`). Every frame of the room is the room principal's, whichever member's
store framed it (`seenOf`).

The input is one room's fold (`OneRoom`): a frame of another room keeps its own key and lends no
rank (`rooms_apart`). A row's switch at its answer (`peers.yaml, Switched`) refolds the records
still pending over the fresh answer; a key is a function of the room and the pending set
(`key_perm`), so the switch moves none.

* **Counter order** (`own_counter_order`, `own_in_order`): in one room's fold whose frames rise
  with their store's counter, one writer's records fold in counter order, whatever mix of alone and
  framed.
* **Frames unmoved** (`framed_unmoved`, `frames_alone`, `rooms_apart`): every framed record keeps
  today's key, a peer's and the device's own, so the order of frames is today's, and an end holding
  only the frames folds them in the order this device does.
* **Agreement** (`agree`, `agree_fold`): two ends holding one room's fold fold it in one order, so
  every name, a keyed register's and a text's alike, takes one value, in any arrival order. The
  text here (`insert`) places a later-folded insert nearer its anchor, so it depends on fold order
  as no product text does (a text field takes no room rank); agreement holds even so.
* **Cases** (`relaunched`, `queued`, `seated`, `interleaved_below`, `interleaved_above`,
  `second_device`, `answered`, `floored_before`, `floored_after`).
* **One resolution** (`nearest`, `nearest_exact`, `nearest_below`, `replaced`, `left`, `rekeyed`,
  `refused_lender`): the walk a
  device runs as a frame arrives, as a lender is framed again or leaves, and as the field is
  reopened gives each record its nearest frame above, which is the rule; the records below a
  standing frame resolve from it alone, so the walk ends there, and live and reopen agree by
  running the one walk.
* **Work** (`borrow_low`, `kept_exact`, `kept_work`, `kept_bound`, `depart`): the index keeping
  each record's borrowed rank as a store's records in one fold commit in counter order gives each
  framed record's rank to the unborrowed alone records before it and to no other, which is
  `borrow` (`borrow_low`); over any run the records it re-keys number at most the alone records,
  each re-keyed at most once, a framed one never. The bound covers the two changes such records
  see: an append, a commit in counter order, and a departure from the head, which is the only one,
  as the deployment answers a writer's pushes in counter order, so a record leaves pending, landed
  or refused, only as its writer's lowest (`depart`). No other removal is bounded here.
-/

set_option linter.unusedSimpArgs false

namespace Embedded.CounterOrder

open Embedded

/-- Framed in room `room` at rank `r`, or alone. -/
inductive Place where
  | alone
  | framed (room r : Nat)
deriving DecidableEq, Repr

/-- The rank a record framed in `room` holds there: none for one alone or framed in another room. -/
def Place.in? (room : Nat) : Place → Option Nat
  | .alone => none
  | .framed q r => if q = room then some r else none

structure Rec (α : Type) where
  writer : Nat
  counter : Nat
  place : Place
  body : α
deriving Repr

/-- A fold key, compared lexicographically: lane 0 for a ranked or borrowing record, lane 1 for one
with nothing to borrow, then rank, writer, counter. -/
structure Key where
  lane : Nat
  rank : Nat
  writer : Nat
  counter : Nat
deriving DecidableEq, Repr

namespace Key

def lt (a b : Key) : Prop :=
  a.lane < b.lane ∨ (a.lane = b.lane ∧ (a.rank < b.rank ∨ (a.rank = b.rank ∧
    (a.writer < b.writer ∨ (a.writer = b.writer ∧ a.counter < b.counter)))))

instance : LT Key := ⟨lt⟩

instance (a b : Key) : Decidable (a < b) := by
  show Decidable (lt a b); unfold lt; infer_instance

theorem lt_irrefl (a : Key) : ¬ a < a := by
  show ¬ lt a a; unfold lt; omega

theorem lt_trans {a b c : Key} : a < b → b < c → a < c := by
  show lt a b → lt b c → lt a c; unfold lt; omega

theorem lt_asymm {a b : Key} (h : a < b) : ¬ b < a :=
  fun h' => lt_irrefl a (lt_trans h h')

theorem lt_total (a b : Key) (h : a ≠ b) : a < b ∨ b < a := by
  cases a; cases b
  show lt _ _ ∨ lt _ _
  simp only [ne_eq, Key.mk.injEq] at h
  unfold lt; dsimp only; omega

end Key

variable {α σ : Type}

/-! ## The key -/

/-- The least of a list, none when it is empty. -/
def least : List Nat → Option Nat
  | [] => none
  | a :: l => some ((least l).elim a (min a))

theorem least_none : ∀ {l : List Nat}, least l = none ↔ l = []
  | [] => by simp [least]
  | a :: l => by simp [least]

theorem least_some : ∀ {l : List Nat} {m : Nat}, least l = some m → m ∈ l ∧ ∀ x ∈ l, m ≤ x
  | [], _, h => by simp [least] at h
  | a :: l, m, h => by
    simp only [least, Option.some.injEq] at h
    cases hl : least l with
    | none =>
      have hnil := least_none.mp hl
      subst hnil
      simp only [hl, Option.elim] at h; subst h; simp
    | some k =>
      simp only [hl, Option.elim] at h
      obtain ⟨hk, hall⟩ := least_some hl
      subst h
      refine ⟨?_, ?_⟩
      · rcases Nat.le_total a k with h1 | h1
        · simp [Nat.min_eq_left h1]
        · simp [Nat.min_eq_right h1, hk]
      · intro x hx
        rcases List.mem_cons.mp hx with rfl | hx
        · exact Nat.min_le_left _ _
        · exact Nat.le_trans (Nat.min_le_right _ _) (hall x hx)

/-- Lists of one membership have one least. -/
theorem least_mem {l1 l2 : List Nat} (h : ∀ x, x ∈ l1 ↔ x ∈ l2) : least l1 = least l2 := by
  cases h1 : least l1 with
  | none =>
    rw [least_none] at h1; subst h1
    symm; rw [least_none]
    exact List.eq_nil_iff_forall_not_mem.mpr fun x hx => by simpa using (h x).mpr hx
  | some m1 =>
    obtain ⟨hm1, hall1⟩ := least_some h1
    cases h2 : least l2 with
    | none =>
      rw [least_none] at h2; subst h2; simpa using (h m1).mp hm1
    | some m2 =>
      obtain ⟨hm2, hall2⟩ := least_some h2
      have := hall1 m2 ((h m2).mpr hm2)
      have := hall2 m1 ((h m1).mp hm1)
      congr 1; omega

/-- The ranks `x`'s writer framed in `room` at or after `x`'s counter. -/
def later (room : Nat) (rs : List (Rec α)) (x : Rec α) : List Nat :=
  rs.filterMap fun y =>
    if y.writer = x.writer ∧ x.counter ≤ y.counter then y.place.in? room else none

theorem mem_later {room : Nat} {rs : List (Rec α)} {x : Rec α} {m : Nat} :
    m ∈ later room rs x ↔
      ∃ y ∈ rs, y.writer = x.writer ∧ x.counter ≤ y.counter ∧ y.place = .framed room m := by
  simp only [later, List.mem_filterMap]
  constructor
  · rintro ⟨y, hy, h⟩
    by_cases hc : y.writer = x.writer ∧ x.counter ≤ y.counter
    · simp only [hc, and_self, ↓reduceIte] at h
      refine ⟨y, hy, hc.1, hc.2, ?_⟩
      cases hp : y.place with
      | alone => simp [hp, Place.in?] at h
      | framed q r =>
        simp only [hp, Place.in?] at h
        by_cases hq : q = room
        · simp only [hq, ↓reduceIte, Option.some.injEq] at h; rw [hq, h]
        · simp [hq] at h
    · simp only [hc, ↓reduceIte] at h; cases h
  · rintro ⟨y, hy, hw, hc, hp⟩
    exact ⟨y, hy, by simp [hw, hc, hp, Place.in?]⟩

/-- The rank an alone record folds at in `room`'s fold: the least its writer framed there at or
after it. -/
def borrow (room : Nat) (rs : List (Rec α)) (x : Rec α) : Option Nat := least (later room rs x)

/-- The key every record of `room`'s fold folds by: a framed record its own rank, an alone one the
rank it borrows. -/
def key (room : Nat) (rs : List (Rec α)) (x : Rec α) : Key :=
  match x.place with
  | .framed _ r => ⟨0, r, x.writer, x.counter⟩
  | .alone =>
    match borrow room rs x with
    | some r => ⟨0, r, x.writer, x.counter⟩
    | none => ⟨1, 0, x.writer, x.counter⟩

/-- Today's key: an alone record after every framed one. -/
def today (x : Rec α) : Key :=
  match x.place with
  | .framed _ r => ⟨0, r, x.writer, x.counter⟩
  | .alone => ⟨1, 0, x.writer, x.counter⟩

/-! ## Sorting by a key -/

def ins (k : Rec α → Key) (e : Rec α) : List (Rec α) → List (Rec α)
  | [] => [e]
  | y :: m => if k e < k y then e :: y :: m else y :: ins k e m

def sort (k : Rec α → Key) (l : List (Rec α)) : List (Rec α) := l.foldr (ins k) []

/-- The order a device folds `room`'s fold in. -/
def order (room : Nat) (rs : List (Rec α)) : List (Rec α) := sort (key room rs) rs

def orderToday (rs : List (Rec α)) : List (Rec α) := sort today rs

def Strict (k : Rec α → Key) (l : List (Rec α)) : Prop := l.Pairwise fun a b => k a < k b

theorem mem_ins {k : Rec α → Key} {e y : Rec α} :
    ∀ {m : List (Rec α)}, y ∈ ins k e m ↔ y = e ∨ y ∈ m
  | [] => by simp [ins]
  | z :: m => by
    unfold ins
    split
    · simp
    · simp only [List.mem_cons, mem_ins]; exact or_left_comm

theorem mem_sort {k : Rec α → Key} {y : Rec α} : ∀ {l : List (Rec α)}, y ∈ sort k l ↔ y ∈ l
  | [] => by simp [sort]
  | e :: l => by
    show y ∈ ins k e (sort k l) ↔ _
    rw [mem_ins, mem_sort]; simp

theorem strict_ins (k : Rec α → Key) (e : Rec α) :
    ∀ {m : List (Rec α)}, Strict k m → (∀ y ∈ m, k e ≠ k y) → Strict k (ins k e m)
  | [], _, _ => by simp [ins, Strict]
  | z :: m, hs, hne => by
    unfold ins
    have hs' : Strict k m := (List.pairwise_cons.mp hs).2
    have hz : ∀ y ∈ m, k z < k y := (List.pairwise_cons.mp hs).1
    split
    · rename_i hlt
      refine List.pairwise_cons.mpr ⟨?_, hs⟩
      intro y hy
      rcases List.mem_cons.mp hy with rfl | hy
      · exact hlt
      · exact Key.lt_trans hlt (hz y hy)
    · rename_i hlt
      have hzl : k z < k e := by
        rcases Key.lt_total (k e) (k z) (hne z (by simp)) with h | h
        · exact absurd h hlt
        · exact h
      refine List.pairwise_cons.mpr ⟨?_, strict_ins k e hs' fun y hy => hne y (by simp [hy])⟩
      intro y hy
      rcases mem_ins.mp hy with rfl | hy
      · exact hzl
      · exact hz y hy

/-- Keys pairwise distinct over a list. -/
def Distinct (k : Rec α → Key) (l : List (Rec α)) : Prop := l.Pairwise fun a b => k a ≠ k b

theorem strict_sort (k : Rec α → Key) : ∀ {l : List (Rec α)}, Distinct k l → Strict k (sort k l)
  | [], _ => by simp [sort, Strict]
  | e :: l, hd => by
    show Strict k (ins k e (sort k l))
    have hd' := List.pairwise_cons.mp hd
    exact strict_ins k e (strict_sort k hd'.2) fun y hy => hd'.1 y (mem_sort.mp hy)

/-- Two lists strictly ordered by one key, of one membership, are one list. -/
theorem strict_unique (k : Rec α → Key) :
    ∀ {l1 l2 : List (Rec α)}, Strict k l1 → Strict k l2 → (∀ x, x ∈ l1 ↔ x ∈ l2) → l1 = l2
  | [], [], _, _, _ => rfl
  | [], b :: _, _, _, h => by simpa using (h b).mpr (by simp)
  | a :: _, [], _, _, h => by simpa using (h a).mp (by simp)
  | a :: t1, b :: t2, h1, h2, h => by
    have p1 := List.pairwise_cons.mp h1
    have p2 := List.pairwise_cons.mp h2
    have hab : a = b := by
      refine Classical.byContradiction fun hne => ?_
      have ha : a ∈ t2 := by
        rcases List.mem_cons.mp ((h a).mp (by simp)) with h' | h'
        · exact absurd h' hne
        · exact h'
      have hb : b ∈ t1 := by
        rcases List.mem_cons.mp ((h b).mpr (by simp)) with h' | h'
        · exact absurd h'.symm hne
        · exact h'
      exact Key.lt_asymm (p1.1 b hb) (p2.1 a ha)
    subst hab
    congr 1
    refine strict_unique k p1.2 p2.2 fun x => ⟨fun hx => ?_, fun hx => ?_⟩
    · rcases List.mem_cons.mp ((h x).mp (by simp [hx])) with rfl | h'
      · exact absurd (p1.1 x hx) (Key.lt_irrefl _)
      · exact h'
    · rcases List.mem_cons.mp ((h x).mpr (by simp [hx])) with rfl | h'
      · exact absurd (p2.1 x hx) (Key.lt_irrefl _)
      · exact h'

/-! ## Counter order -/

/-- The fold is one room's: every framed record in it is framed in `room`. A row's writes rank in
the row's room (`docs/spec/sync/peers.yaml, Ranked`); a frame of another room is no input. -/
def OneRoom (room : Nat) (rs : List (Rec α)) : Prop :=
  ∀ y ∈ rs, ∀ q r, y.place = .framed q r → q = room

/-- A writer's framed ranks rise with its counter, as one room's frames of one store do: `prev`
links them across the store's writer and author rotations within the room, so each frame's depth is
past its predecessor's (`docs/spec/sync/peers.yaml, Chained`). -/
def Chain (rs : List (Rec α)) : Prop :=
  ∀ y ∈ rs, ∀ z ∈ rs, ∀ qy ry qz rz, y.writer = z.writer → y.counter ≤ z.counter →
    y.place = .framed qy ry → z.place = .framed qz rz → ry ≤ rz

theorem key_lt {a b : Key} (hl : a.lane = b.lane) (hr : a.rank ≤ b.rank) (hw : a.writer = b.writer)
    (hc : a.counter < b.counter) : a < b := by
  show Key.lt a b; unfold Key.lt; omega

/-- One writer's record before another of its, by counter, has the lesser key in one room's fold
whose frames rise (`Chain`). -/
theorem own_counter_order (room : Nat) (rs : List (Rec α)) (hone : OneRoom room rs)
    (hch : Chain rs) {x y : Rec α} (hx : x ∈ rs) (hy : y ∈ rs) (hw : x.writer = y.writer)
    (hc : x.counter < y.counter) : key room rs x < key room rs y := by
  have hsub : ∀ m, m ∈ later room rs y → m ∈ later room rs x := by
    intro m hm
    obtain ⟨z, hz, hzw, hzc, hzp⟩ := mem_later.mp hm
    exact mem_later.mpr ⟨z, hz, hzw.trans hw.symm, Nat.le_trans (Nat.le_of_lt hc) hzc, hzp⟩
  unfold key borrow
  cases hpx : x.place with
  | framed qx rx =>
    cases hpy : y.place with
    | framed qy ry =>
      dsimp only
      exact key_lt rfl (hch x hx y hy qx rx qy ry hw (Nat.le_of_lt hc) hpx hpy) hw hc
    | alone =>
      dsimp only
      cases hb : least (later room rs y) with
      | none => show Key.lt _ _; unfold Key.lt; dsimp only; omega
      | some my =>
        obtain ⟨z, hz, hzw, hzc, hzp⟩ := mem_later.mp (least_some hb).1
        have := hch x hx z hz qx rx room my (hw.trans hzw.symm)
          (Nat.le_trans (Nat.le_of_lt hc) hzc) hpx hzp
        exact key_lt rfl this hw hc
  | alone =>
    cases hpy : y.place with
    | framed qy ry =>
      have hq := hone y hy qy ry hpy
      subst hq
      have hmem : ry ∈ later qy rs x := mem_later.mpr ⟨y, hy, hw.symm, Nat.le_of_lt hc, hpy⟩
      dsimp only
      cases hb : least (later qy rs x) with
      | none => rw [least_none] at hb; simp [hb] at hmem
      | some mx => exact key_lt rfl ((least_some hb).2 ry hmem) hw hc
    | alone =>
      dsimp only
      cases hby : least (later room rs y) with
      | none =>
        cases hbx : least (later room rs x) with
        | none => exact key_lt rfl (Nat.le_refl _) hw hc
        | some mx => show Key.lt _ _; unfold Key.lt; dsimp only; omega
      | some my =>
        obtain ⟨hmy, _⟩ := least_some hby
        cases hbx : least (later room rs x) with
        | none => rw [least_none] at hbx; simpa [hbx] using hsub my hmy
        | some mx => exact key_lt rfl ((least_some hbx).2 my (hsub my hmy)) hw hc

/-- A writer's records pairwise distinct by counter, so every two records' keys differ. -/
def Ids (rs : List (Rec α)) : Prop :=
  rs.Pairwise fun a b => ¬ (a.writer = b.writer ∧ a.counter = b.counter)

theorem distinct_of_ids (k : Rec α → Key) (hk : ∀ x, (k x).writer = x.writer ∧ (k x).counter = x.counter)
    {rs : List (Rec α)} (h : Ids rs) : Distinct k rs :=
  h.imp fun {a b} hab heq => hab ⟨by rw [← (hk a).1, heq, (hk b).1], by rw [← (hk a).2, heq, (hk b).2]⟩

theorem key_ids (room : Nat) (rs : List (Rec α)) (x : Rec α) :
    (key room rs x).writer = x.writer ∧ (key room rs x).counter = x.counter := by
  unfold key; split
  · simp
  · split <;> simp

theorem today_ids (x : Rec α) : (today x).writer = x.writer ∧ (today x).counter = x.counter := by
  unfold today; split <;> simp

theorem perm_ins (k : Rec α → Key) (e : Rec α) : ∀ (m : List (Rec α)), List.Perm (ins k e m) (e :: m)
  | [] => by simp [ins]
  | z :: m => by
    unfold ins
    split
    · exact List.Perm.refl _
    · exact ((perm_ins k e m).cons z).trans (List.Perm.swap e z m)

theorem perm_sort (k : Rec α → Key) : ∀ (l : List (Rec α)), List.Perm (sort k l) l
  | [] => List.Perm.refl _
  | e :: l => (perm_ins k e (sort k l)).trans ((perm_sort k l).cons e)

theorem ids_perm {l1 l2 : List (Rec α)} (hp : List.Perm l1 l2) (h : Ids l1) : Ids l2 :=
  (hp.pairwise_iff fun hab hba => hab ⟨hba.1.symm, hba.2.symm⟩).mp h

/-- **Counter order.** In one room's fold, one writer's records stand in counter order. -/
theorem own_in_order (room : Nat) (rs : List (Rec α)) (h : Ids rs) (hone : OneRoom room rs)
    (hch : Chain rs) :
    (order room rs).Pairwise fun a b => a.writer = b.writer → a.counter < b.counter := by
  have hs := strict_sort (key room rs) (distinct_of_ids (key room rs) (key_ids room rs) h)
  have hi : Ids (order room rs) := ids_perm (perm_sort (key room rs) rs).symm h
  have hmem : ∀ x, x ∈ order room rs → x ∈ rs := fun x hx => mem_sort.mp hx
  refine List.Pairwise.imp_of_mem ?_ (hs.and hi)
  intro a b ha hb ⟨hab, hne⟩ hw
  rcases Nat.lt_trichotomy a.counter b.counter with hc | hc | hc
  · exact hc
  · exact absurd ⟨hw, hc⟩ hne
  · exact absurd hab
      (Key.lt_asymm (own_counter_order room rs hone hch (hmem b hb) (hmem a ha) hw.symm hc))

/-! ## Frames unmoved -/

/-- **Frames unmoved.** A framed record keeps today's key, a peer's and the device's own alike,
in any room: only alone records move, and only within the fold they are in. -/
theorem framed_unmoved (room : Nat) (rs : List (Rec α)) {x : Rec α} {q r : Nat}
    (hp : x.place = .framed q r) : key room rs x = today x := by
  unfold key today; simp [hp]

def Rec.framed? (x : Rec α) : Bool :=
  match x.place with
  | .alone => false
  | .framed _ _ => true

theorem key_frames (room : Nat) (rs : List (Rec α)) :
    key room (rs.filter Rec.framed?) = key room rs := by
  funext x
  have hm : ∀ m, m ∈ later room (rs.filter Rec.framed?) x ↔ m ∈ later room rs x := by
    intro m
    rw [mem_later, mem_later]
    exact ⟨fun ⟨y, hy, h⟩ => ⟨y, (List.mem_filter.mp hy).1, h⟩,
      fun ⟨y, hy, hw, hc, hp⟩ => ⟨y, List.mem_filter.mpr ⟨hy, by simp [Rec.framed?, hp]⟩, hw, hc, hp⟩⟩
  unfold key borrow
  rw [least_mem hm]

/-- **Frames alone.** An end holding only the frames, every record but the alone ones, which no
member holds a frame of, folds them in the order this device folds them among its own. -/
theorem frames_alone (room : Nat) (rs : List (Rec α)) (h : Ids rs) :
    order room (rs.filter Rec.framed?) = (order room rs).filter Rec.framed? := by
  unfold order
  rw [key_frames]
  apply strict_unique (key room rs)
  · exact strict_sort (key room rs) (distinct_of_ids (key room rs) (key_ids room rs) (h.filter _))
  · exact (strict_sort (key room rs) (distinct_of_ids (key room rs) (key_ids room rs) h)).filter _
  · intro x; simp only [mem_sort, List.mem_filter]

/-- **Rooms apart.** A store framing one record in room 1 at 10 and a later one in room 2 at 2:
in room 1's fold the first keeps 10, and an alone record between them borrows nothing from the
frame of room 2. -/
theorem rooms_apart :
    key 1 [⟨0, 0, .framed 1 10, ()⟩, ⟨0, 1, .alone, ()⟩, ⟨0, 2, .framed 2 2, ()⟩]
        (⟨0, 0, .framed 1 10, ()⟩ : Rec Unit) = ⟨0, 10, 0, 0⟩ ∧
    key 1 [⟨0, 0, .framed 1 10, ()⟩, ⟨0, 1, .alone, ()⟩, ⟨0, 2, .framed 2 2, ()⟩]
        (⟨0, 1, .alone, ()⟩ : Rec Unit) = ⟨1, 0, 0, 1⟩ := by decide

/-! ## Agreement -/

theorem key_perm (room : Nat) {rs1 rs2 : List (Rec α)} (hp : List.Perm rs1 rs2) :
    key room rs1 = key room rs2 := by
  funext x
  have hm : ∀ m, m ∈ later room rs1 x ↔ m ∈ later room rs2 x := by
    intro m
    rw [mem_later, mem_later]
    exact ⟨fun ⟨y, hy, h⟩ => ⟨y, hp.subset hy, h⟩, fun ⟨y, hy, h⟩ => ⟨y, hp.symm.subset hy, h⟩⟩
  unfold key borrow
  rw [least_mem hm]

/-- **Agreement.** Two ends holding one room's fold, in any arrival order, fold it in one order. -/
theorem agree (room : Nat) {rs1 rs2 : List (Rec α)} (hp : List.Perm rs1 rs2) (h : Ids rs1) :
    order room rs1 = order room rs2 := by
  unfold order
  rw [key_perm room hp]
  apply strict_unique (key room rs2)
  · exact strict_sort (key room rs2) (distinct_of_ids (key room rs2) (key_ids room rs2) h)
  · exact strict_sort (key room rs2) (distinct_of_ids (key room rs2) (key_ids room rs2) (ids_perm hp h))
  · intro x; simp only [mem_sort]; exact hp.mem_iff

/-- Every name, a keyed register's or a text's, takes one value at both ends: any fold over the
order agrees. -/
theorem agree_fold (room : Nat) (f : σ → Rec α → σ) (s : σ) {rs1 rs2 : List (Rec α)}
    (hp : List.Perm rs1 rs2) (h : Ids rs1) :
    (order room rs1).foldl f s = (order room rs2).foldl f s := by
  rw [agree room hp h]

/-! ## Cases -/

/-- A keystroke: its keyed reset of `seen.stamp` and its text insert `(id, anchor, char)`. -/
structure Keystroke where
  stamp : Act Nat
  text : Nat × Nat × Char
deriving Repr

/-- A keystroke's reset as `Register` folds it: an alone record is a plain write, a framed one the
room principal `P`'s at its rank, whichever member's store framed it: every frame of a room is its
scope's principal's (`docs/spec/sync/peers.yaml, Folded`). -/
def seenOf (P : Nat) (x : Rec Keystroke) : Eff Nat :=
  ⟨match x.place with
    | .alone => .plain
    | .framed _ r => .framed P ⟨r, 0, 0⟩, x.body.stamp, x.counter⟩

/-- A text insert after its anchor's char, at the end where the anchor is not yet held. -/
def insert : List (Nat × Char) → Nat × Nat × Char → List (Nat × Char)
  | [], (id, _, c) => [(id, c)]
  | (i, d) :: t, (id, a, c) => if i = a then (i, d) :: (id, c) :: t else (i, d) :: insert t (id, a, c)

/-- The room's principal: no writer's. -/
def P : Nat := 0

def seen (ord : List (Rec Keystroke)) (s : Slot Nat) : Content Nat :=
  (fold (ord.map (seenOf P)) s).content

def text (ord : List (Rec Keystroke)) : String :=
  String.ofList ((ord.foldl (fun t x => insert t x.body.text) [(0, 'x')]).map (·.2))

/-- The relaunched keystroke, committed before the key slot's read answered: alone. -/
def first : Rec Keystroke := ⟨5, 1, .alone, ⟨.reset (.val 11), (1, 0, '5')⟩⟩
/-- The keystroke after it, framed in room 0. -/
def second : Rec Keystroke := ⟨5, 2, .framed 0 5, ⟨.reset (.val 22), (2, 1, '6')⟩⟩

/-- Today the relaunched device's `seen.stamp` is its first keystroke's. -/
theorem relaunched_today : seen (orderToday [first, second]) {} = .val 11 := by decide

/-- **Relaunched.** By counter order it is its second's, as the deployment's commit order leaves
it. -/
theorem relaunched : seen (order 0 [first, second]) {} = .val 22 := by decide

/-- Its text is the same either way: an insert anchors after the char it follows. -/
theorem relaunched_text : text (orderToday [first, second]) = "x56" ∧
    text (order 0 [first, second]) = "x56" := by decide

def bare (w c : Nat) (p : Place) : Rec Unit := ⟨w, c, p, ()⟩

/-- **Queued.** A room coming into being while three records wait alone: today the frame folds
first; by counter order last. -/
theorem queued :
    (orderToday [bare 0 1 .alone, bare 0 2 .alone, bare 0 3 .alone, bare 0 4 (.framed 0 7)]).map
        (·.counter) = [4, 1, 2, 3] ∧
    (order 0 [bare 0 1 .alone, bare 0 2 .alone, bare 0 3 .alone, bare 0 4 (.framed 0 7)]).map
        (·.counter) = [1, 2, 3, 4] := by decide

/-- **Seated.** A launch whose slot read was refused writes alone, the next launch framed, then a
relaunch alone again: the record with nothing after it to borrow folds last, as today. -/
theorem seated :
    (orderToday [bare 0 1 .alone, bare 0 2 (.framed 0 4), bare 0 3 .alone]).map (·.counter) =
        [2, 1, 3] ∧
    (order 0 [bare 0 1 .alone, bare 0 2 (.framed 0 4), bare 0 3 .alone]).map (·.counter) =
        [1, 2, 3] := by decide

/-- **Interleaved.** A peer's frame ranked below the device's next frame folds before both of the
device's records, and one ranked above it after both: the alone record goes where its next frame
goes. -/
theorem interleaved_below :
    (order 0 [bare 0 1 .alone, bare 0 2 (.framed 0 5), bare 9 1 (.framed 0 3)]).map
      (fun x => (x.writer, x.counter)) = [(9, 1), (0, 1), (0, 2)] := by decide

theorem interleaved_above :
    (order 0 [bare 0 1 .alone, bare 0 2 (.framed 0 5), bare 9 1 (.framed 0 8)]).map
      (fun x => (x.writer, x.counter)) = [(0, 1), (0, 2), (9, 1)] := by decide

/-- A peer's frame between the device's two keystrokes. -/
def peer : Rec Keystroke := ⟨9, 1, .framed 0 3, ⟨.reset (.val 33), (3, 0, 'p')⟩⟩

/-- **Second device.** Another end folding the same mixed records, which reach it in another
order, shows the same `seen` and the same text. -/
theorem second_device :
    seen (order 0 [second, peer, first]) {} = seen (order 0 [first, second, peer]) {} ∧
    text (order 0 [second, peer, first]) = text (order 0 [first, second, peer]) ∧
    seen (order 0 [first, second, peer]) {} = .val 22 ∧
    text (order 0 [first, second, peer]) = "x56p" := by decide

/-- **Answered.** An end holding only the second keystroke's frame over the deployment's answer,
which carries the first, shows the `seen` this device shows. -/
theorem answered :
    (fold [seenOf P second] (fold [seenOf P first] {})).content = seen (order 0 [first, second]) {} :=
  by decide

/-- A version's fold rebuilt from the records it saw, the landed ones a store retains and the
pending ones alike: every visible own record resolved together by counter. -/
def rebuilt (room : Nat) (landed pending : List (Rec α)) : List (Rec α) :=
  order room (landed ++ pending)

/-- **Split.** A version that saw both keystrokes pending, rebuilt after the first lands while the
second stays pending, shows the second's `seen`. -/
theorem rebuilt_split : seen (rebuilt 0 [first] [second]) {} = .val 22 := by decide

/-- **Both landed.** Rebuilt after both land, it shows the same. -/
theorem rebuilt_landed : seen (rebuilt 0 [first, second] []) {} = .val 22 := by decide

/-- Ranking a landed record by its own frame alone, after every ranked record, rebuilds the split
version with the first's `seen`. -/
theorem rebuilt_own_frame :
    seen (sort (fun x => if x.counter = 1 then today x else key 0 [first, second] x)
      [first, second]) {} = .val 11 := by decide

/-- **Any split.** Which of a version's records have landed changes nothing it rebuilds. -/
theorem rebuilt_any (room : Nat) (landed pending : List (Rec α)) (h : Ids (landed ++ pending)) :
    rebuilt room landed pending = order room (pending ++ landed) :=
  agree room List.perm_append_comm h

/-- A landed room floor at 9, the room principal's. -/
def floored : Slot Nat := { content := .val 0, floor := some (P, ⟨9, 0, 0⟩) }

/-- A peer's frame ranked between the device's frame and the floor. -/
def peerBelow : Rec Keystroke := ⟨9, 1, .framed 0 8, ⟨.reset (.val 33), (3, 0, 'p')⟩⟩

/-- **Floored.** Under a landed room floor at 9, both frames, the device's at 5 and the peer's at
8, are the room principal's and below it, so both are absorbed and the plain alone keystroke
stands: before it lands and after, when the answer carries it. -/
theorem floored_before : seen (order 0 [first, second, peerBelow]) floored = .val 11 := by decide

theorem floored_after :
    seen (order 0 [second, peerBelow]) (step floored (seenOf P first)) = .val 11 := by decide

/-! ## Work -/

/-- One store's record in one room's fold, by counter: alone, or framed at rank `r`. -/
inductive Seat where
  | alone
  | framed (r : Nat)
deriving DecidableEq, Repr

def Seat.rank? : Seat → Option Nat
  | .alone => none
  | .framed r => some r

def Seat.place (room : Nat) : Seat → Place
  | .alone => .alone
  | .framed r => .framed room r

theorem Seat.place_framed {room m : Nat} : ∀ {s : Seat}, s.place room = .framed room m ↔ s = .framed m
  | .alone => by simp [Seat.place]
  | .framed r => by simp [Seat.place]

def minO : Option Nat → Option Nat → Option Nat
  | some a, some b => some (min a b)
  | some a, none => some a
  | none, b => b

theorem minO_none (b : Option Nat) : minO b none = b := by cases b <;> rfl

theorem minO_assoc (a b c : Option Nat) : minO (minO a b) c = minO a (minO b c) := by
  cases a <;> cases b <;> cases c <;> simp [minO, Nat.min_assoc]

/-- The least rank framed among `ps`. -/
def low : List Seat → Option Nat
  | [] => none
  | p :: ps => minO p.rank? (low ps)

/-- One writer's records in counter order, each with the least rank framed at or after it: what
`borrow` gives each where the writer's records are `ps`. -/
def sufmin : List Seat → List (Option Nat)
  | [] => []
  | p :: ps => low (p :: ps) :: sufmin ps

theorem low_snoc : ∀ (ps : List Seat) (p : Seat), low (ps ++ [p]) = minO (low ps) p.rank?
  | [], p => by simp [low, minO_none]; cases p.rank? <;> rfl
  | q :: ps, p => by simp only [List.cons_append, low, low_snoc ps p, minO_assoc]

theorem sufmin_snoc : ∀ (ps : List Seat) (p : Seat),
    sufmin (ps ++ [p]) = (sufmin ps).map (fun b => minO b p.rank?) ++ [p.rank?]
  | [], p => by simp [sufmin, low, minO_none]
  | q :: ps, p => by
    simp only [List.cons_append, sufmin, List.map_cons, sufmin_snoc ps p, List.cons.injEq]
    refine ⟨?_, by simp⟩
    rw [← List.cons_append, low_snoc]

theorem low_framed : ∀ {ps : List Seat} {m : Nat}, low ps = some m → .framed m ∈ ps
  | [], _, h => by simp [low] at h
  | q :: ps, m, h => by
    simp only [low] at h
    cases hq : q with
    | alone => simp only [hq, Seat.rank?, minO] at h; simp [low_framed h]
    | framed r =>
      cases hl : low ps with
      | none => simp [hq, hl, Seat.rank?, minO] at h; simp [h]
      | some k =>
        simp only [hq, hl, Seat.rank?, minO, Option.some.injEq] at h
        rcases Nat.le_total r k with h1 | h1
        · rw [Nat.min_eq_left h1] at h; simp [h]
        · rw [Nat.min_eq_right h1] at h; subst h; simp [low_framed hl]

theorem sufmin_framed : ∀ {ps : List Seat} {m : Nat}, some m ∈ sufmin ps → .framed m ∈ ps
  | [], _, h => by simp [sufmin] at h
  | q :: ps, m, h => by
    simp only [sufmin, List.mem_cons] at h
    rcases h with h | h
    · exact low_framed h.symm
    · exact List.mem_cons_of_mem _ (sufmin_framed h)

/-- One store's records in `room`'s fold at counters `c, c+1, …`, seats `ps`. -/
def recs (w room : Nat) : Nat → List Seat → List (Rec Unit)
  | _, [] => []
  | c, p :: ps => ⟨w, c, p.place room, ()⟩ :: recs w room (c + 1) ps

theorem mem_recs {w room : Nat} {y : Rec Unit} : ∀ {c : Nat} {ps : List Seat},
    y ∈ recs w room c ps ↔ ∃ (j : Nat) (h : j < ps.length), y = ⟨w, c + j, ps[j].place room, ()⟩
  | _, [] => by simp [recs]
  | c, p :: ps => by
    simp only [recs, List.mem_cons, mem_recs, List.length_cons]
    constructor
    · rintro (h | ⟨j, hj, h⟩)
      · exact ⟨0, by omega, by simpa using h⟩
      · exact ⟨j + 1, by omega, by simpa [Nat.add_assoc, Nat.add_comm 1 j] using h⟩
    · rintro ⟨j, hj, h⟩
      cases j with
      | zero => exact Or.inl (by simpa using h)
      | succ j =>
        exact Or.inr ⟨j, by omega, by simpa [Nat.add_assoc, Nat.add_comm 1 j] using h⟩

theorem low_none : ∀ {ps : List Seat}, low ps = none ↔ ∀ m, .framed m ∉ ps
  | [] => by simp [low]
  | q :: ps => by
    cases q with
    | alone => simp only [low, Seat.rank?, minO, List.mem_cons, low_none]; simp
    | framed r =>
      simp only [low, Seat.rank?, List.mem_cons]
      cases low ps <;> simp [minO]
      all_goals exact ⟨r, fun h => absurd rfl h⟩

theorem low_least : ∀ {ps : List Seat} {m : Nat}, low ps = some m → ∀ k, .framed k ∈ ps → m ≤ k
  | [], _, h, _, _ => by simp [low] at h
  | q :: ps, m, h, k, hk => by
    simp only [low] at h
    rcases List.mem_cons.mp hk with hq | hk
    · subst hq
      cases hl : low ps with
      | none => simp [hl, Seat.rank?, minO] at h; omega
      | some j =>
        simp only [hl, Seat.rank?, minO, Option.some.injEq] at h
        subst h; exact Nat.min_le_left _ _
    · cases hl : low ps with
      | none => rw [low_none] at hl; exact absurd hk (hl k)
      | some j =>
        have := low_least hl k hk
        cases q with
        | alone => simp only [hl, Seat.rank?, minO, Option.some.injEq] at h; omega
        | framed r =>
          simp only [hl, Seat.rank?, minO, Option.some.injEq] at h
          subst h; exact Nat.le_trans (Nat.min_le_right _ _) this

theorem sufmin_drop : ∀ (ps : List Seat) (i : Nat) (h : i < ps.length),
    (sufmin ps)[i]'(by
      have : ∀ qs : List Seat, (sufmin qs).length = qs.length := fun qs => by
        induction qs with
        | nil => rfl
        | cons q qs ih => simp [sufmin, ih]
      rw [this]; exact h) = low (ps.drop i)
  | [], _, h => by simp at h
  | q :: ps, 0, _ => by simp [sufmin]
  | q :: ps, i + 1, h => by
    simp only [sufmin, List.getElem_cons_succ, List.drop_succ_cons]
    exact sufmin_drop ps i (by simpa using h)

/-- **Bridge.** On one writer's records in counter order, `borrow` is `sufmin`: the index
`kept_exact` proves exact keeps the rank the rule folds each record at. -/
theorem borrow_low (w room c : Nat) (ps : List Seat) (i : Nat) (h : i < ps.length) :
    borrow room (recs w room c ps) ⟨w, c + i, ps[i].place room, ()⟩ = low (ps.drop i) := by
  have hm : ∀ m, m ∈ later room (recs w room c ps) ⟨w, c + i, ps[i].place room, ()⟩ ↔
      .framed m ∈ ps.drop i := by
    intro m
    rw [mem_later, List.mem_drop_iff_getElem]
    constructor
    · rintro ⟨y, hy, _, hc, hp⟩
      obtain ⟨j, hj, rfl⟩ := mem_recs.mp hy
      simp only at hc hp
      refine ⟨j - i, by omega, ?_⟩
      rw [← Seat.place_framed (room := room), ← hp]; congr 2; omega
    · rintro ⟨j, hj, hp⟩
      exact ⟨⟨w, c + (i + j), ps[i + j].place room, ()⟩, mem_recs.mpr ⟨i + j, by omega, rfl⟩, rfl,
        by simp, Seat.place_framed.mpr hp⟩
  unfold borrow
  cases hl : low (ps.drop i) with
  | none =>
    rw [low_none] at hl
    rw [least_none]
    exact List.eq_nil_iff_forall_not_mem.mpr fun m hm' => hl m ((hm m).mp hm')
  | some m =>
    have hmem := (hm m).mpr (low_framed hl)
    cases hb : least (later room (recs w room c ps) ⟨w, c + i, ps[i].place room, ()⟩) with
    | none => rw [least_none] at hb; simp [hb] at hmem
    | some k =>
      obtain ⟨hk, hall⟩ := least_some hb
      have h1 := hall m hmem
      have h2 := low_least hl k ((hm k).mp hk)
      congr 1; omega

/-- The index: an alone record enters unborrowed; a framed one gives its rank to every unborrowed
record before it, and the second component counts the records re-keyed. -/
def give (r : Nat) : Option Nat → Option Nat
  | none => some r
  | b => b

def unborrowed (bs : List (Option Nat)) : Nat := (bs.filter Option.isNone).length

def push : List (Option Nat) × Nat → Seat → List (Option Nat) × Nat
  | (bs, w), .alone => (bs ++ [none], w)
  | (bs, w), .framed r => (bs.map (give r) ++ [some r], w + unborrowed bs)

def kept (ps : List Seat) : List (Option Nat) × Nat := ps.foldl push ([], 0)

theorem snoc_induct {P : List Seat → Prop} (nil : P [])
    (snoc : ∀ ps p, P ps → P (ps ++ [p])) (ps : List Seat) : P ps := by
  rw [← List.reverse_reverse ps]
  induction ps.reverse with
  | nil => exact nil
  | cons p ps ih => rw [List.reverse_cons]; exact snoc _ _ ih

/-- Framed ranks rise in counter order (`Chain` for one writer). -/
def Ascent (ps : List Seat) : Prop :=
  ps.Pairwise fun a b => ∀ ra rb, a = .framed ra → b = .framed rb → ra ≤ rb

theorem kept_snoc (ps : List Seat) (p : Seat) : kept (ps ++ [p]) = push (kept ps) p := by
  simp [kept, List.foldl_append]

/-- **Exact.** The index holds each record's borrowed rank. -/
theorem kept_exact : ∀ (ps : List Seat), Ascent ps → (kept ps).1 = sufmin ps := by
  intro ps
  induction ps using snoc_induct with
  | nil => intro _; rfl
  | snoc ps p ih =>
    intro h
    have hps : Ascent ps := h.sublist (List.sublist_append_left _ _)
    have hlast := (List.pairwise_append.mp h).2.2
    rw [kept_snoc, sufmin_snoc]
    rcases hk : kept ps with ⟨bs, w⟩
    simp only [hk] at ih
    cases p with
    | alone =>
      simp only [push, Seat.rank?, minO_none, List.map_id', ih hps]
    | framed r =>
      simp only [push, Seat.rank?, ih hps]
      congr 1
      apply List.map_congr_left
      intro b hb
      cases b with
      | none => rfl
      | some m =>
        have hm := hlast (.framed m) (sufmin_framed hb) (.framed r) (by simp) m r rfl rfl
        simp [give, minO, Nat.min_eq_left hm]

theorem unborrowed_give (r : Nat) : ∀ (bs : List (Option Nat)), unborrowed (bs.map (give r)) = 0
  | [] => rfl
  | b :: bs => by
    cases b <;> simpa [unborrowed, give] using unborrowed_give r bs

/-- **Work.** The records re-keyed and the records still unborrowed together number the alone
records: each alone record is re-keyed at most once, a framed one never, so a commit costs its own
insert and the re-keys it pays for, each `O(log n)` in the index. -/
theorem kept_work : ∀ (ps : List Seat),
    (kept ps).2 + unborrowed (kept ps).1 = (ps.filter (· == .alone)).length := by
  intro ps
  induction ps using snoc_induct with
  | nil => rfl
  | snoc ps p ih =>
    rw [kept_snoc]
    rcases hk : kept ps with ⟨bs, w⟩
    simp only [hk] at ih
    cases p with
    | alone =>
      simp only [push, unborrowed, List.filter_append, List.length_append] at ih ⊢
      simp; omega
    | framed r =>
      simp only [push, List.filter_append, List.length_append]
      have := unborrowed_give r bs
      simp only [unborrowed, List.filter_append, List.length_append] at this ih ⊢
      simp; omega

theorem kept_bound (ps : List Seat) : (kept ps).2 ≤ (ps.filter (· == .alone)).length := by
  have := kept_work ps; omega

/-- **Depart.** A writer's lowest record leaving pending, landed or refused, as the deployment
answers its pushes in counter order, re-keys none. -/
theorem depart (p : Seat) (ps : List Seat) : sufmin ps = (sufmin (p :: ps)).tail := rfl

/-! ## One resolution, live and on reopen -/

/-- The above rank framed among `ps`, the lowest counter above: the nearest frame above a record
whose later records are `ps`. -/
def above : List Seat → Option Nat
  | [] => none
  | .framed r :: _ => some r
  | .alone :: ps => above ps

/-- The one resolution a device runs as a frame arrives, as a lender is framed again or leaves,
and as the field is reopened: each record's nearest frame above it, its own rank where it is
framed. -/
def nearest : List Seat → List (Option Nat)
  | [] => []
  | .framed r :: ps => some r :: nearest ps
  | .alone :: ps => above ps :: nearest ps

theorem above_framed : ∀ {ps : List Seat} {m : Nat}, above ps = some m → .framed m ∈ ps
  | [], _, h => by simp [above] at h
  | .framed r :: _, m, h => by simp only [above, Option.some.injEq] at h; subst h; simp
  | .alone :: ps, m, h => by simp only [above] at h; exact List.mem_cons_of_mem _ (above_framed h)

theorem low_above : ∀ {ps : List Seat}, Ascent ps → low ps = above ps
  | [], _ => rfl
  | .alone :: ps, h => by
    simp only [low, Seat.rank?, minO, above]
    exact low_above (List.pairwise_cons.mp h).2
  | .framed r :: ps, h => by
    have ih := low_above (List.pairwise_cons.mp h).2
    simp only [low, Seat.rank?, above, ih]
    cases hf : above ps with
    | none => rfl
    | some m =>
      have := (List.pairwise_cons.mp h).1 (.framed m) (above_framed hf) r m rfl rfl
      simp [minO, Nat.min_eq_left this]

/-- **Exact.** The resolution is the rule: under rising frames each record takes the least rank
framed at or after it. -/
theorem nearest_exact : ∀ (ps : List Seat), Ascent ps → nearest ps = sufmin ps
  | [], _ => rfl
  | .framed r :: ps, h => by
    simp only [nearest, sufmin, low_above h, above]
    rw [nearest_exact ps (List.pairwise_cons.mp h).2]
  | .alone :: ps, h => by
    simp only [nearest, sufmin, low_above h, above]
    rw [nearest_exact ps (List.pairwise_cons.mp h).2]

theorem above_append (ps qs : List Seat) (r : Nat) :
    above (ps ++ .framed r :: qs) = (above ps).elim (some r) some := by
  induction ps with
  | nil => rfl
  | cons p ps ih =>
    cases p with
    | alone => simpa [above] using ih
    | framed m => rfl

/-- **Below a frame.** The records below a standing frame resolve from it and them alone: what
stands above it, framed again, left or added, moves none of them, so a walk down from a changed
frame ends at the above standing frame below. -/
theorem nearest_below (ps qs qs' : List Seat) (r : Nat) :
    (nearest (ps ++ .framed r :: qs)).take ps.length =
      (nearest (ps ++ .framed r :: qs')).take ps.length := by
  induction ps with
  | nil => rfl
  | cons p ps ih =>
    cases p with
    | alone =>
      simp only [List.cons_append, nearest, List.length_cons, List.take_succ_cons, above_append]
      rw [ih]
    | framed m =>
      simp only [List.cons_append, nearest, List.length_cons, List.take_succ_cons]
      rw [ih]

/-- **Replaced.** A lender framed again at another rank: its alone records take the new rank, and
the records below the frame beneath them keep theirs. -/
theorem replaced :
    nearest [.framed 2, .alone, .alone, .framed 5] = [some 2, some 5, some 5, some 5] ∧
    nearest [.framed 2, .alone, .alone, .framed 9] = [some 2, some 9, some 9, some 9] := by decide

/-- **Left.** A lender leaving: its alone records take the next frame above, or none. -/
theorem left :
    nearest [.alone, .alone, .framed 9] = [some 9, some 9, some 9] ∧
    nearest [.alone, .alone] = [none, none] := by decide

/-- The seats a record held before a partial re-key, `keep` naming the survivors. -/
def survive (keep : List Bool) (ps : List Seat) : List Seat :=
  (ps.zip keep).filterMap fun (p, k) => if k then some p else none

theorem survive_sublist : ∀ (keep : List Bool) (ps : List Seat), (survive keep ps).Sublist ps
  | _, [] => by simp [survive]
  | [], _ :: _ => by simp [survive]
  | k :: keep, p :: ps => by
    have ih := survive_sublist keep ps
    unfold survive at ih ⊢
    cases k
    · simpa using ih.cons p
    · simpa using ih.cons_cons p

/-- The seat each record took before the re-key, carried to the survivors, as a copy of the lent
rank would carry it. -/
def carried (keep : List Bool) (ps : List Seat) : List (Option Nat) :=
  ((nearest ps).zip keep).filterMap fun (r, k) => if k then some r else none

/-- **Re-keyed.** After a partial re-key the device resolves the survivors once, and a reopen
resolves what it loads, the survivors: one function of one list, so live is reopen, and under
rising frames both are the rule over the survivors. -/
theorem rekeyed (keep : List Bool) (ps : List Seat) (h : Ascent ps) :
    nearest (survive keep ps) = sufmin (survive keep ps) :=
  nearest_exact _ (h.sublist (survive_sublist keep ps))

/-- **Refused lender.** E4's trace: own #1 alone, #2 framed at 7 lending it, and a re-key that
keeps #1 and refuses #2. A copied lent rank keeps 7; the resolution over the survivors, live and on
reopen, gives none. -/
theorem refused_lender :
    carried [true, false] [.alone, .framed 7] = [some 7] ∧
    nearest (survive [true, false] [.alone, .framed 7]) = [none] := by decide

end Embedded.CounterOrder
