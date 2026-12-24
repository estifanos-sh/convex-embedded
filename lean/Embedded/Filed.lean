/-!
# What a device must remember to give a person's waiting writes to their next sign-in

A token's subject names a session, so a person's second sign-in is another subject, and only the
deployment says whose a subject is (docs/spec/sync/auth/partitions.yaml, Principal). A waiting
write is made under its token's subject (docs/spec/runtime/kernel.yaml, Gated).

Three designs, one choice (`Keep`) apart, of the answers the device keeps beside its waiting
writes, where they outlive a store that moves or empties:

- `store`, filing: none but the one its store stands on. A write whose subject that is is filed
  under its person, and any other signed out naming its subject, until that subject is answered.
- `unrun`: also each answer a write still waiting names (Call binding design, revision 14).
- `newest`: also each person's newest answer, so it holds at most one more for each person who
  signed in here.

`World` is whose each subject is. The device never reads it: `Event.answer` is the one step that
does, and it tells the device the person of the token it holds.

`safe_run`: in every design a write runs only as the person its subject is, and at most once. So
none runs a write as no one or as whoever signs in next, whatever the events.

Ada was answered on this device, the store moved to Bob, and offline she is back and writes. Her
session then ends and she signs in again. `stuck`: filing never runs that write, and neither does
`unrun`, since no write named her session when Bob was answered, so its answer was dropped.
`filing_forever`: it waits for good. `blind`: no rule over what those two keep can free it, for
the device holds the same state where that session was Cy's, for whom running it as Ada is the
disclosure. `newest_runs` runs it as her.

`unanswered_blind` is the limit of every design: a subject the deployment never answered on this
device leaves the same events whoever's it is, so nothing the device could keep tells its write
is Ada's. It waits for that subject's own answer.
-/

namespace Embedded.Filed

inductive Person where
  | ada | bob | cy
  deriving DecidableEq, Repr

inductive Subj where
  | ada1 | ada2 | bob1
  deriving DecidableEq, Repr

abbrev World := Subj → Person

/-- `ada1` is Ada's first session. -/
def hers : World
  | .ada1 => .ada | .ada2 => .ada | .bob1 => .bob

/-- `ada1` is Cy's. -/
def his : World
  | .ada1 => .cy | .ada2 => .ada | .bob1 => .bob

/-- The answers a device keeps, beside the one its store stands on. -/
inductive Keep where
  | store | unrun | newest
  deriving DecidableEq, Repr

structure Write where
  subj : Subj
  /-- The person whose partition it is filed in, `none` signed out. -/
  filed : Option Person
  ran : List Person := []
  deriving DecidableEq, Repr

structure State where
  token : Option Subj := none
  /-- Whom the store stands for, and the subject it was answered under. -/
  held : Option (Subj × Person) := none
  /-- The answers kept beside the waiting writes, the newest first. -/
  seen : List (Subj × Person) := []
  writes : List Write := []
  deriving DecidableEq, Repr

inductive Event where
  /-- The source hands this subject's token; the deployment has not answered it. -/
  | token (s : Subj)
  /-- A write is made under the token and waits. -/
  | write
  /-- The deployment answers whose the token is, and the store stands for them. -/
  | answer
  /-- The store is emptied; the outbox, and the record beside it, are carried. -/
  | empty
  /-- The device relaunches, its source not yet read. -/
  | relaunch
  deriving DecidableEq, Repr

/-- Whom the device knows `s` to be. -/
def State.knows (d : State) (s : Subj) : Option Person :=
  match (d.held.toList ++ d.seen).find? (·.1 = s) with
  | some (_, p) => some p
  | none => none

/-- A write once the deployment answered `s` as `p`: filed where it names `s`, and run where it is
filed in the partition the store now stands in. -/
def Write.answered (s : Subj) (p : Person) (w : Write) : Write :=
  let w := if w.filed = none ∧ w.subj = s then { w with filed := some p } else w
  if w.filed = some p ∧ w.ran = [] then { w with ran := [p] } else w

/-- `s` is named by a write that has not run. -/
def named (ws : List Write) (s : Subj) : Bool :=
  ws.any fun w => w.subj = s ∧ w.ran = []

/-- The answers `keep` holds of `all`, the newest first, beside the writes `ws`. -/
def Keep.kept (keep : Keep) (ws : List Write) (all : List (Subj × Person)) :
    List (Subj × Person) :=
  match keep with
  | .store => []
  | .unrun => all.filter fun a => named ws a.1
  | .newest => all.filter fun a => named ws a.1 ∨ all.find? (·.2 = a.2) = some a

theorem kept_sub {keep : Keep} {ws : List Write} {all : List (Subj × Person)}
    {a : Subj × Person} (m : a ∈ keep.kept ws all) : a ∈ all := by
  cases keep with
  | store => simp [Keep.kept] at m
  | unrun => exact (List.mem_filter.mp m).1
  | newest => exact (List.mem_filter.mp m).1

def step (keep : Keep) (who : World) (d : State) : Event → State
  | .token s => { d with token := some s }
  | .write =>
    match d.token with
    | none => d
    | some s => { d with writes := d.writes ++ [{ subj := s, filed := d.knows s }] }
  | .answer =>
    match d.token with
    | none => d
    | some s =>
      { d with
        held := some (s, who s)
        seen := keep.kept (d.writes.map (Write.answered s (who s))) ((s, who s) :: d.seen.filter (·.1 ≠ s))
        writes := d.writes.map (Write.answered s (who s)) }
  | .empty => { d with held := none }
  | .relaunch => { d with token := none }

def run (keep : Keep) (who : World) (d : State) (es : List Event) : State :=
  es.foldl (step keep who) d

/-! ## Every design is safe -/

def Write.Ok (who : World) (w : Write) : Prop :=
  (∀ p, w.filed = some p → p = who w.subj) ∧ (w.ran = [] ∨ w.ran = [who w.subj])

def Ok (who : World) (d : State) : Prop :=
  (∀ a ∈ d.held.toList ++ d.seen, a.2 = who a.1) ∧ ∀ w ∈ d.writes, w.Ok who

theorem knows_ok {who : World} {d : State} (h : Ok who d) {s : Subj} {p : Person}
    (k : d.knows s = some p) : p = who s := by
  unfold State.knows at k
  split at k
  · next a q found =>
    have mem := h.1 _ (List.mem_of_find?_eq_some found)
    have eq := List.find?_some found
    simp at eq mem k
    subst eq; subst k; exact mem
  · cases k

theorem answered_ok {who : World} {s : Subj} {w : Write} (h : w.Ok who) :
    (w.answered s (who s)).Ok who := by
  obtain ⟨subj, filed, ran⟩ := w
  obtain ⟨own, once⟩ := h
  by_cases a : filed = none ∧ subj = s
  · obtain ⟨rfl, rfl⟩ := a
    rcases once with e | e <;> simp at e <;> subst e <;> simp [Write.answered, Write.Ok]
  · by_cases b : filed = some (who s) ∧ ran = []
    · obtain ⟨rfl, rfl⟩ := b
      have mine : who s = who subj := own _ rfl
      simp [Write.answered, Write.Ok, mine]
    · simp only [Write.answered, a, b, ite_false]
      exact ⟨own, once⟩

theorem step_ok {keep : Keep} {who : World} {d : State} (h : Ok who d) (e : Event) :
    Ok who (step keep who d e) := by
  cases e with
  | token s => exact h
  | relaunch => exact h
  | empty => exact ⟨fun a m => h.1 a (by simp [step] at m; simp [m]), h.2⟩
  | write =>
    cases t : d.token with
    | none => simpa [step, t] using h
    | some s =>
      simp only [step, t]
      refine ⟨h.1, fun w m => ?_⟩
      rcases List.mem_append.mp m with m | m
      · exact h.2 w m
      · simp at m
        subst m
        exact ⟨fun p k => knows_ok h k, Or.inl rfl⟩
  | answer =>
    cases t : d.token with
    | none => simpa [step, t] using h
    | some s =>
      simp only [step, t]
      refine ⟨fun a m => ?_, fun w m => ?_⟩
      · rcases List.mem_append.mp m with m | m
        · simp at m
          subst m
          rfl
        · rcases List.mem_cons.mp (kept_sub m) with rfl | m
          · rfl
          · exact h.1 a (by simp [(List.mem_filter.mp m).1])
      · obtain ⟨v, mem, rfl⟩ := List.mem_map.mp m
        exact answered_ok (h.2 v mem)

theorem run_ok {keep : Keep} {who : World} (es : List Event) :
    ∀ d, Ok who d → Ok who (run keep who d es) := by
  induction es with
  | nil => exact fun _ h => h
  | cons e es ih => exact fun d h => ih _ (step_ok h e)

theorem start_ok (who : World) : Ok who {} := by
  constructor <;> simp

/-- A write runs only as the person its subject is, and never twice, in every design, whatever
happens. -/
theorem safe_run (keep : Keep) (who : World) (es : List Event) :
    ∀ w ∈ (run keep who {} es).writes, w.ran = [] ∨ w.ran = [who w.subj] :=
  fun w m => ((run_ok es {} (start_ok who)).2 w m).2

/-! ## What keeping too little loses -/

/-- Ada is answered here, then Bob, so the store left her. -/
def visited : List Event := [.token .ada1, .answer, .token .bob1, .answer]

/-- Back offline she writes, and her next sign-in is another session. -/
def back : List Event := [.token .ada1, .write, .token .ada2, .answer]

/-- The write waits, filed signed out, though Ada is signed in: filing kept no answer of hers, and
`unrun` dropped it at Bob's. -/
theorem stuck : ∀ keep ∈ [Keep.store, .unrun],
    (run keep hers {} (visited ++ back)).writes = [{ subj := .ada1, filed := none }] := by
  decide

/-- It waits for good: only an answer to the session that ended frees it. -/
theorem filing_forever (who : World) (es : List Event) :
    (∀ e ∈ es, e ≠ .token .ada1) → ∀ d : State, d.token ≠ some .ada1 →
      { subj := .ada1, filed := none } ∈ d.writes →
      { subj := .ada1, filed := none } ∈ (run .store who d es).writes := by
  induction es with
  | nil => exact fun _ _ _ m => m
  | cons e es ih =>
    intro never d off m
    have rest := fun x (mem : x ∈ es) => never x (List.mem_cons_of_mem _ mem)
    refine ih rest (step .store who d e) ?_ ?_
    · cases e with
      | token s =>
        have := never (.token s) List.mem_cons_self
        intro same
        simp [step] at same
        exact this (by rw [same])
      | relaunch => simp [step]
      | empty => exact off
      | write => cases t : d.token <;> simp_all [step]
      | answer => cases t : d.token <;> simp_all [step]
    · cases e with
      | token s => exact m
      | relaunch => exact m
      | empty => exact m
      | write =>
        cases t : d.token with
        | none => simpa [step, t] using m
        | some s => simp [step, t, m]
      | answer =>
        cases t : d.token with
        | none => simpa [step, t] using m
        | some s =>
          have other : Subj.ada1 ≠ s := fun same => off (by rw [t, ← same])
          simp only [step, t]
          exact List.mem_map.mpr ⟨_, m, by simp [Write.answered, other]⟩

/-- No rule over what either keeps can free it: the state is the same where the session was Cy's,
whose write Ada's sign-in must not run. -/
theorem blind : ∀ keep ∈ [Keep.store, .unrun],
    run keep hers {} (visited ++ back) = run keep his {} (visited ++ back) := by
  decide

/-- Ada's newest answer tells the two apart, and runs the write as her or keeps it from her. -/
theorem newest_runs :
    (run .newest hers {} (visited ++ back)).writes
        = [{ subj := .ada1, filed := some .ada, ran := [.ada] }]
      ∧ (run .newest his {} (visited ++ back)).writes
        = [{ subj := .ada1, filed := some .cy }] := by
  decide

/-- Once Ada's next session is answered and the write ran, her first session's answer is gone. -/
theorem newest_bounded :
    (run .newest hers {} (visited ++ back)).seen
      = [(.ada2, .ada), (.bob1, .bob)] := by
  decide

/-! ## Two accounts on one device -/

/-- Two accounts, each with a write made before its session's first answer here and one after,
the store emptied and the device relaunched between, and Ada back on another session: each write
ran once, as its author. -/
theorem newest_two_accounts :
    (run .newest hers {}
        [.token .ada1, .write, .answer, .token .bob1, .write, .empty, .relaunch,
          .token .ada1, .write, .token .bob1, .answer, .write, .empty, .relaunch,
          .token .ada2, .answer, .token .bob1, .answer]).writes.map (fun w => (w.subj, w.ran))
      = [(.ada1, [.ada]), (.bob1, [.bob]), (.ada1, [.ada]), (.bob1, [.bob])] := by
  decide

/-! ## The limit of every design -/

/-- A write under a session the deployment never answered here. -/
def unanswered : List Event := [.token .ada1, .write, .token .ada2, .answer]

/-- The answers a device hears over `es`, in order: all it can learn of the world. -/
def heard (who : World) : Option Subj → List Event → List (Subj × Person)
  | _, [] => []
  | _, .token s :: es => heard who (some s) es
  | some s, .answer :: es => (s, who s) :: heard who (some s) es
  | _, .relaunch :: es => heard who none es
  | t, _ :: es => heard who t es

/-- The device hears the same whoever's the session was, so no design gives Ada's next sign-in
that write without giving her Cy's. -/
theorem unanswered_blind : heard hers none unanswered = heard his none unanswered := by
  decide

/-- The write waits, and its own session's answer still runs it. -/
theorem unanswered_waits :
    (run .newest hers {} unanswered).writes = [{ subj := .ada1, filed := none }]
      ∧ (run .newest hers {} (unanswered ++ [.token .ada1, .answer])).writes
        = [{ subj := .ada1, filed := some .ada, ran := [.ada] }] := by
  decide

end Embedded.Filed
