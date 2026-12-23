import Spec.sync.keys.Condition

/-!
# A keyring's condition

The executable model of `docs/spec/sync/keys.yaml, Condition` over its emitted machine
(`Spec.sync.keys.Condition`), as `crates/kernel/src/sealer/keys.rs` moves it (`Ring::part`,
`agree`, `stop`, and `Keys::restop` and `repart` at an open) and as one answer moves it
(`crates/kernel/src/sealer/keys/answers.rs`, `entries_answered`). The devices a split is held
against are opaque to the machine and are not modelled.

* **Settled** (`settled`, `unsettled_stands`): a device signs an append, adds a member or re-keys
  only on a keyring that is settled, and only an active one is (`Ordered`). A keyring that is
  split or stopped is active again by one input alone: a split by the answer that agrees
  (`split_left`), a stop by an open whose version declares its suite (`unsuited_left`). So a run
  of inputs holding neither leaves it unsettled at every step (`split_stands`, `unsuited_stands`),
  and nothing is signed, added or re-keyed on it.
* **One of the three** (`stop_never_splits`, `split_never_stops`): no input takes a stopped
  keyring to a split one, nor a split one to a stopped one.
* **Opens** (`reopened_keeps`, `declared_alone`): an open leaves a split keyring split and a
  stopped one stopped; only `Declared` takes a stopped keyring to an active one.
* **An answer judged whole** (`looped_order_free`, `sorted_order_free`): an answer is taken in
  the order of its entries' places, whatever order they came in, and judged against the kept log
  before any entry is taken (`Added`). So every answer leaves one condition and one log in every
  order of its entries, entries past the kept tip and all. Its judgement gives the condition, or
  a keyring it left active stops (`looped_judged`), and the kept log is only ever extended
  (`taken_extends`).
* **Apart first** (`apart_splits`, `apart_before_stop`): an answer judged apart splits an active
  keyring and takes no entry, so an entry of an undeclared suite at the kept length beside an
  entry apart below it is a split wherever it came. Two entries at one place are apart, and
  neither is taken (`twice_taken_neither`); so is an answer that skips a place between two of its
  entries, which neither agrees nor ends an account's split, though it holds the kept tip
  (`unrun_splits`).
* **Not active, nothing taken** (`taken_inactive`, `stopped_answered`,
  `audience_split_answered`): a stopped keyring's answer leaves its log and its stop as they
  were, and an audience's split stands past any answer, its log no longer.
-/

namespace Embedded
namespace Condition

open Spec.sync.keys.Condition (State Input Step)

/-! ## The machine -/

/-- Whether a keyring is settled for an append its device would sign (`Ordered`): only an active
one is, whatever else settlement asks. -/
def settled : State → Bool
  | .Active => true
  | _ => false

/-- The state an input leaves, as the code moves it; `account` says the log is an account's,
whose split an agreeing answer ends, where an audience's ends in its successor. -/
def step (account : Bool) (s : State) (i : Input) : State :=
  match s, i with
  | .Active, .Apart => .Split
  | .Active, .Stopped suite => .Unsuited suite
  | .Split, .Agreed => if account then .Active else .Split
  | .Unsuited _, .Declared => .Active
  | s, _ => s

/-- The code's moves are the machine's: `Declared` is an open of a store that holds a stop. -/
theorem step_sound (account : Bool) (s : State) (i : Input)
    (h : i = .Declared → ∃ suite, s = .Unsuited suite) : Step s i (step account s i) := by
  cases s <;> cases i
  case Active.Declared => obtain ⟨_, h⟩ := h rfl; cases h
  case Split.Declared => obtain ⟨_, h⟩ := h rfl; cases h
  case Split.Agreed => cases account <;> constructor
  all_goals constructor

/-- A stop keeps the suite it named until an open declares it. -/
theorem step_keeps_suite (account : Bool) (suite : Nat) (i : Input) (h : i ≠ .Declared) :
    step account (.Unsuited suite) i = .Unsuited suite := by
  cases i <;> first | rfl | exact absurd rfl h

theorem unsuited_left {suite : Nat} {i : Input} {t : State} (h : Step (.Unsuited suite) i t) :
    (∃ s, t = .Unsuited s) ∨ (i = .Declared ∧ t = .Active) := by
  cases h <;> simp

theorem split_left {i : Input} {t : State} (h : Step .Split i t) :
    t = .Split ∨ (i = .Agreed ∧ t = .Active) := by
  cases h <;> simp

/-- No input takes a stopped keyring to a split one. -/
theorem stop_never_splits {suite : Nat} {i : Input} {t : State}
    (h : Step (.Unsuited suite) i t) : t ≠ .Split := by
  cases h <;> simp

/-- No input takes a split keyring to a stopped one. -/
theorem split_never_stops {i : Input} {t : State} (h : Step .Split i t) (suite : Nat) :
    t ≠ .Unsuited suite := by
  cases h <;> simp

/-- An open that declares nothing new leaves a keyring unsettled as it found it. -/
theorem reopened_keeps {s t : State} (h : Step s .Reopened t) (hs : settled s = false) :
    settled t = false := by
  cases h <;> first | rfl | exact hs

/-- Only an open whose version declares the suite takes a stopped keyring to an active one. -/
theorem declared_alone {suite : Nat} {i : Input} {t : State} (h : Step (.Unsuited suite) i t)
    (ht : settled t = true) : i = .Declared := by
  cases h <;> first | rfl | exact absurd ht (by simp [settled])

/-- The states a run of inputs passes from one to another. -/
inductive Runs : State → List Input → State → Prop where
  | done (s : State) : Runs s [] s
  | next {s t u : State} {i : Input} {rest : List Input} :
      Step s i t → Runs t rest u → Runs s (i :: rest) u

/-- A stopped keyring is stopped after every run that holds no open declaring its suite. -/
theorem unsuited_stands {s t : State} {inputs : List Input} (h : Runs s inputs t)
    (hs : ∃ suite, s = .Unsuited suite) (hd : Input.Declared ∉ inputs) :
    ∃ suite, t = .Unsuited suite := by
  induction h with
  | done s => exact hs
  | next hstep _ ih =>
    obtain ⟨suite, rfl⟩ := hs
    rcases unsuited_left hstep with hu | ⟨rfl, _⟩
    · exact ih hu (fun hin => hd (List.mem_cons_of_mem _ hin))
    · exact absurd List.mem_cons_self hd

/-- A split keyring is split after every run that holds no answer in agreement. -/
theorem split_stands {s t : State} {inputs : List Input} (h : Runs s inputs t)
    (hs : s = .Split) (ha : Input.Agreed ∉ inputs) : t = .Split := by
  induction h with
  | done s => exact hs
  | next hstep _ ih =>
    subst hs
    rcases split_left hstep with hu | ⟨rfl, _⟩
    · exact ih hu (fun hin => ha (List.mem_cons_of_mem _ hin))
    · exact absurd List.mem_cons_self ha

/-- A keyring that is split or stopped is settled by no run that holds neither the answer in
agreement nor an open declaring its suite: nothing is signed, added or re-keyed on it. -/
theorem unsettled_stands {s t : State} {inputs : List Input} (h : Runs s inputs t)
    (hs : settled s = false) (ha : Input.Agreed ∉ inputs) (hd : Input.Declared ∉ inputs) :
    settled t = false := by
  cases s with
  | Active => simp [settled] at hs
  | Split => rw [split_stands h rfl ha]; rfl
  | Unsuited suite =>
    obtain ⟨_, rfl⟩ := unsuited_stands h ⟨suite, rfl⟩ hd
    rfl

/-! ## An answer -/

/-- What a push reads of an entry's bytes: an entry of a declared suite, one of an undeclared
suite, or no entry. -/
inductive Read where
  | entry
  | later (suite : Nat)
  | unread
deriving DecidableEq, Repr

/-- Bytes are a number here, read by one fixed rule. -/
def read (bytes : Nat) : Read :=
  match bytes % 3 with
  | 0 => .entry
  | 1 => .later (bytes / 3)
  | _ => .unread

/-- An entry an answer holds: its place in the log and its bytes. -/
structure Entry where
  place : Nat
  bytes : Nat
deriving DecidableEq, Repr

/-- The order an answer's entries are taken in: by place, the bytes breaking a tie. -/
def before (a b : Entry) : Bool :=
  decide (a.place < b.place) || (a.place == b.place && decide (a.bytes ≤ b.bytes))

def ins (e : Entry) : List Entry → List Entry
  | [] => [e]
  | x :: xs => if before e x then e :: x :: xs else x :: ins e xs

/-- An answer's entries in the order they are taken, whatever order they came in. -/
def sorted (l : List Entry) : List Entry := l.foldr ins []

/-- One of each entry an answer in order holds twice. -/
def dedup : List Entry → List Entry
  | a :: b :: rest => if a = b then dedup (b :: rest) else a :: dedup (b :: rest)
  | l => l

theorem before_total (a b : Entry) : before a b = true ∨ before b a = true := by
  simp only [before, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
  omega

theorem before_trans {a b c : Entry} (h₁ : before a b = true) (h₂ : before b c = true) :
    before a c = true := by
  simp only [before, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq] at *
  omega

theorem before_antisymm {a b : Entry} (h₁ : before a b = true) (h₂ : before b a = true) :
    a = b := by
  cases a
  cases b
  simp only [before, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq,
    Entry.mk.injEq] at *
  omega

theorem ins_perm (e : Entry) (l : List Entry) : (ins e l).Perm (e :: l) := by
  induction l with
  | nil => exact List.Perm.refl _
  | cons x xs ih =>
    simp only [ins]
    split
    · exact List.Perm.refl _
    · exact (List.Perm.cons x ih).trans (List.Perm.swap e x xs)

theorem sorted_perm (l : List Entry) : (sorted l).Perm l := by
  induction l with
  | nil => exact List.Perm.refl _
  | cons x xs ih => exact (ins_perm x (sorted xs)).trans (List.Perm.cons x ih)

theorem ins_pairwise (e : Entry) {l : List Entry}
    (h : l.Pairwise (fun a b => before a b = true)) :
    (ins e l).Pairwise (fun a b => before a b = true) := by
  induction l with
  | nil => simp [ins]
  | cons x xs ih =>
    rw [List.pairwise_cons] at h
    simp only [ins]
    split
    · rename_i hb
      rw [List.pairwise_cons]
      refine ⟨?_, List.pairwise_cons.mpr h⟩
      intro y hy
      rcases List.mem_cons.mp hy with hy | hy
      · rw [hy]; exact hb
      · exact before_trans hb (h.1 y hy)
    · rename_i hb
      rw [List.pairwise_cons]
      refine ⟨?_, ih h.2⟩
      intro y hy
      rcases List.mem_cons.mp ((ins_perm e xs).mem_iff.mp hy) with hy | hy
      · rw [hy]; exact (before_total e x).resolve_left hb
      · exact h.1 y hy

theorem sorted_pairwise (l : List Entry) :
    (sorted l).Pairwise (fun a b => before a b = true) := by
  induction l with
  | nil => exact List.Pairwise.nil
  | cons x xs ih => exact ins_pairwise x ih

/-- Every order of an answer's entries is taken as one. -/
theorem sorted_order_free {a b : List Entry} (p : a.Perm b) : sorted a = sorted b :=
  List.Perm.eq_of_pairwise (le := fun a b => before a b = true)
    (fun _ _ _ _ h₁ h₂ => before_antisymm h₁ h₂) (sorted_pairwise a) (sorted_pairwise b)
    ((sorted_perm a).trans (p.trans (sorted_perm b).symm))

/-- Whether the kept log holds the entry's bytes at its place. -/
def holds (kept : List Nat) (e : Entry) : Bool := kept[e.place]? == some e.bytes

/-- Whether the answer holds the kept tip at the kept length. -/
def agrees (kept : List Nat) (answer : List Entry) : Bool :=
  answer.any fun e => e.place + 1 == kept.length && holds kept e

/-- Whether an answer in order holds two entries at one place. -/
def twice : List Entry → Bool
  | a :: b :: rest => a.place == b.place || twice (b :: rest)
  | _ => false

/-- Whether an answer in order skips a place between two of its entries. -/
def unrun : List Entry → Bool
  | a :: b :: rest => decide (a.place + 1 < b.place) || unrun (b :: rest)
  | _ => false

/-- Whether the answer is apart: it holds, at a kept place, an entry the kept log does not, two
entries at one place, or skips a place. -/
def parts (kept : List Nat) (answer : List Entry) : Bool :=
  twice answer || unrun answer ||
    answer.any fun e => decide (e.place < kept.length) && !holds kept e

/-- The input an answer in order is to the condition, judged whole against the kept log before
any entry of it is taken. -/
def judged (account : Bool) (kept : List Nat) (answer : List Entry) : Option Input :=
  if account && agrees kept answer && !unrun answer then some .Agreed
  else if parts kept answer then some .Apart
  else none

def after (account : Bool) (s : State) : Option Input → State
  | none => s
  | some i => step account s i

theorem judged_cases (account : Bool) (kept : List Nat) (answer : List Entry) :
    judged account kept answer = some .Agreed ∨ judged account kept answer = some .Apart ∨
      judged account kept answer = none := by
  unfold judged
  split
  · exact .inl rfl
  · split
    · exact .inr (.inl rfl)
    · exact .inr (.inr rfl)

/-- A ring as one answer leaves it: the entries stored and the condition. -/
structure Ring where
  stored : List Nat
  cond : State
deriving DecidableEq, Repr

/-- An answer's entries taken in order, as `entries_answered` takes them once it has judged the
answer: an entry at a kept place is passed, and so is every entry while the keyring is not active;
an entry past the length, or one of two at a place, ends the answer; an entry at the length is
pushed, stops the keyring, or ends the answer unread. -/
def taken (account : Bool) (r : Ring) : List Entry → Ring
  | [] => r
  | e :: rest =>
    if e.place < r.stored.length then taken account r rest
    else if r.cond ≠ .Active then taken account r rest
    else if e.place ≠ r.stored.length ∨ rest.head?.map (·.place) = some e.place then r
    else
      match read e.bytes with
      | .entry => taken account { r with stored := r.stored ++ [e.bytes] } rest
      | .later suite => { r with cond := step account r.cond (.Stopped suite) }
      | .unread => r

/-- An answer as the code takes it, in whatever order its entries came. -/
def looped (account : Bool) (kept : List Nat) (s : State) (answer : List Entry) : Ring :=
  taken account
    { stored := kept, cond := after account s (judged account kept (dedup (sorted answer))) }
    (dedup (sorted answer))

/-- Every answer comes to one ring in every order of its entries: the condition and the log. -/
theorem looped_order_free (account : Bool) (kept : List Nat) (s : State) {a b : List Entry}
    (p : a.Perm b) : looped account kept s a = looped account kept s b := by
  unfold looped
  rw [sorted_order_free p]

/-- A keyring that is not active takes no entry: its log and its condition stand. -/
theorem taken_inactive (account : Bool) (r : Ring) (l : List Entry) (h : r.cond ≠ .Active) :
    taken account r l = r := by
  induction l with
  | nil => rfl
  | cons e rest ih =>
    simp [taken, h, ih]

/-- Taking entries moves an active keyring's condition only to a stop. -/
theorem taken_cond (account : Bool) (l : List Entry) : ∀ r : Ring,
    (taken account r l).cond = r.cond ∨
      (r.cond = .Active ∧ ∃ suite, (taken account r l).cond = .Unsuited suite) := by
  induction l with
  | nil => intro r; exact .inl rfl
  | cons e rest ih =>
    intro r
    unfold taken
    split
    · exact ih r
    · split
      · exact ih r
      · rename_i ha
        have hr : r.cond = .Active := Classical.not_not.mp ha
        split
        · exact .inl rfl
        · split
          · rcases ih { r with stored := r.stored ++ [e.bytes] } with h | ⟨_, h⟩
            · exact .inl h
            · exact .inr ⟨hr, h⟩
          · rename_i suite _
            exact .inr ⟨hr, suite, by simp [hr, step]⟩
          · exact .inl rfl

/-- The kept log is never replaced: an answer only extends it. -/
theorem taken_extends (account : Bool) (l : List Entry) : ∀ r : Ring,
    ∃ more, (taken account r l).stored = r.stored ++ more := by
  induction l with
  | nil => intro r; exact ⟨[], by simp [taken]⟩
  | cons e rest ih =>
    intro r
    unfold taken
    split
    · exact ih r
    · split
      · exact ih r
      · split
        · exact ⟨[], by simp⟩
        · split
          · obtain ⟨more, h⟩ := ih { r with stored := r.stored ++ [e.bytes] }
            exact ⟨e.bytes :: more, by simp [h]⟩
          · exact ⟨[], by simp⟩
          · exact ⟨[], by simp⟩

/-- An answer leaves the condition its judgement gives, or stops a keyring that judgement left
active. -/
theorem looped_judged (account : Bool) (kept : List Nat) (s : State) (answer : List Entry) :
    (looped account kept s answer).cond =
        after account s (judged account kept (dedup (sorted answer))) ∨
      (after account s (judged account kept (dedup (sorted answer))) = .Active ∧
        ∃ suite, (looped account kept s answer).cond = .Unsuited suite) :=
  taken_cond account _ _

/-- An answer judged apart splits an active keyring and takes no entry of it, one of an
undeclared suite at the kept length and all, wherever in the answer it came. -/
theorem apart_splits (account : Bool) (kept : List Nat) (answer : List Entry)
    (h : judged account kept (dedup (sorted answer)) = some .Apart) :
    looped account kept .Active answer = { stored := kept, cond := .Split } := by
  unfold looped
  rw [h]
  exact taken_inactive _ _ _ (by simp [after, step])

/-- No answer ends a stop, turns it into a split or grows the log it stopped, whatever its
entries and their order. -/
theorem stopped_answered (account : Bool) (kept : List Nat) (suite : Nat) (answer : List Entry) :
    looped account kept (.Unsuited suite) answer = { stored := kept, cond := .Unsuited suite } := by
  unfold looped
  have h : after account (.Unsuited suite) (judged account kept (dedup (sorted answer))) =
      .Unsuited suite := by
    rcases judged_cases account kept (dedup (sorted answer)) with h | h | h <;> rw [h] <;> rfl
  rw [h]
  exact taken_inactive _ _ _ (by simp)

/-- No answer ends an audience's split or grows its log: it ends in its successor
(`Succeeded`). -/
theorem audience_split_answered (kept : List Nat) (answer : List Entry) :
    looped false kept .Split answer = { stored := kept, cond := .Split } := by
  unfold looped
  have h : after false .Split (judged false kept (dedup (sorted answer))) = .Split := by
    rcases judged_cases false kept (dedup (sorted answer)) with h | h | h <;> rw [h] <;> rfl
  rw [h]
  exact taken_inactive _ _ _ (by simp)

/-! ## Past the tip

A kept log of two entries, `[0, 3]`, answered in each order. -/

/-- An entry apart at the first place beside an entry of suite 3 at the length: a split, the
entry of suite 3 never taken. -/
theorem apart_before_stop :
    looped true [0, 3] .Active [⟨0, 9⟩, ⟨2, 10⟩] = { stored := [0, 3], cond := .Split } ∧
    looped true [0, 3] .Active [⟨2, 10⟩, ⟨0, 9⟩] = { stored := [0, 3], cond := .Split } := by
  decide

/-- An entry at the length beside one of suite 3 past it: the entry is pushed and the keyring
stops. -/
theorem pushed_then_stopped :
    looped true [0, 3] .Active [⟨2, 6⟩, ⟨3, 10⟩] = { stored := [0, 3, 6], cond := .Unsuited 3 } ∧
    looped true [0, 3] .Active [⟨3, 10⟩, ⟨2, 6⟩] = { stored := [0, 3, 6], cond := .Unsuited 3 } := by
  decide

/-- The kept tip beside two entries at the length, one of an undeclared suite: the answer agrees,
so it raises no split, and neither entry is taken. -/
theorem twice_taken_neither :
    looped true [0, 3] .Active [⟨1, 3⟩, ⟨2, 6⟩, ⟨2, 1⟩] = { stored := [0, 3], cond := .Active } ∧
    looped true [0, 3] .Active [⟨2, 1⟩, ⟨2, 6⟩, ⟨1, 3⟩] = { stored := [0, 3], cond := .Active } ∧
    looped false [0, 3] .Active [⟨2, 6⟩, ⟨2, 1⟩] = { stored := [0, 3], cond := .Split } := by
  decide

/-- The kept tip beside an entry past a skipped place: apart, so the answer neither agrees nor
takes the entry, and an account's split stands. -/
theorem unrun_splits :
    looped true [0, 3] .Active [⟨1, 3⟩, ⟨3, 6⟩] = { stored := [0, 3], cond := .Split } ∧
    looped true [0, 3] .Split [⟨3, 6⟩, ⟨1, 3⟩] = { stored := [0, 3], cond := .Split } ∧
    looped false [0, 3] .Active [⟨3, 6⟩, ⟨1, 3⟩] = { stored := [0, 3], cond := .Split } := by
  decide

end Condition
end Embedded
