/-!
docs/spec/fields/base.yaml, Trailed, Landed: which text a call that names a landing was typed into,
while a row shows a text the device's chunks do not hold yet.

A page puts another writer's text in the row before the chunks that carry it land, so the device
holds two texts: the fold of its chunks (`head`) and the row's. The field records the landing the
row went ahead at (`ahead`), and keeps that span in its history once it ends (`Entry.page`). A call
handed a landing before it was typed into the fold, and is diffed at exactly the fold it was handed
(`typed_base`, `fold_runs`); one handed a landing in the span was typed into a text the device does
not hold, and is the deployment's (`page_asks`). The rule that asked only whether the row stands
ahead sent both to the deployment, which diffs a call at its own head: a call typed into the fold
then deletes the text it was never shown (`old_deletes`).

`Step.hand` is the premise: a client is handed the row and the landing that leads it together, so
none holds a landing of the span while its screen shows the fold. `queries/watches.yaml, Late` keeps
it while the chunks are read, for it releases such a client nothing, and once the link drops the
client is released the row as it stands with the landing it stands at.

A call writes several fields. Handed to the deployment whole, its declared text is diffed at the
deployment's head, so a call that types into a fold and also writes a field standing ahead, one its
handler made, deletes what others added to the text (`old_hands`). The device commits such a call
and records nothing of the field standing ahead, which the replay writes (`hand`, `typed_stays`). A
declared write typed into a page's text still hands the whole call over, the writes typed into a
fold among them (`mixed_hands`; Embedded/Rendered.lean is the design that does not).

A version is what the other writers' records had made of the text; the device's own records stand on
every one of them and are left out. Reopening drops the history and keeps `ahead` and `mark`.
-/

namespace Embedded.Ahead

/-- What the row began to show at a landing. -/
inductive Entry where
  /-- The fold, at a version. -/
  | fold (version : Nat)
  /-- A page's text, which the chunks did not hold. -/
  | page
deriving DecidableEq, Repr

/-- What a client was handed: a landing, a version, and whether the fold rendered it. -/
structure Handed where
  token : Nat
  version : Nat
  folded : Bool
deriving DecidableEq, Repr

structure State where
  /-- The store's last landing. -/
  token : Nat
  /-- The version the chunks fold to. -/
  head : Nat
  /-- The landing the row went ahead of the chunks at, and the version it shows. -/
  ahead : Option (Nat × Nat)
  /-- What the row showed since the store opened, newest first. -/
  history : List (Nat × Entry)
  /-- The version the chunks folded to when the store opened. -/
  stood : Nat
  /-- The last landing that moved what the row shows of others, which the store keeps. -/
  mark : Nat
  /-- `mark` when the store opened: a call naming an earlier landing is refused (Restart). -/
  opened : Nat
  clients : List Handed

def initial (v : Nat) : State := ⟨0, v, none, [], v, 0, 0, []⟩

def lookup (stood : Nat) : List (Nat × Entry) → Nat → Entry
  | [], _ => .fold stood
  | (at_, entry) :: rest, token => if at_ ≤ token then entry else lookup stood rest token

/-- What a call naming `token` is diffed against. -/
def State.base (s : State) (token : Nat) : Entry :=
  match s.ahead with
  | some (since, _) => if since ≤ token then .page else lookup s.stood s.history token
  | none => lookup s.stood s.history token

/-- The history once the row shows the fold again: the span it stood ahead is kept. -/
def State.closed (s : State) : List (Nat × Entry) :=
  match s.ahead with
  | some (since, _) => (since, .page) :: s.history
  | none => s.history

/-- The row shows the fold, at version `v`, from a landing of its own. -/
def State.folds (s : State) (v : Nat) : State :=
  { s with
    token := s.token + 1
    head := v
    ahead := none
    history := (s.token + 1, .fold v) :: s.closed
    mark := s.token + 1 }

inductive Step : State → State → Prop
  /-- A page shows a version the chunks do not hold: the first since the row showed the fold takes
  a landing, a later one keeps it. -/
  | page (s : State) (v : Nat) (first : s.ahead = none) :
      Step s { s with token := s.token + 1, ahead := some (s.token + 1, v) }
  | paged (s : State) (since old v : Nat) (stands : s.ahead = some (since, old)) :
      Step s { s with ahead := some (since, v) }
  /-- The chunks of version `v` render into the row, or a page shows the fold again (`v = s.head`),
  or a call typed into the fold commits over a row that stood ahead (`v = s.head`). An answer taken
  and not rendered (`fields/log.yaml, Unrendered`) is no step: the row shows what it showed. -/
  | folds (s : State) (v : Nat) : Step s (s.folds v)
  /-- Another field's landing. -/
  | other (s : State) : Step s { s with token := s.token + 1 }
  /-- A client is handed the row and the landing the store stands at. -/
  | hand (s : State) :
      Step s { s with clients :=
        (match s.ahead with
          | some (_, v) => ⟨s.token, v, false⟩
          | none => ⟨s.token, s.head, true⟩) :: s.clients }
  | reopen (s : State) :
      Step s { s with history := [], stood := s.head, opened := s.mark }

structure Sound (s : State) : Prop where
  since : ∀ t v, s.ahead = some (t, v) → t ≤ s.token
  mark : s.mark ≤ s.token
  opened : s.opened ≤ s.mark
  /-- From the kept mark on, the history reads the fold as it stands. -/
  kept : ∀ t, s.mark ≤ t → lookup s.stood s.history t = .fold s.head
  handed : ∀ c ∈ s.clients, c.token ≤ s.token ∧
    (s.opened ≤ c.token → s.base c.token = if c.folded then .fold c.version else .page)

theorem initial_sound (v : Nat) : Sound (initial v) :=
  ⟨by simp [initial], by simp [initial], by simp [initial], by simp [initial, lookup],
    by simp [initial]⟩

/-- A step to the fold moves the base of no landing already handed. -/
theorem folds_base (s : State) (v t : Nat) (le : t ≤ s.token) : (s.folds v).base t = s.base t := by
  have skip : ¬ s.token + 1 ≤ t := by omega
  cases h : s.ahead with
  | none => simp [State.base, State.folds, State.closed, lookup, h, skip]
  | some a => simp [State.base, State.folds, State.closed, lookup, h, skip]

theorem step_sound {s t : State} (sound : Sound s) (step : Step s t) : Sound t := by
  obtain ⟨since, mark, opened, kept, handed⟩ := sound
  cases step with
  | page v first =>
    refine ⟨by simp, by simp; omega, opened, kept, fun c mem => ?_⟩
    obtain ⟨le, base⟩ := handed c mem
    refine ⟨by simp; omega, fun from_ => ?_⟩
    have skip : ¬ s.token + 1 ≤ c.token := by omega
    simpa [State.base, first, skip] using base from_
  | paged since' old v stands =>
    refine ⟨fun t w h => ?_, mark, opened, kept, fun c mem => ?_⟩
    · simp at h; exact h.1 ▸ since _ _ stands
    · obtain ⟨le, base⟩ := handed c mem
      exact ⟨le, fun from_ => by simpa [State.base, stands] using base from_⟩
  | folds v =>
    refine ⟨by simp [State.folds], by simp [State.folds], by simp [State.folds]; omega,
      fun t le => ?_, fun c mem => ?_⟩
    · simp [State.folds] at le
      simp [State.folds, lookup, le]
    · obtain ⟨le, base⟩ := handed c mem
      refine ⟨by simp [State.folds]; omega, fun from_ => ?_⟩
      rw [folds_base s v c.token le]
      exact base from_
  | other =>
    refine ⟨fun t v h => ?_, by simp; omega, opened, kept, fun c mem => ?_⟩
    · have := since t v h; simp; omega
    · obtain ⟨le, base⟩ := handed c mem
      exact ⟨by simp; omega, base⟩
  | hand =>
    refine ⟨since, mark, opened, kept, fun c mem => ?_⟩
    simp only [List.mem_cons] at mem
    rcases mem with new | old
    · subst new
      cases h : s.ahead with
      | none => exact ⟨by simp, fun _ => by simp [State.base, kept s.token mark]⟩
      | some a => exact ⟨by simp, fun _ => by simp [State.base, since a.1 a.2 h]⟩
    · exact handed c old
  | reopen =>
    refine ⟨since, mark, Nat.le_refl _, by simp [lookup], fun c mem => ?_⟩
    obtain ⟨le, base⟩ := handed c mem
    refine ⟨le, fun from_ => ?_⟩
    simp only at from_
    have was := base (Nat.le_trans opened from_)
    rw [← was]
    cases h : s.ahead <;> simp [State.base, h, lookup, kept c.token from_]

inductive Reached (v : Nat) : State → Prop
  | initial : Reached v (initial v)
  | step {s t : State} : Reached v s → Step s t → Reached v t

theorem reached_sound {v : Nat} {s : State} (reached : Reached v s) : Sound s := by
  induction reached with
  | initial => exact initial_sound v
  | step _ step sound => exact step_sound sound step

/-- A call the device diffs is diffed at the version its client was handed. -/
theorem typed_base {v : Nat} {s : State} (reached : Reached v s) (c : Handed) (mem : c ∈ s.clients)
    (from_ : s.opened ≤ c.token) (w : Nat) (diffed : s.base c.token = .fold w) : w = c.version := by
  have := ((reached_sound reached).handed c mem).2 from_
  rw [this] at diffed
  cases h : c.folded <;> simp_all

/-- A call typed into the fold runs on the device, whatever the row shows since. -/
theorem fold_runs {v : Nat} {s : State} (reached : Reached v s) (c : Handed) (mem : c ∈ s.clients)
    (from_ : s.opened ≤ c.token) (folded : c.folded = true) :
    s.base c.token = .fold c.version := by
  simpa [folded] using ((reached_sound reached).handed c mem).2 from_

/-- A call typed into a page's text the chunks did not hold is never diffed at the fold. -/
theorem page_asks {v : Nat} {s : State} (reached : Reached v s) (c : Handed) (mem : c ∈ s.clients)
    (from_ : s.opened ≤ c.token) (paged : c.folded = false) : s.base c.token = .page := by
  simpa [paged] using ((reached_sound reached).handed c mem).2 from_

/-- The rule before: any call is the deployment's while the row stands ahead. -/
def State.old (s : State) (token : Nat) : Entry :=
  if s.ahead.isSome then .page else s.base token

/-- Handed version 0 of the fold, then a page shows version 1: the old rule sends the call to the
deployment, whose head it diffs the call at holds version 1; this one diffs it at version 0. -/
theorem old_deletes : ∃ s, Reached 0 s ∧ ∃ c ∈ s.clients, c.version = 0 ∧
    s.old c.token = .page ∧ s.base c.token = .fold 0 :=
  ⟨_, .step (.step .initial (.hand _)) (.page _ 1 rfl), ⟨0, 0, true⟩, by simp [initial], rfl,
    rfl, rfl⟩

/-- A field a call writes: whether the client handed its value, and what it is diffed against. -/
structure Write where
  declared : Bool
  base : Entry
deriving DecidableEq, Repr

def Write.paged (w : Write) : Bool := w.base == .page

/-- Where a call goes: the device commits the writes named, or the deployment runs it whole. -/
inductive Sent where
  | device (committed : List Write)
  | deployment
deriving DecidableEq, Repr

def hand (writes : List Write) : Sent :=
  if writes.any (fun w => w.declared && w.paged) ||
      (writes.all (fun w => !w.declared) && writes.any Write.paged) then
    .deployment
  else .device (writes.filter (fun w => !w.paged))

/-- **A call that typed only into folds stays on the device**, with every write it typed, whatever
else of it stands ahead. -/
theorem typed_stays (writes : List Write) (typed : writes.any (fun w => w.declared) = true)
    (folded : ∀ w ∈ writes, w.declared = true → w.paged = false) :
    ∃ committed, hand writes = .device committed ∧
      ∀ w ∈ writes, w.declared = true → w ∈ committed := by
  have none_paged : writes.any (fun w => w.declared && w.paged) = false := by
    rw [List.any_eq_false]
    intro w mem both
    simp only [Bool.and_eq_true] at both
    rw [folded w mem both.1] at both
    exact Bool.noConfusion both.2
  have some_declared : writes.all (fun w => !w.declared) = false := by
    obtain ⟨w, mem, declared⟩ := List.any_eq_true.mp typed
    rw [List.all_eq_false]
    exact ⟨w, mem, by simp [declared]⟩
  refine ⟨writes.filter (fun w => !w.paged), by simp [hand, none_paged, some_declared],
    fun w mem declared => ?_⟩
  exact List.mem_filter.mpr ⟨mem, by simp [folded w mem declared]⟩

/-- A call its handler alone wrote goes where it did. -/
theorem made_hands (writes : List Write) (made : writes.all (fun w => !w.declared) = true)
    (ahead : writes.any Write.paged = true) : hand writes = .deployment := by
  simp [hand, made, ahead]

/-- The rule before handed this call over for `seen`, and its text ran at the deployment's head. -/
theorem old_hands :
    [⟨true, .fold 0⟩, ⟨false, .page⟩].any Write.paged = true ∧
    hand [⟨true, .fold 0⟩, ⟨false, .page⟩] = .device [⟨true, .fold 0⟩] := by decide

/-- A declared write typed into a page takes a write typed into a fold to the deployment with it. -/
theorem mixed_hands : hand [⟨true, .fold 0⟩, ⟨true, .page⟩] = .deployment := by decide

end Embedded.Ahead
