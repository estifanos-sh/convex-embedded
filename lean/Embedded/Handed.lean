/-!
docs/spec/fields/base.yaml, Handed; docs/spec/queries/watches.yaml, Late: what a client is shown of
a held field is the base its next declared write is compared with.

A declared write is a whole value, compared with the field holding every record of its writer
(fields/base.yaml, Device): it replaces what its client was handed. So a record the client was not
shown is deleted by the next value written from the screen (`old_deletes`). The base is right, as a
later whole value replaces its writer's earlier one in Convex; the screen must not lag it.

Late withholds a watch's run while a chunk read of the row is asked, so that no client is handed a
row a page landed ahead of the chunks of its field. The rule before withheld every such run
(`Rule.asked`). This one withholds all but those the device can prove read a row not ahead of its
field (`Rule.proved`, `known`): the field is a seed its own record just made of the row, never of a value
kept of it (`lifted_withheld`), or its last
chunk answer read the pair the row's page names, or no page carried the row since that answer. The
proof is sound (`known_sound`), a device that opened again or only reads the row has none
(`reopened_unknown`, `reader_withheld`), and without one the rule is the rule before
(`unproved_same`).

- Wherever no run is withheld, the client's screen is the field (`shown_base`), and a value typed on
  it deletes nothing (`typed_kept`).
- A rule that read only what the pages named while the device held the field hands a reader a row
  ahead of its text (`paged_ahead`), and one that kept its proof while the row was out of every
  held query hands its writer the row a page returned ahead (`returned_ahead`): the device reads a
  row's pages only while it follows the row.
- The window that is left, a page ahead of its chunks, still loses a mark (`ahead_deletes`): it ends
  where a page's answer and its folds land together (`Event.landed`).

A pair is a point in the deployment's order of the row's writes: everything the other writers'
records made of the row by then. The device's own records stand on every one and are the marks. A
chunk answer reads no pair before one its socket already landed (`Event.chunks`); an answer a device
kept back and released later is docs/spec/sync/reclaim.yaml, Wait, and outside this.
-/

namespace Embedded.Handed

/-- Which runs Late withholds while a chunk read of the row is asked. -/
inductive Rule where
  /-- The rule before: every one. -/
  | asked
  /-- Every one the device cannot prove read a row not ahead of its field. -/
  | proved
  /-- Refused: those of a row a page named, while the device held the field, at another pair than
  its last chunk answer. -/
  | paged
  /-- Refused: `proved`, the proof kept while the row was out of every held query. -/
  | listed
deriving DecidableEq, Repr

structure State where
  /-- The pair the row stands at: the last page answer's. -/
  row : Nat
  /-- The pair the field stands at: the last chunk answer's, or the row's it was seeded from. -/
  field : Nat
  /-- The store holds state of the field. -/
  stored : Bool
  /-- The device holds the field in this process. -/
  held : Bool
  /-- A chunk read of the row is asked. -/
  asked : Bool
  /-- The field is a seed the device's own record made, and no answer carried the row since. -/
  fresh : Bool
  /-- The pair the last chunk answer read, in this process. -/
  answered : Option Nat
  /-- The pair the last page answer named, of those that carried the row while the device followed
  it. -/
  named : Option Nat
  /-- The device follows the row, and reads the pair of each page that carries it. -/
  placed : Bool
  /-- The row left every held query since a page last named it. -/
  left : Bool
  /-- The writer's own marks the field holds, in the order typed. -/
  marks : List Nat
  /-- The marks the client was last handed. -/
  shown : List Nat
deriving DecidableEq, Repr

def initial (pair : Nat) : State :=
  ⟨pair, pair, false, false, false, false, none, none, false, false, [], []⟩

/-- The last chunk answer read the pair the last page read named, or none was read since. -/
def State.read (s : State) : Bool :=
  match s.answered, s.named with
  | some read, some page => read == page
  | some _, none => true
  | none, _ => false

/-- The device can prove the row is not ahead of its field. -/
def State.known (s : State) : Bool := s.fresh || (!s.left && s.read)

def State.withheld (rule : Rule) (s : State) : Bool :=
  s.asked &&
    match rule with
    | .asked => true
    | .proved => !s.known
    | .paged => s.named.isSome && s.answered != s.named
    | .listed => !(s.fresh || s.read)

/-- The watch runs over the store unless Late withholds it. -/
def State.run (rule : Rule) (s : State) : State :=
  if s.withheld rule then s else { s with shown := s.marks }

inductive Event where
  /-- The client writes the text it is shown with one mark more. -/
  | type (mark : Nat)
  /-- The device's own first record seeds a field the store held no state of. -/
  | seed
  /-- The device's own first record seeds the field with a value the store kept of the row at an
  earlier pair, the one its client was shown (docs/spec/fields/base.yaml, Unwritten): the row is
  ahead of the field, whose chunks are owed. -/
  | lift (pair : Nat)
  | ask
  /-- A page answer lands the row at a pair; a row past its field's chunks asks them. -/
  | page (pair : Nat)
  /-- A page answer and the row's chunks land in one transition, its follow standing. -/
  | landed (pair : Nat)
  /-- A chunk answer lands the field at a pair, and ends the read. -/
  | chunks (pair : Nat)
  /-- The row leaves every held query: its follow ends, and its pages go unread. -/
  | leave
  /-- The core opens again: the store stays, and what the device held in memory goes. -/
  | reopen
deriving DecidableEq, Repr

def move (s : State) : Event → State
  | .type mark => { s with marks := s.shown ++ [mark] }
  | .seed =>
    if s.stored = true then s
    else { s with field := s.row, stored := true, held := true, fresh := true }
  | .lift pair =>
    if s.stored = true ∨ s.row ≤ pair then s
    else { s with field := pair, stored := true, held := true, fresh := false, asked := true }
  | .ask => { s with asked := true, placed := true }
  | .page pair =>
    if s.row ≤ pair then
      { s with
        row := pair
        fresh := false
        named := if s.placed = true then some pair else s.named
        left := if s.placed = true then false else s.left
        placed := s.placed || s.held || s.stored
        held := s.held || s.stored
        asked := s.asked || decide (s.field < pair) }
    else s
  | .landed pair =>
    if s.row ≤ pair ∧ s.field ≤ pair ∧ s.held = true ∧ s.placed = true then
      { s with
        row := pair, field := pair, fresh := false, asked := false
        answered := some pair, named := some pair, left := false }
    else s
  | .chunks pair =>
    if s.row ≤ pair ∧ s.field ≤ pair ∧ s.held = true ∧ s.placed = true then
      { s with field := pair, stored := true, fresh := false, asked := false, answered := some pair }
    else s
  | .leave => { s with placed := false, left := true, asked := false }
  | .reopen =>
    { s with
      held := false, asked := false, fresh := false, answered := none, named := none
      placed := false, left := false }

def step (rule : Rule) (s : State) (e : Event) : State :=
  match e with
  | .ask => move s .ask
  | e => State.run rule (move s e)

def runs (rule : Rule) (s : State) (events : List Event) : State := events.foldl (step rule) s

/-- What the proof rests on. -/
structure Sound (s : State) : Prop where
  fresh : s.fresh = true → s.row = s.field
  read : ∀ pair, s.answered = some pair → s.field = pair ∧ s.held = true
  page : ∀ pair, s.named = some pair → s.left = false → s.row = pair
  since : ∀ pair, s.answered = some pair → s.named = none → s.left = false → s.row ≤ pair
  followed : (s.answered.isSome = true ∨ s.named.isSome = true) → s.left = false → s.placed = true
  kept : s.held = true → s.stored = true

theorem initial_sound (pair : Nat) : Sound (initial pair) :=
  ⟨by simp [initial], by simp [initial], by simp [initial], by simp [initial], by simp [initial],
    by simp [initial]⟩

theorem run_same (rule : Rule) (s : State) :
    (State.run rule s).row = s.row ∧ (State.run rule s).field = s.field ∧
      (State.run rule s).stored = s.stored ∧ (State.run rule s).held = s.held ∧
      (State.run rule s).asked = s.asked ∧ (State.run rule s).fresh = s.fresh ∧
      (State.run rule s).answered = s.answered ∧ (State.run rule s).named = s.named ∧
      (State.run rule s).placed = s.placed ∧ (State.run rule s).left = s.left ∧
      (State.run rule s).marks = s.marks := by
  unfold State.run
  split <;> simp

theorem run_sound (rule : Rule) {s : State} (sound : Sound s) : Sound (State.run rule s) := by
  obtain ⟨row, field, stored, held, _, fresh, answered, named, placed, left, _⟩ := run_same rule s
  exact ⟨by rw [fresh, row, field]; exact sound.fresh,
    by rw [answered, field, held]; exact sound.read,
    by rw [named, left, row]; exact sound.page,
    by rw [answered, named, left, row]; exact sound.since,
    by rw [answered, named, left, placed]; exact sound.followed,
    by rw [held, stored]; exact sound.kept⟩

theorem move_sound {s : State} (sound : Sound s) (e : Event) : Sound (move s e) := by
  obtain ⟨fresh, read, page, since, followed, kept⟩ := sound
  cases e with
  | type mark => exact ⟨fresh, read, page, since, followed, kept⟩
  | ask => exact ⟨fresh, read, page, since, fun _ _ => rfl, kept⟩
  | leave =>
    exact ⟨fresh, read, by simp [move], by simp [move], by simp [move], kept⟩
  | reopen =>
    exact ⟨by simp [move], by simp [move], by simp [move], by simp [move], by simp [move],
      by simp [move]⟩
  | seed =>
    simp only [move]
    split
    · exact ⟨fresh, read, page, since, followed, kept⟩
    · rename_i bare
      refine ⟨fun _ => rfl, fun pair was => ?_, page, fun pair was _ => ?_, followed, fun _ => rfl⟩
      · exact absurd (kept (read pair was).2) bare
      · exact absurd (kept (read pair was).2) bare
  | lift at_ =>
    simp only [move]
    split
    · exact ⟨fresh, read, page, since, followed, kept⟩
    · rename_i bare
      have bare : ¬ s.stored = true := fun stored => bare (Or.inl stored)
      refine ⟨by simp, fun pair was => ?_, page, fun pair was _ => ?_, followed, fun _ => rfl⟩
      · exact absurd (kept (read pair was).2) bare
      · exact absurd (kept (read pair was).2) bare
  | page pair =>
    simp only [move]
    split
    · by_cases placed : s.placed = true
      · refine ⟨by simp, fun read_ was => ?_, fun named was _ => ?_, fun read_ _ none => ?_,
          fun _ _ => by simp [placed], ?_⟩
        · exact ⟨(read read_ was).1, by simp [(read read_ was).2]⟩
        · simp only [placed, ite_true, Option.some.injEq] at was
          exact was
        · simp [placed] at none
        · intro held
          simp only [Bool.or_eq_true] at held
          exact held.elim kept id
      · refine ⟨by simp, fun read_ was => ?_, fun named was stays => ?_,
          fun read_ was _ stays => ?_, fun some_ stays => ?_, ?_⟩
        · exact ⟨(read read_ was).1, by simp [(read read_ was).2]⟩
        · simp [placed] at was stays
          exact absurd (followed (Or.inr (by simp [was])) stays) placed
        · have got : s.answered = some read_ := was
          exact absurd (followed (Or.inl (by simp [got])) (by simpa [placed] using stays)) placed
        · simp [placed] at some_ stays
          exact absurd (followed some_ stays) placed
        · intro held
          simp only [Bool.or_eq_true] at held
          exact held.elim kept id
    · exact ⟨fresh, read, page, since, followed, kept⟩
  | landed pair =>
    simp only [move]
    split
    · rename_i lands
      refine ⟨by simp, fun read_ was => ?_, fun named was _ => ?_, by simp,
        fun _ _ => lands.2.2.2, kept⟩
      · simp only [Option.some.injEq] at was
        exact ⟨was, lands.2.2.1⟩
      · simp only [Option.some.injEq] at was
        exact was
    · exact ⟨fresh, read, page, since, followed, kept⟩
  | chunks pair =>
    simp only [move]
    split
    · rename_i lands
      refine ⟨by simp, fun read_ was => ?_, page, fun read_ was _ _ => ?_,
        fun _ _ => lands.2.2.2, fun _ => rfl⟩
      · simp only [Option.some.injEq] at was
        exact ⟨was, lands.2.2.1⟩
      · simp only [Option.some.injEq] at was
        exact was ▸ lands.1
    · exact ⟨fresh, read, page, since, followed, kept⟩

theorem step_sound (rule : Rule) {s : State} (sound : Sound s) (e : Event) :
    Sound (step rule s e) := by
  cases e with
  | ask => exact move_sound sound .ask
  | type mark => exact run_sound rule (move_sound sound _)
  | seed => exact run_sound rule (move_sound sound _)
  | lift pair => exact run_sound rule (move_sound sound _)
  | page pair => exact run_sound rule (move_sound sound _)
  | landed pair => exact run_sound rule (move_sound sound _)
  | chunks pair => exact run_sound rule (move_sound sound _)
  | leave => exact run_sound rule (move_sound sound _)
  | reopen => exact run_sound rule (move_sound sound _)

theorem runs_sound (rule : Rule) (events : List Event) : ∀ s : State, Sound s →
    Sound (runs rule s events) := by
  induction events with
  | nil => exact fun _ sound => sound
  | cons e rest ih => exact fun s sound => ih _ (step_sound rule sound e)

/-- A row the device can prove is not ahead of its field is not. -/
theorem known_sound (rule : Rule) (pair : Nat) (events : List Event)
    (known : (runs rule (initial pair) events).known = true) :
    (runs rule (initial pair) events).row ≤ (runs rule (initial pair) events).field := by
  obtain ⟨fresh, read, page, since, _, _⟩ := runs_sound rule events _ (initial_sound pair)
  generalize runs rule (initial pair) events = s at *
  unfold State.known State.read at known
  by_cases seeded : s.fresh = true
  · exact Nat.le_of_eq (fresh seeded)
  · simp only [seeded, Bool.false_or, Bool.and_eq_true, Bool.not_eq_true'] at known
    obtain ⟨stays, known⟩ := known
    cases answered : s.answered with
    | none => simp [answered] at known
    | some got =>
      cases named : s.named with
      | none => exact (read got answered).1 ▸ since got answered named stays
      | some listed =>
        simp only [answered, named, beq_iff_eq] at known
        rw [(read got answered).1, page listed named stays, known]
        exact Nat.le_refl _

/-- Without a proof the rule is the rule before, and with one it withholds nothing. -/
theorem unproved_same (s : State) :
    s.withheld .proved = (s.withheld .asked && !s.known) := by
  simp [State.withheld]

theorem run_shown (rule : Rule) (s : State) (free : (State.run rule s).withheld rule = false) :
    (State.run rule s).shown = (State.run rule s).marks := by
  unfold State.run at free ⊢
  by_cases held : s.withheld rule = true
  · simp [held] at free
  · simp [held]

theorem step_shown (rule : Rule) (s : State) (e : Event)
    (was : s.withheld rule = false → s.shown = s.marks)
    (free : (step rule s e).withheld rule = false) :
    (step rule s e).shown = (step rule s e).marks := by
  cases e with
  | type mark => exact run_shown rule _ free
  | seed => exact run_shown rule _ free
  | lift pair => exact run_shown rule _ free
  | page pair => exact run_shown rule _ free
  | landed pair => exact run_shown rule _ free
  | chunks pair => exact run_shown rule _ free
  | leave => exact run_shown rule _ free
  | reopen => exact run_shown rule _ free
  | ask =>
    simp only [step, move] at free ⊢
    apply was
    simp [State.withheld, State.known, State.read] at free ⊢
    intro _
    cases rule <;> simp_all

theorem runs_shown (rule : Rule) (events : List Event) : ∀ s : State,
    (s.withheld rule = false → s.shown = s.marks) →
    (runs rule s events).withheld rule = false →
    (runs rule s events).shown = (runs rule s events).marks := by
  induction events with
  | nil => exact fun s was free => was free
  | cons e rest ih => exact fun s was free => ih (step rule s e) (step_shown rule s e was) free

/-- Wherever no run is withheld, the client's screen is the field: the base of its next write. -/
theorem shown_base (rule : Rule) (pair : Nat) (events : List Event)
    (free : (runs rule (initial pair) events).withheld rule = false) :
    (runs rule (initial pair) events).shown = (runs rule (initial pair) events).marks :=
  runs_shown rule events (initial pair) (fun _ => rfl) free

/-- A value typed on such a screen deletes nothing. -/
theorem typed_kept (rule : Rule) (pair : Nat) (events : List Event) (mark : Nat)
    (free : (runs rule (initial pair) events).withheld rule = false) :
    (step rule (runs rule (initial pair) events) (.type mark)).marks =
      (runs rule (initial pair) events).marks ++ [mark] := by
  simp [step, move, (run_same rule _).2.2.2.2.2.2.2.2.2.2, shown_base rule pair events free]

/-- The rule before: a first keystroke seeds the field and asks its first read, and the third,
typed on a screen without the second, deletes it. This rule shows the second and keeps it. -/
theorem old_deletes :
    let typed := [Event.seed, .type 1, .ask, .type 2, .type 3]
    (runs .asked (initial 0) typed).marks = [1, 3] ∧
      (runs .proved (initial 0) typed).marks = [1, 2, 3] := by
  decide

/-- What this rule leaves: a page lands the row ahead of the chunks, a fold of the writer's own
first record that issued no keyed version or another writer's, and the mark typed before the chunks
land is deleted by the next. Landed in one transition with its chunks, the page withholds nothing. -/
theorem ahead_deletes :
    (runs .proved (initial 0)
        [.seed, .type 1, .ask, .chunks 0, .page 1, .type 2, .type 3, .chunks 1]).marks = [1, 3] ∧
      (runs .proved (initial 0)
        [.seed, .type 1, .ask, .chunks 0, .landed 1, .type 2, .type 3]).marks = [1, 2, 3] := by
  decide

/-- A device that opened again proves nothing until a chunk answer lands. -/
theorem reopened_unknown (rule : Rule) (s : State) : (step rule s .reopen).known = false := by
  simp [step, move, State.known, State.read, (run_same rule _).2.2.2.2.2.1,
    (run_same rule _).2.2.2.2.2.2.1]

/-- A seed of a value the store kept of the row, taken where a page moved the row since its client
read it, is no proof: the row is ahead of the field and the run is withheld until its chunks land. -/
theorem lifted_withheld :
    let typed := [Event.page 1, .lift 0, .type 1]
    (runs .proved (initial 0) typed).withheld .proved = true ∧
      (runs .proved (initial 0) typed).known = false ∧
      (runs .proved (initial 0) typed).row = 1 ∧ (runs .proved (initial 0) typed).field = 0 := by
  decide

/-- A reader, whose device held nothing of the field in memory when a page carried its row ahead of
the chunks its store holds, is shown nothing until they land: under this rule, as under the rule
before. -/
theorem reader_withheld :
    let read := [Event.seed, .type 1, .ask, .chunks 0, .reopen, .page 1]
    (runs .proved (initial 0) read).withheld .proved = true ∧
      (runs .proved (initial 0) read).row = 1 ∧ (runs .proved (initial 0) read).field = 0 := by
  decide

/-- Refused: a rule reading only the pages named while the device held the field hands that reader
his row ahead of its text, the read still asked. -/
theorem paged_ahead :
    let read := [Event.seed, .type 1, .ask, .chunks 0, .reopen, .page 1]
    (runs .paged (initial 0) read).withheld .paged = false ∧
      (runs .paged (initial 0) read).asked = true ∧
      (runs .paged (initial 0) read).row = 1 ∧ (runs .paged (initial 0) read).field = 0 := by
  decide

/-- Refused: the device reads a row's pages only while it follows the row, so a proof kept while
the row was out of every held query hands its writer the row a page returned ahead of the text;
this rule keeps none until a chunk answer lands. -/
theorem returned_ahead :
    let back := [Event.seed, .type 1, .ask, .chunks 0, .leave, .page 1]
    (runs .listed (initial 0) back).withheld .listed = false ∧
      (runs .listed (initial 0) back).asked = true ∧
      (runs .listed (initial 0) back).row = 1 ∧ (runs .listed (initial 0) back).field = 0 ∧
      (runs .proved (initial 0) back).withheld .proved = true := by
  decide

end Embedded.Handed
