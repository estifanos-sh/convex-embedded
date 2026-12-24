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
  before any entry is taken (`Judged`). So every answer leaves one condition and one log in every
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
* **Pages held ahead** (`ahead_moves_nothing`, `below_dropped`, `tip_serial`,
  `inactive_holds_none`, `split_healed`): a log's later pages are asked at once, page k from
  k·(PAGE−1), so each holds the tip of the page below it (`docs/spec/sync/sealer.yaml, Asked`).
  An active keyring holds them in order of their starts, one a start, and walks them after each
  arrival: a page starting past the kept tip is held and moves neither the log nor the
  condition, so it holds no signer at fault; one starting below it is dropped, a hold the log has
  passed included; one starting at it is taken exactly as the serial answer from the kept tip
  is. The transition that leaves the keyring split or stopped drops every hold, and a keyring
  not active holds none; it takes only a page from its kept tip, as its standing read's answer,
  so an answer that agrees ends an account's split as it does without holds (`Judged`).
* **Order free** (`arrive_drain`, `arrive_comm`): an arrival after a walk is the walk of the holds
  with that page put among them, so two pages of different starts, neither held, leave an active
  ring one ring and one set of holds in either order, whatever it held. A ring not active drops a
  page ahead of its tip, so there the order moves only the turns: its standing read asks again
  from the tip and reaches the same ring a turn later.
* **No wait on a hold** (`tail_alone`): the holds dropped, the same pages answered afresh in order
  of their starts reach the same ring and holds, so a hold only saves turns and nothing waits on
  it.
* **Recipients cut at one version** (`prefix_stands`, `honest_filed`): a `Key`'s recipient pages
  are cut from the members the log adds after the `Key` before it, a prefix no answer rewrites
  (`taken_extends`). They are filed as the sorted union of the pages only once the cuts start at
  the empty cursor and increase, the top page answered done and every lower page, itself or by
  its continuations from its last row, reaches the next cut; two different rows for one member
  are apart. Honest pages so covered file exactly the `Key`'s rows, whatever the cuts, the
  continuations and the order the pages came in: never a false split.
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

/-! ## Pages held ahead -/

/-- A page answered from a place: that start and its entries. -/
abbrev Held := Nat × List Entry

/-- Whether holds are in order of their starts, one a start. -/
def Keyed (held : List Held) : Prop := held.Pairwise fun a b => a.1 < b.1

/-- A hold put in order of its start; a page answered again from a held start replaces it. -/
def put (h : Held) : List Held → List Held
  | [] => [h]
  | x :: xs =>
    if h.1 < x.1 then h :: x :: xs
    else if h.1 = x.1 then h :: xs
    else x :: put h xs

/-- A ring and the pages it holds ahead of its kept tip, in order of their starts. -/
structure Ahead where
  ring : Ring
  held : List Held
deriving DecidableEq, Repr

/-- The holds walked from `r` in order of their starts: one starting below the kept tip is
dropped, one at it is taken as the serial answer from the kept tip is, and the first past it ends
the walk, held with every later one. A keyring left split or stopped holds none. -/
def drain (account : Bool) (r : Ring) : List Held → Ahead
  | [] => ⟨r, []⟩
  | (start, page) :: rest =>
    if r.cond ≠ .Active then ⟨r, []⟩
    else if start + 1 < r.stored.length then drain account r rest
    else if start + 1 = r.stored.length then
      drain account (looped account r.stored r.cond page) rest
    else ⟨r, (start, page) :: rest⟩

/-- A page answered from `start`. An active keyring puts it among its holds and walks them. One
split or stopped holds none and takes only a page from its kept tip, as the standing read's
answer is taken, which ends an account's split when it agrees (`Judged`). -/
def arrive (account : Bool) (p : Ahead) (start : Nat) (page : List Entry) : Ahead :=
  if p.ring.cond = .Active then drain account p.ring (put (start, page) p.held)
  else if start + 1 = p.ring.stored.length then
    ⟨looped account p.ring.stored p.ring.cond page, []⟩
  else ⟨p.ring, []⟩

/-- Pages answered one after another. -/
def arrives (account : Bool) (p : Ahead) (pages : List Held) : Ahead :=
  pages.foldl (fun q h => arrive account q h.1 h.2) p

theorem mem_put {h y : Held} {held : List Held} (hy : y ∈ put h held) : y = h ∨ y ∈ held := by
  induction held with
  | nil => simpa [put] using hy
  | cons x xs ih =>
    simp only [put] at hy
    split at hy
    · simpa using hy
    · split at hy
      · simp only [List.mem_cons] at hy
        rcases hy with hy | hy
        · exact .inl hy
        · exact .inr (List.mem_cons_of_mem _ hy)
      · simp only [List.mem_cons] at hy
        rcases hy with hy | hy
        · exact .inr (hy ▸ List.mem_cons_self)
        · rcases ih hy with hy | hy
          · exact .inl hy
          · exact .inr (List.mem_cons_of_mem _ hy)

theorem put_keyed (h : Held) {held : List Held} (hk : Keyed held) : Keyed (put h held) := by
  induction held with
  | nil => simp [put, Keyed]
  | cons x xs ih =>
    unfold Keyed at hk
    rw [List.pairwise_cons] at hk
    simp only [put]
    split
    · rename_i hl
      unfold Keyed
      rw [List.pairwise_cons, List.pairwise_cons]
      refine ⟨?_, hk⟩
      intro y hy
      rcases List.mem_cons.mp hy with hy | hy
      · rw [hy]; exact hl
      · exact Nat.lt_trans hl (hk.1 y hy)
    · split
      · rename_i _ he
        unfold Keyed
        rw [List.pairwise_cons]
        exact ⟨fun y hy => he ▸ hk.1 y hy, hk.2⟩
      · rename_i hl he
        unfold Keyed
        rw [List.pairwise_cons]
        refine ⟨?_, ih hk.2⟩
        intro y hy
        rcases mem_put hy with hy | hy
        · rw [hy]; omega
        · exact hk.1 y hy

/-- Two holds of different starts put in either order make one list. -/
theorem put_comm {a b : Held} (hab : a.1 ≠ b.1) (held : List Held) :
    put a (put b held) = put b (put a held) := by
  induction held with
  | nil =>
    rcases Nat.lt_or_gt_of_ne hab with h | h
    · simp [put, h, Nat.not_lt.mpr (Nat.le_of_lt h)] <;> omega
    · simp [put, h, Nat.not_lt.mpr (Nat.le_of_lt h)] <;> omega
  | cons x xs ih =>
    rcases Nat.lt_trichotomy a.1 x.1 with ha | ha | ha <;>
    rcases Nat.lt_trichotomy b.1 x.1 with hb | hb | hb
    all_goals first
      | omega
      | (rcases Nat.lt_or_gt_of_ne hab with h | h <;>
          simp [put, ha, hb, h, Nat.ne_of_gt, Nat.not_lt.mpr, Nat.le_of_lt, ih] <;> omega)

theorem put_head {h : Held} {held : List Held} (hl : ∀ y ∈ held, h.1 < y.1) :
    put h held = h :: held := by
  cases held with
  | nil => rfl
  | cons x xs => simp [put, hl x List.mem_cons_self]

theorem put_last {h : Held} {held : List Held} (hl : ∀ y ∈ held, y.1 < h.1) :
    put h held = held ++ [h] := by
  induction held with
  | nil => rfl
  | cons x xs ih =>
    have hx := hl x List.mem_cons_self
    simp only [put, Nat.not_lt.mpr (Nat.le_of_lt hx), Nat.ne_of_gt hx, ite_false,
      List.cons_append, List.cons.injEq, true_and]
    exact ih fun y hy => hl y (List.mem_cons_of_mem _ hy)

/-- Holds put in order of their starts rebuild themselves. -/
theorem put_all (acc held : List Held) (hk : Keyed (acc ++ held)) :
    held.foldl (fun l h => put h l) acc = acc ++ held := by
  induction held generalizing acc with
  | nil => simp
  | cons x xs ih =>
    have hx : ∀ y ∈ acc, y.1 < x.1 := fun y hy =>
      (List.pairwise_append.mp hk).2.2 y hy x List.mem_cons_self
    simp only [List.foldl_cons, put_last hx]
    rw [ih (acc ++ [x]) (by simpa using hk)]
    simp

theorem drain_inactive_eq (account : Bool) (r : Ring) (held : List Held)
    (h : r.cond ≠ .Active) : drain account r held = ⟨r, []⟩ := by
  cases held with
  | nil => rfl
  | cons x xs => obtain ⟨start, page⟩ := x; simp [drain, h]

theorem drain_ahead (account : Bool) (r : Ring) (held : List Held) (ha : r.cond = .Active)
    (hl : ∀ y ∈ held, r.stored.length < y.1 + 1) : drain account r held = ⟨r, held⟩ := by
  cases held with
  | nil => rfl
  | cons x xs =>
    obtain ⟨start, page⟩ := x
    have h := hl (start, page) List.mem_cons_self
    have h₁ : ¬start + 1 < r.stored.length := by simp only at h; omega
    have h₂ : ¬start + 1 = r.stored.length := by simp only at h; omega
    simp [drain, ha, h₁, h₂]

theorem looped_extends (account : Bool) (kept : List Nat) (s : State) (page : List Entry) :
    ∃ more, (looped account kept s page).stored = kept ++ more :=
  taken_extends account _ _

/-- An answer that splits an active keyring takes none of its entries. -/
theorem looped_split_kept (account : Bool) (kept : List Nat) (page : List Entry)
    (h : (looped account kept .Active page).cond = .Split) :
    (looped account kept .Active page).stored = kept := by
  unfold looped at h ⊢
  rcases judged_cases account kept (dedup (sorted page)) with hj | hj | hj <;> rw [hj] at h ⊢
  · rcases taken_cond account (dedup (sorted page))
        { stored := kept, cond := after account .Active (some .Agreed) } with hc | ⟨_, _, hc⟩
    · rw [hc] at h; simp [after, step] at h
    · rw [hc] at h; cases h
  · rw [taken_inactive _ _ _ (by simp [after, step])]
  · rcases taken_cond account (dedup (sorted page))
        { stored := kept, cond := after account .Active none } with hc | ⟨_, _, hc⟩
    · rw [hc] at h; simp [after] at h
    · rw [hc] at h; cases h

/-- A page arriving after a walk is walked with the holds it found: the walk and the arrival
commute, whatever the holds and the ring, so long as a split ring's kept tip is not its start. -/
theorem arrive_drain (account : Bool) (b : Nat) (pg : List Entry) :
    ∀ (held : List Held) (r : Ring), Keyed held → b ∉ held.map (·.1) →
      (r.cond = .Split → b + 1 ≠ r.stored.length) →
      arrive account (drain account r held) b pg = drain account r (put (b, pg) held) := by
  intro held
  induction held with
  | nil =>
    intro r _ _ hs
    by_cases ha : r.cond = .Active
    · simp [drain, arrive, ha]
    · rw [drain_inactive_eq _ _ _ ha, drain_inactive_eq _ _ _ ha]
      simp only [arrive, ha, ↓reduceIte]
      by_cases ht : b + 1 = r.stored.length
      · simp only [ht, ite_true, Ahead.mk.injEq, and_true]
        obtain ⟨stored, cond⟩ := r
        cases cond with
        | Active => exact absurd rfl ha
        | Split => exact absurd ht (hs rfl)
        | Unsuited suite => exact stopped_answered _ _ _ _
      · simp [ht]
  | cons x rest ih =>
    intro r hk hb hs
    obtain ⟨s, px⟩ := x
    unfold Keyed at hk
    rw [List.pairwise_cons] at hk
    have hbs : b ≠ s := fun h => hb (by simp [h])
    have hbr : b ∉ rest.map (·.1) := fun h => hb (List.mem_cons_of_mem _ h)
    have hput : put (b, pg) ((s, px) :: rest) =
        if b < s then (b, pg) :: (s, px) :: rest else (s, px) :: put (b, pg) rest := by
      by_cases hl : b < s
      · simp [put, hl]
      · simp [put, hl, hbs]
    have hsmall : b < s → put (b, pg) rest = (b, pg) :: rest := fun hl =>
      put_head fun y hy => Nat.lt_trans hl (hk.1 y hy)
    by_cases ha : r.cond = .Active
    · by_cases h₁ : s + 1 < r.stored.length
      · have hd : drain account r ((s, px) :: rest) = drain account r rest := by
          simp [drain, ha, h₁]
        rw [hd, ih r hk.2 hbr hs, hput]
        by_cases hl : b < s
        · simp only [hl, ↓reduceIte, hsmall hl]
          simp [drain, ha, h₁, show b + 1 < r.stored.length by omega]
        · simp [hl, drain, ha, h₁]
      · by_cases h₂ : s + 1 = r.stored.length
        · have hd : drain account r ((s, px) :: rest) =
              drain account (looped account r.stored r.cond px) rest := by
            simp [drain, ha, h₂]
          obtain ⟨more, hm⟩ := looped_extends account r.stored r.cond px
          have hs' : (looped account r.stored r.cond px).cond = .Split →
              b + 1 ≠ (looped account r.stored r.cond px).stored.length := by
            intro hsp
            rw [ha] at hsp ⊢
            rw [looped_split_kept _ _ _ hsp]
            omega
          rw [hd, ih _ hk.2 hbr hs', hput]
          by_cases hl : b < s
          · simp only [hl, ↓reduceIte, hsmall hl]
            have hlen : b + 1 < (looped account r.stored r.cond px).stored.length := by
              rw [hm, List.length_append]; omega
            have hdrop : drain account r ((b, pg) :: (s, px) :: rest) =
                drain account (looped account r.stored r.cond px) rest := by
              simp [drain, ha, show b + 1 < r.stored.length by omega, h₂]
            rw [hdrop]
            by_cases ha' : (looped account r.stored r.cond px).cond = .Active
            · simp [drain, ha', hlen]
            · rw [drain_inactive_eq _ _ _ ha', drain_inactive_eq _ _ _ ha']
          · simp only [hl, ↓reduceIte]
            simp [drain, ha, h₂]
        · have hd : drain account r ((s, px) :: rest) = ⟨r, (s, px) :: rest⟩ := by
            simp [drain, ha, h₁, h₂]
          rw [hd]
          simp [arrive, ha]
    · rw [drain_inactive_eq _ _ _ ha]
      have hne : put (b, pg) ((s, px) :: rest) ≠ [] := by
        rw [hput]; split <;> simp
      obtain ⟨y, ys, hy⟩ := List.exists_cons_of_ne_nil hne
      rw [hy, drain_inactive_eq _ _ _ ha]
      simp only [arrive, ha, ite_false]
      by_cases ht : b + 1 = r.stored.length
      · simp only [ht, ite_true, Ahead.mk.injEq, and_true]
        obtain ⟨stored, cond⟩ := r
        cases cond with
        | Active => exact absurd rfl ha
        | Split => exact absurd ht (hs rfl)
        | Unsuited suite => exact stopped_answered _ _ _ _
      · simp [ht]

/-- A page held ahead moves neither the log nor the condition. -/
theorem ahead_moves_nothing (account : Bool) (p : Ahead) (start : Nat) (page : List Entry)
    (ha : p.ring.cond = .Active) (hl : ∀ y ∈ p.held, p.ring.stored.length < y.1 + 1)
    (h : p.ring.stored.length < start + 1) :
    (arrive account p start page).ring = p.ring := by
  simp only [arrive, ha, ite_true]
  rw [drain_ahead _ _ _ ha]
  intro y hy
  rcases mem_put hy with hy | hy
  · rw [hy]; exact h
  · exact hl y hy

/-- A page starting below the kept tip is dropped. -/
theorem below_dropped (account : Bool) (p : Ahead) (start : Nat) (page : List Entry)
    (ha : p.ring.cond = .Active) (hl : ∀ y ∈ p.held, p.ring.stored.length < y.1 + 1)
    (h : start + 1 < p.ring.stored.length) :
    arrive account p start page = p := by
  have hp : put (start, page) p.held = (start, page) :: p.held :=
    put_head fun y hy => by have := hl y hy; simp only at this ⊢; omega
  simp only [arrive, ha, ite_true, hp]
  simp only [drain, ha, ne_eq, not_true_eq_false, ite_false, h, ite_true]
  rw [drain_ahead _ _ _ ha hl]

/-- A page starting at the kept tip, nothing held, is taken as the serial answer is. -/
theorem tip_serial (account : Bool) (r : Ring) (page : List Entry) (ha : r.cond = .Active)
    (h : 0 < r.stored.length) :
    arrive account { ring := r, held := [] } (r.stored.length - 1) page =
      { ring := looped account r.stored r.cond page, held := [] } := by
  have h₂ : r.stored.length - 1 + 1 = r.stored.length := by omega
  simp [arrive, ha, put, drain, h₂]

/-- A keyring left split or stopped holds no page. -/
theorem drain_inactive (account : Bool) (held : List Held) : ∀ r : Ring,
    (drain account r held).ring.cond ≠ .Active → (drain account r held).held = [] := by
  induction held with
  | nil => intro r _; rfl
  | cons x rest ih =>
    intro r h
    obtain ⟨s, page⟩ := x
    by_cases ha : r.cond = .Active
    · by_cases h₁ : s + 1 < r.stored.length
      · have hd : drain account r ((s, page) :: rest) = drain account r rest := by
          simp [drain, ha, h₁]
        rw [hd] at h ⊢
        exact ih r h
      · by_cases h₂ : s + 1 = r.stored.length
        · have hd : drain account r ((s, page) :: rest) =
              drain account (looped account r.stored r.cond page) rest := by
            simp [drain, ha, h₂]
          rw [hd] at h ⊢
          exact ih _ h
        · simp [drain, ha, h₁, h₂] at h
    · simp [drain, ha]

theorem inactive_holds_none (account : Bool) (p : Ahead) (start : Nat) (page : List Entry)
    (h : (arrive account p start page).ring.cond ≠ .Active) :
    (arrive account p start page).held = [] := by
  unfold arrive at h ⊢
  split
  · rename_i ha; simp only [ha, ↓reduceIte] at h; exact drain_inactive _ _ _ h
  · split <;> rfl

/-- A split account log is taken, at its kept tip, by an answer that agrees exactly as an active
one is: its split ends (`Judged`), the page from the tip its standing read. -/
theorem split_healed (p : Ahead) (start : Nat) (page : List Entry) (hs : p.ring.cond = .Split)
    (ht : start + 1 = p.ring.stored.length)
    (hj : judged true p.ring.stored (dedup (sorted page)) = some .Agreed) :
    arrive true p start page =
      { ring := looped true p.ring.stored .Active page, held := [] } := by
  simp only [arrive, hs, ht, ite_true, reduceCtorEq, ite_false, Ahead.mk.injEq, and_true]
  unfold looped
  rw [hj]
  rfl

/-- Two pages of different starts, neither held, leave one ring and one set of holds in either
order of arrival, whatever the ring holds. -/
theorem arrive_comm (account : Bool) (p : Ahead) (ha : p.ring.cond = .Active)
    (hk : Keyed p.held) (s t : Nat) (P Q : List Entry) (hst : s ≠ t)
    (hs : s ∉ p.held.map (·.1)) (ht : t ∉ p.held.map (·.1)) :
    arrive account (arrive account p s P) t Q = arrive account (arrive account p t Q) s P := by
  have hn : ∀ (u v : Nat) (U : List Entry), u ≠ v → u ∉ p.held.map (·.1) →
      u ∉ (put (v, U) p.held).map (·.1) := by
    intro u v U huv hu hm
    obtain ⟨y, hy, hyu⟩ := List.mem_map.mp hm
    rcases mem_put hy with hy | hy
    · rw [hy] at hyu; exact huv hyu.symm
    · exact hu (List.mem_map.mpr ⟨y, hy, hyu⟩)
  have hsp : p.ring.cond = .Split → False := fun h => by rw [ha] at h; cases h
  have hp : ∀ (u : Nat) (U : List Entry),
      arrive account p u U = drain account p.ring (put (u, U) p.held) := fun u U => by
    simp [arrive, ha]
  rw [hp s P, hp t Q,
    arrive_drain _ _ _ _ _ (put_keyed _ hk) (hn t s P (Ne.symm hst) ht) (fun h => (hsp h).elim),
    arrive_drain _ _ _ _ _ (put_keyed _ hk) (hn s t Q hst hs) (fun h => (hsp h).elim),
    put_comm (by exact Ne.symm hst)]

/-- The holds dropped, the pages answered afresh in order of their starts reach the same ring
and the same holds: a hold only saves turns, and nothing waits on it. -/
theorem tail_alone (account : Bool) (p : Ahead) (ha : p.ring.cond = .Active)
    (hk : Keyed p.held) (t : Nat) (page : List Entry) :
    arrives account { ring := p.ring, held := [] } (put (t, page) p.held) =
      arrive account p t page := by
  have walk : ∀ (pages acc : List Held), Keyed (acc ++ pages) →
      arrives account (drain account p.ring acc) pages =
        drain account p.ring (pages.foldl (fun l h => put h l) acc) := by
    intro pages
    induction pages with
    | nil => intro acc _; rfl
    | cons h rest ih =>
      intro acc hk'
      have hacc : Keyed acc := (List.pairwise_append.mp hk').1
      have hh : h.1 ∉ acc.map (·.1) := by
        intro hm
        obtain ⟨y, hy, hyh⟩ := List.mem_map.mp hm
        have := (List.pairwise_append.mp hk').2.2 y hy h List.mem_cons_self
        omega
      have hl : ∀ y ∈ acc, y.1 < h.1 := fun y hy =>
        (List.pairwise_append.mp hk').2.2 y hy h List.mem_cons_self
      simp only [arrives, List.foldl_cons] at ih ⊢
      rw [arrive_drain _ _ _ _ _ hacc hh (fun hs => by rw [ha] at hs; cases hs)]
      rw [put_last hl]
      exact ih (acc ++ [h]) (by simpa using hk')
  have hk' : Keyed ([] ++ put (t, page) p.held) := by simpa using put_keyed (t, page) hk
  rw [show ({ ring := p.ring, held := [] } : Ahead) = drain account p.ring [] from rfl,
    walk _ [] hk', put_all [] _ hk']
  simp [arrive, ha]

-- A kept log of two entries and its next pages, cut from the kept tip, in each order: one ring
-- and no hold the log has passed.
#guard
  let kept : Ahead := { ring := { stored := [0, 3], cond := .Active }, held := [] }
  let a : List Entry := [⟨1, 3⟩, ⟨2, 6⟩, ⟨3, 9⟩, ⟨4, 12⟩]
  let b : List Entry := [⟨2, 6⟩, ⟨3, 9⟩]
  [true, false].all fun account =>
    arrive account (arrive account kept 2 b) 1 a == arrive account (arrive account kept 1 a) 2 b &&
    arrive account (arrive account kept 1 a) 2 b ==
      { ring := { stored := [0, 3, 6, 9, 12], cond := .Active }, held := [] }
-- The page below a held one skips a place: the keyring splits and drops the held page.
#guard
  let kept : Ahead := { ring := { stored := [0, 3], cond := .Active }, held := [] }
  [true, false].all fun account =>
    arrive account (arrive account kept 3 [⟨3, 9⟩, ⟨4, 12⟩]) 1 [⟨1, 3⟩, ⟨3, 9⟩] ==
      { ring := { stored := [0, 3], cond := .Split }, held := [] }
-- A split account log, two pages answered in each order: the page ahead dropped while split, the
-- standing read's next answer from the new tip reaches the same ring.
#guard
  let split : Ahead := { ring := { stored := [0, 3], cond := .Split }, held := [] }
  let a : List Entry := [⟨1, 3⟩, ⟨2, 6⟩]
  let b : List Entry := [⟨2, 6⟩, ⟨3, 9⟩]
  let whole : Ahead := { ring := { stored := [0, 3, 6, 9], cond := .Active }, held := [] }
  arrive true (arrive true split 1 a) 2 b == whole &&
    arrive true (arrive true split 2 b) 1 a ==
      { ring := { stored := [0, 3, 6], cond := .Active }, held := [] } &&
    arrive true (arrive true (arrive true split 2 b) 1 a) 2 b == whole
-- A split account log's standing read answers in agreement: active, the entry taken.
#guard arrive true { ring := { stored := [0, 3], cond := .Split }, held := [] } 1
    [⟨1, 3⟩, ⟨2, 6⟩] = { ring := { stored := [0, 3, 6], cond := .Active }, held := [] }

/-! ## Recipients cut at one version -/

/-- The members a `Key` at place `k` is wrapped to are read from the log before it; no answer
rewrites that prefix, so the recipient pages cut from it stay cut. -/
theorem prefix_stands (account : Bool) (r : Ring) (l : List Entry) (k : Nat)
    (hk : k ≤ r.stored.length) : (taken account r l).stored.take k = r.stored.take k := by
  obtain ⟨more, h⟩ := taken_extends account l r
  rw [h, List.take_append_of_le_length hk]

/-- A recipient row: its member, and everything else it carries (its kind and recipient) as one
value, so two rows are compared whole. Member 0 stands for the empty cursor, below every
member. -/
abbrev Row := Nat × Nat

/-- The order rows are filed in: by member, then by the rest of the row. -/
def rowLe (a b : Row) : Bool := decide (a.1 < b.1) || (a.1 == b.1 && decide (a.2 ≤ b.2))

/-- One of each row a list in order holds twice. -/
def dedupRows : List Row → List Row
  | a :: b :: rest => if a = b then dedupRows (b :: rest) else a :: dedupRows (b :: rest)
  | l => l

/-- The rows of every page, in order whatever order the pages came in, one of each row. -/
def union (pages : List (List Row)) : List Row := dedupRows (pages.flatten.mergeSort rowLe)

/-- Two different rows for one member. -/
def conflict : List Row → Bool
  | a :: b :: rest => a.1 == b.1 || conflict (b :: rest)
  | _ => false

/-- A page answered from a cursor: its rows and whether it reached the last filed member. -/
structure Page where
  after : Nat
  rows : List Row
  done : Bool
deriving DecidableEq, Repr

/-- Whether the page from `c`, or the continuations from its last row, are done or reach `d`. -/
def reaches (pages : List Page) : Nat → Nat → Option Nat → Bool
  | 0, _, _ => false
  | n + 1, c, d =>
    pages.any fun p => p.after == c &&
      (p.done || match p.rows.getLast?, d with
        | some (m, _), some d => d ≤ m || (c < m && reaches pages n m (some d))
        | some (m, _), none => c < m && reaches pages n m none
        | none, _ => false)

/-- Whether the pages from `c` and from each later cut, every cut past the one before it, reach
the next cut, the last one done. -/
def spans (pages : List Page) (n : Nat) : Nat → List Nat → Bool
  | c, [] => reaches pages n c none
  | c, d :: ds => decide (c < d) && reaches pages n c (some d) && spans pages n d ds

/-- Whether the pages cover every filed row: cut from the empty cursor, each cut past the one
before it, each page or its continuations reaching the next cut and the top page done. -/
def covered (cuts : List Nat) (pages : List Page) : Bool :=
  match cuts with
  | 0 :: ds => spans pages (pages.length + 1) 0 ds
  | _ => false

/-- The rows filed for the `Key`: the union once covered and free of conflict; a conflict is
apart. -/
def filed (cuts : List Nat) (pages : List Page) : Option (Option (List Row)) :=
  let rows := union (pages.map (·.rows))
  if conflict rows then some none
  else if covered cuts pages then some (some rows) else none

/-- What an honest deployment answers a page from `after`, two rows a page. -/
def answered (rows : List Row) (after : Nat) : Page :=
  let rest := rows.filter (after < ·.1)
  { after, rows := rest.take 2, done := rest.length ≤ 2 }

theorem rowLe_trans (a b c : Row) (h₁ : rowLe a b = true) (h₂ : rowLe b c = true) :
    rowLe a c = true := by
  simp only [rowLe, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq] at *
  omega

theorem rowLe_total (a b : Row) : (rowLe a b || rowLe b a) = true := by
  simp only [rowLe, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
  omega

theorem rowLe_antisymm {a b : Row} (h₁ : rowLe a b = true) (h₂ : rowLe b a = true) : a = b := by
  obtain ⟨a₁, a₂⟩ := a
  obtain ⟨b₁, b₂⟩ := b
  simp only [rowLe, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq,
    Prod.mk.injEq] at *
  omega

theorem mem_dedupRows : ∀ (l : List Row) (x : Row), x ∈ dedupRows l ↔ x ∈ l
  | [], _ => by simp [dedupRows]
  | [_], _ => by simp [dedupRows]
  | a :: b :: rest, x => by
    have ih := mem_dedupRows (b :: rest) x
    by_cases h : a = b
    · subst h; simp only [dedupRows, ite_true, ih]; simp
    · simp only [dedupRows, h, ite_false, List.mem_cons, ih]

/-- Rows in order, one of each row twice held, are strictly in order. -/
theorem dedupRows_strict : ∀ l : List Row, l.Pairwise (fun a b => rowLe a b = true) →
    (dedupRows l).Pairwise (fun a b => rowLe a b = true ∧ a ≠ b)
  | [], _ => by simp [dedupRows]
  | [_], _ => by simp [dedupRows]
  | a :: b :: rest, hp => by
    have ih := dedupRows_strict (b :: rest) (List.pairwise_cons.mp hp).2
    by_cases h : a = b
    · simp only [dedupRows, h, ite_true]; exact h ▸ ih
    · simp only [dedupRows, h, ite_false]
      rw [List.pairwise_cons]
      refine ⟨?_, ih⟩
      intro y hy
      have hy := (mem_dedupRows _ y).mp hy
      have hay := (List.pairwise_cons.mp hp).1 y hy
      refine ⟨hay, fun hay' => h ?_⟩
      subst hay'
      rcases List.mem_cons.mp hy with hb | hb
      · exact hb ▸ rfl
      · have hab := (List.pairwise_cons.mp hp).1 b List.mem_cons_self
        have hby := (List.pairwise_cons.mp (List.pairwise_cons.mp hp).2).1 a hb
        exact rowLe_antisymm hab hby

/-- Two lists strictly in order holding the same rows are one list. -/
theorem strict_eq {l₁ l₂ : List Row} (h₁ : l₁.Pairwise (fun a b => rowLe a b = true ∧ a ≠ b))
    (h₂ : l₂.Pairwise (fun a b => rowLe a b = true ∧ a ≠ b)) (hm : ∀ x, x ∈ l₁ ↔ x ∈ l₂) :
    l₁ = l₂ :=
  List.Perm.eq_of_pairwise
    (fun _ _ _ _ hab hba => absurd (rowLe_antisymm hab.1 hba.1) hab.2) h₁ h₂
    ((List.perm_ext_iff_of_nodup (h₁.imp fun h => h.2) (h₂.imp fun h => h.2)).mpr hm)

theorem conflict_free : ∀ rows : List Row, rows.Pairwise (fun a b => a.1 < b.1) →
    conflict rows = false
  | [], _ => rfl
  | [_], _ => rfl
  | a :: b :: rest, hp => by
    have hab := (List.pairwise_cons.mp hp).1 b List.mem_cons_self
    simp only [conflict, Bool.or_eq_false_iff, beq_eq_false_iff_ne, ne_eq]
    exact ⟨by omega, conflict_free (b :: rest) (List.pairwise_cons.mp hp).2⟩

/-- A row no further in order than the last a prefix holds is in that prefix. -/
theorem in_take {l : List Row} (hp : l.Pairwise (fun a b => a.1 < b.1)) {r y : Row} (k : Nat)
    (hr : r ∈ l) (hy : (l.take k).getLast? = some y) (hry : r.1 ≤ y.1) : r ∈ l.take k := by
  have hsplit : (l.take k ++ l.drop k).Pairwise (fun a b => a.1 < b.1) := by
    rw [List.take_append_drop]; exact hp
  rw [← List.take_append_drop k l] at hr
  rcases List.mem_append.mp hr with hr | hr
  · exact hr
  · have := (List.pairwise_append.mp hsplit).2.2 y (List.mem_of_getLast? hy) r hr
    omega

/-- Honest pages that reach a cut, themselves or by their continuations, hold every row between
the cursor and the cut. -/
theorem reaches_cover (rows : List Row) (hs : rows.Pairwise (fun a b => a.1 < b.1))
    (pages : List Page) (hh : ∀ p ∈ pages, ∃ c, p = answered rows c) :
    ∀ n c d, reaches pages n c d = true → ∀ r ∈ rows, c < r.1 →
      (∀ e, d = some e → r.1 ≤ e) → ∃ p ∈ pages, r ∈ p.rows := by
  intro n
  induction n with
  | zero => intro c d h; simp [reaches] at h
  | succ n ih =>
    intro c d h r hr hc hd
    simp only [reaches, List.any_eq_true, Bool.and_eq_true, beq_iff_eq] at h
    obtain ⟨p, hp, hpc, hcase⟩ := h
    obtain ⟨c', rfl⟩ := hh p hp
    simp only [answered] at hpc hcase
    subst hpc
    have hrest : r ∈ rows.filter (c' < ·.1) := List.mem_filter.mpr ⟨hr, by simpa using hc⟩
    have hps : (rows.filter (c' < ·.1)).Pairwise (fun a b => a.1 < b.1) := hs.filter _
    have mine : r ∈ (answered rows c').rows → ∃ p ∈ pages, r ∈ p.rows := fun h => ⟨_, hp, h⟩
    simp only [answered] at mine
    simp only [Bool.or_eq_true, decide_eq_true_eq] at hcase
    rcases hcase with hdone | hcase
    · exact mine (by rwa [List.take_of_length_le hdone])
    · revert hcase
      cases hl : ((rows.filter (c' < ·.1)).take 2).getLast? with
      | none => cases d <;> simp
      | some y =>
        obtain ⟨m, v⟩ := y
        by_cases hrm : r.1 ≤ m
        · intro _; exact mine (in_take hps 2 hrest hl hrm)
        · cases d with
          | some e =>
            simp only [Bool.or_eq_true, decide_eq_true_eq, Bool.and_eq_true]
            intro hcase
            rcases hcase with hem | ⟨_, hn⟩
            · exact absurd (Nat.le_trans (hd e rfl) hem) hrm
            · exact ih m (some e) hn r hr (by omega) hd
          | none =>
            simp only [Bool.and_eq_true, decide_eq_true_eq]
            intro ⟨_, hn⟩
            exact ih m none hn r hr (by omega) hd

theorem spans_cover (rows : List Row) (hs : rows.Pairwise (fun a b => a.1 < b.1))
    (pages : List Page) (hh : ∀ p ∈ pages, ∃ c, p = answered rows c) (n : Nat) :
    ∀ ds c, spans pages n c ds = true → ∀ r ∈ rows, c < r.1 → ∃ p ∈ pages, r ∈ p.rows := by
  intro ds
  induction ds with
  | nil => intro c h r hr hc; exact reaches_cover rows hs pages hh n c none h r hr hc (by simp)
  | cons d ds ih =>
    intro c h r hr hc
    simp only [spans, Bool.and_eq_true, decide_eq_true_eq] at h
    obtain ⟨⟨_, hreach⟩, hrest⟩ := h
    by_cases hrd : r.1 ≤ d
    · exact reaches_cover rows hs pages hh n c (some d) hreach r hr hc (by simp [hrd])
    · exact ih d hrest r hr (by omega)

/-- Never a false split: honest pages, cut from the empty cursor at any increasing cuts and
continued from any short page, in any order and any number, once covered file exactly the
`Key`'s rows. -/
theorem honest_filed (rows : List Row) (hs : rows.Pairwise (fun a b => a.1 < b.1))
    (hpos : ∀ r ∈ rows, 0 < r.1) (cuts : List Nat) (pages : List Page)
    (hh : ∀ p ∈ pages, ∃ c, p = answered rows c) (hc : covered cuts pages = true) :
    filed cuts pages = some (some rows) := by
  have hspan : ∃ ds, spans pages (pages.length + 1) 0 ds = true := by
    unfold covered at hc
    split at hc
    · exact ⟨_, hc⟩
    · cases hc
  obtain ⟨ds, hspan⟩ := hspan
  have hunion : union (pages.map (·.rows)) = rows := by
    apply strict_eq
    · exact dedupRows_strict _ (List.pairwise_mergeSort rowLe_trans rowLe_total _)
    · exact hs.imp fun h => ⟨by simp [rowLe, h], fun he => by rw [he] at h; omega⟩
    · intro x
      simp only [union, mem_dedupRows, List.mem_mergeSort, List.mem_flatten, List.mem_map]
      constructor
      · rintro ⟨_, ⟨p, hp, rfl⟩, hx⟩
        obtain ⟨c, rfl⟩ := hh p hp
        exact (List.mem_filter.mp (List.mem_of_mem_take hx)).1
      · intro hx
        obtain ⟨p, hp, hxp⟩ :=
          spans_cover rows hs pages hh _ ds 0 hspan x hx (hpos x hx)
        exact ⟨_, ⟨p, hp, rfl⟩, hxp⟩
  simp only [filed, hunion, conflict_free rows hs, hc]
  rfl

def filedRows : List Row := [(1, 10), (2, 20), (3, 30), (4, 40), (5, 50)]

-- Cut at the boundaries or at others, in either order, overlapping or not, the honest pages file
-- the same rows; a page short of the next cut files nothing yet, nor do cuts that miss the empty
-- cursor.
#guard filed [0, 2, 4] ([0, 2, 4].map (answered filedRows)) = some (some filedRows)
#guard filed [0, 2, 4] ([4, 0, 2].map (answered filedRows)) = some (some filedRows)
#guard filed [0, 1, 3] ([0, 1, 3].map (answered filedRows)) = some (some filedRows)
#guard filed [0, 1, 4] ([0, 1, 4].map (answered filedRows)) = none
#guard filed [2, 4] ([2, 4].map (answered filedRows)) = none
-- A cut past the end of the page below leaves that page short: nothing is filed until its
-- continuation from its last row answers.
#guard filed [0, 3] ([0, 3].map (answered filedRows)) = none
#guard filed [0, 3] ([0, 3, 2].map (answered filedRows)) = some (some filedRows)
-- A page serving another row for a filed member is apart, whichever page came first.
#guard
  let forged : Page := { after := 2, rows := [(3, 31), (4, 40)], done := false }
  filed [0, 2, 4] [answered filedRows 0, forged, answered filedRows 2,
      answered filedRows 4] = some none &&
    filed [0, 2, 4] [answered filedRows 4, answered filedRows 2, forged,
      answered filedRows 0] = some none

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
