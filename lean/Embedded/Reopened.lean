import Embedded.Handed

/-!
docs/spec/fields/base.yaml, Handed. A device behind a held text catches up today by a chunk read
asked after its page, under that page's capability, which answers `renew` once anything folded
since: far from the deployment, beside a writer, it never does, and the device's watch is withheld
(`Handed.ahead_deletes`). This model is the rule that closes it: the device opens its page again
naming what it holds, and the page run that returns the row answers the chunk read itself, each
chunk that changed since the version named and each the device lacks.

A text is its chunks' positions, in order; a position keeps its character for life. A fold replaces
any chunks' positions, splits included, and stamps each chunk it changed with its version. The
answer is made of the chunks as they stand in the run that returns the value, and nothing kept of
their past.

- What the device holds after an answer is the text's, whatever folded since the version it named
  (`catches_up`), and so after every later answer of that subscription (`stays`): nothing depends
  on the round trip.
- Every chunk sent is a chunk of the text returned (`shown_only`). Refused, a list of the folds' own
  added and removed positions, which names characters no answer showed (`list_leaks`).
- A page run with room for only `room` of the chunks a device lacks leaves at least that many fewer
  lacking (`catches_up`), so a text too large for one run is whole after as many openings as it
  takes (`whole`).
- The row and its text land in one transition, so no watch is withheld (`lands_runs`).

Not modelled: the changed chunks alone not fitting a run, the writer's own unanswered records, chunk
maps of a re-key, marks, kinds other than text, and the transitions a device holds back while its
second opening is unanswered.
-/

namespace Embedded.Reopened

open Embedded

structure Chunk where
  /-- The version of the fold that last changed it. -/
  stamp : Nat
  /-- The positions of its characters. -/
  keys : List Nat
deriving DecidableEq, Repr

structure Text where
  version : Nat
  chunks : List Chunk
deriving DecidableEq, Repr

/-- The chunks a device holds, by place: `none` where it lacks one. -/
abbrev Holds := List (Option (List Nat))

/-- The chunks after a fold at `version` leaves `next`: a chunk it left as it was keeps its stamp. -/
def stamp (version : Nat) : List Chunk → List (List Nat) → List Chunk
  | c :: cs, n :: ns => (if c.keys = n then c else ⟨version, n⟩) :: stamp version cs ns
  | [], n :: ns => ⟨version, n⟩ :: stamp version [] ns
  | _, [] => []

def fold (t : Text) (next : List (List Nat)) : Text :=
  ⟨t.version + 1, stamp (t.version + 1) t.chunks next⟩

def folds (t : Text) (nexts : List (List (List Nat))) : Text := nexts.foldl fold t

/-- What a page brings a device that names version `since` and holds `held`: every chunk changed
after that version, and of the others it lacks the first `room`. -/
def answer (since : Nat) : List Chunk → Holds → Nat → Holds
  | [], _, _ => []
  | c :: cs, held, room =>
    if since < c.stamp then some c.keys :: answer since cs held.tail room
    else if (held.headD none).isSome then none :: answer since cs held.tail room
    else match room with
      | 0 => none :: answer since cs held.tail 0
      | room + 1 => some c.keys :: answer since cs held.tail room

/-- The device's chunks after it lands an answer. -/
def land : Holds → Holds → Holds
  | held, sent :: rest => sent.or (held.headD none) :: land held.tail rest
  | _, [] => []

/-- Every chunk the device holds is the text's, at its place. -/
def Right : Holds → List Chunk → Prop
  | held, c :: cs => (held.headD none = none ∨ held.headD none = some c.keys) ∧ Right held.tail cs
  | _, [] => True

/-- Every chunk held that nothing changed since `since` is the text's. -/
def Unchanged (since : Nat) : Holds → List Chunk → Prop
  | held, c :: cs => (c.stamp ≤ since → held.headD none = none ∨ held.headD none = some c.keys) ∧
      Unchanged since held.tail cs
  | _, [] => True

/-- How many of the text's chunks the device lacks. -/
def lacks : Holds → List Chunk → Nat
  | held, _ :: cs => (if (held.headD none).isSome then 0 else 1) + lacks held.tail cs
  | _, [] => 0

theorem unchanged_of_right (since : Nat) : ∀ (chunks : List Chunk) (held : Holds),
    Right held chunks → Unchanged since held chunks
  | [], _, _ => trivial
  | _ :: cs, held, right =>
    ⟨fun _ => right.1, unchanged_of_right since cs held.tail right.2⟩

theorem unchanged_stamp (since version : Nat) (later : since < version) :
    ∀ (next : List (List Nat)) (chunks : List Chunk) (held : Holds),
    Unchanged since held chunks → Unchanged since held (stamp version chunks next) := by
  intro next
  induction next with
  | nil =>
    intro chunks held _
    cases chunks <;> simp [stamp, Unchanged]
  | cons n ns ih =>
    intro chunks held kept
    cases chunks with
    | nil => exact ⟨fun old => absurd old (Nat.not_le_of_lt later), ih [] _ trivial⟩
    | cons c cs =>
      obtain ⟨here, rest⟩ := kept
      refine ⟨?_, ih cs _ rest⟩
      by_cases same : c.keys = n
      · simpa [same] using here
      · simp only [same, ite_false]
        exact fun old => absurd old (Nat.not_le_of_lt later)

theorem unchanged_folds (since : Nat) (held : Holds) :
    ∀ (nexts : List (List (List Nat))) (t : Text), since ≤ t.version →
    Unchanged since held t.chunks → Unchanged since held (folds t nexts).chunks := by
  intro nexts
  induction nexts with
  | nil => exact fun _ _ kept => kept
  | cons n ns ih =>
    intro t reach kept
    have later : since < t.version + 1 := Nat.lt_succ_of_le reach
    exact ih (fold t n) (Nat.le_of_lt later) (unchanged_stamp since _ later n t.chunks held kept)

theorem folds_version (nexts : List (List (List Nat))) : ∀ t : Text,
    t.version ≤ (folds t nexts).version := by
  induction nexts with
  | nil => exact fun _ => Nat.le_refl _
  | cons n ns ih => exact fun t => Nat.le_trans (Nat.le_succ _) (ih (fold t n))

theorem land_answer (since : Nat) : ∀ (chunks : List Chunk) (held : Holds) (room : Nat),
    Unchanged since held chunks →
    Right (land held (answer since chunks held room)) chunks ∧
      lacks (land held (answer since chunks held room)) chunks ≤ lacks held chunks - room := by
  intro chunks
  induction chunks with
  | nil => intro held room _; simp [Right, lacks]
  | cons c cs ih =>
    intro held room ⟨here, rest⟩
    by_cases changed : since < c.stamp
    · have next := ih held.tail room rest
      simp only [answer, changed, ite_true, land, Option.some_or, Right, lacks, List.headD_cons,
        List.tail_cons, Option.isSome_some]
      refine ⟨⟨Or.inr trivial, next.1⟩, ?_⟩
      have := next.2
      omega
    · have same := here (Nat.le_of_not_lt changed)
      have next := fun room => ih held.tail room rest
      cases got : held.headD none with
      | some k =>
        have eq : k = c.keys := by
          rcases same with gone | is
          · rw [got] at gone; cases gone
          · rw [got] at is; exact Option.some.inj is
        have step : answer since (c :: cs) held room = none :: answer since cs held.tail room := by
          simp only [answer, changed, ite_false, got, Option.isSome_some, ite_true]
        rw [step]
        simp only [land, Option.none_or, got, Right, lacks, List.headD_cons, List.tail_cons,
          Option.isSome_some, ite_true]
        refine ⟨⟨Or.inr (congrArg some eq), (next room).1⟩, ?_⟩
        have := (next room).2
        omega
      | none =>
        cases room with
        | zero =>
          have step : answer since (c :: cs) held 0 = none :: answer since cs held.tail 0 := by
            simp only [answer, changed, ite_false, got, Option.isSome_none, Bool.false_eq_true]
          rw [step]
          simp only [land, Option.none_or, got, Right, lacks, List.headD_cons, List.tail_cons,
            Option.isSome_none, Bool.false_eq_true, ite_false]
          refine ⟨⟨Or.inl trivial, (next 0).1⟩, ?_⟩
          have := (next 0).2
          omega
        | succ room =>
          have step : answer since (c :: cs) held (room + 1) =
              some c.keys :: answer since cs held.tail room := by
            simp only [answer, changed, ite_false, got, Option.isSome_none, Bool.false_eq_true]
          rw [step]
          simp only [land, Option.some_or, Right, lacks, List.headD_cons, List.tail_cons,
            Option.isSome_some, ite_true, got, Option.isSome_none, Bool.false_eq_true, ite_false]
          refine ⟨⟨Or.inr trivial, (next room).1⟩, ?_⟩
          have := (next room).2
          omega

/-- A device whose chunks were the text's at any version from the one it names holds, after one
answer, only the text's chunks as they stand, whatever folded since, and lacks at least `room`
fewer of them. -/
theorem catches_up (t : Text) (held : Holds) (right : Right held t.chunks) (since : Nat)
    (named : since ≤ t.version) (nexts : List (List (List Nat))) (room : Nat) :
    let now := (folds t nexts).chunks
    let after := land held (answer since now held room)
    Right after now ∧ lacks after now ≤ lacks held now - room :=
  land_answer since _ held room
    (unchanged_folds since held nexts t named (unchanged_of_right since t.chunks held right))

/-- A device that holds every chunk, each the text's, holds the text. -/
theorem whole : ∀ (chunks : List Chunk) (held : Holds), Right held chunks →
    lacks held chunks = 0 → held.take chunks.length = chunks.map fun c => some c.keys := by
  intro chunks
  induction chunks with
  | nil => intro held _ _; simp
  | cons c cs ih =>
    intro held ⟨here, rest⟩ full
    cases held with
    | nil => simp [lacks] at full
    | cons h hs =>
      cases h with
      | none => simp [lacks] at full
      | some k =>
        have same : k = c.keys := by simpa using here
        have next := ih hs (by simpa using rest) (by simpa [lacks] using full)
        simp [same, next]

/-- The next answer of the same subscription, naming the same version, lands on what the last one
left and leaves it the text's again. -/
theorem stays (t : Text) (held : Holds) (right : Right held t.chunks) (since : Nat)
    (named : since ≤ t.version) (first second : List (List (List Nat))) (room more : Nat) :
    let middle := folds t first
    let once := land held (answer since middle.chunks held room)
    let now := (folds middle second).chunks
    Right (land once (answer since now once more)) now :=
  (catches_up (folds t first) _ (catches_up t held right since named first room).1 since
    (Nat.le_trans named (folds_version first t)) second more).1

/-- Every chunk an answer sends is a chunk of the text it returns. -/
theorem shown_only (since : Nat) (sent : List Nat) : ∀ (chunks : List Chunk) (held : Holds)
    (room : Nat), some sent ∈ answer since chunks held room → sent ∈ chunks.map Chunk.keys := by
  intro chunks
  induction chunks with
  | nil => intro _ _ member; simp [answer] at member
  | cons c cs ih =>
    intro held room member
    simp only [List.map_cons, List.mem_cons]
    simp only [answer] at member
    split at member
    · rcases List.mem_cons.mp member with eq | later
      · exact Or.inl (Option.some.inj eq)
      · exact Or.inr (ih _ _ later)
    · split at member
      · rcases List.mem_cons.mp member with eq | later
        · cases eq
        · exact Or.inr (ih _ _ later)
      · split at member <;> rcases List.mem_cons.mp member with eq | later
        · cases eq
        · exact Or.inr (ih _ _ later)
        · exact Or.inl (Option.some.inj eq)
        · exact Or.inr (ih _ _ later)

/-- The positions a fold from `old` to `new` added or removed, as an edit list would name them. -/
def edited (old new : Text) : List Nat :=
  let was := (old.chunks.map Chunk.keys).flatten
  let is := (new.chunks.map Chunk.keys).flatten
  is.filter (!was.contains ·) ++ was.filter (!is.contains ·)

/-- Refused: the other writer types a character and takes it back. A list of the folds' positions
names it, though neither the text the device held nor the one returned has it; the chunk answer
names neither. -/
theorem list_leaks :
    let held : Text := ⟨0, [⟨0, [1, 3]⟩]⟩
    let typed := fold held [[1, 2, 3]]
    let shown := fold typed [[1, 3]]
    edited held typed ++ edited typed shown = [2, 2] ∧
      answer 0 shown.chunks [some [1, 3]] 0 = [some [1, 3]] := by
  decide

/-- A device in step lands the row and its text in the page's own transition: its watch runs. -/
theorem lands_runs (rule : Handed.Rule) (s : Handed.State) (to : Nat) (held : s.held = true)
    (placed : s.placed = true) (row : s.row ≤ to) (field : s.field ≤ to) :
    (Handed.move s (.landed to)).withheld rule = false := by
  simp [Handed.move, held, placed, row, field, Handed.State.withheld]

end Embedded.Reopened
