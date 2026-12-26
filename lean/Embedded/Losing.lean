/-!
# A losing carried root

Two devices open a row that has no keyring yet and each runs a call that would seat its user: each
signs a root its push carries (`docs/spec/sync/keys.yaml, Borne`). The first roots the row. The
second run finds the membership there, inserts nothing, and `Borne` refused its whole record, every
other write of it included, where Convex applies the call.

`decide` is the deployment's verdict on a record's carried root. Proposed (`Design.unsealed`): a
root of a row a keyring of its kind stands for is dropped and its record applied, where the caller
could have rooted the row by this record or the standing keyring already seats it, and, for a keyed
root, the record seals nothing.

Proved: a record applies once however often it is sent (`sent_once`); a standing root never changes
and only rooting an unrooted row names anyone in a keyring (`root_stands`, `never_widens`); a root
is dropped only where its record holds nothing sealed under it (`dropped_unsealed`); a caller that
could not root the row and holds no seat is refused, the same answer whatever stands
(`stranger_refused`, `stranger_blind`); and two devices of one account both apply, one root standing
and both finding it (`second_device`, `keyed_unsealed`, with `today_refuses` the refusal it
replaces).

Why a keyed root whose record seals is kept refused: a root that never stands files no sender
record, so the record's sealed values would reach no one (`keyed_drop_strands`, `keyed_refused`).
A value its device seals under the dropped root in a later record files no sender record either,
and the deployment refuses it as it does today. Applying those needs the device to seal them again
under the standing keyring first, which it does not. And why the drop asks for the right or the
seat: without it a stranger learns whether a row it may not read has a keyring
(`unguarded_discloses`).
-/

namespace Embedded.Losing

inductive Kind where
  | keyless
  | keyed
  deriving DecidableEq, Repr

/-- Which losing roots are dropped rather than refusing their record. -/
inductive Design where
  /-- None: `Borne` as it was. -/
  | today
  /-- A root of a row of its kind, from a caller with the right or the seat, keyed only where the
  record seals nothing. -/
  | unsealed
  /-- Any root of a rooted row, from such a caller. -/
  | keyed
  /-- A keyless root of a keyless row, from anyone. -/
  | unguarded
  deriving DecidableEq, Repr

structure Root where
  id : Nat
  kind : Kind
  deriving DecidableEq, Repr

/-- One row as the deployment holds it. -/
structure S where
  /-- The users a membership row of it names. -/
  members : List Nat
  root : Option Root
  /-- The accounts its keyring's log names. -/
  seats : List Nat
  /-- The records applied, by their receipts. -/
  applied : List Nat

def S.init : S := ⟨[], none, [], []⟩

/-- A record as its device sends it, `seating` where its handler inserts its user's membership when
there is none. A record that does not is any other write, a hostile one naming a row included. -/
structure Record where
  id : Nat
  user : Nat
  seating : Bool
  root : Root
  /-- Whether the record itself holds a value sealed under `root`. -/
  sealing : Bool

/-- Whether this run inserts its user's membership, the right to root the row. -/
def bears (s : S) (r : Record) : Bool := r.seating && !s.members.contains r.user

inductive Verdict where
  | rooted
  | dropped
  | denied
  deriving DecidableEq, Repr

def decide (d : Design) (s : S) (r : Record) : Verdict :=
  match s.root with
  | none => if bears s r then .rooted else .denied
  | some standing =>
    let entitled := bears s r || s.seats.contains r.user
    let plain := r.root.kind == .keyless && standing.kind == .keyless
    let empty := r.root.kind == standing.kind && (r.root.kind == .keyless || !r.sealing)
    match d with
    | .today => .denied
    | .unsealed => if empty && entitled then .dropped else .denied
    | .keyed => if entitled then .dropped else .denied
    | .unguarded => if plain then .dropped else .denied

/-- The push's transaction: whether it applied, and the row after it. -/
def push (d : Design) (s : S) (r : Record) : S × Bool :=
  if s.applied.contains r.id then (s, true)
  else
    let members := if bears s r then r.user :: s.members else s.members
    let applied := r.id :: s.applied
    match decide d s r with
    | .denied => (s, false)
    | .dropped => ({ s with members, applied }, true)
    | .rooted => (⟨members, some r.root, [r.user], applied⟩, true)

/-- `find`: the standing root, answered to an account its log names alone. -/
def find (s : S) (user : Nat) : Option Root :=
  if s.seats.contains user then s.root else none

/-- Whether a value sealed under `root` can file: its sender record names a standing root. -/
def files (s : S) (root : Root) : Bool := s.root == some root

/-- A keyless audience refuses every envelope (`docs/spec/fields/sealed.yaml, Audience`). -/
def seals (root : Root) : Bool := root.kind == .keyed

theorem sent_once (d : Design) (s : S) (r : Record) (h : (push d s r).2 = true) :
    push d (push d s r).1 r = ((push d s r).1, true) := by
  have key : (push d s r).1.applied.contains r.id = true := by
    by_cases a : r.id ∈ s.applied
    · simp [push, a]
    · cases v : decide d s r <;> simp_all [push]
  show (if _ then _ else _) = _
  rw [ite_eq_left key]

theorem root_stands (d : Design) (s : S) (r : Record) (k : Root) (h : s.root = some k) :
    (push d s r).1.root = some k := by
  by_cases a : r.id ∈ s.applied
  · simp [push, a, h]
  · cases v : decide d s r <;> simp_all [push]
    simp only [decide, h] at v
    cases d <;> simp only at v <;> (try split at v) <;> simp at v

theorem never_widens (d : Design) (s : S) (r : Record) (h : (push d s r).1.seats ≠ s.seats) :
    s.root = none ∧ bears s r = true := by
  by_cases a : r.id ∈ s.applied
  · simp [push, a] at h
  · cases v : decide d s r <;> simp_all [push]
    cases e : s.root with
    | none => simp only [decide, e] at v; split at v <;> simp_all
    | some k =>
      simp only [decide, e] at v
      cases d <;> simp only at v <;> (try split at v) <;> simp at v

theorem dropped_unsealed (s : S) (r : Record) (h : decide .unsealed s r = .dropped) :
    seals r.root = false ∨ r.sealing = false := by
  unfold decide at h
  split at h
  · split at h <;> simp at h
  · simp only at h
    split at h
    · rename_i c
      simp only [Bool.and_eq_true, Bool.or_eq_true, beq_iff_eq, Bool.not_eq_true'] at c
      rcases c.1.2 with plain | silent
      · exact .inl (by simp [seals, plain])
      · exact .inr silent
    · simp at h

theorem stranger_refused (s : S) (r : Record) (b : bears s r = false)
    (n : s.seats.contains r.user = false) : decide .unsealed s r = .denied := by
  unfold decide
  split <;> simp [b, -List.contains_eq_mem, n]

/-- What a stranger is answered says nothing of whether the row has a keyring. -/
theorem stranger_blind (s t : S) (r : Record) (bs : bears s r = false) (bt : bears t r = false)
    (ns : s.seats.contains r.user = false) (nt : t.seats.contains r.user = false) :
    decide .unsealed s r = decide .unsealed t r := by
  rw [stranger_refused s r bs ns, stranger_refused t r bt nt]

def shared (id : Nat) : Root := ⟨id, .keyless⟩
def sealedRoot (id : Nat) : Root := ⟨id, .keyed⟩

/-- Device `id` of user 1 opening the row. -/
def device (id : Nat) (root : Root) : Record := ⟨id, 1, true, root, root.kind == .keyed⟩

theorem today_refuses :
    (push .today (push .today S.init (device 1 (shared 1))).1 (device 2 (shared 2))).2
      = false := by
  rfl

theorem second_device :
    let first := push .unsealed S.init (device 1 (shared 1))
    let second := push .unsealed first.1 (device 2 (shared 2))
    let resent := push .unsealed second.1 (device 2 (shared 2))
    first.2 = true ∧ second.2 = true ∧ resent.2 = true ∧
      resent.1.applied = [2, 1] ∧ resent.1.root = some (shared 1) ∧
      find resent.1 1 = some (shared 1) := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩

/-- Another member opening the row at once applies too, and is named in no keyring: its user finds
none, as one seated after the row was rooted does. -/
theorem second_user :
    let first := push .unsealed S.init (device 1 (shared 1))
    let second := push .unsealed first.1 ⟨2, 2, true, shared 2, false⟩
    second.2 = true ∧ second.1.seats = [1] ∧ find second.1 2 = none := by
  refine ⟨rfl, rfl, rfl⟩

/-- A second keyed root whose record seals nothing, as a second device's seat does, applies. -/
theorem keyed_unsealed :
    let first := push .unsealed S.init (device 1 (sealedRoot 1))
    let second := push .unsealed first.1 ⟨2, 1, true, sealedRoot 2, false⟩
    second.2 = true ∧ second.1.root = some (sealedRoot 1) := by
  refine ⟨rfl, rfl⟩

/-- A second keyed root whose record seals is refused, as before. -/
theorem keyed_refused :
    (push .unsealed (push .unsealed S.init (device 1 (sealedRoot 1))).1
      (device 2 (sealedRoot 2))).2 = false := by
  rfl

theorem keyed_drop_strands :
    let first := push .keyed S.init (device 1 (sealedRoot 1))
    let second := push .keyed first.1 (device 2 (sealedRoot 2))
    second.2 = true ∧ seals (sealedRoot 2) = true ∧ files second.1 (sealedRoot 2) = false := by
  refine ⟨rfl, rfl, rfl⟩

theorem unguarded_discloses :
    let rooted := (push .unguarded S.init (device 1 (shared 1))).1
    let stranger : Record := ⟨9, 7, false, shared 9, false⟩
    (push .unguarded rooted stranger).2 = true ∧ (push .unguarded S.init stranger).2 = false := by
  refine ⟨rfl, rfl⟩

end Embedded.Losing
