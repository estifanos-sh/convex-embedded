import Embedded.Register

/-!
# The front: collecting a principal's floors (`docs/spec/fields/conflicts.yaml, Front`)

The gaps of a front over the admissions the deployment lists, and the invariants of Design A that
close them. Reuses the register of `Embedded/Register.lean`: `step`, `fold`, `collect`, `Above`,
`collect_fold`.
-/

set_option linter.unusedSimpArgs false

namespace Embedded
namespace C4R

/-! ## Gap 1: a replica outside the front resurrects a superseded write

Device `B` of principal 0 has no admission row. It stamps a frame at `L = 2` (`x := 1`) and
sends it to device `A`, which places it and then writes `x := 5` at `L = 3`, which supersedes it
(A's clock passed 2). A pushes; its row says 3; the front over the listed rows is 3, so the fold
drops A's floor. B pushes its frame last. Kept, A's floor skips it; collected, it applies and A's
later write is gone. -/

def gA : Slot Nat := { content := .val 5, floor := some (0, ⟨3, 0, 0⟩), src := some 1 }
def gB : Eff Nat := ⟨.framed 0 ⟨2, 7, 0⟩, .reset (.val 1), 2⟩

theorem gap1_resurrects :
    (fold [gB] gA).content = .val 5 ∧
    (fold [gB] (collect 0 (front [⟨3, []⟩]) gA)).content = .val 1 := by
  decide

/-! ## Gap 3 (found in review): admitted is not folded

`admissions.stamp` is the greatest stamp the writer's records were admitted at, but a fold slice
stops at `ROWS` and the writer's earlier admitted rows of the field can still be unfolded. Writer
`a` admitted a row at `L = 4` in field F, then a row at `L = 6` in field G; its stamp is 6, the
other replica's 7, so the front is 6, while `a`'s `L = 4` row of F is still to fold. `Rising`
fails for the row the deployment holds, and the collection changes the result. -/

def g3 : List Replica := [⟨6, [4]⟩, ⟨7, []⟩]

theorem gap3_admitted_not_folded :
    ¬ Rising g3 ∧ front g3 = 6 ∧
    (fold [(⟨.framed 0 ⟨4, 0, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
        { content := .val 5, floor := some (0, ⟨5, 0, 0⟩), src := some 1 }).content = .val 5 ∧
    (fold [(⟨.framed 0 ⟨4, 0, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
        (collect 0 (front g3) { content := .val 5, floor := some (0, ⟨5, 0, 0⟩), src := some 1 })).content
      = .val 1 := by
  refine ⟨?_, by decide, by decide, by decide⟩
  intro h
  have := h ⟨6, [4]⟩ (by simp [g3]) 4 (by simp)
  simp at this

/-! ## Design A: a registered front, its stamps read stale

A device states on every push its `low`: one less than the least stamp among its frames not yet
answered, its clock when none is. The deployment keeps the greatest low each device stated. A
slice collects at `F`, the least over the registered devices of the low it read, only when it
folded every row through its snapshot. -/

/-- One device's frames in stamp order, the first `done` of them answered, and its clock. -/
structure Dev where
  stamps : List Nat
  done : Nat
  clock : Nat

/-- Stamps rise and the clock is at or past every one (Lamport, `docs/spec/sync/peers.yaml, Stamp`). -/
def Dev.ok (d : Dev) : Prop :=
  d.stamps.Pairwise (· < ·) ∧ (∀ L ∈ d.stamps, L ≤ d.clock) ∧ ∀ L ∈ d.stamps, 0 < L

/-- The low a push states. -/
def Dev.low (d : Dev) : Nat :=
  match d.stamps.drop d.done with
  | [] => d.clock
  | L :: _ => L - 1

/-- Every frame of the device not yet answered, and every frame it stamps after, is above the low
it states now. -/
theorem low_below (d : Dev) (h : d.ok) :
    (∀ L ∈ d.stamps.drop d.done, d.low < L) ∧ d.low < d.clock + 1 := by
  obtain ⟨hpw, hc, hpos⟩ := h
  unfold Dev.low
  have hcd : ∀ L ∈ d.stamps.drop d.done, L ≤ d.clock :=
    fun L hL => hc L (List.mem_of_mem_drop hL)
  have hpd : ∀ L ∈ d.stamps.drop d.done, 0 < L :=
    fun L hL => hpos L (List.mem_of_mem_drop hL)
  have hp : (d.stamps.drop d.done).Pairwise (· < ·) := hpw.sublist (List.drop_sublist _ _)
  revert hcd hpd hp
  cases d.stamps.drop d.done with
  | nil => intro _ _ _; simp
  | cons x xs =>
    intro hcd hpd hp
    refine ⟨fun L hL => ?_, ?_⟩
    · rcases List.mem_cons.mp hL with rfl | hL
      · have := hpd L (by simp); simp only; omega
      · have := List.rel_of_pairwise_cons hp hL
        have := hpd x (by simp)
        simp only; omega
    · have := hcd x (by simp); have := hpd x (by simp)
      simp only; omega

/-- A device's later frames, once it has stated `low`, are its unanswered ones then and those it
stamps after: every one above. -/
def LaterOf (d : Dev) (L : Nat) : Prop := L ∈ d.stamps.drop d.done ∨ d.clock < L

theorem later_above (d : Dev) (h : d.ok) (L : Nat) (hL : LaterOf d L) : d.low < L := by
  rcases hL with hL | hL
  · exact (low_below d h).1 L hL
  · have := (low_below d h).2; omega

/-- The front a slice reads: the least low over the registered devices, as a stale read may hold
any earlier one of each (`le`), and 0 for none. -/
def frontOf : List Nat → Nat
  | [] => 0
  | x :: xs => xs.foldl min x

theorem foldl_min_le : ∀ (ys : List Nat) (m : Nat),
    ys.foldl min m ≤ m ∧ ∀ z ∈ ys, ys.foldl min m ≤ z
  | [], m => ⟨Nat.le_refl m, by simp⟩
  | z :: zs, m => by
    have ih := foldl_min_le zs (min m z)
    simp only [List.foldl_cons, List.mem_cons]
    refine ⟨by omega, fun w hw => ?_⟩
    rcases hw with rfl | hw
    · omega
    · exact ih.2 w hw

theorem frontOf_le : ∀ (l : List Nat), ∀ x ∈ l, frontOf l ≤ x
  | [], _, hx => by simp at hx
  | y :: ys, x, hx => by
    simp only [frontOf]
    rcases List.mem_cons.mp hx with rfl | hx
    · exact (foldl_min_le ys x).1
    · exact (foldl_min_le ys y).2 x hx

/-- **Design A, registered devices.** A slice reads each registered device's low stale (`read`, at
or below the low the device stated last, `stated`), and every frame of that device the slice has
not folded is later than that statement (the slice drained every row through its snapshot, which
is at or past the stale read). Then every such frame is `Above` the front. -/
theorem registered_above (ds : List Dev) (read : List Nat) (hlen : read.length = ds.length)
    (hok : ∀ d ∈ ds, d.ok) (hread : ∀ i (hi : i < ds.length), read[i]'(by omega) ≤ (ds[i]'hi).low)
    (i : Nat) (hi : i < ds.length) (L : Nat) (hL : LaterOf (ds[i]'hi) L) :
    frontOf read < L := by
  have h1 : frontOf read ≤ read[i]'(by omega) := frontOf_le read _ (List.getElem_mem _)
  have h2 := hread i hi
  have h3 := later_above (ds[i]'hi) (hok _ (List.getElem_mem _)) L hL
  omega

/-- **Design A, a device registered after the collection.** Its registration commits after the
collection, so every chunk it frames against it landed at a version past it, carrying the chunk's
mark (at or past `F`), and its clock absorbed the mark (`clock_absorbs_front`). -/
theorem late_registered_above (clock mark F : Nat) (hF : F ≤ mark) (hm : mark < cap) :
    F < stamp (max clock mark) := by
  have := clock_absorbs_front clock mark hm; omega

/-- Design A refuses a framed record stamped at or below the greatest low its writer's row holds
(a second live copy of the store: one store's stamps always rise past its own lows,
`later_above`), answering it `reclaimed`; Gap 1's resurrection is then unreachable for a copy. -/
example : ¬ ((⟨[2, 4], 2, 4⟩ : Dev).low < 3) := by decide

/-! ## Design B: the admitted front read stale, a mark, and a flip below it

The fold keeps, per keyed chunk and principal, `mark`, the greatest front it collected at. A framed
op of the principal at or below the mark is flipped (`EMBEDDED_REJECTED`, its record kept as a
`rejected` revision on its device) and never folded; every other op folds as if nothing was
collected. -/

def Below (P mark : Nat) (e : Eff V) : Bool :=
  match e.who with
  | .framed p r => p == P && decide (r.L ≤ mark)
  | .plain => false

theorem designB_invisible (P mark : Nat) (l : List (Eff V)) (s : Slot V)
    (hl : ∀ e ∈ l, e.who = .plain ∨ ∃ r, e.who = .framed P r) :
    collect P mark (fold (l.filter (fun e => !Below P mark e)) s) =
      collect P mark (fold (l.filter (fun e => !Below P mark e)) (collect P mark s)) :=
  collect_fold P mark _ s (fun e he => by
    obtain ⟨hm, hb⟩ := List.mem_filter.mp he
    rcases hl e hm with hw | ⟨r, hw⟩
    · simp [Above, hw]
    · have hn : ¬ r.L ≤ mark := by
        intro hle; simp [Below, hw, hle] at hb
      simp only [Above, hw]
      exact ⟨by trivial, by omega⟩)

/-- Gap 1 under Design B: B's frame is at or below the mark, flipped, and A's write stands. -/
example : Below 0 (front [⟨3, []⟩]) gB = true := by decide

/-! ## Rejected: a frame below the mark ranked as plain

Ranking `gB` as plain over the collected slot applies it: the resurrection of Gap 1 stays. -/

example : (fold [({ gB with who := .plain } : Eff Nat)] (collect 0 3 gA)).content = .val 1 := by
  decide

/-! ## Gap 4 (found in review): "it changes no value" holds for the principal's own ops only

`P`'s floor at `x` stands under `Q`'s reset at rank 2, so `Q`'s later frame at rank 1 applies in
commit order (Framed: another principal's write leaves the floor standing). Collected first,
`Q`'s reset sets its own floor, which skips that frame: `collect_other`, at the value. -/

theorem gap4_other_principal :
    let s : Slot Nat := { content := .val 5, floor := some (0, ⟨1, 0, 0⟩), src := some 1 }
    let q2 : Eff Nat := ⟨.framed 1 ⟨2, 0, 0⟩, .reset (.val 7), 2⟩
    let q1 : Eff Nat := ⟨.framed 1 ⟨1, 0, 0⟩, .reset (.val 9), 3⟩
    (fold [q2, q1] s).content = .val 9 ∧ (fold [q2, q1] (collect 0 1 s)).content = .val 7 := by
  decide

/-! ## Gap 4 closed: a collected floor keeps its principal

The floor `P`'s ops met at or below the front only ever ranks them past it, so its rank carries
nothing; but its principal does, for every other principal: `Q`'s reset over a floor of `P` leaves
it standing (`Who.moves`), where over none it sets its own. So the fold collects a floor of `P`
stamped at or below the front by keeping its principal at the least rank, `held`: every op of `P`
still to come outranks it as it outranked the floor, and every other principal's op meets a floor
of `P` as before. Nothing else about the slot changes (`retire_content`). -/

/-- The rank a collected floor keeps: below every framed op, all stamped from 1. -/
def held : Rank := ⟨0, 0, 0⟩

/-- Collect a floor of `P` stamped at or below `F`: it keeps `P`, at `held`. -/
def retire (P F : Nat) (s : Slot V) : Slot V :=
  match s.floor with
  | some (p, f) => if p = P ∧ f.L ≤ F then { s with floor := some (P, held) } else s
  | none => s

theorem retire_content (P F : Nat) (s : Slot V) : (retire P F s).content = s.content := by
  unfold retire; split
  · split <;> rfl
  · rfl

/-- The ops that may still reach the deployment after a collection of `P` at `F`: `P`'s framed
ops stamped past `F` (`registered_above`, `late_registered_above`), and every op of every other
principal and every plain op, whatever its stamp and order. -/
def Owned (P F : Nat) (e : Eff V) : Prop :=
  match e.who with
  | .framed p r => p = P → F < r.L
  | .plain => True

theorem retire_step (P F : Nat) (s : Slot V) (e : Eff V) (he : Owned P F e) :
    retire P F (step s e) = retire P F (step (retire P F s) e) := by
  rcases s with ⟨sc, sf, ss⟩
  rcases e with ⟨w, a, i⟩
  rcases sf with _ | ⟨q, f⟩
  · rfl
  · by_cases hc : q = P ∧ f.L ≤ F
    · obtain ⟨hq, hfl⟩ := hc
      subst hq
      rcases w with ⟨p, r⟩ | _
      · by_cases hp : p = q
        · subst hp
          have hF : F < r.L := he rfl
          have hlt : f < r := absorb_rank f r (by omega)
          have hlt0 : held < r := absorb_rank held r (by simp [held]; omega)
          have hnr : ¬ r.L ≤ F := by omega
          cases a <;> simp [step, blocks, hlt, hlt0, retire, hfl, hnr, Who.moves]
        · have hne : (q == p) = false := by simp; omega
          cases a <;> simp [step, blocks, hne, retire, hfl, Who.moves, Ne.symm hp]
      · cases a <;> simp [step, blocks, retire, hfl, Who.moves]
    · have hcol : retire P F ({ content := sc, floor := some (q, f), src := ss } : Slot V) =
          { content := sc, floor := some (q, f), src := ss } := by simp [retire, hc]
      rw [hcol]

/-- **Gap 4 closed: collection is invisible.** Over any later ops of any principals in which
`P`'s framed ops are stamped past `F`, the slot folded from the collected floor equals the slot
folded from the kept one, once its own collectable floor is collected too; its value is the same at
every step. -/
theorem retire_fold (P F : Nat) : ∀ (l : List (Eff V)) (s : Slot V), (∀ e ∈ l, Owned P F e) →
    retire P F (fold l s) = retire P F (fold l (retire P F s))
  | [], s, _ => by
    simp only [fold_nil]
    rcases s with ⟨sc, sf, ss⟩
    rcases sf with _ | ⟨q, f⟩
    · rfl
    · by_cases hc : q = P ∧ f.L ≤ F
      · obtain ⟨rfl, hfl⟩ := hc
        simp [retire, hfl, held]
      · simp [retire, hc]
  | e :: l, s, h => by
    simp only [fold_cons]
    rw [retire_fold P F l (step s e) (fun x hx => h x (by simp [hx])),
      retire_step P F s e (h e (by simp)),
      ← retire_fold P F l (step (retire P F s) e) (fun x hx => h x (by simp [hx]))]

/-- **Design A: collection is invisible.** Every frame of `P` still to come is from a device
registered before the collection (above the front, `registered_above`) or after it (above the mark,
`late_registered_above`); every other principal's op and every plain op may come in any order. So
`retire_fold` holds over them and no later result changes. -/
theorem designA_invisible (P F : Nat) (l : List (Eff V)) (s : Slot V)
    (hl : ∀ e ∈ l, match e.who with
      | .framed p r => p = P → F < r.L
      | .plain => True) :
    retire P F (fold l s) = retire P F (fold l (retire P F s)) :=
  retire_fold P F l s hl

/-- Gap 4 at the value, closed: `Q` resets at stamp 3, then at stamp 2, over `P`'s floor at 1
collected at mark 1. Kept or collected, `Q`'s writes order by commit over a floor of `P`: 9 both. -/
theorem gap4_residual :
    let s : Slot Nat := { content := .val 5, floor := some (0, ⟨1, 0, 0⟩), src := some 1 }
    let q3 : Eff Nat := ⟨.framed 1 ⟨3, 0, 0⟩, .reset (.val 7), 2⟩
    let q2 : Eff Nat := ⟨.framed 1 ⟨2, 0, 0⟩, .reset (.val 9), 3⟩
    (fold [q3, q2] s).content = .val 9 ∧ (fold [q3, q2] (retire 0 1 s)).content = .val 9 := by
  decide

/-- `gap4_other_principal`, closed the same way: 9 kept and collected. -/
theorem gap4_other_principal_closed :
    let s : Slot Nat := { content := .val 5, floor := some (0, ⟨1, 0, 0⟩), src := some 1 }
    let q2 : Eff Nat := ⟨.framed 1 ⟨2, 0, 0⟩, .reset (.val 7), 2⟩
    let q1 : Eff Nat := ⟨.framed 1 ⟨1, 0, 0⟩, .reset (.val 9), 3⟩
    (fold [q2, q1] (retire 0 1 s)).content = .val 9 := by
  decide

/-- A floor of `P` on an entry that holds no value (a take's) is collected to `held`, not removed:
an absent entry leaves no floor, and `Q`'s reset there would set its own. -/
theorem retire_keeps_taken :
    let s : Slot Nat := { content := .none, floor := some (0, ⟨1, 0, 0⟩), src := some 1 }
    let q3 : Eff Nat := ⟨.framed 1 ⟨3, 0, 0⟩, .reset (.val 7), 2⟩
    let q2 : Eff Nat := ⟨.framed 1 ⟨2, 0, 0⟩, .reset (.val 9), 3⟩
    (fold [q3, q2] (retire 0 1 s)).content = .val 9 ∧ (fold [q3, q2] {}).content = .val 7 := by
  decide

/-! ## Gap 1's gate: a device frames only against chunks landed at or past its registration

A collection of `P` at snapshot `s` writes its front `f` as `P`'s mark in each keyed chunk it
writes; a chunk read at version `v` carries the greatest mark a collection at or below `v` wrote.
A device registered at `T` is read by every collection at a snapshot at or past `T`
(`registered_above`), and by none below it. -/

/-- A collection of `P` at snapshot `s`, writing the mark `f`. -/
structure Coll where
  s : Nat
  f : Nat
deriving DecidableEq, Repr

/-- The mark of `P` a chunk read at version `v` carries. -/
def markAt (cs : List Coll) (v : Nat) : Nat :=
  (cs.filter (fun c => decide (c.s ≤ v))).foldl (fun m c => max m c.f) 0

theorem foldl_max_ge : ∀ (l : List Coll) (m : Nat),
    m ≤ l.foldl (fun m c => max m c.f) m ∧ ∀ c ∈ l, c.f ≤ l.foldl (fun m c => max m c.f) m
  | [], m => ⟨Nat.le_refl m, by simp⟩
  | c :: cs, m => by
    have ih := foldl_max_ge cs (max m c.f)
    simp only [List.foldl_cons, List.mem_cons]
    refine ⟨by omega, fun d hd => ?_⟩
    rcases hd with rfl | hd
    · omega
    · exact ih.2 d hd

theorem foldl_max_lt : ∀ (l : List Coll) (m L : Nat), m < L → (∀ c ∈ l, c.f < L) →
    l.foldl (fun m c => max m c.f) m < L
  | [], _, _, hm, _ => by simpa using hm
  | c :: cs, m, L, hm, h => by
    simp only [List.foldl_cons]
    exact foldl_max_lt cs _ L (by have := h c (by simp); omega)
      (fun d hd => h d (by simp [hd]))

theorem le_markAt (cs : List Coll) (v : Nat) (c : Coll) (hc : c ∈ cs) (hs : c.s ≤ v) :
    c.f ≤ markAt cs v :=
  (foldl_max_ge _ 0).2 c (List.mem_filter.mpr ⟨hc, by simp [hs]⟩)

/-- **The gate.** The device lands the chunk at a version `V` at or past its registration `T`, and
gives the frame a stamp `L` above the mark it landed there (its clock absorbs it, `Stamp`); every
collection that read it registered left a front below `L` (`registered_above`). Then every mark a
collection writes, before the frame arrives or after, is below `L`: whatever version of the chunk
the fold reads, the frame never meets its own principal's mark at or past its stamp, and the
refusal of `docs/spec/fields/conflicts.yaml, Front` never reaches it. -/
theorem gated_above (cs : List Coll) (T V L : Nat) (hgate : T ≤ V) (hL : markAt cs V < L)
    (hreg : ∀ c ∈ cs, T ≤ c.s → c.f < L) (W : Nat) : ¬ L ≤ markAt cs W := by
  have hall : ∀ c ∈ cs, c.f < L := by
    intro c hc
    by_cases hs : T ≤ c.s
    · exact hreg c hc hs
    · have := le_markAt cs V c hc (by omega); omega
  have : markAt cs W < L := by
    unfold markAt
    exact foldl_max_lt _ 0 L (by omega) (fun c hc => hall c (List.mem_filter.mp hc).1)
  omega

/-- Ungated, the refusal is reachable: registered at 5, the device framed at stamp 1 against the
chunk as it landed at 2, before the collection at 3 that left it out and marked 4. -/
theorem ungated_meets : markAt [⟨3, 4⟩] 2 < 1 ∧ 1 ≤ markAt [⟨3, 4⟩] 10 := by decide

/-- A wait after the stamp does not close it: the frame's stamp is its queuing commit's
(`docs/spec/sync/peers.yaml, Stamp`), so the frame of `ungated_meets` kept unsent until the chunk
lands at 6, past the registration at 5, still meets the mark 4 at its stamp 1. The gate holds only
for a stamp given after the landing at or past `T` (`gated_above`'s `hL`). -/
theorem waited_meets : 5 ≤ 6 ∧ markAt [⟨3, 4⟩] 6 = 4 ∧ 1 ≤ markAt [⟨3, 4⟩] 6 := by decide

/-! ## The clock before a session: a landing teaches it whether or not one is open

A store lands chunks before its session opens, and between a close and the next open. Before the
fix the clock lived in the session's head: a landing with no session absorbed nothing (the marks
and floors it carried were taken and dropped), and an open with no head started the clock at 0,
so a frame stamped after could meet its own principal's mark (refused) or floor (skipped). After,
the clock is the store's, kept whether or not a session is open: every landing raises it, an open
starts from it and a close keeps it (`docs/spec/sync/peers.yaml, Stamp`). -/

/-- What a store does, in its commits' order: land chunks carrying, at most, a mark or a floor of
its principal stamped `m`; open its session; close it; or queue a frame. -/
inductive Ev where
  | lands (m : Nat)
  | opens
  | closes
  | frames
deriving DecidableEq, Repr

/-- The store's clock, and whether a session is open. -/
structure Clk where
  live : Bool
  clock : Nat
deriving DecidableEq, Repr

/-- Before: the clock is the session's head, cleared at a close; a landing with none open is
dropped, and an open with none starts at 0. -/
def stepBefore (c : Clk) : Ev → Clk
  | .lands m => if c.live then { c with clock := max c.clock m } else c
  | .opens => if c.live then c else ⟨true, 0⟩
  | .closes => ⟨false, 0⟩
  | .frames => if c.live then { c with clock := stamp c.clock } else c

/-- After: one path, a session or none. -/
def stepAfter (c : Clk) : Ev → Clk
  | .lands m => { c with clock := max c.clock m }
  | .opens => { c with live := true }
  | .closes => { c with live := false }
  | .frames => if c.live then { c with clock := stamp c.clock } else c

/-- The stamp each frame queued in an open session gets, beside the greatest mark or floor the
store landed before it (`seen`). -/
def run (step : Clk → Ev → Clk) : Clk → List Ev → Nat → List (Nat × Nat)
  | _, [], _ => []
  | c, e :: es, seen =>
    let rest := run step (step c e) es (match e with | .lands m => max seen m | _ => seen)
    match e with
    | .frames => if c.live then (stamp c.clock, seen) :: rest else rest
    | _ => rest

/-- Before, a landing ahead of the open: the frame is stamped 1 under the mark or floor at 3. -/
theorem before_meets : run stepBefore ⟨false, 0⟩ [.lands 3, .opens, .frames] 0 = [(1, 3)] := by
  decide

/-- Before, a landing between a close and the next open: the same. -/
theorem before_reopen_meets :
    run stepBefore ⟨false, 0⟩ [.opens, .lands 3, .closes, .opens, .frames] 0 = [(1, 3)] := by
  decide

/-- What that stamp meets. A mark at 3 refuses it (`Front`: at or below its own principal's mark).
A floor of its own principal at 3, which another device of the principal left, skips its reset
(`blocks`, Framed): a write the device made after landing the value is folded as if it never
happened, the field keeps 5, and the device's own fold renders the same once the record folds, so
the write is lost without a refusal. -/
theorem before_skips :
    1 ≤ 3 ∧
    (fold [(⟨.framed 0 ⟨1, 0, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
        { content := .val 5, floor := some (0, ⟨3, 0, 0⟩), src := some 1 }).content = .val 5 := by
  decide

/-- After: both orders stamp the frame past what landed, and its write applies. -/
theorem after_above :
    run stepAfter ⟨false, 0⟩ [.lands 3, .opens, .frames] 0 = [(4, 3)] ∧
    run stepAfter ⟨false, 0⟩ [.opens, .lands 3, .closes, .opens, .frames] 0 = [(4, 3)] ∧
    (fold [(⟨.framed 0 ⟨4, 0, 0⟩, .reset (.val 1), 2⟩ : Eff Nat)]
        { content := .val 5, floor := some (0, ⟨3, 0, 0⟩), src := some 1 }).content = .val 1 := by
  decide

theorem run_after_above : ∀ (es : List Ev) (c : Clk) (seen : Nat),
    seen ≤ c.clock → seen < cap → (∀ m, Ev.lands m ∈ es → m < cap) →
    ∀ p ∈ run stepAfter c es seen, p.2 < p.1
  | [], _, _, _, _, _, p, hp => by simp [run] at hp
  | e :: es, c, seen, hs, hcap, hm, p, hp => by
    have hm' : ∀ m, Ev.lands m ∈ es → m < cap := fun m h => hm m (by simp [h])
    cases e with
    | lands m =>
      have := hm m (by simp)
      exact run_after_above es (stepAfter c (.lands m)) (max seen m) (by simp [stepAfter]; omega)
        (by omega) hm' p hp
    | opens => exact run_after_above es _ _ (by simpa [stepAfter] using hs) hcap hm' p hp
    | closes => exact run_after_above es _ _ (by simpa [stepAfter] using hs) hcap hm' p hp
    | frames =>
      have hst : seen < stamp c.clock := by unfold stamp; omega
      by_cases hl : c.live
      · simp only [run, hl, ↓reduceIte, List.mem_cons] at hp
        rcases hp with rfl | hp
        · exact hst
        · exact run_after_above es _ _ (by simp [stepAfter, hl]; omega) hcap hm' p hp
      · simp only [run, hl] at hp
        exact run_after_above es _ _ (by simpa [stepAfter, hl] using hs) hcap hm' p hp

/-- **The fix.** From a store that landed nothing, in any order of landings, opens, closes and
frames, every frame is stamped above every mark and floor of its principal the store landed before
it: no mark refuses it, and no floor of its own principal skips its reset (`blocks` is false). -/
theorem after_clear (es : List Ev) (hm : ∀ m, Ev.lands m ∈ es → m < cap) (P : Nat) :
    ∀ p ∈ run stepAfter ⟨false, 0⟩ es 0, ¬ p.1 ≤ p.2 ∧
      ∀ f r : Rank, f.L ≤ p.2 → r.L = p.1 → blocks (some (P, f)) (.framed P r) = false := by
  intro p hp
  have h := run_after_above es ⟨false, 0⟩ 0 (by simp) (by simp [cap]) hm p hp
  refine ⟨by omega, fun f r hf hr => ?_⟩
  have : f < r := absorb_rank f r (by omega)
  simp [blocks, this]

/-! ## Stamp at send: the gate made sound

The stamp is drawn when the frame is first sent, on a link or in a push, not when it is queued
(`docs/spec/sync/peers.yaml, Stamp`). A frame is sent through the gate: the store holds its
registration `T` and its chunks landed at a version at or past it. A landing raises the clock past
the mark its chunk carries at that version, so a stamp drawn after it is above that mark, which is
`gated_above`'s `hL`; a frame queued while the gate is shut waits unsent, and every own frame
after it, so the frames take their stamps in counter order. A gate reads only the registration
and the landings of the fields its frame writes, never a send, so no wait is on a send: the
store's first push, which registers it, goes ungated, its frames stamped as it is dispatched, and
every later wait ends on a landing at or past `T`. -/

theorem foldl_max_le : ∀ (l : List Coll) (m M : Nat), m ≤ M → (∀ c ∈ l, c.f ≤ M) →
    l.foldl (fun m c => max m c.f) m ≤ M
  | [], _, _, hm, _ => by simpa using hm
  | c :: cs, m, M, hm, h => by
    simp only [List.foldl_cons]
    exact foldl_max_le cs _ M (by have := h c (by simp); omega)
      (fun d hd => h d (by simp [hd]))

/-- A later version carries every mark an earlier one does. -/
theorem markAt_mono (cs : List Coll) (v w : Nat) (h : v ≤ w) : markAt cs v ≤ markAt cs w := by
  unfold markAt
  refine foldl_max_le _ 0 _ (Nat.zero_le _) (fun c hc => ?_)
  obtain ⟨hc, hs⟩ := List.mem_filter.mp hc
  exact le_markAt cs w c hc (by simp at hs; omega)

theorem markAt_lt_cap (cs : List Coll) (h : ∀ c ∈ cs, c.f < cap) (v : Nat) :
    markAt cs v < cap := by
  unfold markAt
  exact foldl_max_lt _ 0 cap (by simp [cap]) (fun c hc => h c (List.mem_filter.mp hc).1)

/-- The store as the gate reads it: its clock, the version its chunks landed at, its registration
once a push answer named it, and how many frames it holds queued unsent. -/
structure Gs where
  clock : Nat
  version : Nat
  reg : Option Nat
  unsent : Nat
deriving DecidableEq, Repr

/-- The gate: registered at `T`, and landed at or past it. -/
def Gs.gated (g : Gs) : Bool :=
  match g.reg with
  | some T => decide (T ≤ g.version)
  | none => false

/-- What the store does: land its chunks at version `v`; learn its registration `T` from a push
answer, the first it learns kept; queue a frame, unstamped; send its oldest unsent frame through
the gate; or dispatch the push that registers it, which stamps its frames as it goes. -/
inductive Gv where
  | lands (v : Nat)
  | registers (T : Nat)
  | queues
  | sends
  | registering
deriving DecidableEq, Repr

/-- One step, and the stamp it drew, if any. A landing older than the one held lands nothing. -/
def gstep (cs : List Coll) (g : Gs) : Gv → Gs × Option Nat
  | .lands v =>
    if g.version ≤ v then ({ g with version := v, clock := max g.clock (markAt cs v) }, none)
    else (g, none)
  | .registers T => ({ g with reg := g.reg.or (some T) }, none)
  | .queues => ({ g with unsent := g.unsent + 1 }, none)
  | .sends =>
    if 0 < g.unsent ∧ g.gated = true then
      ({ g with clock := stamp g.clock, unsent := g.unsent - 1 }, some (stamp g.clock))
    else (g, none)
  | .registering =>
    if 0 < g.unsent ∧ g.reg = none then
      ({ g with clock := stamp g.clock, unsent := g.unsent - 1 }, some (stamp g.clock))
    else (g, none)

/-- The landing invariant: the clock is at or past the mark its chunks carry where they landed. -/
def Gs.ok (cs : List Coll) (g : Gs) : Prop := markAt cs g.version ≤ g.clock

theorem gstep_ok (cs : List Coll) (hcap : ∀ c ∈ cs, c.f < cap) (g : Gs) (e : Gv)
    (h : g.ok cs) : (gstep cs g e).1.ok cs := by
  unfold Gs.ok at *
  have hm := markAt_lt_cap cs hcap g.version
  cases e with
  | lands v =>
    simp only [gstep]
    split
    · simp only; omega
    · exact h
  | registers T => exact h
  | queues => exact h
  | sends =>
    simp only [gstep]
    split
    · simp only; unfold stamp; omega
    · exact h
  | registering =>
    simp only [gstep]
    split
    · simp only; unfold stamp; omega
    · exact h

/-- Over a run from any store that keeps the invariant (one that landed nothing does), every
state keeps it. -/
theorem grun_ok (cs : List Coll) (hcap : ∀ c ∈ cs, c.f < cap) : ∀ (es : List Gv) (g : Gs),
    g.ok cs → (es.foldl (fun g e => (gstep cs g e).1) g).ok cs
  | [], _, h => h
  | e :: es, g, h => grun_ok cs hcap es _ (gstep_ok cs hcap g e h)

/-- **Gated, a stamp drawn at send is above every mark it can meet.** A frame sent through the
gate by a store whose chunks landed at `version ≥ T` is stamped past the mark there (the clock
absorbed it, `grun_ok`); with every collection that read the store registered leaving a front
below the stamp (`registered_above`: a stamp drawn after a low is above it), no mark at any
version reaches it, so the own-mark refusal of `docs/spec/fields/conflicts.yaml, Front` never
meets a gated frame. -/
theorem sent_gated (cs : List Coll) (hcap : ∀ c ∈ cs, c.f < cap) (g : Gs) (hg : g.ok cs)
    (T : Nat) (hT : g.reg = some T) (L : Nat) (hL : (gstep cs g .sends).2 = some L)
    (hreg : ∀ c ∈ cs, T ≤ c.s → c.f < L) (W : Nat) : ¬ L ≤ markAt cs W := by
  simp only [gstep] at hL
  split at hL
  · rename_i hc
    obtain ⟨_, hgate⟩ := hc
    simp only [Option.some.injEq] at hL
    subst hL
    have hv : T ≤ g.version := by simpa [Gs.gated, hT] using hgate
    have hm := markAt_lt_cap cs hcap g.version
    have hlt : markAt cs g.version < stamp g.clock := by unfold Gs.ok at hg; unfold stamp; omega
    exact gated_above cs T g.version (stamp g.clock) hv hlt hreg W
  · simp at hL

/-- **The first push cannot deadlock.** An unregistered store with a frame queued always draws a
stamp for it in the push that registers it: that push waits on nothing. -/
theorem registering_goes (cs : List Coll) (g : Gs) (hu : 0 < g.unsent) (hr : g.reg = none) :
    (gstep cs g .registering).2 = some (stamp g.clock) := by
  simp [gstep, hu, hr]

/-- **Every later wait ends on a landing.** Once registered at `T`, a landing at or past `T` and
the one held opens the gate, whatever frames are queued: the gate reads no frame, so no wait is on
another frame's send. -/
theorem lands_opens (cs : List Coll) (g : Gs) (T v : Nat) (hr : g.reg = some T) (hv : T ≤ v)
    (hver : g.version ≤ v) : (gstep cs g (.lands v)).1.gated = true := by
  simp [gstep, hver, Gs.gated, hr, hv]

/-- A registration learnt is kept: a later answer naming a later commit moves no gate. -/
theorem registers_keeps (cs : List Coll) (g : Gs) (T T' : Nat) (hr : g.reg = some T) :
    (gstep cs g (.registers T')).1.reg = some T := by
  simp [gstep, hr]

/-- **What the gate cannot cover.** The registering push stamps its frames before the store is
registered: landed at 2, it stamps 1, and a collection at 3 that left it out marks 4 before the
push commits at 5. The frame meets its principal's mark at its stamp, so the own-mark refusal of
`Front` stays, reachable for a registering push's frames alone (`sent_gated`). -/
theorem registering_meets :
    (gstep [⟨3, 4⟩] (gstep [⟨3, 4⟩] (gstep [⟨3, 4⟩] ⟨0, 0, none, 0⟩ (.lands 2)).1 .queues).1
        .registering).2 = some 1 ∧ 1 ≤ markAt [⟨3, 4⟩] 5 := by
  decide

/-- The frame of `waited_meets`, gated: registered at 5, it waits unsent at the landing at 2, and
once its chunks land at 6 the clock passes the mark 4, so its stamp at send is 5, above it. -/
theorem gated_waits :
    (gstep [⟨3, 4⟩] ⟨0, 2, some 5, 1⟩ .sends).2 = none ∧
    (gstep [⟨3, 4⟩] (gstep [⟨3, 4⟩] ⟨0, 2, some 5, 1⟩ (.lands 6)).1 .sends).2 = some 5 ∧
    ¬ 5 ≤ markAt [⟨3, 4⟩] 6 := by
  decide

/-! ## A waiting frame keeps its place

While its gate is shut an own frame holds no stamp: its rows and held records rank at `top`, above
every stamp a member draws (`docs/spec/sync/peers.yaml, Stamp`; the store's `WAITING`), and its
held records fold as an unframed record's do, standing over every floor. Its first send stamps it
one past the clock, which is past every stamp the member placed and every mark and floor it
landed, and stamps the waiting frames in counter order, so the frame stands where it stood against
every rank and floor the store holds then: the send moves nothing on its device (Principle 4).
Every field the gate reads is kept in the store (the clock and the registration in the clock
record, each landed field under its own key), so a reopen opens or shuts no gate. -/

/-- The order the store ranks rows and held records by: stamp, then author, then counter. -/
def rlt (x y : Nat × Nat × Nat) : Prop :=
  x.1 < y.1 ∨ (x.1 = y.1 ∧ (x.2.1 < y.2.1 ∨ (x.2.1 = y.2.1 ∧ x.2.2 < y.2.2)))

instance (x y : Nat × Nat × Nat) : Decidable (rlt x y) := by unfold rlt; infer_instance

/-- **Restamped, a waiting frame keeps its place against every rank the store holds.** Every
rank held has its stamp at or below the clock, so the frame at `top` and at its stamp `s`, past
the clock, compare alike with each. -/
theorem restamp_keeps (clock top s me c : Nat) (hs : clock < s) (ht : s < top)
    (r : Nat × Nat × Nat) (hr : r.1 ≤ clock) :
    (rlt r (top, me, c) ↔ rlt r (s, me, c)) ∧ (rlt (top, me, c) r ↔ rlt (s, me, c) r) := by
  obtain ⟨a, b, d⟩ := r
  simp only at hr
  simp only [rlt]
  omega

/-- The frame's place among the ranks `rs` the store holds, each stamped at or below the clock:
how many rank below it, the same before its send and after. -/
theorem place_kept (clock top s me c : Nat) (hs : clock < s) (ht : s < top)
    (rs : List (Nat × Nat × Nat)) (hr : ∀ r ∈ rs, r.1 ≤ clock) :
    (rs.filter (fun r => decide (rlt r (top, me, c)))).length =
      (rs.filter (fun r => decide (rlt r (s, me, c)))).length := by
  congr 1
  apply List.filter_congr
  intro r hm
  simp [(restamp_keeps clock top s me c hs ht r (hr r hm)).1]

/-- The waiting frames take their stamps in counter order, so at every step of it the earlier
ranks below the later: both waiting, the earlier stamped, and both stamped. -/
theorem waiting_keeps (top me c₁ c₂ s₁ s₂ : Nat) (hc : c₁ < c₂) (h : s₁ < s₂) (ht : s₂ < top) :
    rlt (top, me, c₁) (top, me, c₂) ∧ rlt (s₁, me, c₁) (top, me, c₂) ∧
      rlt (s₁, me, c₁) (s₂, me, c₂) :=
  ⟨Or.inr ⟨rfl, Or.inr ⟨rfl, hc⟩⟩, Or.inl (by simp only; omega), Or.inl h⟩

/-- An op stands over its own principal's floor `f`: an unframed one always, a framed one past
it. -/
def admitsAt : Option Nat → Nat → Bool
  | none, _ => true
  | some s, f => decide (f < s)

/-- **Restamped, a waiting frame's ops stand over the same floors.** Every floor of its principal
the store landed is at or below the clock, so the op unframed and framed at its stamp both stand. -/
theorem floor_keeps (clock s f : Nat) (hs : clock < s) (hf : f ≤ clock) :
    admitsAt none f = admitsAt (some s) f := by
  simp [admitsAt]
  omega

/-! ## A store that signs in as another principal is registered under it

A store keeps a partition per principal, each its own replica (`docs/spec/sync/auth/partitions.yaml,
Partition`), so signed in as `B` it pushes as its `B` partition's writer, fresh, never as the one it
pushed as under `A`; and `Bound` (`docs/spec/mutations/admission.yaml`) answers a writer pushed under
an identity other than its admission row's `unbound`, admitting nothing. The deployment files a
writer once, at its first admitted push, under that push's principal (`Ancestry.file`), and the
store keeps the registration in the partition's own clock record. So the store is registered once
per principal, and under `B` from its first admitted `B` push. -/

/-- An `ancestry` row: the writer, the principal it registered under, the commit that did, and the
low its first push stated. -/
structure Anc where
  w : Nat
  p : Nat
  ts : Nat
  base : Nat
deriving DecidableEq, Repr

/-- `Ancestry.file`: a writer filed is left as it is; another is filed under `p` at `ts`. -/
def file (a : List Anc) (w p ts base : Nat) : List Anc :=
  if a.any (fun r => r.w == w) then a else a ++ [⟨w, p, ts, base⟩]

/-- The writers a fold at snapshot `S` reads registered under `p`. -/
def members (a : List Anc) (p S : Nat) : List Anc :=
  a.filter (fun r => r.p == p && decide (r.ts ≤ S))

/-- `Bound`: a push of writer `w` under `p` is admitted only where `w`'s admission row names `p`,
or it has none. -/
def binds (adm : List (Nat × Nat)) (w p : Nat) : Bool :=
  match adm.find? (fun r => r.1 == w) with
  | some r => r.2 == p
  | none => true

/-- **Registered under `B` from its first `B` push.** The store's `B` writer is filed by no earlier
push, under `A` or any principal; its first admitted push at commit `t` files it under `B`, and
every fold at a snapshot at or past `t` reads it among `B`'s writers. -/
theorem switched_registered (a : List Anc) (wB B t base S : Nat)
    (hfresh : ∀ r ∈ a, r.w ≠ wB) (hS : t ≤ S) :
    (⟨wB, B, t, base⟩ : Anc) ∈ members (file a wB B t base) B S := by
  have hany : a.any (fun r => r.w == wB) = false := by
    simp only [List.any_eq_false, beq_iff_eq]
    exact hfresh
  simp [file, hany, members, hS]

/-- **In `B`'s front.** So the front such a fold reads for `B` is at or below the low the store's
first `B` push stated, and every frame the store stamps under `B` after it is above that front
(`registered_above`). -/
theorem switched_in_front (a : List Anc) (wB B t base S : Nat)
    (hfresh : ∀ r ∈ a, r.w ≠ wB) (hS : t ≤ S) :
    frontOf ((members (file a wB B t base) B S).map Anc.base) ≤ base :=
  frontOf_le _ _ (List.mem_map.mpr ⟨_, switched_registered a wB B t base S hfresh hS, rfl⟩)

/-- A store signed in as `A` (principal 0) registered writer 7 at commit 1; signed in as `B`
(principal 1) it pushes as writer 8 at commit 2, which `B`'s fold at 3 reads. -/
example : members (file (file [] 7 0 1 2) 8 1 2 4) 1 3 = [⟨8, 1, 2, 4⟩] := by decide

/-- **Why one writer per partition.** One writer for the whole store, filed once under `A`, would
be filed under `B` by no push: `B`'s fold reads none of the store's writers at any snapshot, its
front passes the store's frames, and `gap1_resurrects` follows. `Bound` keeps that writer out of
`B` instead: its push under `B` is `unbound`. -/
theorem shared_unregistered :
    members (file (file [] 7 0 1 2) 7 1 2 4) 1 10 = [] ∧ binds [(7, 0)] 7 1 = false := by
  decide

end C4R
end Embedded
