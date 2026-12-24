/-!
# A forward sent across a reset

The rule of `docs/spec/sync/reset.md, Pushed` for a call the deployment runs. A reset gives each
item a new `_id`, so a call that spells one read before it must never run after it as though the
`_id` were current: every item it names would be new, and each the list holds dropped.

- A forward names the epoch its store replicated. Its receipt answers first; else, where a reset
  runs or the state is of another epoch, it is answered `moved`, nothing of it run or filed. No
  epoch and the first stamp's are one (`era`), as Adopted has it.
- `moved` empties nothing. The call is held until an identity answer says no reset runs, or goes
  again at once where its store already left the epoch that send named.
- An identity answer alone empties a store, its denials filed first, and an emptying alone crosses
  a call. A crossed call that spells an item is refused.

So in every state devices, resets and lost connections reach: no call takes an `_id` a reset
replaced (`took_current`); each is decided once (`decided_once`); a crossed call was made in an
epoch its store left, so none made in the present one is refused as crossed (`crossed_left`); and
a write told applied that a reset denied is held still or kept `rejected` (`denied_kept`). An
identity answer read while no reset runs leaves no call held and its store in the deployment's
epoch (`heard_frees`, `heard_taken`), so only another reset holds one again.

Two other rules fail. One that empties on `moved` loses a denied write (`vanishes`), refuses a
current call (`late_moved`) and empties a fresh deployment's device (`fresh`). One whose forward
names no epoch takes a call made before a reset and sent after it (`unnamed_wipes`) or during it
(`amid_wipes`).

It leaves out a call that spells no item, a store opened on another deployment, a restored state,
whose epoch may be an earlier one, and when the device asks for its identity again, which is
Restamped's.
-/

namespace Embedded.Moved

/-- What a device does on `moved`, or that a forward names no epoch. -/
inductive Rule where
  | held
  | empties
  | unnamed
deriving DecidableEq, Repr

/-- An epoch: 0 before the first stamp, 1 the first stamp's, each later one begun by a reset's end.
The first two are one state. -/
def era (epoch : Nat) : Nat := max epoch 1

/-- A record the device was told applied, and the era it applied in. -/
structure Rec where
  id : Nat
  era : Nat
deriving DecidableEq, Repr

inductive Answer where
  | moved (named : Nat)
  | decided
deriving DecidableEq, Repr

/-- What a run came to: refused, or taken, its `_id`s the list's own or not. -/
inductive Verdict where
  | refused
  | took (current : Bool)
deriving DecidableEq, Repr

inductive Phase where
  | waits
  | out (named : Nat)
  | held (named : Nat)
  | done
deriving DecidableEq, Repr

/-- A call that spells an item: the epoch it was made in, which naming of the items its `_id`s are,
its sends that may still arrive, each the epoch it named and whether crossed, and the answers that
may still be heard. -/
structure Call where
  id : Nat
  made : Nat
  spelled : Nat
  crossed : Bool := false
  phase : Phase := .waits
  sends : List (Nat × Bool) := []
  answers : List Answer := []
  verdicts : List Verdict := []
deriving DecidableEq, Repr

/-- What an identity read saw. -/
structure Seen where
  epoch : Nat
  running : Bool
  names : Nat
  denied : List Rec
deriving DecidableEq, Repr

/-- The deployment, then the device. `names` counts the items' namings. `store` is the epoch the
store replicated or, not yet `read` since it was emptied, the one that emptied it. -/
structure World where
  epoch : Nat := 0
  running : Bool := false
  names : Nat := 0
  denied : List Rec := []
  store : Nat := 0
  read : Bool := true
  page : Nat := 0
  told : List Rec := []
  holds : List Rec := []
  rejected : List Rec := []
  seen : Option Seen := none
  calls : List Call := []
deriving DecidableEq, Repr

inductive Event where
  | stamp
  | begin
  | rename
  | deny (r : Rec)
  | finish
  | push (id : Nat)
  | pull
  | ask
  | hear
  | make (id : Nat)
  | send (id : Nat)
  | judge (id named : Nat) (crossed : Bool)
  | answer (id : Nat) (a : Answer)
  | lost (id : Nat)
deriving DecidableEq, Repr

/-- The store emptied: every call is crossed, and what it held of its records gone. -/
def World.emptied (w : World) : World :=
  { w with
    read := false, holds := [], seen := none,
    calls := w.calls.map fun c => { c with crossed := true } }

def Call.freed (c : Call) : Call :=
  match c.phase with
  | .held _ => { c with phase := .waits }
  | _ => c

/-- An identity answer: while a reset runs it says that alone. -/
def World.hear (w : World) (s : Seen) : World :=
  if s.running then { w with seen := none }
  else
    let w := { w with
      seen := none, calls := w.calls.map Call.freed,
      rejected := w.rejected ++ w.holds.filter (· ∈ s.denied) }
    if !w.read then { w with store := s.epoch, read := true, page := s.names }
    else if era w.store = era s.epoch then { w with store := s.epoch }
    else { w.emptied with store := s.epoch }

/-- Whether the deployment runs a forward naming `named`. -/
def takes (rule : Rule) (w : World) (named : Nat) : Bool :=
  match rule with
  | .held => !w.running && era named == era w.epoch
  | .empties => !w.running && named == w.epoch
  | .unnamed => true

/-- The one component call of a forward: the receipt, `moved`, or the run. -/
def Call.judged (rule : Rule) (w : World) (named : Nat) (crossed : Bool) (c : Call) : Call :=
  if (named, crossed) ∈ c.sends then
    if c.verdicts ≠ [] then { c with answers := .decided :: c.answers }
    else if takes rule w named then
      { c with
        answers := .decided :: c.answers,
        verdicts := [if crossed then .refused else .took (c.spelled == w.names)] }
    else { c with answers := .moved named :: c.answers }
  else c

/-- An answer heard. One of a send the device no longer waits on is none. -/
def Call.heard (store : Nat) (a : Answer) (c : Call) : Call :=
  if a ∈ c.answers then
    match a, c.phase with
    | .decided, .out _ => { c with phase := .done }
    | .moved named, .out now =>
      if named = now then
        { c with phase := if era store = era named then .held named else .waits }
      else c
    | _, _ => c
  else c

def World.at (w : World) (id : Nat) (f : Call → Call) : World :=
  { w with calls := w.calls.map fun c => if c.id = id then f c else c }

def step (rule : Rule) (w : World) : Event → World
  | .stamp => if w.running then w else { w with epoch := era w.epoch }
  | .begin => { w with running := true }
  | .rename => if w.running then { w with names := w.names + 1 } else w
  | .deny r => if w.running ∧ r.era = era w.epoch then { w with denied := r :: w.denied } else w
  | .finish => if w.running then { w with running := false, epoch := era w.epoch + 1 } else w
  | .push id =>
    if w.read ∧ !w.running ∧ era w.store = era w.epoch then
      { w with
        epoch := era w.epoch,
        told := ⟨id, era w.epoch⟩ :: w.told, holds := ⟨id, era w.epoch⟩ :: w.holds }
    else w
  | .pull => if w.read ∧ era w.store = era w.epoch then { w with page := w.names } else w
  | .ask => { w with seen := some ⟨w.epoch, w.running, w.names, w.denied⟩ }
  | .hear => match w.seen with
    | some s => w.hear s
    | none => w
  | .make id =>
    if w.read then { w with calls := { id, made := w.store, spelled := w.page } :: w.calls } else w
  | .send id =>
    if w.read then
      w.at id fun c =>
        if c.phase = .waits then
          { c with phase := .out w.store, sends := (w.store, c.crossed) :: c.sends }
        else c
    else w
  | .judge id named crossed => w.at id (Call.judged rule w named crossed)
  | .answer id a =>
    let next := w.at id (Call.heard w.store a)
    match rule, a with
    | .empties, .moved _ =>
      if w.calls.any fun c => c.id == id && c.answers.contains a then
        (next.at id Call.freed).emptied
      else next
    | _, _ => next
  | .lost id => w.at id fun c =>
      match c.phase with
      | .out _ => { c with phase := .waits }
      | _ => c

def runs (rule : Rule) (w : World) (events : List Event) : World := events.foldl (step rule) w

/-- A state the rule reaches from a fresh deployment and a store that read it. -/
def Reached (w : World) : Prop := ∃ events, w = runs .held {} events

/-! ## What holds of every state -/

/-- What holds of one call. -/
structure Fits (w : World) (c : Call) : Prop where
  before : c.made ≤ w.store
  same : c.crossed = false → w.read = true ∧ era c.made = era w.store
  left : c.crossed = true → era c.made < era w.store
  current : era c.made = era w.epoch → w.running = false → c.spelled = w.names
  sends : ∀ named, (named, false) ∈ c.sends → era named = era c.made
  once : c.verdicts.length ≤ 1
  took : .took false ∉ c.verdicts

/-- What holds of the last identity read. -/
structure Read (w : World) (s : Seen) : Prop where
  after : w.store ≤ s.epoch
  before : s.epoch ≤ w.epoch
  names : era s.epoch = era w.epoch → s.running = false → w.running = false → s.names = w.names
  denied : ∀ r ∈ w.denied, r.era < era s.epoch → r ∈ s.denied

structure Fit (w : World) : Prop where
  store : w.store ≤ w.epoch
  page : w.read = true → era w.store = era w.epoch → w.running = false → w.page = w.names
  holds : ∀ r ∈ w.holds, w.read = true ∧ r.era = era w.store
  told : ∀ r ∈ w.told, r ∈ w.holds ∨ r ∈ w.rejected ∨ (r ∉ w.denied ∧ r.era < era w.epoch)
  seen : ∀ s, w.seen = some s → Read w s
  calls : ∀ c ∈ w.calls, Fits w c

/-- A call whose device and deployment moved as they may: what fitted fits. -/
theorem Fits.stays {w next : World} {c : Call} (fits : Fits w c)
    (store : next.store = w.store) (read : next.read = w.read)
    (current : era c.made = era next.epoch → next.running = false →
      era c.made = era w.epoch ∧ w.running = false ∧ next.names = w.names) : Fits next c := by
  obtain ⟨before, same, left, now, sends, once, took⟩ := fits
  refine ⟨store ▸ before, by rw [store, read]; exact same, by rw [store]; exact left, ?_, sends,
    once, took⟩
  intro e r
  obtain ⟨a, b, n⟩ := current e r
  rw [n]; exact now a b

/-- One call changed, and nothing else. -/
theorem Fit.at {w : World} (fit : Fit w) (id : Nat) (f : Call → Call)
    (keeps : ∀ c, Fits w c → Fits w (f c)) : Fit (w.at id f) := by
  obtain ⟨store, page, holds, told, seen, calls⟩ := fit
  have stays {c : Call} (fits : Fits w c) : Fits (w.at id f) c :=
    fits.stays rfl rfl fun e r => ⟨e, r, rfl⟩
  refine ⟨store, page, holds, told, fun s h => ?_, ?_⟩
  · obtain ⟨a, b, n, d⟩ := seen s h
    exact ⟨a, b, n, d⟩
  · intro c member
    simp only [World.at, List.mem_map] at member
    obtain ⟨old, there, rfl⟩ := member
    split
    · exact stays (keeps _ (calls old there))
    · exact stays (calls old there)

theorem Fits.freed {w : World} {c : Call} (fits : Fits w c) : Fits w c.freed := by
  unfold Call.freed
  split
  · exact ⟨fits.before, fits.same, fits.left, fits.current, fits.sends, fits.once, fits.took⟩
  · exact fits

theorem Fits.judged {w : World} {c : Call} (fits : Fits w c) (named : Nat) (crossed : Bool) :
    Fits w (c.judged .held w named crossed) := by
  unfold Call.judged
  split
  · rename_i sent
    split
    · exact ⟨fits.before, fits.same, fits.left, fits.current, fits.sends, fits.once, fits.took⟩
    · split
      · rename_i taken
        simp only [takes, Bool.and_eq_true, Bool.not_eq_true', beq_iff_eq] at taken
        refine ⟨fits.before, fits.same, fits.left, fits.current, fits.sends, by simp, ?_⟩
        cases crossed with
        | true => simp
        | false =>
          have now := fits.current ((fits.sends named sent).symm.trans taken.2) taken.1
          simp [now]
      · exact ⟨fits.before, fits.same, fits.left, fits.current, fits.sends, fits.once, fits.took⟩
  · exact fits

theorem Fits.heard {w : World} {c : Call} (fits : Fits w c) (store : Nat) (a : Answer) :
    Fits w (c.heard store a) := by
  unfold Call.heard
  repeat' split
  all_goals
    first
    | exact fits
    | exact ⟨fits.before, fits.same, fits.left, fits.current, fits.sends, fits.once, fits.took⟩

theorem Fit.hear {w : World} (fit : Fit w) {s : Seen} (saw : w.seen = some s) :
    Fit (w.hear s) := by
  obtain ⟨store, page, holds, told, seen, calls⟩ := fit
  obtain ⟨after, before, names, denied⟩ := seen s saw
  unfold World.hear
  split
  · exact ⟨store, page, holds, told, by simp, fun c member =>
      (calls c member).stays rfl rfl fun e r => ⟨e, r, rfl⟩⟩
  rename_i still
  have still : s.running = false := by simpa using still
  have kept (r : Rec) (member : r ∈ w.told) :
      r ∈ w.holds ∨ r ∈ w.rejected ++ w.holds.filter (· ∈ s.denied) ∨
        (r ∉ w.denied ∧ r.era < era w.epoch) := by
    rcases told r member with h | h | h
    · exact .inl h
    · exact .inr (.inl (by simp [h]))
    · exact .inr (.inr h)
  dsimp only
  split
  · rename_i unread
    have unread : w.read = false := by simpa using unread
    refine ⟨before, fun _ e r => names e still r, ?_, kept, by simp, ?_⟩
    · intro r member
      have := (holds r member).1
      simp [unread] at this
    · intro c member
      simp only [List.mem_map] at member
      obtain ⟨old, there, rfl⟩ := member
      have fits := (calls old there).freed
      have crossed : old.freed.crossed = true := by
        cases h : old.freed.crossed with
        | true => rfl
        | false => have := (fits.same h).1; simp [unread] at this
      have := fits.before
      have := fits.left crossed
      refine ⟨by dsimp only; omega, by simp [crossed], fun _ => ?_, fits.current, fits.sends,
        fits.once, fits.took⟩
      dsimp only
      unfold era at *
      omega
  · split
    · rename_i read same
      have read : w.read = true := by simpa using read
      refine ⟨before, fun a e r => page a (by dsimp only at e; omega) r, ?_, kept, by simp, ?_⟩
      · intro r member
        exact ⟨(holds r member).1, (holds r member).2.trans same⟩
      · intro c member
        simp only [List.mem_map] at member
        obtain ⟨old, there, rfl⟩ := member
        have fits := (calls old there).freed
        have := fits.before
        refine ⟨by dsimp only; omega, fun h => ⟨read, (fits.same h).2.trans same⟩,
          fun h => same ▸ fits.left h, fits.current, fits.sends, fits.once, fits.took⟩
    · rename_i read other
      have moved : era w.store < era s.epoch := by unfold era at *; omega
      refine ⟨before, by simp [World.emptied], by simp [World.emptied], ?_,
        by simp [World.emptied], ?_⟩
      · intro r member
        simp only [World.emptied, List.not_mem_nil, false_or]
        rcases kept r member with h | h | h
        · by_cases named : r ∈ s.denied
          · exact .inl (by simp [h, named])
          · have age := (holds r h).2
            refine .inr ⟨fun d => named (denied r d (age ▸ moved)), ?_⟩
            rw [age]; unfold era at *; omega
        · exact .inl h
        · exact .inr h
      · intro c member
        simp only [World.emptied, List.map_map, List.mem_map, Function.comp] at member
        obtain ⟨old, there, rfl⟩ := member
        have fits := (calls old there).freed
        have := fits.before
        refine ⟨by dsimp only [World.emptied]; omega, by simp, fun _ => ?_, fits.current,
          fits.sends, fits.once, fits.took⟩
        dsimp only [World.emptied]
        unfold era at *
        omega

theorem Fit.step {w : World} (fit : Fit w) (event : Event) : Fit (step .held w event) := by
  have whole := fit
  obtain ⟨store, page, holds, told, seen, calls⟩ := fit
  have twice (n : Nat) : era (era n) = era n := by unfold era; omega
  have least : w.epoch ≤ era w.epoch := by unfold era; omega
  cases event with
  | stamp =>
    dsimp only [Moved.step]
    split
    · exact whole
    · rename_i still
      refine ⟨by dsimp only; omega, by simpa only [twice] using page, holds,
        by simpa only [twice] using told, fun s h => ?_, fun c member =>
          (calls c member).stays rfl rfl (by simp only [twice]; exact fun e r => ⟨e, r, trivial⟩)⟩
      obtain ⟨a, b, n, d⟩ := seen s h
      exact ⟨a, by dsimp only; omega, by simpa only [twice] using n, d⟩
  | begin =>
    refine ⟨store, by simp [Moved.step], holds, told, fun s h => ?_, fun c member =>
      (calls c member).stays rfl rfl (by simp [Moved.step])⟩
    obtain ⟨a, b, n, d⟩ := seen s h
    exact ⟨a, b, by simp [Moved.step], d⟩
  | rename =>
    dsimp only [Moved.step]
    split
    · rename_i on
      refine ⟨store, by simp [on], holds, told, fun s h => ?_, fun c member =>
        (calls c member).stays rfl rfl (by simp [on])⟩
      obtain ⟨a, b, n, d⟩ := seen s h
      exact ⟨a, b, by simp [on], d⟩
    · exact whole
  | deny r =>
    dsimp only [Moved.step]
    split
    · rename_i on
      refine ⟨store, page, holds, fun t member => ?_, fun s h => ?_, fun c member =>
        (calls c member).stays rfl rfl fun e r => ⟨e, r, rfl⟩⟩
      · rcases told t member with h | h | ⟨h, old⟩
        · exact .inl h
        · exact .inr (.inl h)
        · refine .inr (.inr ⟨?_, old⟩)
          simp only [List.mem_cons, not_or]
          refine ⟨?_, h⟩
          rintro rfl
          omega
      · obtain ⟨a, b, n, d⟩ := seen s h
        refine ⟨a, b, n, fun t member young => ?_⟩
        simp only [List.mem_cons] at member
        rcases member with rfl | member
        · have := on.2
          unfold era at *
          omega
        · exact d t member young
    · exact whole
  | finish =>
    dsimp only [Moved.step]
    split
    · have next : era (era w.epoch + 1) = era w.epoch + 1 := by unfold era; omega
      refine ⟨by dsimp only; omega, fun _ e => ?_, holds, fun t member => ?_, fun s h => ?_,
        fun c member => (calls c member).stays rfl rfl fun e => ?_⟩
      · dsimp only at e; unfold era at *; omega
      · rcases told t member with h | h | ⟨h, old⟩
        · exact .inl h
        · exact .inr (.inl h)
        · exact .inr (.inr ⟨h, by dsimp only; omega⟩)
      · obtain ⟨a, b, n, d⟩ := seen s h
        exact ⟨a, by dsimp only; omega, fun e => by dsimp only at e; unfold era at *; omega, d⟩
      · have := (calls c member).before
        dsimp only at e; unfold era at *; omega
    · exact whole
  | push id =>
    dsimp only [Moved.step]
    split
    · rename_i on
      refine ⟨by dsimp only; omega, by simpa only [twice] using page, ?_, ?_, fun s h => ?_,
        fun c member => (calls c member).stays rfl rfl
          (by simp only [twice]; exact fun e r => ⟨e, r, trivial⟩)⟩
      · intro r member
        simp only [List.mem_cons] at member
        rcases member with rfl | member
        · exact ⟨on.1, on.2.2.symm⟩
        · exact holds r member
      · intro r member
        simp only [List.mem_cons, twice] at member ⊢
        rcases member with rfl | member
        · exact .inl (.inl rfl)
        · rcases told r member with h | h | h
          · exact .inl (.inr h)
          · exact .inr (.inl h)
          · exact .inr (.inr h)
      · obtain ⟨a, b, n, d⟩ := seen s h
        exact ⟨a, by dsimp only; omega, by simpa only [twice] using n, d⟩
    · exact whole
  | pull =>
    dsimp only [Moved.step]
    split
    · refine ⟨store, fun _ _ _ => rfl, holds, told, fun s h => ?_, fun c member =>
        (calls c member).stays rfl rfl fun e r => ⟨e, r, rfl⟩⟩
      obtain ⟨a, b, n, d⟩ := seen s h
      exact ⟨a, b, n, d⟩
    · exact whole
  | ask =>
    refine ⟨store, page, holds, told, fun s h => ?_, fun c member =>
      (calls c member).stays rfl rfl fun e r => ⟨e, r, rfl⟩⟩
    simp only [Moved.step, Option.some.injEq] at h
    subst h
    exact ⟨store, Nat.le_refl _, fun _ _ _ => rfl, fun _ member _ => member⟩
  | hear =>
    dsimp only [Moved.step]
    split
    · rename_i s h
      exact whole.hear h
    · exact whole
  | make id =>
    dsimp only [Moved.step]
    split
    · rename_i read
      refine ⟨store, page, holds, told, fun s h => ?_, fun c member => ?_⟩
      · obtain ⟨a, b, n, d⟩ := seen s h
        exact ⟨a, b, n, d⟩
      · simp only [List.mem_cons] at member
        rcases member with rfl | member
        · exact ⟨Nat.le_refl _, fun _ => ⟨read, rfl⟩, by simp, page read, by simp, by simp,
            by simp⟩
        · exact (calls c member).stays rfl rfl fun e r => ⟨e, r, rfl⟩
    · exact whole
  | send id =>
    dsimp only [Moved.step]
    split
    · refine whole.at id _ fun c fits => ?_
      split
      · refine ⟨fits.before, fits.same, fits.left, fits.current, fun named member => ?_,
          fits.once, fits.took⟩
        simp only [List.mem_cons, Prod.mk.injEq] at member
        rcases member with ⟨rfl, plain⟩ | member
        · exact (fits.same plain.symm).2.symm
        · exact fits.sends named member
      · exact fits
    · exact whole
  | judge id named crossed => exact whole.at id _ fun c fits => fits.judged named crossed
  | answer id a => exact whole.at id _ fun c fits => fits.heard _ _
  | lost id =>
    refine whole.at id _ fun c fits => ?_
    split
    · exact ⟨fits.before, fits.same, fits.left, fits.current, fits.sends, fits.once, fits.took⟩
    · exact fits

theorem Reached.fit {w : World} (reached : Reached w) : Fit w := by
  obtain ⟨events, rfl⟩ := reached
  have start : Fit {} := by
    refine ⟨by simp, by simp, by simp, by simp, by simp, by simp⟩
  suffices ∀ (events : List Event) (w : World), Fit w → Fit (runs .held w events) from
    this events _ start
  intro events
  induction events with
  | nil => exact fun _ fit => fit
  | cons event rest more => exact fun w fit => more _ (fit.step event)

/-! ## The rule -/

/-- No call is taken whose `_id`s are not the ones its list's items carry, however its sends, the
resets and the emptyings fell. -/
theorem took_current {w : World} (reached : Reached w) :
    ∀ c ∈ w.calls, .took false ∉ c.verdicts :=
  fun c member => (reached.fit.calls c member).took

/-- A call is decided once, however often it is sent. -/
theorem decided_once {w : World} (reached : Reached w) : ∀ c ∈ w.calls, c.verdicts.length ≤ 1 :=
  fun c member => (reached.fit.calls c member).once

/-- A crossed call was made in an epoch its store left, so one made in the epoch it holds is never
refused as crossed. -/
theorem crossed_left {w : World} (reached : Reached w) :
    ∀ c ∈ w.calls, c.crossed = true → era c.made < era w.store :=
  fun c member => (reached.fit.calls c member).left

/-- A record told applied that a reset denied is held still, for the identity answer to refuse, or
kept `rejected`. -/
theorem denied_kept {w : World} (reached : Reached w) :
    ∀ r ∈ w.told, r ∈ w.denied → r ∈ w.holds ∨ r ∈ w.rejected := by
  intro r told denied
  rcases reached.fit.told r told with h | h | h
  · exact .inl h
  · exact .inr h
  · exact absurd denied h.1

/-- An identity answer read while no reset runs leaves no call held. -/
theorem heard_frees (w : World) (still : w.running = false) :
    ∀ c ∈ (runs .held w [.ask, .hear]).calls, ∀ named, c.phase ≠ .held named := by
  have freed (c : Call) (named : Nat) : c.freed.phase ≠ .held named := by
    unfold Call.freed
    split
    · simp
    · rename_i other
      exact other named
  simp only [runs, List.foldl_cons, List.foldl_nil, step, World.hear, still]
  intro c member named
  simp only [Bool.false_eq_true, ite_false] at member
  split at member
  · simp only [List.mem_map] at member
    obtain ⟨old, _, rfl⟩ := member
    exact freed old named
  · split at member
    · simp only [List.mem_map] at member
      obtain ⟨old, _, rfl⟩ := member
      exact freed old named
    · simp only [World.emptied, List.map_map, List.mem_map, Function.comp] at member
      obtain ⟨old, _, rfl⟩ := member
      exact freed old named

/-- And a store whose next send the deployment decides, unless another reset begins first. -/
theorem heard_taken (w : World) (still : w.running = false) :
    let next := runs .held w [.ask, .hear]
    takes .held next next.store = true := by
  simp only [runs, List.foldl_cons, List.foldl_nil, step, World.hear, still]
  simp only [Bool.false_eq_true, ite_false]
  split
  · simp [takes]
  · split
    · simp [takes]
    · simp [takes, World.emptied]

/-! ## Cases -/

/-- What a run of the events leaves of the call. -/
def ends (rule : Rule) (events : List Event) (id : Nat) : Option (Bool × Phase × List Verdict) :=
  ((runs rule {} events).calls.find? (·.id = id)).map fun c => (c.crossed, c.phase, c.verdicts)

/-- A reset that names every item again. -/
def reset : List Event := [.begin, .rename, .finish]

/-- Made before a reset, sent after it, its device not emptied yet. -/
def late : List Event := [.stamp, .ask, .hear, .make 0] ++ reset ++ [.send 0, .judge 0 1 false]

/-- It is held and runs nothing. The identity answer empties and crosses it, and sent again it is
refused. -/
theorem late_refused :
    ends .held (late ++ [.answer 0 (.moved 1)]) 0 = some (false, .held 1, []) ∧
      ends .held (late ++ [.answer 0 (.moved 1), .ask, .hear, .ask, .hear, .send 0,
        .judge 0 2 true, .answer 0 .decided]) 0 = some (true, .done, [.refused]) := by
  decide

/-- Named no epoch, it is taken, each `_id` new and every item the list holds dropped. -/
theorem unnamed_wipes : ends .unnamed late 0 = some (false, .out 1, [.took false]) := by
  decide

/-- Sent while the reset runs, the epoch not moved yet and the items named again. -/
def amid : List Event := [.stamp, .ask, .hear, .make 0, .begin, .rename, .send 0, .judge 0 1 false]

theorem amid_wipes :
    ends .unnamed amid 0 = some (false, .out 1, [.took false]) ∧
      ends .held (amid ++ [.answer 0 (.moved 1)]) 0 = some (false, .held 1, []) := by
  decide

/-- Record 7 is told applied, the reset denies it, and the call's `moved` is heard before the
identity answer. -/
def denies : List Event :=
  [.stamp, .ask, .hear, .push 7, .make 0, .begin, .deny ⟨7, 1⟩, .send 0, .judge 0 1 false,
    .answer 0 (.moved 1), .finish, .ask, .hear]

/-- Emptied by `moved`, the store holds nothing to refuse the record by, and it is gone. -/
theorem vanishes :
    (runs .held {} denies).rejected = [⟨7, 1⟩] ∧
      (runs .empties {} denies).rejected = [] ∧ (runs .empties {} denies).holds = [] := by
  decide

/-- Call 0 is in flight across the reset. The identity answer empties the store, which reads the new
epoch and pulls, and call 1 spells an item so read before call 0's `moved` is heard. -/
def reopened : List Event :=
  late ++ [.ask, .hear, .ask, .hear, .pull, .make 1, .answer 0 (.moved 1), .ask, .hear, .send 1,
    .judge 1 2 false, .judge 1 2 true]

/-- Emptied again, call 1 is crossed and refused, though its `_id` is current. Emptying nothing,
`moved` sends call 0 again and call 1 is taken. -/
theorem late_moved :
    ends .held reopened 1 = some (false, .out 2, [.took true]) ∧
      ends .held reopened 0 = some (true, .waits, []) ∧
      ends .empties reopened 1 = some (true, .out 2, [.refused]) := by
  decide

/-- The store read no epoch, for none was stamped, and another device's write stamps the first. -/
def adopts : List Event :=
  [.ask, .hear, .make 0, .stamp, .send 0, .judge 0 0 false, .answer 0 (.moved 0),
    .answer 0 .decided]

theorem fresh :
    ends .held adopts 0 = some (false, .done, [.took true]) ∧
      ends .empties adopts 0 = some (true, .waits, []) := by
  decide

/-- A call that ran before the reset, its answer lost, is answered from its receipt after it. -/
theorem receipt_first :
    ends .held ([.stamp, .ask, .hear, .make 0, .send 0, .judge 0 1 false, .lost 0] ++ reset ++
      [.send 0, .judge 0 1 false, .answer 0 .decided]) 0 = some (false, .done, [.took true]) := by
  decide

end Embedded.Moved
