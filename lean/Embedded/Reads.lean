/-!
# A held field read by a record that does not name it

The model of `docs/spec/fields/merge.yaml, Reads` and `docs/spec/fields/log.yaml, Prepared` for
the fields a push holds as chunks: the call holds one `S` a field, from the head on the push's
snapshot, and each record that names the field moves it in turn (`step`). A record that names a
field reads `render(S)` before its own edit (`named`). Owner ruling 2026-11-30: a record that
reads a held field it does not name reads the same thing, the head on the push's snapshot plus
the call's earlier records' writes.

The rule this replaces carried the field to an unnamed reader only once a record before it in the
call had moved it, and let the first reads find the row (`stood`): the row is the settle's render,
so a writer's own rows logged by an earlier call and not folded yet are missing from it, and the
first record reads other than a record naming the field (`stood_first`).

What a run's records are handed is one table of overlays on the row (`Stands`), each entry a
field's read where it is not the row's value (`entry`): whole where a run begins (`whole`), and
past each record only the entries of the fields that record named (`hand`), the only fields its
turn moved. A read through the table (`look`) is the field's `S` before the record, for every
field and every record (`stands_look`), so it is what a record naming the field reads
(`unnamed_named`): a read never depends on naming. A run hands each field once and once more for
each record that names it (`handed_touched`): what the call touched, never a field for each
record.
-/

namespace Embedded.Reads

variable {σ : Type} [DecidableEq σ]

/-- A record of the call: the held fields it names, and its edit of each. -/
structure Rec (σ : Type) where
  names : List Nat
  edit : Nat → σ → σ

/-- `S` past one record: each field it names moved by its edit, every other as it stood. -/
def step (s : Nat → σ) (r : Rec σ) : Nat → σ :=
  fun f => if f ∈ r.names then r.edit f (s f) else s f

/-- `S` past the call's records `rs`, from the head on the push's snapshot `s0`. -/
def heads (s0 : Nat → σ) (rs : List (Rec σ)) : Nat → σ := rs.foldl step s0

/-- What record `k` naming `f` reads of it: `render(S)` before its edit (`server/heads.ts`,
`prepare`). -/
def named (s0 : Nat → σ) (rs : List (Rec σ)) (k : Nat) (f : Nat) : σ := heads s0 (rs.take k) f

/-- The overlays a run's records read their held fields through, none where the row's value is
what the field reads. -/
abbrev Stands (σ : Type) := Nat → Option σ

/-- A read through the overlays: the row's value where none stands. -/
def look (row : Nat → σ) (st : Stands σ) (f : Nat) : σ := (st f).getD (row f)

/-- A field's entry: none where `S` renders the row's value, which the handler reads from its row. -/
def entry (row : σ) (s : σ) : Option σ := if s = row then none else some s

/-- The table a run begins with: every field's entry. -/
def whole (row : Nat → σ) (s : Nat → σ) : Stands σ := fun f => entry (row f) (s f)

/-- The entries handed past a record: those of the fields it named, as `S` stands past it. -/
def hand (row : Nat → σ) (s : Nat → σ) (r : Rec σ) (st : Stands σ) : Stands σ :=
  fun f => if f ∈ r.names then entry (row f) (s f) else st f

/-- One record's turn: `S` moved by it, and the overlays it hands the records after it. -/
def turn (row : Nat → σ) (p : (Nat → σ) × Stands σ) (r : Rec σ) : (Nat → σ) × Stands σ :=
  (step p.1 r, hand row (step p.1 r) r p.2)

/-- `S` and the overlays past the records `rs` of a run that began at `s`. -/
def run (row : Nat → σ) (s : Nat → σ) (rs : List (Rec σ)) : (Nat → σ) × Stands σ :=
  rs.foldl (turn row) (s, whole row s)

theorem look_entry (row s : σ) : (entry row s).getD row = s := by
  unfold entry
  split
  · simp_all
  · simp

theorem look_whole (row s : Nat → σ) (f : Nat) : look row (whole row s) f = s f := by
  simp [look, whole, look_entry]

/-- The invariant a turn keeps: every field reads through the overlays as `S` renders it. -/
def Agrees (row : Nat → σ) (p : (Nat → σ) × Stands σ) : Prop := ∀ f, look row p.2 f = p.1 f

theorem turn_agrees (row : Nat → σ) (p : (Nat → σ) × Stands σ) (r : Rec σ)
    (h : Agrees row p) : Agrees row (turn row p r) := by
  intro f
  simp only [turn, look, hand]
  split
  · exact look_entry _ _
  · have := h f
    simp only [look] at this
    rw [this]
    simp [step, *]

theorem foldl_agrees (row : Nat → σ) (rs : List (Rec σ)) :
    ∀ p, Agrees row p → Agrees row (rs.foldl (turn row) p) := by
  induction rs with
  | nil => intro p h; exact h
  | cons r rs ih => intro p h; exact ih _ (turn_agrees row p r h)

theorem foldl_fst (row : Nat → σ) (rs : List (Rec σ)) :
    ∀ p, (rs.foldl (turn row) p).1 = rs.foldl step p.1 := by
  induction rs with
  | nil => intro p; rfl
  | cons r rs ih => intro p; simp only [List.foldl]; rw [ih]; rfl

theorem run_heads (row s0 : Nat → σ) (rs : List (Rec σ)) : (run row s0 rs).1 = heads s0 rs :=
  foldl_fst row rs (s0, whole row s0)

/-- Every field read through the overlays past the run's records is the field's `S` there. -/
theorem stands_look (row s0 : Nat → σ) (rs : List (Rec σ)) (f : Nat) :
    look row (run row s0 rs).2 f = heads s0 rs f := by
  rw [← run_heads]
  exact foldl_agrees row rs (s0, whole row s0) (fun g => look_whole row s0 g) f

/-- What record `k` reads of `f` where it does not name it: the overlays its run handed it. -/
def unnamed (row s0 : Nat → σ) (rs : List (Rec σ)) (k : Nat) (f : Nat) : σ :=
  look row (run row s0 (rs.take k)).2 f

/-- A read never depends on naming: a record that does not name a held field reads what a record
naming it in its place reads. -/
theorem unnamed_named (row s0 : Nat → σ) (rs : List (Rec σ)) (k f : Nat) :
    unnamed row s0 rs k f = named s0 rs k f :=
  stands_look row s0 (rs.take k) f

/-- A run that begins later begins whole, from `S` as the records before it left it: its reads
are the same as one run over every record. -/
theorem split_run (row s0 : Nat → σ) (as bs : List (Rec σ)) (f : Nat) :
    look row (run row (heads s0 as) bs).2 f = look row (run row s0 (as ++ bs)).2 f := by
  rw [stands_look, stands_look]
  simp [heads, List.foldl_append]

/-- The entries a run hands: one a field where it begins, then one for each field each record
names. -/
def handed (fields : Nat) (rs : List (Rec σ)) : Nat := fields + (rs.map (·.names.length)).sum

omit [DecidableEq σ] in
theorem handed_touched (fields : Nat) (rs : List (Rec σ)) (r : Rec σ) :
    handed fields (rs ++ [r]) = handed fields rs + r.names.length := by
  simp [handed, Nat.add_assoc]

/-! ## The rule it replaces -/

/-- Whether a record before `k` named `f`. -/
def moved (rs : List (Rec σ)) (k f : Nat) : Bool := (rs.take k).any (fun r => decide (f ∈ r.names))

/-- The old read of a field a record does not name: `S` once a record before it moved it, the row
until then (`Heads.stood`). -/
def stood (row s0 : Nat → σ) (rs : List (Rec σ)) (k f : Nat) : σ :=
  if moved rs k f then heads s0 (rs.take k) f else row f

omit [DecidableEq σ] in
/-- Where the head on the push's snapshot is not the row (the writer's rows an earlier call logged
and no settle folded yet), the first record of a call reads the row under the old rule, and a
record naming the field reads the head. -/theorem stood_first (row s0 : Nat → σ) (rs : List (Rec σ)) (f : Nat) (h : s0 f ≠ row f) :
    stood row s0 rs 0 f ≠ named s0 rs 0 f := by
  simp [stood, moved, named, heads]
  exact fun e => h e.symm

/-- The same, at its smallest: a field whose head is 2 and row 1, read by a call's first record. -/
example : stood (σ := Nat) (fun _ => 1) (fun _ => 2) [] 0 0 ≠ named (fun _ => 2) [] 0 0 := by
  decide

end Embedded.Reads
