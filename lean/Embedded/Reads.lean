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

/-- What record `k` naming `f` reads of it: `render(S)` before its edit (`component/chunked/push.ts`,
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

/-! ## A lazy read

The call keeps one cache across its records, whatever runs they are replayed in: a field enters
it on the first record that reads or names it, resolved from the head on the push's snapshot,
and a record naming it moves it there. A read through the cache (`lazy`) is the field's `S` before
the record for every field, named or not (`lazy_heads`), so it is what a record naming it reads
(`lazy_named`) and what a run's overlays hand (`lazy_look`), for any split of the call into runs
(`lazy_split`). A field resolves from the snapshot once a call (`touch_kept`): what a call reads of
the snapshot is the fields its records touched, never a field for each record. -/

/-- The fields the call's records touched, each as `S` stands past them. -/
abbrev Cache (σ : Type) := Nat → Option σ

/-- A read through the cache: the field as it holds it, else the head on the push's snapshot. -/
def lazy (s0 : Nat → σ) (c : Cache σ) (f : Nat) : σ := (c f).getD (s0 f)

/-- A record of the call with the held fields its handler reads. -/
structure Touch (σ : Type) where
  reads : List Nat
  record : Rec σ

/-- The cache past one record: each field it names moved from its read, each it reads kept. -/
def touch (s0 : Nat → σ) (c : Cache σ) (t : Touch σ) : Cache σ :=
  fun f =>
    if f ∈ t.record.names then some (t.record.edit f (lazy s0 c f))
    else if f ∈ t.reads then some (lazy s0 c f)
    else c f

/-- The cache past the call's records `ts`. -/
def cached (s0 : Nat → σ) (ts : List (Touch σ)) : Cache σ := ts.foldl (touch s0) (fun _ => none)

omit [DecidableEq σ] in
theorem touch_lazy (s0 s : Nat → σ) (c : Cache σ) (t : Touch σ)
    (h : ∀ f, lazy s0 c f = s f) : ∀ f, lazy s0 (touch s0 c t) f = step s t.record f := by
  intro f
  have hf := h f
  simp only [lazy] at hf
  simp only [lazy, touch, step]
  split
  · simp [hf]
  · split
    · simp [hf]
    · exact hf

omit [DecidableEq σ] in
theorem foldl_lazy (s0 : Nat → σ) (ts : List (Touch σ)) :
    ∀ (c : Cache σ) (s : Nat → σ), (∀ f, lazy s0 c f = s f) →
      ∀ f, lazy s0 (ts.foldl (touch s0) c) f = heads s (ts.map (·.record)) f := by
  induction ts with
  | nil => intro c s h f; exact h f
  | cons t ts ih =>
    intro c s h f
    exact ih (touch s0 c t) (step s t.record) (touch_lazy s0 s c t h) f

omit [DecidableEq σ] in
/-- A lazy read past the call's records is the field's `S` there, named or not. -/
theorem lazy_heads (s0 : Nat → σ) (ts : List (Touch σ)) (f : Nat) :
    lazy s0 (cached s0 ts) f = heads s0 (ts.map (·.record)) f :=
  foldl_lazy s0 ts (fun _ => none) s0 (fun _ => rfl) f

omit [DecidableEq σ] in
/-- Record `k`'s lazy read of a field is what a record naming it in its place reads. -/
theorem lazy_named (s0 : Nat → σ) (ts : List (Touch σ)) (k f : Nat) :
    lazy s0 (cached s0 (ts.take k)) f = named s0 (ts.map (·.record)) k f := by
  rw [lazy_heads, named, List.map_take]

/-- It is what the overlays of a run over the same records hand. -/
theorem lazy_look (row s0 : Nat → σ) (ts : List (Touch σ)) (f : Nat) :
    lazy s0 (cached s0 ts) f = look row (run row s0 (ts.map (·.record))).2 f := by
  rw [lazy_heads, stands_look]

/-- However the call's records split into runs, the cache the call keeps reads as the overlays of
the last run, begun whole where the records before it left `S`. -/
theorem lazy_split (row s0 : Nat → σ) (as bs : List (Touch σ)) (f : Nat) :
    lazy s0 (cached s0 (as ++ bs)) f =
      look row (run row (heads s0 (as.map (·.record))) (bs.map (·.record))).2 f := by
  rw [lazy_heads, split_run, ← List.map_append, stands_look]

omit [DecidableEq σ] in
/-- A field a record touched stays in the cache, so it resolves from the snapshot once a call. -/
theorem touch_kept (s0 : Nat → σ) (c : Cache σ) (t : Touch σ) (f : Nat)
    (h : c f ≠ none ∨ f ∈ t.reads ∨ f ∈ t.record.names) : touch s0 c t f ≠ none := by
  simp only [touch]
  split
  · simp
  · split
    · simp
    · rcases h with h | h | h <;> simp_all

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

/-! ## The rows a push writes

Owner ruling 2026-11-30 (option C): the push's one check reads `S` for every held field of each
row its records write (`viewed`, `checked`), not only the fields they name. A record reads a held
field as `S` before it where the field's row is one it writes or a record of the call before it
named the field, as Convex's queued mutations each read what the one before wrote, and any other
field as the row holds it (`ruled`). What a record is handed is the run's overlays on its rows and
on the fields named before it (`served`): the same as the rule (`served_ruled`), across rows
(`cross_row`), whatever split of the call into runs (`served_split`), and whether the check read
`S` for every field or only those of the rows the call writes and the fields it names
(`checked_ruled`). A record replayed alone is handed its own rows' entries and those of the fields
named before it, and no other (`alone_off`), which read as `S` (`alone_ruled`): under the 64-context
push bound at most 63 records named before it. -/

/-- A record with the rows it writes. -/
structure Wrote (σ : Type) where
  record : Rec σ
  rows : List Nat

variable (rowOf : Nat → Nat)

/-- Whether a record of `before` named `f`. -/
def seen (before : List (Rec σ)) (f : Nat) : Bool := before.any (fun r => decide (f ∈ r.names))

/-- Whether a record after `before` reads `f` as `S`: a field of a row it writes, or one a record
before it named. -/
def shows (before : List (Rec σ)) (w : Wrote σ) (f : Nat) : Bool :=
  decide (rowOf f ∈ w.rows) || seen before f

/-- The rule: a record reads a field it shows as `S` past the call's records `before` it, and any
other as the row holds it. -/
def ruled (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (f : Nat) : σ :=
  if shows rowOf before w f then heads s0 before f else row f

/-- What a record of a run that began at `s` is handed: the overlays past the run's records `ran`
on the fields it shows past the call's records `before` it, the row elsewhere
(`server/stands.ts`, `get`). -/
def served (row s : Nat → σ) (ran before : List (Rec σ)) (w : Wrote σ) (f : Nat) : σ :=
  if shows rowOf before w f then look row (run row s ran).2 f else row f

theorem served_ruled (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (f : Nat) :
    served rowOf row s0 before before w f = ruled rowOf row s0 before w f := by
  unfold served ruled
  split
  · exact stands_look row s0 before f
  · rfl

/-- A run that begins after the call's records `as` reads as one run over them all. -/
theorem served_split (row s0 : Nat → σ) (as bs : List (Rec σ)) (w : Wrote σ) (f : Nat) :
    served rowOf row (heads s0 as) bs (as ++ bs) w f =
      served rowOf row s0 (as ++ bs) (as ++ bs) w f := by
  unfold served
  split
  · exact split_run row s0 as bs f
  · rfl

omit [DecidableEq σ] in
/-- A record reads a field a record before it named on another row as `S`, that record's write
included. -/
theorem cross_row (row s0 : Nat → σ) (before : List (Rec σ)) (r : Rec σ) (hr : r ∈ before)
    (w : Wrote σ) (f : Nat) (hf : f ∈ r.names) :
    ruled rowOf row s0 before w f = heads s0 before f := by
  have : seen before f = true := List.any_eq_true.mpr ⟨r, hr, by simp [hf]⟩
  simp [ruled, shows, this]

/-- Whether a record of the call writes `f`'s row or names `f`: the fields its check reads. -/
def viewed (ws : List (Wrote σ)) (f : Nat) : Bool :=
  ws.any (fun w => decide (rowOf f ∈ w.rows) || decide (f ∈ w.record.names))

/-- `S` as the call's check reads it: the head on the push's snapshot for a field it views; any
other field it never reads, here its row. -/
def checked (row s0 : Nat → σ) (ws : List (Wrote σ)) : Nat → σ :=
  fun f => if viewed rowOf ws f then s0 f else row f

omit [DecidableEq σ] in
/-- `S` past records depends on a field's own start alone. -/
theorem heads_point (rs : List (Rec σ)) :
    ∀ (s s' : Nat → σ) (f : Nat), s f = s' f → heads s rs f = heads s' rs f := by
  induction rs with
  | nil => intro s s' f h; exact h
  | cons r rs ih =>
    intro s s' f h
    exact ih (step s r) (step s' r) f (by simp only [step]; split <;> simp [h])

omit [DecidableEq σ] in
/-- A record of the call reads the same through the check's `S` as through the head on every
field: every field it shows is one the check viewed, for the records before it are the call's. -/
theorem checked_ruled (row s0 : Nat → σ) (ws : List (Wrote σ)) (before : List (Rec σ))
    (hb : ∀ r ∈ before, ∃ v ∈ ws, v.record = r) (w : Wrote σ) (hw : w ∈ ws) (f : Nat) :
    ruled rowOf row (checked rowOf row s0 ws) before w f = ruled rowOf row s0 before w f := by
  unfold ruled
  split
  · next h =>
    apply heads_point
    have : viewed rowOf ws f = true := by
      simp only [shows, Bool.or_eq_true, decide_eq_true_eq] at h
      rcases h with h | h
      · exact List.any_eq_true.mpr ⟨w, hw, by simp [h]⟩
      · obtain ⟨r, hr, hf⟩ := List.any_eq_true.mp h
        obtain ⟨v, hv, rfl⟩ := hb r hr
        exact List.any_eq_true.mpr ⟨v, hv, by simp_all⟩
    simp [checked, this]
  · rfl

/-- The table a record replayed alone is handed: the entries of the fields it shows. -/
def alone (row s : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) : Stands σ :=
  fun f => if shows rowOf before w f then entry (row f) (s f) else none

theorem alone_off (row s : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (f : Nat)
    (h : shows rowOf before w f = false) : alone rowOf row s before w f = none := by
  simp [alone, h]

/-- A record alone at its place in the call reads as the rule says. -/
theorem alone_ruled (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (f : Nat) :
    (if shows rowOf before w f then look row (alone rowOf row (heads s0 before) before w) f
      else row f) = ruled rowOf row s0 before w f := by
  unfold ruled
  split
  · next h => simp [look, alone, h, look_entry]
  · rfl

/-- At its smallest: record A names field 0 of row 0 and moves it from 2 to 3; record B, writing
row 1 alone, reads field 0 as 3, A's write, where the row holds 1; and field 2, of row 2, which
no record writes or names, as the row. -/
example :
    ruled (σ := Nat) id (fun _ => 1) (fun _ => 2) [⟨[0], fun _ _ => 3⟩] ⟨⟨[1], fun _ s => s⟩, [1]⟩
        0 = 3 ∧
      ruled (σ := Nat) id (fun _ => 1) (fun _ => 2) [⟨[0], fun _ _ => 3⟩]
        ⟨⟨[1], fun _ s => s⟩, [1]⟩ 2 = 1 := by
  decide

/-! ## What a call hands, counted

Each nested call's table begins empty, so a record replayed alone is handed every field named
before it that does not read as its row (`alone`). A call of `n` records, each naming one field of
its own row and each replayed alone, hands `0 + 1 + … + (n - 1)` entries (`aloneTotal`), against
`n - 1` past the first record of one run over the same records (`handed`): quadratic in the call's
records, 2,016 against 63 at the 64-context push bound (`bench/oracle/carry.ts`). The lazy cache
(`touch`) resolves each field from the snapshot once a call (`touch_kept`), whatever its runs. -/

/-- The entries `n` records replayed alone are handed, each naming one field of its own row. -/
def aloneTotal : Nat → Nat
  | 0 => 0
  | n + 1 => aloneTotal n + n

theorem aloneTotal_closed (n : Nat) : aloneTotal (n + 1) * 2 = (n + 1) * n := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [aloneTotal, Nat.add_mul, ih, ← Nat.mul_add, Nat.mul_comm]

example : aloneTotal 64 = 2016 := by decide

/-! ## Handed by need

A record replayed alone handed, of the fields it shows, only those of the rows it writes and of the
rows its handler reads (`reached`, `needed`), the rows its device's run of the record read. What
it reads of every such row is the rule's (`need_ruled`), a field a record before it named on
another row included (`need_cross`), and the same as one run over the call's records, however
they split (`need_served`, `need_split`). A row it reads outside them is a miss (`none`): the
replay is rolled back and replayed again handed that row too, and then reads it as the rule says
(`need_again`). It is handed at most the held fields of the rows it writes or reads
(`need_touched`), what its handler touches: a call of `n` records each reading only its own row
is handed none of the fields named before it on other rows, where alone it is handed
`aloneTotal n`. -/

/-- Whether a replay is handed `f`'s row: one it writes, or one its device's run read. -/
def reached (w : Wrote σ) (reads : List Nat) (f : Nat) : Bool :=
  decide (rowOf f ∈ w.rows) || decide (rowOf f ∈ reads)

/-- The table a record replayed alone is handed by need: the entries of the fields it shows of
the rows it is handed. -/
def needed (row s : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (reads : List Nat) :
    Stands σ :=
  fun f => if shows rowOf before w f && reached rowOf w reads f then entry (row f) (s f) else none

/-- What a replay handed by need reads of `f`, or a miss where it was not handed `f`'s row. -/
def byNeed (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (reads : List Nat)
    (f : Nat) : Option σ :=
  if reached rowOf w reads f then
    some
      (if shows rowOf before w f then
        look row (needed rowOf row (heads s0 before) before w reads) f
      else row f)
  else none

theorem need_ruled (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (reads : List Nat)
    (f : Nat) (h : reached rowOf w reads f = true) :
    byNeed rowOf row s0 before w reads f = some (ruled rowOf row s0 before w f) := by
  unfold byNeed ruled
  simp only [h, ite_true]
  split
  · next hs => simp [look, needed, hs, h, look_entry]
  · rfl

/-- A read that answers is the rule's: a replay handed by need never reads other than the rule. -/
theorem need_answers (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ)
    (reads : List Nat) (f : Nat) (v : σ) (h : byNeed rowOf row s0 before w reads f = some v) :
    v = ruled rowOf row s0 before w f := by
  by_cases hr : reached rowOf w reads f = true
  · rw [need_ruled rowOf row s0 before w reads f hr] at h
    exact (Option.some.inj h).symm
  · simp [byNeed, hr] at h

/-- A miss replayed again with its row handed reads as the rule says. -/
theorem need_again (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (reads : List Nat)
    (f : Nat) :
    byNeed rowOf row s0 before w (reads ++ [rowOf f]) f =
      some (ruled rowOf row s0 before w f) :=
  need_ruled rowOf row s0 before w _ f (by simp [reached])

/-- A field a record before it named, on a row its handler reads, reads as `S`, that record's
write included. -/
theorem need_cross (row s0 : Nat → σ) (before : List (Rec σ)) (r : Rec σ) (hr : r ∈ before)
    (w : Wrote σ) (reads : List Nat) (f : Nat) (hf : f ∈ r.names) (hread : rowOf f ∈ reads) :
    byNeed rowOf row s0 before w reads f = some (heads s0 before f) := by
  rw [need_ruled rowOf row s0 before w reads f (by simp [reached, hread])]
  exact congrArg some (cross_row rowOf row s0 before r hr w f hf)

/-- It is what one run over the call's records hands. -/
theorem need_served (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ)
    (reads : List Nat) (f : Nat) (h : reached rowOf w reads f = true) :
    byNeed rowOf row s0 before w reads f = some (served rowOf row s0 before before w f) := by
  rw [need_ruled rowOf row s0 before w reads f h, served_ruled]

/-- However the call's records before it split into runs. -/
theorem need_split (row s0 : Nat → σ) (as bs : List (Rec σ)) (w : Wrote σ) (reads : List Nat)
    (f : Nat) (h : reached rowOf w reads f = true) :
    byNeed rowOf row s0 (as ++ bs) w reads f =
      some (served rowOf row (heads s0 as) bs (as ++ bs) w f) := by
  rw [need_served rowOf row s0 (as ++ bs) w reads f h, served_split]

omit [DecidableEq σ] in
theorem filter_le (l : List Nat) (p q : Nat → Bool) (h : ∀ a, p a = true → q a = true) :
    (l.filter p).length ≤ (l.filter q).length := by
  induction l with
  | nil => simp
  | cons a l ih =>
    by_cases hp : p a = true
    · simp [hp, h a hp, ih]
    · by_cases hq : q a = true
      · simp only [List.filter_cons, hp, hq]
        simp only [Bool.false_eq_true, ite_false, ite_true, List.length_cons]
        omega
      · simp only [List.filter_cons, hp, hq]
        simp only [Bool.false_eq_true, ite_false]
        exact ih

/-- Of `fields`, a replay handed by need takes at most those of the rows it writes or reads. -/
theorem need_touched (row s : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (reads : List Nat)
    (fields : List Nat) :
    (fields.filter (fun f => (needed rowOf row s before w reads f).isSome)).length ≤
      (fields.filter (reached rowOf w reads)).length := by
  apply filter_le
  intro f hf
  simp only [needed] at hf
  split at hf
  · next hc => simp only [Bool.and_eq_true] at hc; exact hc.2
  · simp at hf

/-! ## Handed only on the rows a record writes

Restricting the hand-off to the rows a record writes (group by row) hands what the record
touches, but a field a record before it named on another row then reads as the row: the cross-row
read of the owner's option C is lost (the example below against `cross_row`'s). -/

/-- A record handed only its own rows' fields. -/
def grouped (row s0 : Nat → σ) (before : List (Rec σ)) (w : Wrote σ) (f : Nat) : σ :=
  if rowOf f ∈ w.rows then heads s0 before f else row f

example :
    grouped (σ := Nat) id (fun _ => 1) (fun _ => 2) [⟨[0], fun _ _ => 3⟩]
        ⟨⟨[1], fun _ s => s⟩, [1]⟩ 0 ≠
      ruled (σ := Nat) id (fun _ => 1) (fun _ => 2) [⟨[0], fun _ _ => 3⟩]
        ⟨⟨[1], fun _ s => s⟩, [1]⟩ 0 := by
  decide

/-! ## Runs that begin again

Every record in one run, a run beginning again only where one must end (a record of another
module, one that throws once it wrote, a Convex limit): each run begins whole, so a call whose runs
begin every `m` records hands `startsTotal m n`, quadratic where `m` is bounded
(`startsTotal 2 64 = 992`) and the same as alone at `m = 1`. -/

/-- The entries a call of `n` records hands where a run begins every `m` records, each record
naming one field of its own row. -/
def startsTotal (m : Nat) : Nat → Nat
  | 0 => 0
  | n + 1 => startsTotal m n + if n % m = 0 then n else 0

theorem starts_alone (n : Nat) : startsTotal 1 n = aloneTotal n := by
  induction n with
  | zero => rfl
  | succ n ih => simp [startsTotal, aloneTotal, ih, Nat.mod_one]

example : startsTotal 2 64 = 992 ∧ startsTotal 64 64 = 0 := by decide

/-! ## Rows the call inserts

`docs/spec/fields/log.yaml, Born`: a row a record of the call inserts has an id only the call
holds, so no transaction before the call wrote a document of its fields, and their head on the
push's snapshot is the value a field holds before any write (`e`). The check takes that head
without reading it, and the hold reads none of the field's documents (`fieldReads`), only the row
it writes into. The head the check so builds is the snapshot's (`born_head`), so every law above
stands with born rows: a record reads as the rule says (`born_served`), across rows
(`born_cross`), however the call splits into runs (`born_split`), through the check's `S`
(`born_checked`). -/

/-- Whether the check or the hold reads `f`'s documents: never a field of a row the call inserts. -/
def fieldReads (born : Nat → Bool) (ws : List (Wrote σ)) (f : Nat) : Bool :=
  viewed rowOf ws f && !born (rowOf f)

omit [DecidableEq σ] in
theorem born_unread (born : Nat → Bool) (ws : List (Wrote σ)) (f : Nat)
    (h : born (rowOf f) = true) : fieldReads rowOf born ws f = false := by
  simp [fieldReads, h]

/-- The head the check builds: `e` on a row the call inserts, read on the snapshot elsewhere. -/
def bornHead (born : Nat → Bool) (e s0 : Nat → σ) : Nat → σ :=
  fun f => if born (rowOf f) then e f else s0 f

omit [DecidableEq σ] in
/-- Where no transaction before the call wrote a born row's field, the built head is the
snapshot's. -/
theorem born_head (born : Nat → Bool) (e s0 : Nat → σ)
    (unwritten : ∀ f, born (rowOf f) = true → s0 f = e f) : bornHead rowOf born e s0 = s0 := by
  funext f
  unfold bornHead
  split
  · next h => exact (unwritten f h).symm
  · rfl

theorem born_served (born : Nat → Bool) (e row s0 : Nat → σ)
    (unwritten : ∀ f, born (rowOf f) = true → s0 f = e f) (before : List (Rec σ)) (w : Wrote σ)
    (f : Nat) :
    served rowOf row (bornHead rowOf born e s0) before before w f =
      ruled rowOf row s0 before w f := by
  rw [born_head rowOf born e s0 unwritten]
  exact served_ruled rowOf row s0 before w f

omit [DecidableEq σ] in
theorem born_cross (born : Nat → Bool) (e row s0 : Nat → σ)
    (unwritten : ∀ f, born (rowOf f) = true → s0 f = e f) (before : List (Rec σ)) (r : Rec σ)
    (hr : r ∈ before) (w : Wrote σ) (f : Nat) (hf : f ∈ r.names) :
    ruled rowOf row (bornHead rowOf born e s0) before w f = heads s0 before f := by
  rw [born_head rowOf born e s0 unwritten]
  exact cross_row rowOf row s0 before r hr w f hf

theorem born_split (born : Nat → Bool) (e row s0 : Nat → σ)
    (unwritten : ∀ f, born (rowOf f) = true → s0 f = e f) (as bs : List (Rec σ)) (w : Wrote σ)
    (f : Nat) :
    served rowOf row (heads (bornHead rowOf born e s0) as) bs (as ++ bs) w f =
      served rowOf row s0 (as ++ bs) (as ++ bs) w f := by
  rw [born_head rowOf born e s0 unwritten]
  exact served_split rowOf row s0 as bs w f

omit [DecidableEq σ] in
theorem born_checked (born : Nat → Bool) (e row s0 : Nat → σ)
    (unwritten : ∀ f, born (rowOf f) = true → s0 f = e f) (ws : List (Wrote σ))
    (before : List (Rec σ)) (hb : ∀ r ∈ before, ∃ v ∈ ws, v.record = r) (w : Wrote σ)
    (hw : w ∈ ws) (f : Nat) :
    ruled rowOf row (checked rowOf row (bornHead rowOf born e s0) ws) before w f =
      ruled rowOf row s0 before w f := by
  rw [born_head rowOf born e s0 unwritten]
  exact checked_ruled rowOf row s0 ws before hb w hw f

/-- At its smallest: field 0 of row 0, which the call inserts, holds 0 before any write; the
check reads none of its documents, and a record naming it reads the head the check built. -/
example :
    fieldReads (σ := Nat) id (fun r => r == 0) [⟨⟨[0], fun _ v => v + 1⟩, [0]⟩] 0 = false ∧
      bornHead id (fun r => r == 0) (fun _ => 0) (fun _ => 0) 0 = 0 := by decide

/-! ## The rows a record's device read

Deployment oracle seed 1, calls history 219: record #8 edits only a held `body` of row k3, so its
push leaves the row to the settle; in the next call, record #12 names no field of k3 and its handler
reads k3. The check read `S` of k3's `body` (another record of the call names k3), the writer's
unfolded row included, but the rule handed it only to a record writing k3 or past one naming it, so
#12 read the row, `""`, where its device read `"k"` and plain Convex, running #8 before #12, reads
`"k"` (`stood_read`). The rule now also shows, of each row its device's run read (`q`,
sync/push.yaml, Sent), every field whose writer holds a row no fold folded (`pend`: the fields its
device names, `b`, its own records no fold folded, `Field::pending`), which the check reads: sound where
`pend` covers every field whose head on the push's snapshot is not its row, a record reads every
field of a row its device read as Convex's queued run does (`read_convex`); a field its writer
holds nothing unfolded of reads as before (`read_same`), and its entry is none, so it is handed
nothing (`read_free`). -/

/-- Whether a record shows `f` past `before`, a row its device read counted where its writer holds
a row of `f` no fold folded. -/
def showsRead (pend : Nat → Bool) (reads : List Nat) (before : List (Rec σ)) (w : Wrote σ)
    (f : Nat) : Bool :=
  shows rowOf before w f || (decide (rowOf f ∈ reads) && pend f)

/-- The rule with the rows a record's device read. -/
def readRuled (pend : Nat → Bool) (reads : List Nat) (row s0 : Nat → σ) (before : List (Rec σ))
    (w : Wrote σ) (f : Nat) : σ :=
  if showsRead rowOf pend reads before w f then heads s0 before f else row f

omit [DecidableEq σ] in
/-- A field no record of `before` named stands as the head on the push's snapshot. -/
theorem heads_unseen (s0 : Nat → σ) (before : List (Rec σ)) (f : Nat)
    (h : seen before f = false) : heads s0 before f = s0 f := by
  induction before generalizing s0 with
  | nil => rfl
  | cons r rs ih =>
    simp only [seen, List.any_cons, Bool.or_eq_false_iff, decide_eq_false_iff_not] at h
    simp only [heads, List.foldl_cons] at ih ⊢
    rw [ih (step s0 r) (by simpa [seen] using h.2)]
    simp [step, h.1]

omit [DecidableEq σ] in
/-- Sound `pend`: a record reads every field of a row its device read as `S` before it, what
Convex's queued run of the writer's records reads. -/
theorem read_convex (pend : Nat → Bool) (reads : List Nat) (row s0 : Nat → σ)
    (sound : ∀ g, s0 g ≠ row g → pend g = true) (before : List (Rec σ)) (w : Wrote σ) (f : Nat)
    (hf : rowOf f ∈ reads) : readRuled rowOf pend reads row s0 before w f = heads s0 before f := by
  unfold readRuled
  split
  · rfl
  · next h =>
    simp only [showsRead, shows, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, not_or,
      not_and] at h
    have hp : pend f = false := by simpa using h.2 hf
    have hs : seen before f = false := by simpa using h.1.2
    rw [heads_unseen s0 before f hs]
    by_cases hne : s0 f = row f
    · exact hne.symm
    · have := sound f hne
      simp [hp] at this

omit [DecidableEq σ] in
/-- A field its writer holds nothing unfolded of reads as the rule before. -/
theorem read_same (pend : Nat → Bool) (reads : List Nat) (row s0 : Nat → σ)
    (before : List (Rec σ)) (w : Wrote σ) (f : Nat) (h : pend f = false) :
    readRuled rowOf pend reads row s0 before w f = ruled rowOf row s0 before w f := by
  simp [readRuled, ruled, showsRead, h]

/-- A field whose head is its row is handed no entry. -/
theorem read_free (row s : σ) (h : s = row) : entry row s = none := by simp [entry, h]

/-- History 219 at its smallest: field 0 is k3's `body`, field 1 its `items`, both of row 3; the
row holds 0 (`""`) and the head 1 (`"k"`, #8's unfolded row). #10 names `items`, #11 nothing; #12
names nothing and reads row 3. The rule before read 0; the rule now reads 1. -/
theorem stood_read :
    ruled (σ := Nat) (fun _ => 3) (fun _ => 0) (fun f => if f = 0 then 1 else 0)
        [⟨[1], fun _ _ => 5⟩, ⟨[], fun _ v => v⟩] ⟨⟨[], fun _ v => v⟩, []⟩ 0 = 0 ∧
      readRuled (σ := Nat) (fun _ => 3) (fun f => f == 0) [3] (fun _ => 0)
          (fun f => if f = 0 then 1 else 0) [⟨[1], fun _ _ => 5⟩, ⟨[], fun _ v => v⟩]
          ⟨⟨[], fun _ v => v⟩, []⟩ 0 = 1 := by
  decide

end Embedded.Reads
