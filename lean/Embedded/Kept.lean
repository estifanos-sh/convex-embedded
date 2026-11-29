/-!
# A record its handler kept

The model of `docs/spec/fields/log.yaml, Prepared` where a held record's replayed handler leaves
the field as it read it. Convex writes nothing to a field its handler did not write, so the record
lands as a no-op: it is logged and answered, and the fold retracts its ops (`Rec.kept`), which
`packages/embedded/src/component/chunked/fold.ts` performs and the device's answer
(`crates/remote/src/held.rs`, `Verdict::Retracted`) takes up by taking the record out of its view.

A field is a state of locations (a text's char, a list's item, a tree's node by its id, a map's
key), and an op reads and writes one location alone (`Op.run_at`): a put places what its record
minted, and an assignment, a move or a mark (`set`) and a delete, drop or unset (`drop`) are no
work at a location that holds nothing (`docs/spec/fields/conflicts.yaml, Retracted`; the list
law of `packages/embedded/src/sequence/chunk/fold.ts`: "an op on an item the list does not hold
is no work"). The fold takes a log's records in order (`fold`), every one of them total.

The theorems are the ruling's three asks. A kept record's effect on the field is the identity
(`kept_identity`, `fold_kept`), and retracting its ops in the fold is logging none
(`retract_logs_none`), so the log keeps the record and nothing else moves; every log folds as its
records the handlers did not keep (`fold_unkept`). A later record that anchored on what the kept
record minted still applies: an op on what it named is no work (`anchored_no_work`), every other
location stands as it would had the kept record applied (`retract_frame`), and the device that
takes the record out of its view folds what the deployment folds (`view_agrees`). No other
writer's write is reverted: past a write at a location, records the handlers kept and records
that touch it not leave it as that write left it (`write_stands`). The judge this replaces wrote
`render(S)` back, the value the handler read on its own stale `S`, and that reverts a write of
another writer logged before it (`read_back_reverts`).
-/

namespace Embedded.Kept

/-- A location of the field. -/
abbrev Loc := Nat

/-- What a location holds, none when nothing stands there. -/
abbrev State := Loc → Option Int

/-- `s` with `ℓ` holding `v`. -/
def update (s : State) (ℓ : Loc) (v : Option Int) : State := fun j => if j = ℓ then v else s j

inductive Op where
  /-- A char, item, node or key placed at `ℓ`, minted by the record that places it. -/
  | put (ℓ : Loc) (v : Int)
  /-- An assignment of what `ℓ` holds: a set, a move, a mark, a map key's edit. -/
  | set (ℓ : Loc) (v : Int)
  /-- A delete, drop or unset of `ℓ`. -/
  | drop (ℓ : Loc)
deriving DecidableEq, Repr

/-- The one location an op reads and writes. -/
def Op.loc : Op → Loc
  | .put ℓ _ | .set ℓ _ | .drop ℓ => ℓ

/-- What an op leaves at its location, given what that held. -/
def Op.at : Op → Option Int → Option Int
  | .put _ v, _ => some v
  | .set _ v, some _ => some v
  | .set _ _, none => none
  | .drop _, _ => none

def Op.run (o : Op) (s : State) : State := update s o.loc (o.at (s o.loc))

/-- A record's ops on the field, and whether its handler kept the field as it read it. -/
structure Rec where
  ops : List Op
  kept : Bool

/-- The fold of one record: a kept one's ops are retracted. -/
def Rec.run (r : Rec) (s : State) : State :=
  if r.kept then s else r.ops.foldl (fun s o => o.run s) s

/-- A log's records folded in its order. -/
def fold (s : State) (log : List Rec) : State := log.foldl (fun s r => r.run s) s

/-- Whether a record reads or writes `ℓ`. -/
def Rec.touches (r : Rec) (ℓ : Loc) : Bool := r.ops.any (·.loc == ℓ)

theorem fold_append (s : State) (a b : List Rec) : fold s (a ++ b) = fold (fold s a) b := by
  simp [fold, List.foldl_append]

/-! ## A kept record is the identity -/

theorem kept_identity (r : Rec) (h : r.kept = true) (s : State) : r.run s = s := by
  simp [Rec.run, h]

/-- Wherever a kept record stands in the log, the log folds as it does without it. -/
theorem fold_kept (s : State) (pre post : List Rec) (r : Rec) (h : r.kept = true) :
    fold s (pre ++ r :: post) = fold s (pre ++ post) := by
  rw [fold_append, fold_append]
  simp only [fold, List.foldl_cons]
  rw [show r.run (List.foldl (fun s r => r.run s) s pre) = _ from kept_identity r h _]

/-- Retracting a record's ops in the fold is logging it with none. -/
theorem retract_logs_none (r : Rec) (h : r.kept = true) :
    r.run = ({ ops := [], kept := false } : Rec).run := by
  funext s
  simp [Rec.run, h]

/-- A log folds as its records the handlers did not keep. -/
theorem fold_unkept : ∀ (log : List Rec) (s : State),
    fold s log = fold s (log.filter (fun r => !r.kept))
  | [], _ => rfl
  | r :: rs, s => by
    cases h : r.kept with
    | true =>
      simp only [fold, List.foldl_cons, List.filter_cons, h]
      rw [kept_identity r h]
      exact fold_unkept rs s
    | false =>
      simp only [fold, List.foldl_cons, List.filter_cons, h]
      exact fold_unkept rs _

/-! ## Later records still apply -/

theorem Op.run_at (o : Op) (s : State) (ℓ : Loc) :
    o.run s ℓ = if ℓ = o.loc then o.at (s o.loc) else s ℓ := by simp [Op.run, update]

/-- An op on what the field does not hold, the kept record's minted ids among it, is no work. -/
theorem anchored_no_work (s : State) (ℓ : Loc) (v : Int) (h : s ℓ = none) :
    (Op.set ℓ v).run s = s ∧ (Op.drop ℓ).run s = s := by
  constructor <;> funext j <;> by_cases hj : j = ℓ <;> simp [Op.run, update, Op.loc, Op.at, hj, h]

/-- Two states alike at `ℓ` stay alike there under any op. -/
theorem Op.run_agree (o : Op) {s t : State} {ℓ : Loc} (h : s ℓ = t ℓ) : o.run s ℓ = o.run t ℓ := by
  rw [Op.run_at, Op.run_at]
  by_cases hl : ℓ = o.loc
  · subst hl; simp [h]
  · simp [hl, h]

theorem ops_agree : ∀ (os : List Op) {s t : State} {ℓ : Loc}, s ℓ = t ℓ →
    os.foldl (fun s o => o.run s) s ℓ = os.foldl (fun s o => o.run s) t ℓ
  | [], _, _, _, h => h
  | o :: os, _, _, _, h => ops_agree os (o.run_agree h)

theorem Rec.run_agree (r : Rec) {s t : State} {ℓ : Loc} (h : s ℓ = t ℓ) :
    r.run s ℓ = r.run t ℓ := by
  unfold Rec.run
  split
  · exact h
  · exact ops_agree r.ops h

theorem fold_agree : ∀ (log : List Rec) {s t : State} {ℓ : Loc}, s ℓ = t ℓ →
    fold s log ℓ = fold t log ℓ
  | [], _, _, _, h => h
  | r :: rs, _, _, _, h => fold_agree rs (r.run_agree h)

/-- Ops that touch not `ℓ` leave it. -/
theorem ops_apart : ∀ (os : List Op) (s : State) (ℓ : Loc), os.all (·.loc != ℓ) = true →
    os.foldl (fun s o => o.run s) s ℓ = s ℓ
  | [], _, _, _ => rfl
  | o :: os, s, ℓ, h => by
    simp only [List.all_cons, Bool.and_eq_true, bne_iff_ne, ne_eq] at h
    simp only [List.foldl_cons]
    rw [ops_apart os _ ℓ (by simpa using h.2), Op.run_at]
    simp [Ne.symm h.1]

/-- A record that touches not `ℓ` leaves it. -/
theorem Rec.run_apart (r : Rec) (s : State) (ℓ : Loc) (h : r.touches ℓ = false) :
    r.run s ℓ = s ℓ := by
  unfold Rec.run
  split
  · rfl
  · apply ops_apart
    simp only [Rec.touches, List.any_eq_false, beq_iff_eq] at h
    simpa [List.all_eq_true] using h

/-- Every location the kept record touches not stands, through every later record, as it would
had the record applied: its retraction moves only what it minted or named. -/
theorem retract_frame (s : State) (r : Rec) (later : List Rec) (ℓ : Loc)
    (h : r.touches ℓ = false) :
    fold s ({ r with kept := true } :: later) ℓ = fold s ({ r with kept := false } :: later) ℓ := by
  simp only [fold, List.foldl_cons]
  apply fold_agree
  rw [kept_identity { r with kept := true } rfl,
    Rec.run_apart { r with kept := false } s ℓ (by simpa [Rec.touches] using h)]

/-- The device takes a kept record out of its view (`Verdict::Retracted`): its own records after it,
over any head, fold as the deployment's log folds them. -/
theorem view_agrees (head : State) (r : Rec) (h : r.kept = true) (pending : List Rec) :
    fold head (r :: pending) = fold head pending :=
  fold_kept head [] pending r h

/-! ## No other writer's write is reverted -/

/-- Past a write at `ℓ`, records the handlers kept and records that touch it not leave `ℓ` as
that write left it. -/
theorem write_stands (s : State) (pre post : List Rec) (p : Rec) (ℓ : Loc)
    (h : ∀ r ∈ post, r.kept = true ∨ r.touches ℓ = false) :
    fold s (pre ++ p :: post) ℓ = fold s (pre ++ [p]) ℓ := by
  rw [fold_append, fold_append]
  simp only [fold, List.foldl_cons, List.foldl_nil]
  generalize p.run (List.foldl (fun s r => r.run s) s pre) = t
  induction post generalizing t with
  | nil => rfl
  | cons r rs ih =>
    simp only [List.foldl_cons]
    rw [ih (fun q hq => h q (List.mem_cons_of_mem r hq))]
    rcases h r (List.mem_cons_self ..) with hk | ht
    · rw [kept_identity r hk]
    · exact Rec.run_apart r t ℓ ht

/-- The judge this replaces: key `c` (location 2) holds 3; device 1 drops it, logged before
device 2's call checks on a stale `S` that still holds it; device 2's handler kept what it read
of its own drop of `c`, and a correction writing `render(S)` back puts 3 again. Retracted, the
first device's drop stands. -/
theorem read_back_reverts :
    let s : State := fun ℓ => if ℓ = 2 then some 3 else none
    let d1 : Rec := { ops := [.drop 2], kept := false }
    fold s [d1, { ops := [.drop 2, .put 2 3], kept := false }] 2 = some 3 ∧
      fold s [d1, { ops := [.drop 2], kept := true }] 2 = none := by
  decide

end Embedded.Kept
