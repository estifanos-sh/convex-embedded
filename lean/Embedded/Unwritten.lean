/-!
docs/spec/fields/base.yaml, Unwritten: which value a call was typed on, in a field the device holds
no state of because none of its writers wrote it.

A page moves such a field's value in the row. Every value the row shows takes a landing of its own
(`Step.page`), so a value spans the landings from its own to the next one's. The store keeps the
value a page replaced while a landing of its span is named (runtime/kernel.yaml, Acked): by a
client, attached or departed, at the last it applied and each it was handed since, or by a waiting
call. It keeps no other, so its cost is the names and never the values the field went through
(`kept_named`): a tab that stands still while another member types ten thousand letters keeps one
(`still_one`).

A named landing finds the value shown at it, whatever pages, collections and calls came between
(`named_value`), and a declared call is diffed there or not at all (`never_another`). A reopen is no
step: the values and what names them are the store's, and those a dead process named go by `drop`.
A client that names a landing nothing held for it is admitted from the last value let go, and refused
below it (`Step.name`).

A write seeds the field at the value its call was typed on, and every value kept of it goes: the
field holds no state before its seed. Where a page moved the row since, the row went on showing the
page until the commit, so that span is the field's `.page` landing (`lean/Embedded/Ahead.lean`) and
the commit is its first fold: one typed on the seed, by any client of the store, is diffed at the
seed. A call typed on another value, before the seed's (`below_refused`) or in the span
(`ahead_refused`), is refused, its view held or not: the first holds letters the field has as no
record, the second lacks the write's own, and the deployment, whose head holds both, would delete
what either lacks. Only another client of the store names such a landing, for a page lands what it
was handed together with its own call (queries/watches.yaml, Taken).

A member who clears their data empties the store of the values it kept and of the field, and no page
says what they were shown (sync/auth/partitions.yaml, Clear). The count goes on (`Step.clear`): the
clear is a landing, and every one before it is let go, so none is named again (`cleared_unnamed`) and
a call typed before the clear is refused. With the count begun again at 0 such a call named a
landing taken since, and was diffed at a value its client was never shown (`restarted_deletes`).
A field a queued record writes keeps its held state across the clear, and its own sequence judges
such a call there (fields/base.yaml, Restart), which this model leaves out.

The rule before took no landing for the page, and diffed the call at the row as it stands
(`old_deletes`).
-/

namespace Embedded.Unwritten

/-- A field a write seeded. -/
structure Seeded where
  /-- The version its first call was typed on. -/
  seed : Nat
  /-- The landing the seed's value was shown from. -/
  opened : Nat
  /-- The landing from which the row showed a page past the seed, where one had moved it. -/
  ahead : Option Nat
  /-- The commit's landing, from which the row shows the field's own fold. -/
  fold : Nat

structure State where
  /-- The store's last landing. -/
  token : Nat
  /-- The version the row shows. -/
  version : Nat
  /-- Each value kept that a page replaced, by the landing that replaced it, newest first. -/
  kept : List (Nat × Nat)
  /-- The greatest landing that replaced a value not kept. -/
  gone : Nat
  /-- Each landing a client or a waiting call can name. -/
  names : List Nat
  field : Option Seeded
  /-- What the row showed at each landing: no state of the store's, but what the rule is about. -/
  truth : Nat → Nat

def initial (v : Nat) : State := ⟨0, v, [], 0, [], none, fun _ => v⟩

/-- The landing that replaced the newest value kept, 0 where none is. -/
def last : List (Nat × Nat) → Nat
  | [] => 0
  | e :: _ => e.1

/-- The value shown at `token`: the one the first landing past it replaced. -/
def shownAt (now : Nat) : List (Nat × Nat) → Nat → Nat
  | [], _ => now
  | (next, version) :: rest, token => if next ≤ token then now else shownAt version rest token

/-- Whether a landing from `first` to before `next` is named. -/
def spanned (names : List Nat) (first next : Nat) : Bool :=
  names.any fun n => decide (first ≤ n) && decide (n < next)

/-- The values whose span is still named. -/
def pruned (names : List Nat) : List (Nat × Nat) → List (Nat × Nat)
  | [] => []
  | e :: rest => if spanned names (last rest) e.1 then e :: pruned names rest else pruned names rest

/-- The greatest landing that replaced a value `pruned` lets go. -/
def let_go (names : List Nat) (gone : Nat) : List (Nat × Nat) → Nat
  | [] => gone
  | e :: rest =>
    if spanned names (last rest) e.1 then let_go names gone rest else max e.1 (let_go names gone rest)

inductive Answer where
  | refused
  /-- Diffed against this version. -/
  | diffed (version : Nat)
  /-- Typed into the field's own fold (Device). -/
  | folded
deriving DecidableEq

def Seeded.answer (f : Seeded) (n : Nat) : Answer :=
  if n < f.opened then .refused
  else if f.fold ≤ n then .folded
  else match f.ahead with
    | some since => if since ≤ n then .refused else .diffed f.seed
    | none => .diffed f.seed

/-- What becomes of a declared call typed on the value shown at `n`. -/
def State.answer (s : State) (n : Nat) : Answer :=
  if n ∉ s.names then .refused
  else match s.field with
    | some f => f.answer n
    | none => .diffed (shownAt s.version s.kept n)

/-- The landing the value shown at `n` was shown from, as far as the values kept tell. -/
def openedAt : List (Nat × Nat) → Nat → Nat
  | [], _ => 0
  | (next, _) :: rest, n => if next ≤ n then next else openedAt rest n

/-- The first landing past `n` a page took. -/
def passedAt : List (Nat × Nat) → Nat → Option Nat
  | [], _ => none
  | (next, _) :: rest, n => if next ≤ n then none else (passedAt rest n).or (some next)

def put (f : Nat → Nat) (n v : Nat) : Nat → Nat := fun m => if m = n then v else f m

/-- The store a clear leaves: its count gone on, every landing before it let go. -/
def State.cleared (s : State) (v : Nat) : State :=
  ⟨s.token + 1, v, [], s.token + 1, [], none, put s.truth (s.token + 1) v⟩

inductive Step : State → State → Prop
  /-- A page moves the row's value, the one it replaced kept where its span is named. -/
  | page (s : State) (v : Nat) (unheld : s.field = none) :
      Step s { s with
        token := s.token + 1
        version := v
        kept := if spanned s.names (last s.kept) (s.token + 1) then
          (s.token + 1, s.version) :: s.kept else s.kept
        gone := if spanned s.names (last s.kept) (s.token + 1) then s.gone else s.token + 1
        truth := put s.truth (s.token + 1) v }
  /-- Another field's landing. -/
  | other (s : State) :
      Step s { s with token := s.token + 1, truth := put s.truth (s.token + 1) s.version }
  /-- A client is handed the store's landing, the core takes a call that names one held, or a client
  the store held nothing for attaches, naming one past every value let go. -/
  | name (s : State) (n : Nat) (held : n ∈ s.names ∨ s.gone ≤ n) (to : n ≤ s.token) :
      Step s { s with names := n :: s.names }
  /-- A client applied a later landing or ended, or a call settled: some names go. -/
  | drop (s : State) (names : List Nat) (left : ∀ n ∈ names, n ∈ s.names) :
      Step s { s with
        names := names, kept := pruned names s.kept, gone := let_go names s.gone s.kept }
  /-- The first declared write, typed on the value shown at `n`, leaving the row at `v`. -/
  | write (s : State) (n v : Nat) (unheld : s.field = none) (named : n ∈ s.names) :
      Step s { s with
        token := s.token + 1
        version := v
        kept := []
        field := some ⟨shownAt s.version s.kept n, openedAt s.kept n, passedAt s.kept n, s.token + 1⟩
        truth := put s.truth (s.token + 1) v }
  /-- The member clears their data, and the row is held again at `v`. -/
  | clear (s : State) (v : Nat) : Step s (s.cleared v)

inductive Reached (v : Nat) : State → Prop
  | initial : Reached v (initial v)
  | step {s t : State} : Reached v s → Step s t → Reached v t

/-- Newest first, each past the one before it. -/
def Falls : List (Nat × Nat) → Prop
  | [] => True
  | e :: rest => last rest < e.1 ∧ Falls rest

theorem spanned_iff {names : List Nat} {first next : Nat} :
    spanned names first next = true ↔ ∃ n ∈ names, first ≤ n ∧ n < next := by
  simp [spanned]

theorem shown_past (now n : Nat) (kept : List (Nat × Nat)) (past : last kept ≤ n) :
    shownAt now kept n = now := by
  cases kept with
  | nil => rfl
  | cons e rest => simp [shownAt, show e.1 ≤ n from past]

/-- Below the newest value kept, what the row shows now is no matter. -/
theorem shown_below (now other n : Nat) (kept : List (Nat × Nat)) (below : n < last kept) :
    shownAt now kept n = shownAt other kept n := by
  cases kept with
  | nil => simp [last] at below
  | cons e rest => simp [shownAt, show ¬ e.1 ≤ n from by simp [last] at below; omega]

theorem last_pruned (names : List Nat) (kept : List (Nat × Nat)) (falls : Falls kept) :
    last (pruned names kept) ≤ last kept := by
  induction kept with
  | nil => simp [pruned]
  | cons e rest ih =>
    obtain ⟨lt, falls⟩ := falls
    simp only [pruned]
    split
    · simp [last]
    · have := ih falls
      simp only [last] at *
      omega

theorem pruned_falls (names : List Nat) (kept : List (Nat × Nat)) (falls : Falls kept) :
    Falls (pruned names kept) := by
  induction kept with
  | nil => simp [pruned, Falls]
  | cons e rest ih =>
    obtain ⟨lt, falls⟩ := falls
    simp only [pruned]
    split
    · exact ⟨Nat.lt_of_le_of_lt (last_pruned names rest falls) lt, ih falls⟩
    · exact ih falls

theorem gone_le (names : List Nat) (gone : Nat) (kept : List (Nat × Nat)) :
    gone ≤ let_go names gone kept := by
  induction kept with
  | nil => simp [let_go]
  | cons e rest ih =>
    simp only [let_go]
    split <;> omega

/-- Letting go of the values nothing names moves none that is named, nor any past the last let go. -/
theorem shown_pruned (names : List Nat) (gone n : Nat) (kept : List (Nat × Nat))
    (falls : Falls kept) (h : n ∈ names ∨ let_go names gone kept ≤ n) :
    ∀ now, shownAt now (pruned names kept) n = shownAt now kept n := by
  induction kept with
  | nil => intro now; simp [pruned]
  | cons e rest ih =>
    obtain ⟨lt, falls⟩ := falls
    intro now
    simp only [let_go, pruned] at *
    by_cases span : spanned names (last rest) e.1 = true
    · simp only [span, ite_true] at *
      simp only [shownAt]
      split
      · rfl
      · exact ih falls h e.2
    · simp only [Bool.not_eq_true] at span
      simp only [span, Bool.false_eq_true, ite_false] at h ⊢
      by_cases past : e.1 ≤ n
      · have low := last_pruned names rest falls
        rw [shown_past _ _ _ (show last (pruned names rest) ≤ n by omega)]
        simp [shownAt, past]
      · have named : n ∈ names := by
          rcases h with h | h
          · exact h
          · omega
        have below : n < last rest := by
          by_cases b : n < last rest
          · exact b
          · have := spanned_iff.mpr ⟨n, named, Nat.le_of_not_lt b, Nat.lt_of_not_le past⟩
            simp [this] at span
        rw [ih falls (.inl named) now, shown_below now e.2 n rest below]
        simp only [shownAt, past, ite_false]

/-- Every value kept has a landing of its span named. -/
def Named (names : List Nat) : List (Nat × Nat) → Prop
  | [] => True
  | e :: rest => (∃ n ∈ names, last rest ≤ n ∧ n < e.1) ∧ Named names rest

theorem named_more {names more : List Nat} (le : ∀ n ∈ names, n ∈ more) (kept : List (Nat × Nat))
    (named : Named names kept) : Named more kept := by
  induction kept with
  | nil => trivial
  | cons e rest ih =>
    obtain ⟨⟨n, mem, h⟩, named⟩ := named
    exact ⟨⟨n, le n mem, h⟩, ih named⟩

theorem named_pruned (names : List Nat) (kept : List (Nat × Nat)) (falls : Falls kept) :
    Named names (pruned names kept) := by
  induction kept with
  | nil => simp [pruned, Named]
  | cons e rest ih =>
    obtain ⟨_, falls⟩ := falls
    simp only [pruned]
    split
    · rename_i span
      obtain ⟨n, mem, ge, lt⟩ := spanned_iff.mp span
      exact ⟨⟨n, mem, Nat.le_trans (last_pruned names rest falls) ge, lt⟩, ih falls⟩
    · exact ih falls

structure Sound (s : State) : Prop where
  falls : Falls s.kept
  bound : last s.kept ≤ s.token
  past : s.gone ≤ s.token
  below : ∀ n ∈ s.names, n ≤ s.token
  named : Named s.names s.kept
  shown : s.field = none → ∀ n ≤ s.token, n ∈ s.names ∨ s.gone ≤ n →
    shownAt s.version s.kept n = s.truth n
  seeded : ∀ f, s.field = some f → f.fold ≤ s.token ∧ s.kept = [] ∧
    ∀ n ≤ s.token, n ∈ s.names ∨ s.gone ≤ n → ∀ w, f.answer n = .diffed w → w = s.truth n

theorem let_go_le (names : List Nat) (gone bound : Nat) (kept : List (Nat × Nat))
    (falls : Falls kept) (low : gone ≤ bound) (top : last kept ≤ bound) :
    let_go names gone kept ≤ bound := by
  induction kept with
  | nil => simpa [let_go]
  | cons e rest ih =>
    obtain ⟨lt, falls⟩ := falls
    simp only [last] at top
    have := ih falls (by omega)
    simp only [let_go]
    split <;> omega

theorem passed_last (kept : List (Nat × Nat)) (falls : Falls kept) (n q : Nat)
    (h : passedAt kept n = some q) : q ≤ last kept := by
  induction kept with
  | nil => simp [passedAt] at h
  | cons e rest ih =>
    obtain ⟨lt, falls⟩ := falls
    simp only [passedAt] at h
    split at h
    · contradiction
    · cases r : passedAt rest n with
      | none => simp [r] at h; simp [last, h]
      | some q' =>
        simp [r] at h
        have := ih falls (by rw [r, h])
        simp only [last]; omega

theorem seed_answer (now n m fold : Nat) (kept : List (Nat × Nat)) (falls : Falls kept) (w : Nat)
    (h : (Seeded.mk (shownAt now kept n) (openedAt kept n) (passedAt kept n) fold).answer m
      = .diffed w) : w = shownAt now kept m := by
  induction kept generalizing now with
  | nil =>
    simp only [Seeded.answer, shownAt, openedAt, passedAt, Nat.not_lt_zero, ite_false] at *
    split at h
    · contradiction
    · injection h with h; exact h.symm
  | cons e rest ih =>
    obtain ⟨lt, falls⟩ := falls
    by_cases past : e.1 ≤ n
    · simp only [Seeded.answer, shownAt, openedAt, passedAt, past, ite_true] at *
      split at h
      · contradiction
      · split at h
        · contradiction
        · have : e.1 ≤ m := by omega
          injection h with h; simp [this, h]
    · simp only [Seeded.answer, shownAt, openedAt, passedAt, past, ite_false] at h ⊢
      split at h
      · contradiction
      rename_i low
      split at h
      · contradiction
      rename_i high
      by_cases top : e.1 ≤ m
      · exfalso
        cases p : passedAt rest n with
        | none => simp [p, top] at h
        | some q =>
          have := passed_last rest falls n q p
          have : q ≤ m := by omega
          simp [p, this] at h
      · simp only [top, ite_false]
        apply ih e.2 falls
        simp only [Seeded.answer, low, high, ite_false]
        cases p : passedAt rest n with
        | none => simpa [p, top] using h
        | some q => simpa [p] using h

theorem step_sound {s t : State} (sound : Sound s) (step : Step s t) : Sound t := by
  obtain ⟨falls, bound, past, below, named, shown, seeded⟩ := sound
  cases step with
  | page v unheld =>
    have low : ∀ n ∈ s.names, n ≤ s.token + 1 := fun n mem => Nat.le_succ_of_le (below n mem)
    by_cases span : spanned s.names (last s.kept) (s.token + 1) = true
    · simp only [span, ite_true]
      refine ⟨⟨Nat.lt_succ_of_le bound, falls⟩, Nat.le_refl _, Nat.le_succ_of_le past, low,
        ⟨spanned_iff.mp span, named⟩, ?_, fun f h => by simp [unheld] at h⟩
      intro _ n le h
      by_cases new : n = s.token + 1
      · simp [shownAt, put, new]
      · have le : n ≤ s.token + 1 := le
        have : ¬ s.token + 1 ≤ n := by omega
        simp only [shownAt, this, ite_false, put, new]
        exact shown unheld n (by omega) h
    · simp only [Bool.not_eq_true] at span
      simp only [span, Bool.false_eq_true, ite_false]
      refine ⟨falls, Nat.le_succ_of_le bound, Nat.le_refl _, low, named, ?_,
        fun f h => by simp [unheld] at h⟩
      intro _ n le h
      have le : n ≤ s.token + 1 := le
      by_cases new : n = s.token + 1
      · simp only [put, new, ite_true]
        exact shown_past _ _ _ (Nat.le_succ_of_le bound)
      · have mem : n ∈ s.names := by
          rcases h with h | h
          · exact h
          · have : s.token + 1 ≤ n := h
            omega
        have lt : n < last s.kept := by
          by_cases b : n < last s.kept
          · exact b
          · have := spanned_iff.mpr ⟨n, mem, Nat.le_of_not_lt b, Nat.lt_succ_of_le (below n mem)⟩
            simp [this] at span
        simp only [put, new, ite_false]
        rw [shown_below v s.version n s.kept lt]
        exact shown unheld n (below n mem) (.inl mem)
  | other =>
    refine ⟨falls, Nat.le_succ_of_le bound, Nat.le_succ_of_le past,
      fun n mem => Nat.le_succ_of_le (below n mem), named, ?_, ?_⟩
    · intro unheld n le h
      have le : n ≤ s.token + 1 := le
      by_cases new : n = s.token + 1
      · simp only [put, new, ite_true]
        exact shown_past _ _ _ (Nat.le_succ_of_le bound)
      · simp only [put, new, ite_false]
        exact shown unheld n (by omega) h
    · intro f h
      obtain ⟨fold, none_, answers⟩ := seeded f h
      refine ⟨Nat.le_succ_of_le fold, none_, fun n le h w diffed => ?_⟩
      have le : n ≤ s.token + 1 := le
      by_cases new : n = s.token + 1
      · have low : ¬ n < f.opened ∨ n < f.opened := by omega
        have : f.fold ≤ n := by omega
        simp only [Seeded.answer, this, ite_true] at diffed
        split at diffed <;> contradiction
      · simp only [put, new, ite_false]
        exact answers n (by omega) h w diffed
  | name m held to =>
    have same : ∀ n, n ∈ m :: s.names ∨ s.gone ≤ n → n ∈ s.names ∨ s.gone ≤ n := by
      intro n h
      rcases h with h | h
      · simp only [List.mem_cons] at h
        rcases h with new | old
        · exact new ▸ held
        · exact .inl old
      · exact .inr h
    refine ⟨falls, bound, past, fun n mem => ?_, named_more (fun n mem => by simp [mem]) _ named,
      fun unheld n le h => shown unheld n le (same n h), fun f h => ?_⟩
    · simp only [List.mem_cons] at mem
      rcases mem with new | old
      · exact new ▸ to
      · exact below n old
    · obtain ⟨fold, none_, answers⟩ := seeded f h
      exact ⟨fold, none_, fun n le h => answers n le (same n h)⟩
  | drop names left =>
    have same : ∀ n, n ∈ names ∨ let_go names s.gone s.kept ≤ n → n ∈ s.names ∨ s.gone ≤ n :=
      fun n h => h.imp (left n) (Nat.le_trans (gone_le _ _ _))
    refine ⟨pruned_falls _ _ falls, Nat.le_trans (last_pruned _ _ falls) bound,
      let_go_le _ _ _ _ falls past bound, fun n mem => below n (left n mem),
      named_pruned _ _ falls, ?_, ?_⟩
    · intro unheld n le h
      simp only
      rw [shown_pruned names s.gone n s.kept falls h]
      exact shown unheld n le (same n h)
    · intro f h
      obtain ⟨fold, none_, answers⟩ := seeded f h
      exact ⟨fold, by simp [none_, pruned], fun n le h => answers n le (same n h)⟩
  | write n v unheld named_ =>
    refine ⟨trivial, Nat.zero_le _, Nat.le_succ_of_le past,
      fun n mem => Nat.le_succ_of_le (below n mem), trivial, fun h => by simp at h, ?_⟩
    intro f h
    injection h with h
    subst h
    refine ⟨Nat.le_refl _, rfl, fun m le h w diffed => ?_⟩
    have le : m ≤ s.token + 1 := le
    by_cases new : m = s.token + 1
    · simp only [Seeded.answer, new, Nat.le_refl, ite_true] at diffed
      split at diffed <;> contradiction
    · simp only [put, new, ite_false]
      rw [seed_answer _ _ _ _ _ falls w diffed]
      exact shown unheld m (by omega) h

  | clear v =>
    refine ⟨trivial, Nat.zero_le _, Nat.le_refl _, by simp [State.cleared], trivial, ?_,
      fun f h => by simp [State.cleared] at h⟩
    intro _ n le h
    have le : n ≤ s.token + 1 := le
    have ge : s.token + 1 ≤ n := by simpa [State.cleared] using h
    simp [State.cleared, shownAt, put, Nat.le_antisymm le ge]

theorem reached_sound {v : Nat} {s : State} (reached : Reached v s) : Sound s := by
  induction reached with
  | initial =>
    exact ⟨trivial, Nat.le_refl _, Nat.le_refl _, by simp [initial], trivial,
      fun _ _ _ _ => rfl, fun f h => by simp [initial] at h⟩
  | step _ step sound => exact step_sound sound step

/-- While a landing is named, the store finds the value shown at it. -/
theorem named_value {v : Nat} {s : State} (reached : Reached v s) (unheld : s.field = none)
    (n : Nat) (named : n ∈ s.names) : s.answer n = .diffed (s.truth n) := by
  have sound := reached_sound reached
  simp [State.answer, named, unheld, sound.shown unheld n (sound.below n named) (.inl named)]

/-- No call is diffed at a value other than the one it was typed on. -/
theorem never_another {v : Nat} {s : State} (reached : Reached v s) (n w : Nat)
    (diffed : s.answer n = .diffed w) : w = s.truth n := by
  have sound := reached_sound reached
  simp only [State.answer] at diffed
  split at diffed
  · contradiction
  · rename_i mem
    have mem : n ∈ s.names := Decidable.not_not.mp mem
    have le := sound.below n mem
    split at diffed
    · rename_i f h
      exact (sound.seeded f h).2.2 n le (.inl mem) w diffed
    · rename_i h
      injection diffed with diffed
      rw [← diffed]
      exact sound.shown h n le (.inl mem)

theorem kept_below (names : List Nat) (kept : List (Nat × Nat)) (named : Named names kept) :
    kept.length ≤ names.countP (fun n => decide (n < last kept)) := by
  induction kept with
  | nil => simp
  | cons e rest ih =>
    obtain ⟨⟨n, mem, ge, lt⟩, named⟩ := named
    have := ih named
    have more : names.countP (fun n => decide (n < last rest)) <
        names.countP (fun n => decide (n < e.1)) := by
      clear ih this named
      induction names with
      | nil => simp at mem
      | cons m names ih =>
        have le : names.countP (fun m => decide (m < last rest)) ≤
            names.countP (fun m => decide (m < e.1)) :=
          List.countP_mono_left fun x _ h => by simp at *; omega
        simp only [List.mem_cons] at mem
        simp only [List.countP_cons]
        rcases mem with new | old
        · subst new
          simp [lt, Nat.not_lt.mpr ge]; omega
        · have := ih old
          by_cases h : m < last rest
          · simp [h, show m < e.1 by omega]; omega
          · simp only [h, decide_false]; simp; omega
    simp only [List.length_cons]
    exact Nat.lt_of_le_of_lt this more

/-- The store keeps no more values of a field than landings are named. -/
theorem kept_named {v : Nat} {s : State} (reached : Reached v s) :
    s.kept.length ≤ s.names.length :=
  Nat.le_trans (kept_below _ _ (reached_sound reached).named) List.countP_le_length

/-- `t` follows `s` in some steps. -/
inductive After (s : State) : State → Prop
  | here : After s s
  | step {t u : State} : After s t → Step t u → After s u

/-- No landing from before a clear is named again, so a call typed on one is refused. -/
theorem cleared_unnamed (s t : State) (v n : Nat) (before : n ≤ s.token)
    (after : After (s.cleared v) t) : t.answer n = .refused := by
  have : n ∉ t.names ∧ n < t.gone ∧ n < t.token := by
    induction after with
    | here => simp [State.cleared]; omega
    | step _ step ih =>
      obtain ⟨unnamed, gone, token⟩ := ih
      cases step with
      | page v unheld => refine ⟨unnamed, ?_, by simp only; omega⟩; simp only; split <;> omega
      | other => exact ⟨unnamed, gone, Nat.lt_succ_of_lt token⟩
      | name m held to =>
        refine ⟨?_, gone, token⟩
        simp only [List.mem_cons, not_or]
        refine ⟨fun new => ?_, unnamed⟩
        subst new
        exact held.elim unnamed (fun low => absurd low (by omega))
      | drop names left =>
        exact ⟨fun mem => unnamed (left n mem), Nat.lt_of_lt_of_le gone (gone_le _ _ _), token⟩
      | write m v unheld named => exact ⟨unnamed, gone, Nat.lt_succ_of_lt token⟩
      | clear v => exact ⟨by simp [State.cleared], by simp [State.cleared]; omega,
          by simp [State.cleared]; omega⟩
  simp [State.answer, this.1]

/-- The store the clear left before this rule: its count begun again. -/
def State.restarted (s : State) (v : Nat) : State := { s.cleared v with token := 0, gone := 0 }

/-- With the count begun again, a page's landing after the clear takes the number of one before it,
and a call typed on that is diffed at the page. -/
theorem restarted_deletes : ∃ s, Reached 0 s ∧ s.truth 1 = 1 ∧ ∃ t, After (s.restarted 1) t ∧
    t.answer 1 = .diffed 2 := by
  refine ⟨_, .step .initial (.page _ 1 rfl), by decide, _,
    .step (.step .here (.page _ 2 rfl)) (.name _ 1 (.inr (by decide)) (by decide)), by decide⟩

/-- `k` pages, each moving the value. -/
def typed : Nat → State → State
  | 0, s => s
  | k + 1, s =>
    let s := typed k s
    { s with
      token := s.token + 1
      version := s.version + 1
      kept := if spanned s.names (last s.kept) (s.token + 1) then
        (s.token + 1, s.version) :: s.kept else s.kept
      gone := if spanned s.names (last s.kept) (s.token + 1) then s.gone else s.token + 1
      truth := put s.truth (s.token + 1) (s.version + 1) }

/-- A tab handed the text as it first stood, and no landing since, while another member types. -/
def still (k : Nat) : State := typed k { initial 0 with names := [0] }

theorem still_reached (k : Nat) : Reached 0 (still k) ∧ (still k).field = none ∧
    (still k).names = [0] := by
  induction k with
  | zero => exact ⟨.step .initial (.name _ 0 (.inr (Nat.le_refl _)) (Nat.le_refl _)), rfl, rfl⟩
  | succ k ih =>
    obtain ⟨reached, unheld, names⟩ := ih
    exact ⟨.step reached (.page _ _ unheld), unheld, names⟩

/-- However many letters the other types, the still tab costs the one value it shows, and its
keystroke is diffed there. -/
theorem still_one (k : Nat) :
    (still k).kept.length ≤ 1 ∧ (still k).answer 0 = .diffed ((still k).truth 0) := by
  obtain ⟨reached, unheld, names⟩ := still_reached k
  refine ⟨?_, named_value reached unheld 0 (by simp [names])⟩
  have := kept_named reached
  simpa [names] using this

/-- Two clients of one store: the second types on the page the first has not applied. The first's
keystroke, on the older value, is refused though its landing is named: the field holds no state
before its seed. -/
theorem below_refused : ∃ s, Reached 0 s ∧ 0 ∈ s.names ∧ s.answer 0 = .refused ∧
    s.truth 0 = 0 :=
  ⟨_, .step (.step (.step (.step .initial (.name _ 0 (.inr (by simp [initial])) (by simp [initial])))
      (.page _ 1 rfl)) (.name _ 1 (.inr (by simp [initial, spanned, last])) (by simp [initial])))
      (.write _ 1 2 rfl (by simp)),
    by simp [initial], by simp [initial, State.answer, Seeded.answer, openedAt, spanned, last],
    by simp [initial, put]⟩

/-- The other order: the first types on the older value, which the field is seeded at. The second's,
typed on the page, lacks the first's letters and is refused, and the first's next, typed on the
fold, is the field's. -/
theorem ahead_refused : ∃ s, Reached 0 s ∧ s.answer 0 = .diffed 0 ∧ s.answer 1 = .refused ∧
    s.answer 2 = .folded :=
  ⟨_, .step (.step (.step (.step (.step .initial
      (.name _ 0 (.inr (by simp [initial])) (by simp [initial])))
      (.page _ 1 rfl)) (.name _ 1 (.inr (by simp [initial, spanned, last])) (by simp [initial])))
      (.write _ 0 2 rfl (by simp))) (.name _ 2 (.inr (by simp [initial, spanned, last])) (by simp [initial])),
    by simp [initial, State.answer, Seeded.answer, openedAt, passedAt, shownAt, spanned, last],
    by simp [initial, State.answer, Seeded.answer, openedAt, passedAt, spanned, last],
    by simp [initial, State.answer, Seeded.answer, openedAt, spanned, last]⟩

/-- The rule before: the page takes no landing, and a call is diffed at the row as it stands. -/
def State.old (s : State) : Nat := s.version

/-- Handed version 0, then a page shows version 1: the old rule diffs the call at version 1, whose
letters it never held and so deletes; this one diffs it at version 0. -/
theorem old_deletes : ∃ s, Reached 0 s ∧ 0 ∈ s.names ∧ s.old = 1 ∧ s.answer 0 = .diffed 0 :=
  ⟨_, .step (.step .initial (.name _ 0 (.inr (by simp [initial])) (by simp [initial])))
      (.page _ 1 rfl),
    by simp [initial], rfl, by simp [initial, State.answer, shownAt, spanned, last]⟩

end Embedded.Unwritten
