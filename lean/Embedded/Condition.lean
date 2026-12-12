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
* **An answer judged whole** (`judged_order_free`, `looped_judged`, `looped_order_free`): the
  input an answer is to the condition, judged against the kept log (`Added`), is one in every
  order of its entries, and the loop that takes the entries one by one comes to that input's
  state whenever every entry lies at or below the kept tip. A stopped keyring's answer leaves it
  stopped and an audience's split stands past any answer, entries past the tip and all
  (`stopped_answered`, `audience_split_answered`).
* **Past the tip** (`stop_before_apart`): the loop is not order-free once an answer holds an
  entry past the kept tip beside one apart below it. An entry of an undeclared suite at the kept
  length, taken first, stops the keyring and ends the loop before the entry apart is met; taken
  after it, the keyring is split.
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

/-- An entry's bytes by name, as a push of them reads: an entry of a declared suite, one of an
undeclared suite, or bytes that are no entry. -/
inductive Bytes where
  | entry (name : Nat)
  | later (suite : Nat) (name : Nat)
  | unread (name : Nat)
deriving DecidableEq, Repr

/-- An entry an answer holds: its place in the log and its bytes. -/
structure Entry where
  place : Nat
  bytes : Bytes
deriving DecidableEq, Repr

/-- Whether the kept log holds the entry's bytes at its place. -/
def holds (kept : List Bytes) (e : Entry) : Bool := kept[e.place]? == some e.bytes

/-- Whether the answer holds the kept tip at the kept length. -/
def agrees (kept : List Bytes) (answer : List Entry) : Bool :=
  answer.any fun e => e.place + 1 == kept.length && holds kept e

/-- Whether the answer holds, at a kept place, an entry the kept log does not. -/
def parts (kept : List Bytes) (answer : List Entry) : Bool :=
  answer.any fun e => decide (e.place < kept.length) && !holds kept e

/-- The input an answer is to the condition, judged whole against the kept log. -/
def judged (account : Bool) (kept : List Bytes) (answer : List Entry) : Option Input :=
  if account && agrees kept answer then some .Agreed
  else if parts kept answer then some .Apart
  else none

def after (account : Bool) (s : State) : Option Input → State
  | none => s
  | some i => step account s i

theorem any_perm {α : Type} {f : α → Bool} {a b : List α} (p : a.Perm b) : a.any f = b.any f := by
  rw [Bool.eq_iff_iff]
  simp only [List.any_eq_true]
  constructor
  · rintro ⟨x, hx, hf⟩; exact ⟨x, p.mem_iff.mp hx, hf⟩
  · rintro ⟨x, hx, hf⟩; exact ⟨x, p.mem_iff.mpr hx, hf⟩

/-- An answer is judged whole: every order of its entries is one input. -/
theorem judged_order_free (account : Bool) (kept : List Bytes) {a b : List Entry}
    (p : a.Perm b) : judged account kept a = judged account kept b := by
  unfold judged agrees parts
  rw [any_perm p, any_perm p]

/-- A ring as one answer's loop holds it: the entries stored, the condition, and whether the loop
ended before its entries did. -/
structure Ring where
  stored : List Bytes
  cond : State
  ended : Bool
deriving DecidableEq, Repr

/-- One entry of an answer taken, as `entries_answered` takes it. -/
def take (account agreed : Bool) (r : Ring) (e : Entry) : Ring :=
  if r.ended then r
  else if e.place < r.stored.length then
    if !agreed && !holds r.stored e then { r with cond := step account r.cond .Apart } else r
  else
    match r.cond with
    | .Split => r
    | _ =>
      if e.place ≠ r.stored.length then r
      else
        match e.bytes with
        | .entry _ => { r with stored := r.stored ++ [e.bytes] }
        | .later suite _ => { r with cond := step account r.cond (.Stopped suite), ended := true }
        | .unread _ => { r with ended := true }

/-- An answer taken entry by entry, in the order it holds them. -/
def looped (account : Bool) (kept : List Bytes) (s : State) (answer : List Entry) : Ring :=
  let agreed := account && agrees kept answer
  answer.foldl (take account agreed)
    { stored := kept, cond := if agreed then step account s .Agreed else s, ended := false }

theorem step_apart_twice (account : Bool) (s : State) :
    step account (step account s .Apart) .Apart = step account s .Apart := by
  cases s <;> rfl

theorem fold_below (account agreed : Bool) (kept : List Bytes) (l : List Entry)
    (hb : ∀ e ∈ l, e.place < kept.length) (c : State) :
    l.foldl (take account agreed) { stored := kept, cond := c, ended := false } =
      { stored := kept,
        cond := if !agreed && parts kept l then step account c .Apart else c,
        ended := false } := by
  induction l generalizing c with
  | nil => simp [parts]
  | cons e l ih =>
    have he : e.place < kept.length := hb e List.mem_cons_self
    have hl : ∀ x ∈ l, x.place < kept.length := fun x hx => hb x (List.mem_cons_of_mem _ hx)
    simp only [List.foldl_cons, take, he, ite_true, Bool.false_eq_true, ite_false]
    cases agreed <;> cases hh : holds kept e <;>
      simp [ih hl, parts, he, hh, step_apart_twice] <;>
      split <;> simp_all [step_apart_twice]

/-- Every entry at or below the kept tip: the loop comes to the state of the answer judged whole,
and the kept log is as it was. -/
theorem looped_judged (account : Bool) (kept : List Bytes) (s : State) (answer : List Entry)
    (hb : ∀ e ∈ answer, e.place < kept.length) :
    looped account kept s answer =
      { stored := kept, cond := after account s (judged account kept answer), ended := false } := by
  simp only [looped, fold_below account _ kept answer hb, judged]
  cases h : (account && agrees kept answer) <;> cases hp : parts kept answer <;> simp [after]

/-- So the loop is order-free over entries at or below the kept tip. -/
theorem looped_order_free (account : Bool) (kept : List Bytes) (s : State) {a b : List Entry}
    (p : a.Perm b) (hb : ∀ e ∈ a, e.place < kept.length) :
    looped account kept s a = looped account kept s b := by
  rw [looped_judged account kept s a hb,
    looped_judged account kept s b (fun e he => hb e (p.mem_iff.mpr he)),
    judged_order_free account kept p]

theorem take_stopped (account agreed : Bool) (r : Ring) (e : Entry) (suite : Nat)
    (h : r.cond = .Unsuited suite) : (take account agreed r e).cond = .Unsuited suite := by
  unfold take
  repeat' split
  all_goals simp_all [step]

theorem fold_stopped (account agreed : Bool) (suite : Nat) (l : List Entry) (r : Ring)
    (h : r.cond = .Unsuited suite) : (l.foldl (take account agreed) r).cond = .Unsuited suite := by
  induction l generalizing r with
  | nil => exact h
  | cons e l ih => exact ih _ (take_stopped account agreed r e suite h)

/-- No answer ends a stop or turns it into a split, whatever its entries and their order. -/
theorem stopped_answered (account : Bool) (kept : List Bytes) (suite : Nat)
    (answer : List Entry) : (looped account kept (.Unsuited suite) answer).cond = .Unsuited suite := by
  unfold looped
  apply fold_stopped
  split <;> rfl

theorem take_split (agreed : Bool) (r : Ring) (e : Entry) (h : r.cond = .Split) :
    (take false agreed r e).cond = .Split := by
  unfold take
  repeat' split
  all_goals simp_all [step]

theorem fold_split (agreed : Bool) (l : List Entry) (r : Ring) (h : r.cond = .Split) :
    (l.foldl (take false agreed) r).cond = .Split := by
  induction l generalizing r with
  | nil => exact h
  | cons e l ih => exact ih _ (take_split agreed r e h)

/-- No answer ends an audience's split: it ends in its successor (`Succeeded`). -/
theorem audience_split_answered (kept : List Bytes) (answer : List Entry) :
    (looped false kept .Split answer).cond = .Split := by
  unfold looped
  apply fold_split
  simp

/-! ## Past the tip -/

/-- A kept log of two entries, answered an entry apart at its first place and an entry of suite 3
at its length. -/
def mixed : List Entry := [⟨0, .entry 9⟩, ⟨2, .later 3 0⟩]

/-- The entry apart taken first splits the keyring; the entry of an undeclared suite taken first
stops it and ends the loop, and the entry apart is never met. -/
theorem stop_before_apart :
    (looped true [.entry 0, .entry 1] .Active mixed).cond = .Split ∧
    (looped true [.entry 0, .entry 1] .Active mixed.reverse).cond = .Unsuited 3 := by
  decide

end Condition
end Embedded
