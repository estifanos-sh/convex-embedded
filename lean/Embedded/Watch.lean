/-!
# The device watch

The model of one hosted watch of `crates/kernel/src/watches.rs`: `docs/spec/queries/watches.yaml`,
Online, Holds, Unreturned, Rebuilt, Stood, Late, Reconnected, and `docs/spec/sync/auth/partitions.yaml`,
Clear (`cleared`). A watch is `Loading`, `Local` (no
deployment answer exists), `Landed` (the deployment's copy, the `Basis` a device run may walk, the
`Run` over this device's writes through a commit, and `ahead`: the store holds more than the copy,
set where the copy holds a row a placed frame stands on (`Answer.stands`, `standing` here), by a
co-member's placed frame or by leaving `Late` offline), `Late` (its rows landed ahead of
a text they show) or `uninstalled` (`docs/spec/files/reads.yaml`, Uninstalled: `show` met a stored
file the copy names whose bytes are pending, `installed` here). `shown` is what the application was last handed: each `publish` replaces it.
`queued` is the run the watch owes (`Watches::queued`, one `Over` a watch, a later insert
replacing it, save the `learn` run `show` queues, which replaces none); `ran` is `next` and `ran`, the
run's outcome its input. Rows are not modelled: a
run's walked intervals are `Walked`, and those only this device's rows can hold are its `own`
(`alone`). An event is one call of `Watches`: `committed`, `moved` (`placed` when `beyond`),
`released`, `landed` (its release, its answer, its late pages, then `changed`), `unshown`,
`online`, `cleared`, and a `_storage` change (`stored`), which lands a `uninstalled` watch's copy again
(`fetch`).

Proved, in every state reachable from an opened watch by runs each served or refused
(`invariant`):

- with no unreleased write and not ahead, a landed watch that owes no run shows the copy and keeps
  no run (`shows_copy`);
- a kept run walked nothing outside the basis but intervals only this device's rows can hold, and
  is what the watch shows (`run_within`);
- a `Barred` watch shows its copy and keeps no run (`barred_shows_copy`);
- a kept run is ahead or has an unreleased write at or below its `through`, so releasing every write
  up to it drops a run that is not ahead (`released_drops`, `release_drops`);
- a `Late` watch keeps what it showed until its page lands again or the device goes offline
  (`late_keeps`).

A clear leaves a watch `Loading`, showing nothing, and until a copy lands it is `Loading` or `Local`
and shows nothing or a run of its own over the emptied store (`cleared_keeps_nothing`).

A landing that answers a watch with nothing unreleased, its files installed and no frame standing on
its copy publishes its copy and queues only the run that learns its reads, whatever run the watch
owed (`landing_learns`, `landing_drops_queued`), and that run publishes nothing
(`learn_publishes_nothing`). So an idle device has no landed watch with reads unknown
(`idle_learned`), and a write then runs only the watches it reaches (`write_runs_only_reached`).
`show` replaces no owed run (`show_keeps_owed`), and a write before the learn run queues the run
that publishes in its place (`write_before_learn`). Online, a `Loading` or `Local` watch runs
nothing until the deployment answers (`changed_waits_online`). A placed frame makes ahead only a
learned watch whose rows it reaches (`placed_skips_unreached`, `placed_marks_unlearned`); one whose
copy it stands on runs (`stands_runs`). A `uninstalled` watch shows its copy once its bytes are
installed before any handler run (`fetched_shows`) and keeps `ahead` meanwhile
(`uninstalled_keeps_ahead`).

Runs neither served nor refused (an identity awaiting admission; a refused learn run, which the
core drops) are excluded: such a run pops the watch's owed run and changes nothing, so a watch can
keep a run over an older copy after its writes are released (`unadmitted_keeps_run`).
-/

namespace Embedded.Watch

/-- The intervals a run walked. -/
abbrev Walked := List Nat

/-- A run over the copy and this device's writes up to `through`; `walked` leaves out the
intervals only this device's rows can hold. -/
structure Run where
  id : Nat
  walked : Walked
  through : Nat
  deriving DecidableEq, Repr

/-- What a run on this device may walk, learned by running over the copy alone. -/
inductive Basis where
  | unrun
  | reads (walked : Walked)
  /-- The run met a row the device does not hold, or the copy's mark forbids it. -/
  | barred
  /-- The reads are filed; a run over the copy is owed once they are reached. -/
  | awaited
  deriving DecidableEq, Repr

/-- What the application was last handed. -/
inductive Shown where
  | nothing
  | copy (k : Nat)
  | run (id : Nat)
  /-- A `Local` watch's own result. -/
  | result (id : Nat)
  deriving DecidableEq, Repr

inductive State where
  | unanswered
  /-- `returned`: the result is a value, not an error. -/
  | «local» (id : Nat) (returned : Bool)
  /-- `run` is what is shown while it is there; otherwise the copy is. -/
  | landed (copy : Nat) (basis : Basis) (run : Option Run) (ahead : Bool)
  | late (copy : Nat)
  /-- Its copy names a stored file whose bytes are not installed. -/
  | uninstalled (copy : Nat) (ahead : Bool)
  deriving DecidableEq, Repr

/-- `Over::Copy` learns the basis and answers; `Over::Store` runs over the store as it stands;
`Over::Learn` learns the reads of a shown copy and publishes nothing. -/
inductive Over where
  | copy
  | store
  | learn
  deriving DecidableEq, Repr

structure Watch where
  state : State
  queued : Option Over := none
  shown : Shown := .nothing
  /-- `Watches::unreleased`. -/
  unreleased : List Nat := []
  online : Bool := true
  /-- `Watched::run`: the handler runs so far. -/
  runs : Nat := 0
  /-- The bytes of every stored file the copy names are installed (`served`). -/
  installed : Bool := true
  /-- The copies holding a row a placed frame stands on (`Answer.stands`). -/
  standing : List Nat := []
  deriving DecidableEq, Repr

/-- A run's outcome: `reads.waiting`, `upgraded`, `forbids` (the copy's mark or an unheld row met by
id), what it walked, and which of those only this device's rows can hold. -/
structure Outcome where
  waiting : Bool := false
  upgraded : Bool := false
  forbids : Bool := false
  walked : Walked := []
  own : Walked := []
  returned : Bool := true
  deriving DecidableEq, Repr

inductive Event where
  | committed (c : Nat)
  /-- Rows moved; `reaches`: the readers index hit the watch; `beyond`: a placed frame. -/
  | moved (reaches beyond : Bool)
  | release (writes : List Nat)
  /-- `landed`: it releases `released`, answers the watch's query with `copy`, names the page
  late, and its changed rows, if any, reach the watch by the readers index or not. -/
  | land (copy : Option Nat) (late : Bool) (released : List Nat) (changed : Option Bool)
  /-- `next` and `ran`; `none`: the call is neither served nor refused. -/
  | ran (outcome : Option Outcome)
  | unshown
  | online (up : Bool)
  /-- A stored file's bytes are pending. -/
  | uninstall
  /-- They are installed: a `_storage` change. -/
  | stored
  /-- `clear()` emptied the partition the watch read. -/
  | cleared
  deriving DecidableEq, Repr

/-- `Walked::within`. -/
def within (walked basis : Walked) : Bool := walked.all (basis.contains ·)

/-- Every unreleased write is past the run's `through`. -/
def passed (u : List Nat) (r : Run) : Bool := u.all (r.through < ·)

/-- `unreleased.last()`, or 0. -/
def through (u : List Nat) : Nat := u.foldl max 0

def publish (w : Watch) (s : Shown) : Watch := { w with shown := s }

/-- `Basis::Unrun`: the watch's reads are unknown. -/
def unrun : State → Bool
  | .landed _ .unrun _ _ => true
  | _ => false

/-- `show`: the copy, then the learn run unless one is owed; or `uninstalled` while a file it names is pending, keeping `ahead` and dropping
the run it owes. -/
def «show» (w : Watch) (k : Nat) : Watch :=
  if w.installed then
    { publish w (.copy k) with
      queued := if unrun w.state then w.queued.or (some .learn) else w.queued }
  else
  let a := match w.state with
    | .landed _ _ _ a | .uninstalled _ a => a
    | _ => w.standing.contains k
  { w with state := .uninstalled k a, queued := none }

def overlay (w : Watch) : Watch :=
  match w.state with
  | .landed k b r a =>
    let runs := a || !w.unreleased.isEmpty
    match b with
    | .unrun => if runs then { w with queued := some .copy } else w
    | .reads _ =>
      if runs then { w with queued := some .store }
      else
        match r with
        | some x => if !a && passed w.unreleased x then { w with state := .landed k b none a } else w
        | none => w
    | .awaited => { w with queued := some .copy }
    | .barred =>
      match r with
      | some x => if !a && passed w.unreleased x then { w with state := .landed k b none a } else w
      | none => w
  | .unanswered | .«local» .. => if w.online then w else { w with queued := some .store }
  | .uninstalled .. | .late _ => w

/-- `land`: a copy lands, replacing the run the watch owes. -/
def landCopy (w : Watch) (k : Nat) (a : Bool) : Watch :=
  let w := { w with state := .landed k .unrun none a, queued := none }
  if w.unreleased.isEmpty && !a then «show» w k else overlay w

/-- `fetch`: a `_storage` change reached a `uninstalled` watch; it lands its copy again, no run. -/
def fetched (w : Watch) : Watch :=
  match w.state with
  | .uninstalled k a => landCopy w k a
  | _ => w

def ranWith (w : Watch) (over : Over) (o : Outcome) : Watch :=
  if o.waiting && over != .learn then { w with state := .unanswered } else
  let u := w.unreleased
  match w.state, over with
  | .late _, _ | .uninstalled .., _ => w
  | .landed k _ r a, .copy =>
    let barred := o.upgraded || o.forbids
    let b := if barred then Basis.barred else .reads o.walked
    let r := if barred then none else r
    if !barred && (a || !u.isEmpty) then { w with state := .landed k b r a, queued := some .store }
    else «show» { w with state := .landed k b r a } k
  | .landed k (.reads W) _ a, .store =>
    if (a || !u.isEmpty) && !o.upgraded && o.walked.all (fun i => W.contains i || o.own.contains i)
    then
      let x : Run := ⟨w.runs, o.walked.filter (fun i => !o.own.contains i), through u⟩
      publish { w with state := .landed k (.reads W) (some x) a } (.run w.runs)
    else «show» { w with state := .landed k (.reads W) none a } k
  | .landed .., .store => w
  | .landed k .unrun r a, .learn =>
    let b := if o.waiting || o.upgraded || o.forbids then Basis.awaited else .reads o.walked
    { w with state := .landed k b r a }
  | .landed .., .learn => w
  | .unanswered, _ | .«local» .., _ =>
    if o.upgraded then { w with state := .unanswered }
    else publish { w with state := .«local» w.runs o.returned } (.result w.runs)

def ran (w : Watch) (o : Option Outcome) : Watch :=
  match w.queued with
  | none => w
  | some over =>
    let w := { w with queued := none, runs := w.runs + 1 }
    match o with
    | none => w
    | some o => ranWith w over o

def release (w : Watch) (cs : List Nat) : Watch :=
  if cs.isEmpty then w else
  let w := { w with unreleased := w.unreleased.filter (fun c => !cs.contains c) }
  match w.state with
  | .landed k b (some x) false =>
    if passed w.unreleased x then «show» { w with state := .landed k b none false } k
    else w
  | _ => w

/-- A placed frame that reaches a landed or `uninstalled` watch makes it ahead. -/
def mark (w : Watch) (ahead : Bool) : Watch :=
  if !ahead then w else
  match w.state with
  | .landed k b r _ => { w with state := .landed k b r true }
  | .uninstalled k _ => { w with state := .uninstalled k true }
  | _ => w

/-- `reached`: an `Unrun` landed watch is hit, and marked by a placed frame, whatever moved, and a `uninstalled` one is fetched by a
`_storage` change. -/
def moved (w : Watch) (reaches beyond : Bool) (stored : Bool := false) : Watch :=
  let w := mark w (beyond && (reaches || unrun w.state))
  match w.state with
  | .uninstalled .. => if stored then fetched w else w
  | _ =>
    let hit := reaches || unrun w.state
    if hit then overlay w else w

def answer (w : Watch) (k : Nat) (stalled : Bool) : Watch :=
  if stalled then { w with state := .late k, queued := none } else
  landCopy w k (w.standing.contains k)

def stall (w : Watch) : Watch :=
  match w.state with
  | .landed k .. | .late k | .uninstalled k _ => { w with state := .late k, queued := none }
  | _ => w

def answered (w : Watch) (c : Option Nat) (stalled : Bool) : Watch :=
  match c with
  | some k => answer w k stalled
  | none => w

def stalledStep (w : Watch) (stalled : Bool) : Watch := if stalled then stall w else w

def changed (w : Watch) : Option Bool → Watch
  | some reaches => moved w reaches false
  | none => w

def land (w : Watch) (c : Option Nat) (late : Bool) (cs : List Nat) (ch : Option Bool) : Watch :=
  changed (stalledStep (answered (release w cs) c (w.online && late)) (w.online && late)) ch

def unshown (w : Watch) : Watch :=
  match w.state with
  | .landed k _ _ a => { w with state := .landed k .unrun none a, queued := some .copy }
  | _ => overlay w

def goOnline (w : Watch) (up : Bool) : Watch :=
  match up, w.state with
  | false, .late k => { w with online := up, state := .landed k .unrun none true, queued := some .copy }
  | true, .«local» _ false => { w with online := up, state := .unanswered, queued := none }
  | true, .«local» _ true | true, .unanswered => { w with online := up, queued := none }
  | _, _ => { w with online := up }

/-- Every state loads, showing nothing; offline the watch runs over the emptied store. -/
def cleared (w : Watch) : Watch :=
  { w with
    state := .unanswered
    shown := .nothing
    queued := if w.online then none else some .store }

def step (w : Watch) : Event → Watch
  | .committed c => { w with unreleased := c :: w.unreleased }
  | .moved reaches beyond => moved w reaches beyond
  | .release cs => release w cs
  | .land c late cs ch => land w c late cs ch
  | .ran o => ran w o
  | .unshown => unshown w
  | .online up => goOnline w up
  | .uninstall => { w with installed := false }
  | .stored => moved { w with installed := true } false false true
  | .cleared => cleared w

/-- A watch opens: online it loads; offline it shows its stored copy, or runs over the store. -/
def opened (online : Bool) (stored : Option Nat) (u : List Nat) (standing : List Nat := []) :
    Watch :=
  match online, stored with
  | false, some k =>
    let a := standing.contains k
    let w : Watch :=
      { state := .landed k .unrun none a, unreleased := u, online := false, standing := standing }
    if u.isEmpty && !a then «show» w k else overlay w
  | true, _ => { state := .unanswered, unreleased := u, standing := standing }
  | false, none =>
    { state := .unanswered, queued := some .store, unreleased := u, online := false,
      standing := standing }

def after (w : Watch) (es : List Event) : Watch := es.foldl step w

/-- A run is served or refused. -/
def Served : Event → Prop
  | .ran none => False
  | _ => True

/-! ## Lemmas -/

theorem le_foldl_max (u : List Nat) (a : Nat) : a ≤ u.foldl max a := by
  induction u generalizing a with
  | nil => simp
  | cons x xs ih => exact Nat.le_trans (Nat.le_max_left a x) (ih _)

theorem mem_le_foldl_max {u : List Nat} {c : Nat} (h : c ∈ u) (a : Nat) : c ≤ u.foldl max a := by
  induction u generalizing a with
  | nil => simp at h
  | cons x xs ih =>
    simp only [List.foldl_cons]
    rcases List.mem_cons.mp h with rfl | h
    · exact Nat.le_trans (Nat.le_max_right a c) (le_foldl_max _ _)
    · exact ih h _

/-- A run kept with `through` the newest unreleased write is not passed. -/
theorem through_unpassed {u : List Nat} (h : u ≠ []) (i : Nat) (walked : Walked) :
    passed u ⟨i, walked, through u⟩ = false := by
  cases u with
  | nil => exact absurd rfl h
  | cons c cs =>
    simp only [passed, List.all_cons, Bool.and_eq_false_iff, decide_eq_false_iff_not, Nat.not_lt]
    exact Or.inl (mem_le_foldl_max (List.mem_cons_self) 0)

theorem passed_cons (c : Nat) (u : List Nat) (r : Run) (h : passed u r = false) :
    passed (c :: u) r = false := by
  simp only [passed, List.all_cons] at h ⊢
  simp [h]

theorem passed_ne {u : List Nat} {r : Run} (h : passed u r = false) : u ≠ [] := by
  rintro rfl
  simp [passed] at h

/-- A run that is not passed has an unreleased write at or below its `through`. -/
theorem unpassed_holds {u : List Nat} {r : Run} (h : passed u r = false) :
    ∃ c ∈ u, c ≤ r.through := by
  simp only [passed, List.all_eq_false] at h
  obtain ⟨c, m, n⟩ := h
  exact ⟨c, m, by simpa using n⟩

/-- What a run keeps of what it walked is within the basis. -/
theorem within_filter {walked own W : Walked}
    (h : walked.all (fun i => W.contains i || own.contains i) = true) :
    within (walked.filter (fun i => !own.contains i)) W = true := by
  simp only [within, List.all_eq_true, List.mem_filter] at h ⊢
  intro i ⟨m, n⟩
  have := h i m
  simp_all

/-! ## The invariant -/

/-- What every reachable watch keeps, by its state. -/
def Ok (w : Watch) : Prop :=
  match w.state with
  | .landed k b r a =>
    (¬a → w.unreleased = [] → r = none ∧
      (w.shown = .copy k ∨ w.queued = some .copy ∨ (w.queued = some .store ∧ ∃ W, b = .reads W))) ∧
    (b = .barred → w.shown = .copy k ∧ r = none) ∧
    (b = .unrun → r = none ∧ (w.shown = .copy k ∨ w.queued = some .copy) ∧
      (w.queued = some .learn ∨ w.queued = some .copy)) ∧
    (b = .awaited → r = none ∧ (w.shown = .copy k ∨ w.queued = some .copy)) ∧
    (∀ W, b = .reads W → r = none → w.shown = .copy k ∨ w.queued = some .store) ∧
    (w.queued = some .copy → b = .unrun ∨ b = .awaited) ∧
    (w.queued = some .learn → b = .unrun ∧ w.shown = .copy k) ∧
    (∀ x, r = some x → (∃ W, b = .reads W ∧ within x.walked W = true) ∧
      w.shown = .run x.id ∧ (a = true ∨ passed w.unreleased x = false))
  | .late _ => w.queued = none
  | _ => w.queued ≠ some .learn

theorem within_filter' {walked own W : Walked} (h : ∀ i ∈ walked, i ∈ W ∨ i ∈ own) :
    within (walked.filter (fun i => !decide (i ∈ own))) W = true :=
  within_filter (by simpa [List.all_eq_true] using h)

theorem ok_ran {w : Watch} (h : Ok w) (o : Option Outcome) (hs : Served (.ran o)) :
    Ok (ran w o) := by
  rcases o with _ | o
  · exact absurd hs id
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  rcases o with ⟨wt, up, fb, wk, own, rt⟩
  rcases st with _ | ⟨i, ret⟩ | ⟨k, _ | ⟨W⟩ | _, _ | ⟨x⟩, _ | _⟩ | k | ⟨k, fa⟩ <;>
    rcases q with _ | _ | _ <;>
    simp only [Ok] at h <;> simp only [ran, ranWith, publish, «show»] <;> (repeat' split) <;>
    simp_all [Ok, unrun, through_unpassed] <;> exact within_filter' (by simp_all)

theorem ok_release {w : Watch} (h : Ok w) (cs : List Nat) : Ok (release w cs) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  unfold release
  by_cases e : cs.isEmpty
  · simpa [e] using h
  simp only [e]
  rcases st with _ | ⟨i, ret⟩ | ⟨k, _ | ⟨W⟩ | _, _ | ⟨x⟩, _ | _⟩ | k | ⟨k, fa⟩ <;>
    simp only [Ok] at h <;> simp only [publish, «show»] <;> (repeat' split) <;>
    simp_all [Ok, unrun] <;>
    obtain ⟨c, m, _⟩ := unpassed_holds ‹passed (List.filter _ u) _ = false› <;>
    exact ⟨c, by simpa using m⟩

theorem ok_overlay {w : Watch} (h : Ok w) : Ok (overlay w) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  rcases st with _ | ⟨i, ret⟩ | ⟨k, _ | ⟨W⟩ | _, _ | ⟨x⟩, _ | _⟩ | k | ⟨k, fa⟩ <;>
    rcases q with _ | _ | _ <;> cases on <;>
    simp only [Ok] at h <;> simp only [overlay] <;> (repeat' split) <;> simp_all [Ok]

theorem ok_landCopy (w : Watch) (k : Nat) (a : Bool) : Ok (landCopy w k a) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  cases a <;> cases u <;> cases ins <;> simp [landCopy, overlay, Ok, unrun, publish, «show»]

theorem ok_fetched {w : Watch} (h : Ok w) : Ok (fetched w) := by
  unfold fetched
  split
  · exact ok_landCopy _ _ _
  · exact h

theorem ok_mark {w : Watch} (h : Ok w) (b : Bool) : Ok (mark w b) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  cases b
  · simpa [mark] using h
  rcases st with _ | ⟨i, ret⟩ | ⟨k, b, r, a⟩ | k | ⟨k, fa⟩ <;> simp only [Ok] at h <;>
    simp only [mark, Ok, Bool.not_true, Bool.false_eq_true, ↓reduceIte] <;> try trivial
  all_goals first
    | exact h
    | (obtain ⟨_, h2, h3, h4, h5, h6, h7, h8⟩ := h
       exact ⟨by simp, h2, h3, h4, h5, h6, h7,
         fun x hx => ⟨(h8 x hx).1, (h8 x hx).2.1, Or.inl trivial⟩⟩)

theorem ok_moved {w : Watch} (h : Ok w) (reaches beyond stored : Bool) :
    Ok (moved w reaches beyond stored) := by
  have hm := ok_mark h (beyond && (reaches || unrun w.state))
  unfold moved
  dsimp only
  generalize mark w (beyond && (reaches || unrun w.state)) = w1 at hm
  split
  · split
    · exact ok_fetched hm
    · exact hm
  · (repeat' split) <;> first | exact ok_overlay hm | exact hm

theorem ok_answer {w : Watch} (h : Ok w) (k : Nat) (stalled : Bool) : Ok (answer w k stalled) := by
  unfold answer
  split
  · rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
    simp [Ok]
  · exact ok_landCopy _ _ _

theorem ok_land {w : Watch} (h : Ok w) (c : Option Nat) (late : Bool) (cs : List Nat)
    (ch : Option Bool) : Ok (land w c late cs ch) := by
  have h1 : Ok (answered (release w cs) c (w.online && late)) := by
    cases c with
    | none => exact ok_release h cs
    | some k => exact ok_answer (ok_release h cs) k _
  have h2 : Ok (stalledStep (answered (release w cs) c (w.online && late)) (w.online && late)) := by
    unfold stalledStep
    split
    · generalize answered (release w cs) c (w.online && late) = w2 at h1
      rcases w2 with ⟨st, q, sh, u, on, rs, ins, sd⟩
      rcases st <;> simp_all [stall, Ok]
    · exact h1
  unfold land
  cases ch with
  | none => exact h2
  | some r => exact ok_moved h2 r false false

theorem ok_unshown {w : Watch} (h : Ok w) : Ok (unshown w) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  rcases st with _ | ⟨i, ret⟩ | ⟨k, b, r, a⟩ | k | ⟨k, fa⟩ <;> cases on <;> simp only [Ok] at h <;>
    simp [unshown, overlay, Ok, h]

theorem ok_online {w : Watch} (h : Ok w) (up : Bool) : Ok (goOnline w up) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  rcases st with _ | ⟨i, _ | _⟩ | ⟨k, b, r, a⟩ | k | ⟨k, fa⟩ <;> cases up <;> simp only [Ok] at h <;>
    simp_all [goOnline, Ok]

theorem ok_cleared (w : Watch) : Ok (cleared w) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  cases on <;> simp [cleared, Ok]

theorem ok_step {w : Watch} (h : Ok w) (e : Event) (hs : Served e) : Ok (step w e) := by
  cases e with
  | committed c =>
    simp only [step]
    rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
    rcases st with _ | ⟨i, ret⟩ | ⟨k, b, _ | ⟨x⟩, a⟩ | k | ⟨k, fa⟩
    · trivial
    · trivial
    · simp only [Ok] at h ⊢; simp_all
    · simp only [Ok] at h ⊢
      obtain ⟨_, h2, h3, h4, h5, h6, h7, h8⟩ := h
      refine ⟨by simp, h2, h3, h4, h5, h6, h7, fun y hy => ?_⟩
      cases hy
      obtain ⟨a1, a2, a3⟩ := h8 x rfl
      exact ⟨a1, a2, a3.elim Or.inl (fun e => Or.inr (passed_cons c u x e))⟩
    · simpa [Ok] using h
    · trivial
  | moved r b => exact ok_moved h r b false
  | release cs => exact ok_release h cs
  | land c l cs ch => exact ok_land h c l cs ch
  | ran o => exact ok_ran h o hs
  | unshown => exact ok_unshown h
  | online up => exact ok_online h up
  | uninstall => exact h
  | stored => exact ok_moved (w := { w with installed := true }) h false false true
  | cleared => exact ok_cleared w

theorem ok_opened (online : Bool) (stored : Option Nat) (u standing : List Nat) :
    Ok (opened online stored u standing) := by
  cases online <;> cases stored with
  | none => simp [opened, Ok]
  | some k => by_cases hc : k ∈ standing <;> cases u <;> simp [opened, Ok, unrun, overlay, publish, «show», hc]

theorem ok_after {w : Watch} (h : Ok w) (es : List Event) (hs : ∀ e ∈ es, Served e) :
    Ok (after w es) := by
  induction es generalizing w with
  | nil => exact h
  | cons e es ih =>
    exact ih (ok_step h e (hs e List.mem_cons_self)) fun e m => hs e (List.mem_cons_of_mem _ m)

/-- Every watch reached from its opening by runs each served or refused. -/
theorem invariant (online : Bool) (stored : Option Nat) (u standing : List Nat) (es : List Event)
    (hs : ∀ e ∈ es, Served e) : Ok (after (opened online stored u standing) es) :=
  ok_after (ok_opened online stored u standing) es hs

/-- **With no unreleased write and not ahead, a watch shows the copy** once it owes no run, and
keeps no run. -/
theorem shows_copy {w : Watch} (h : Ok w) {k : Nat} {b : Basis} {r : Option Run}
    (hs : w.state = .landed k b r false) (hu : w.unreleased = []) (hq : w.queued = none) :
    w.shown = .copy k ∧ r = none := by
  simp only [Ok, hs] at h
  obtain ⟨r0, s⟩ := h.1 (by simp) hu
  simp_all

/-- **A shown run walks nothing outside the basis** but intervals only this device's rows can hold:
a kept run walked within it and is what the watch shows. -/
theorem run_within {w : Watch} (h : Ok w) {k : Nat} {b : Basis} {x : Run} {a : Bool}
    (hs : w.state = .landed k b (some x) a) :
    (∃ W, b = .reads W ∧ within x.walked W = true) ∧ w.shown = .run x.id := by
  simp only [Ok, hs] at h
  exact ⟨(h.2.2.2.2.2.2.2 x rfl).1, (h.2.2.2.2.2.2.2 x rfl).2.1⟩

/-- **A `Barred` watch never shows a device run**: it shows its copy. -/
theorem barred_shows_copy {w : Watch} (h : Ok w) {k : Nat} {r : Option Run} {a : Bool}
    (hs : w.state = .landed k .barred r a) : w.shown = .copy k ∧ r = none := by
  simp only [Ok, hs] at h
  simpa using h.2.1

/-- A kept run is ahead or has an unreleased write at or below its `through`. -/
theorem released_drops {w : Watch} (h : Ok w) {k : Nat} {b : Basis} {x : Run} {a : Bool}
    (hs : w.state = .landed k b (some x) a) :
    a = true ∨ ∃ c ∈ w.unreleased, c ≤ x.through := by
  simp only [Ok, hs] at h
  exact (h.2.2.2.2.2.2.2 x rfl).2.2.imp id unpassed_holds

/-- **Releasing writes past a run's `through` drops it** unless the watch is ahead: a run that is
not ahead left after a release has a write at or below its `through` still unreleased. -/
theorem release_drops (w : Watch) {cs : List Nat} (hc : cs ≠ []) {k : Nat} {b : Basis} {x : Run}
    (hs : (release w cs).state = .landed k b (some x) false) :
    ∃ c ∈ (release w cs).unreleased, c ≤ x.through := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  have he : cs.isEmpty = false := by cases cs <;> simp_all
  rcases st with _ | ⟨i, ret⟩ | ⟨k', b', _ | ⟨y⟩, _ | _⟩ | k' <;>
    simp only [release, he, publish, «show»] at hs ⊢ <;> (repeat' split at hs) <;> simp_all <;>
    obtain ⟨rfl, rfl, rfl⟩ := hs <;> obtain ⟨c, m, n⟩ := unpassed_holds ‹_› <;>
    exact ⟨c, by simpa using m, n⟩

/-- **A `Late` watch keeps what it showed** until its page lands again or the device goes offline. -/
theorem late_keeps {w : Watch} (h : Ok w) {k : Nat} (hs : w.state = .late k) (e : Event)
    (hl : ∀ c l cs ch, e ≠ .land c l cs ch) (ho : e ≠ .online false) (hc : e ≠ .cleared) :
    (step w e).state = .late k ∧ (step w e).shown = w.shown := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  simp only at hs
  subst hs
  simp only [Ok] at h
  subst h
  cases e with
  | land c l cs ch => exact absurd rfl (hl c l cs ch)
  | online up => cases up <;> simp_all [step, goOnline]
  | ran o => simp [step, ran]
  | release cs => simp only [step, release]; split <;> simp_all
  | cleared => exact absurd rfl hc
  | _ => simp [step, moved, mark, overlay, unshown]

theorem release_installed (w : Watch) (cs : List Nat) :
    (release w cs).installed = w.installed := by
  unfold release; split
  · rfl
  · simp only; split <;> (try split) <;> simp only [«show»] <;> (try split) <;> rfl

theorem release_standing (w : Watch) (cs : List Nat) :
    (release w cs).standing = w.standing := by
  unfold release; split
  · rfl
  · simp only; split <;> (try split) <;> simp only [«show»] <;> (try split) <;> rfl

/-- A landing that answers a watch, with nothing unreleased once it releases, its files installed and
no placed frame standing on its rows, and does not name its page late, publishes the copy and
queues only the learn run, whatever run the watch owed and whatever rows it changed. -/
theorem landing_learns (w : Watch) (k : Nat) (late : Bool) (cs : List Nat)
    (ch : Option Bool) (hu : (release w cs).unreleased = [])
    (hl : (w.online && late) = false) (hi : w.installed = true)
    (hk : w.standing.contains k = false) :
    (land w (some k) late cs ch).queued = some .learn ∧
      (land w (some k) late cs ch).shown = .copy k := by
  have hi' := release_installed w cs
  have hk' := release_standing w cs
  unfold land
  simp only [answered, hl, stalledStep]
  generalize release w cs = w1 at hu hi' hk'
  rcases w1 with ⟨st, q, sh, u, on, rs, ins, sd⟩
  simp only at hu hi' hk'
  subst hu hi' hk'
  cases ch <;>
    simp_all [changed, answer, landCopy, publish, «show», moved, mark, overlay, unrun,
      Bool.false_eq_true]

/-- **An idle watch has no unlearned landed copy**: owing no run, its reads are not unknown. -/
theorem idle_learned {w : Watch} (h : Ok w) (hq : w.queued = none) : unrun w.state = false := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  rcases st with _ | ⟨i, ret⟩ | ⟨k, _ | ⟨W⟩ | _ | _, r, a⟩ | k | ⟨k, fa⟩ <;> try rfl
  simp_all [Ok]

/-- **A write runs only the watches it reaches**: an idle watch it does not reach is left as it
was, owing nothing, a placed frame included. -/
theorem write_runs_only_reached {w : Watch} (h : Ok w) (hq : w.queued = none) (beyond : Bool) :
    moved w false beyond = w := by
  have hu := idle_learned h hq
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  simp only at hu
  rcases st <;> simp [moved, mark, hu]

/-- The learn run publishes nothing. -/
theorem learn_publishes_nothing {w : Watch} (h : Ok w) (hq : w.queued = some .learn)
    (o : Option Outcome) : (ran w o).shown = w.shown := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  simp only at hq
  subst hq
  cases o with
  | none => rfl
  | some o =>
    rcases st with _ | ⟨i, ret⟩ | ⟨k, _ | ⟨W⟩ | _ | _, r, a⟩ | k | ⟨k, fa⟩ <;> simp [Ok] at h <;>
      simp [ran, ranWith]

/-- `show` replaces no run the watch owes. -/
theorem show_keeps_owed (w : Watch) (k : Nat) (hi : w.installed = true) {o : Over}
    (hq : w.queued = some o) : («show» w k).queued = some o := by
  simp [«show», publish, hi, hq]

/-- A watch holding nothing of a copy: it loads or shows its own run. -/
def Bare (w : Watch) : Prop :=
  (w.state = .unanswered ∨ ∃ i r, w.state = .«local» i r) ∧
    (w.shown = .nothing ∨ ∃ i, w.shown = .result i)

theorem bare_step {w : Watch} (h : Bare w) (e : Event) (hl : ∀ k l cs ch, e ≠ .land (some k) l cs ch) :
    Bare (step w e) := by
  rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
  obtain ⟨hs, hv⟩ := h
  simp only at hs hv
  have idle : ∀ (w : Watch), Bare w → ∀ reaches beyond stored,
      Bare (moved w reaches beyond stored) := by
    intro w h reaches beyond stored
    rcases w with ⟨st, q, sh, u, on, rs, ins, sd⟩
    obtain ⟨hs, hv⟩ := h
    simp only at hs hv
    rcases hs with rfl | ⟨i, r, rfl⟩ <;> cases reaches <;> cases beyond <;> cases on <;>
      simp_all [Bare, moved, mark, overlay, unrun]
  have freed : ∀ cs, release ⟨st, q, sh, u, on, rs, ins, sd⟩ cs =
      ⟨st, q, sh, (release ⟨st, q, sh, u, on, rs, ins, sd⟩ cs).unreleased, on, rs, ins, sd⟩ := by
    intro cs
    rcases hs with rfl | ⟨i, r, rfl⟩ <;> unfold release <;> split <;> rfl
  cases e with
  | committed c => exact ⟨hs, hv⟩
  | moved r b => exact idle _ ⟨hs, hv⟩ r b false
  | release cs => simp only [step]; rw [freed]; exact ⟨hs, hv⟩
  | land c l cs ch =>
    cases c with
    | some k => exact absurd rfl (hl k l cs ch)
    | none =>
      have hf : Bare (release ⟨st, q, sh, u, on, rs, ins, sd⟩ cs) := by rw [freed]; exact ⟨hs, hv⟩
      have hst : Bare (stalledStep (release ⟨st, q, sh, u, on, rs, ins, sd⟩ cs) (on && l)) := by
        generalize release ⟨st, q, sh, u, on, rs, ins, sd⟩ cs = w1 at hf
        unfold stalledStep
        split
        · rcases w1 with ⟨st1, q1, sh1, u1, on1, rs1, ins1, sd1⟩
          obtain ⟨h1, h2⟩ := hf
          simp only at h1 h2
          rcases h1 with rfl | ⟨i, r, rfl⟩ <;> simp_all [stall, Bare]
        · exact hf
      simp only [step, land, answered]
      cases ch with
      | none => exact hst
      | some r => exact idle _ hst r false false
  | ran o =>
    rcases o with _ | ⟨wt, up, fb, wk, own, rt⟩ <;> rcases q with _ | _ | _ <;>
      rcases hs with rfl | ⟨i, r, rfl⟩ <;> simp only [step, ran, ranWith, publish] <;>
      (repeat' split) <;> simp_all [Bare]
  | unshown => rcases hs with rfl | ⟨i, r, rfl⟩ <;> cases on <;> simp_all [step, unshown, overlay, Bare]
  | online up =>
    rcases hs with rfl | ⟨i, _ | _, rfl⟩ <;> cases up <;> simp_all [step, goOnline, Bare]
  | uninstall => exact ⟨hs, hv⟩
  | stored => exact idle ⟨st, q, sh, u, on, rs, true, sd⟩ ⟨hs, hv⟩ false false true
  | cleared => cases on <;> simp [step, cleared, Bare]

theorem bare_after {w : Watch} (h : Bare w) (es : List Event)
    (hl : ∀ e ∈ es, ∀ k l cs ch, e ≠ .land (some k) l cs ch) : Bare (after w es) := by
  induction es generalizing w with
  | nil => exact h
  | cons e es ih =>
    exact ih (bare_step h e (hl e List.mem_cons_self)) fun e m => hl e (List.mem_cons_of_mem _ m)

/-- **After a clear nothing of the copy is shown until a copy lands**: the watch loads or shows its
own run. -/
theorem cleared_keeps_nothing (w : Watch) (es : List Event)
    (hl : ∀ e ∈ es, ∀ k l cs ch, e ≠ .land (some k) l cs ch) :
    Bare (after (step w .cleared) es) :=
  bare_after (by cases h : w.online <;> simp [step, cleared, Bare]) es hl

/-! ## Traces -/

/-- A write before the learn run queues the run over the copy in its place. -/
theorem write_before_learn :
    after (opened true none []) [.land (some 1) false [] none, .committed 7, .moved true false] =
      { state := .landed 1 .unrun none false, queued := some .copy, shown := .copy 1,
        unreleased := [7] } := by
  decide

/-- A placed frame reaches a landed watch, making it ahead and queuing its run; a landing answers it
before the run, in the same turn. -/
def placedThenLanded : List Event :=
  [.land (some 1) false [] none, .moved true true, .land (some 2) false [] none]

/-- The landing drops the run queued before it: with nothing unreleased and no frame standing on
copy 2, the watch shows it and runs only to learn. -/
theorem landing_drops_queued :
    after (opened true none []) placedThenLanded =
        { state := .landed 2 .unrun none false, queued := some .learn, shown := .copy 2 } ∧
      after (opened true none []) (placedThenLanded ++ [.ran (some {})]) =
        { state := .landed 2 (.reads []) none false, shown := .copy 2, runs := 1 } := by
  decide

/-- Offline with no stored page, the watch runs and shows an error; the device comes online, so it
loads (Reconnected); a landing that does not answer its query changes rows its last run read. -/
def reconnected : List Event :=
  [.ran (some { returned := false }), .online true, .land none false [] (some true)]

/-- Online, the watch waits for the deployment (Online): `changed` queues no device run. -/
theorem changed_waits_online :
    after (opened false none []) reconnected =
      { state := .unanswered, shown := .result 1, runs := 1 } := by
  decide

/-- A placed frame whose rows reach no read of a learned watch. -/
def placedUnreached : List Event :=
  [.land (some 1) false [] none, .ran (some { walked := [0] }), .moved false true]

/-- The frame leaves the learned watch not ahead: it runs nothing and shows its copy. -/
theorem placed_skips_unreached :
    after (opened true none []) placedUnreached =
      { state := .landed 1 (.reads [0]) none false, shown := .copy 1, runs := 1 } := by
  decide

/-- Before the learn run the reads are unknown: the frame makes the watch ahead and runs it. -/
theorem placed_marks_unlearned :
    after (opened true none []) [.land (some 1) false [] none, .moved false true] =
      { state := .landed 1 .unrun none true, queued := some .copy, shown := .copy 1 } := by
  decide

/-- A write shows by its run over copy 1; copy 2 lands without releasing it, and its release comes
before the owed run, which is neither served nor refused. -/
def unadmitted : List Event :=
  [.committed 7, .land (some 1) false [] none, .ran (some { walked := [0] }),
    .ran (some { walked := [0] }), .land (some 2) false [] none, .release [7], .ran none]

/-- The watch keeps the run over copy 1 with nothing unreleased and nothing owed. -/
theorem unadmitted_keeps_run :
    after (opened true none []) unadmitted =
      { state := .landed 2 .unrun none false, shown := .run 2, runs := 3 } := by
  decide

/-- A landing whose copy holds a row a placed frame stands on queues a run over it with nothing
unreleased, and shows nothing until it runs. -/
theorem stands_runs :
    after (opened true none [] [1]) [.land (some 1) false [] none] =
      { state := .landed 1 .unrun none true, queued := some .copy, standing := [1] } := by
  decide

/-- A copy lands naming a file whose bytes are pending; they are installed. -/
def fetchedCopy : List Event := [.uninstall, .land (some 1) false [] none, .stored]

/-- The copy shows once its bytes are installed, before any handler run. -/
theorem fetched_shows :
    after (opened true none []) (fetchedCopy.take 2) =
        { state := .uninstalled 1 false, installed := false } ∧
      after (opened true none []) fetchedCopy =
        { state := .landed 1 .unrun none false, queued := some .learn, shown := .copy 1 } := by
  decide

/-- A placed frame reaches the watch; its run over the store walks outside the basis, so it shows
the copy, whose file is pending; the bytes come; it runs over the copy; rows its run read move. -/
def fetchedAhead : List Event :=
  [.land (some 1) false [] none, .moved true true, .ran (some { walked := [0] }), .uninstall,
    .ran (some { walked := [1] }), .stored, .ran (some {}), .moved true false]

/-- `uninstalled` keeps `ahead`: once fetched, the watch still owes a run over the store. -/
theorem uninstalled_keeps_ahead :
    after (opened true none []) (fetchedAhead.take 5) =
        { state := .uninstalled 1 true, shown := .copy 1, runs := 2, installed := false } ∧
      after (opened true none []) fetchedAhead =
        { state := .landed 1 (.reads []) none true, queued := some .store, shown := .copy 1,
          runs := 3 } := by
  decide

end Embedded.Watch
