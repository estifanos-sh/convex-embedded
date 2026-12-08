/-!
# Re-appending a succeeded log on its successor

The executable model of `docs/spec/sync/keys.yaml, Reappended` (and the member set `Succeeded`
derives for a successor): a successor rooted at a prefix of the log it succeeds names the members
that log names there, and its witnesses re-append the entries they verified past that prefix, each
naming its place in the old log's tail. The successor keeps a cursor, the place of the newest
re-append, and every re-append lies past it.

* **The skip** (`skipping_loses`; review 4, B4-4): admitting any re-append past the cursor lets one
  pass over a `Remove` of a member the successor names. The cursor is then past the `Remove`, so its
  own re-append is refused as out of place and the removed member stays a member.
* **The rule** (`fixed_keeps`): a re-append is admitted only where no `Remove` strictly between the
  cursor and its place names a member the successor names. No sequence of re-appends and of the
  successor's own entries leaves a `Remove` of a named member behind the cursor un-re-appended: a
  removal is never lost.
* **The witness** (`honest_admitted`, `honest_done`): a witness re-appends, from the cursor, the
  first entry it carries, carrying every `Remove` of a member the successor names. The rule admits
  it, so the rule refuses no honest witness; once it finds nothing to carry, the successor owes no
  `Remove` past the cursor.
* **Members** (`derived`, `omitted_refused`; review 4, A4-6): a successor's members before its
  first `Key` are the old log's members at the prefix, its creator's account among them, save the
  accounts a device of which signed an entry past the prefix. A successor that leaves out any other
  member is not adopted.
-/

namespace Embedded
namespace Reappend

/-- An entry of the old log past the successor's prefix, by the member it names. -/
inductive Op where
  | add (m : Nat)
  | remove (m : Nat)
  | key
  | other
deriving DecidableEq, Repr

/-- The successor as its entries leave it: the members it names; its cursor, the place in the old
log's tail of the newest entry re-appended (the tail's first entry at place 1); and whether a
`Remove` of a member it named fell behind the cursor un-re-appended. -/
structure State where
  members : List Nat
  cursor : Nat
  lost : Bool
deriving DecidableEq, Repr

def named (s : List Nat) (m : Nat) : Bool := s.contains m

def apply (s : List Nat) : Op → List Nat
  | .add m => if named s m then s else m :: s
  | .remove m => s.filter (· != m)
  | _ => s

/-- Whether the tail's entry at place `k` is a `Remove` of a member `s` names. -/
def owes (tail : List Op) (s : List Nat) (k : Nat) : Bool :=
  match tail[k - 1]? with
  | some (.remove m) => named s m
  | _ => false

/-- Whether a place strictly between `c` and `n` owes. -/
def skips (tail : List Op) (s : List Nat) (c n : Nat) : Bool :=
  (List.range' (c + 1) (n - c - 1)).any (owes tail s)

inductive Rule where
  | skipping
  | fixed
deriving DecidableEq, Repr

/-- Whether the successor admits a re-append of the tail's entry at place `n`. -/
def admits : Rule → List Op → State → Nat → Bool
  | .skipping, tail, st, n => st.cursor < n && n ≤ tail.length
  | .fixed, tail, st, n => st.cursor < n && n ≤ tail.length && !skips tail st.members st.cursor n

/-- A step: a re-append of the tail's entry at a place, or the successor's own `Add` or `Remove`. -/
inductive Step where
  | reappend (n : Nat)
  | add (m : Nat)
  | remove (m : Nat)
deriving DecidableEq, Repr

def step (r : Rule) (tail : List Op) (st : State) : Step → State
  | .reappend n =>
    match admits r tail st n, tail[n - 1]? with
    | true, some op =>
      { members := apply st.members op, cursor := n,
        lost := st.lost || skips tail st.members st.cursor n }
    | _, _ => st
  | .add m => { st with members := apply st.members (.add m) }
  | .remove m => { st with members := apply st.members (.remove m) }

def run (r : Rule) (tail : List Op) (st : State) (steps : List Step) : State :=
  steps.foldl (step r tail) st

/-! ## The skip -/

/-- B4-4's log: the prefix names members 0 and 1; the tail removes 1, then adds 2. -/
def b44 : List Op := [.remove 1, .add 2]

def start : State := { members := [0, 1], cursor := 0, lost := false }

/-- A cursor that may skip: re-appending the `Add` at place 2 first passes the `Remove` at place 1,
whose re-append is then refused; member 1 stays a member. -/
theorem skipping_loses :
    (run .skipping b44 start [.reappend 2]).lost = true ∧
    admits .skipping b44 (run .skipping b44 start [.reappend 2]) 1 = false ∧
    named (run .skipping b44 start [.reappend 2, .reappend 1]).members 1 = true := by
  decide

/-- The rule refuses the skip, and admits the `Remove` and then the `Add`, in order. -/
theorem fixed_orders :
    admits .fixed b44 start 2 = false ∧
    run .fixed b44 start [.reappend 2] = start ∧
    named (run .fixed b44 start [.reappend 1, .reappend 2]).members 1 = false ∧
    (run .fixed b44 start [.reappend 1, .reappend 2]).cursor = 2 := by
  decide

/-! ## The rule -/

theorem step_keeps (tail : List Op) (st : State) (x : Step) (h : st.lost = false) :
    (step .fixed tail st x).lost = false := by
  cases x with
  | reappend n =>
    simp only [step]
    split
    · rename_i ha _
      simp only [admits, Bool.and_eq_true, decide_eq_true_eq, Bool.not_eq_eq_eq_not,
        Bool.not_true] at ha
      simp [h, ha.2]
    · exact h
  | add m => simp [step, h]
  | remove m => simp [step, h]

/-- Under the rule, no sequence of re-appends, in any order and at any places, and of the
successor's own entries leaves a `Remove` of a member it names behind the cursor. -/
theorem fixed_keeps (tail : List Op) (steps : List Step) :
    ∀ st : State, st.lost = false → (run .fixed tail st steps).lost = false := by
  induction steps with
  | nil => intro st h; simpa [run] using h
  | cons x xs ih =>
    intro st h
    exact ih (step .fixed tail st x) (step_keeps tail st x h)

/-! ## The witness -/

/-- The first place past `c`, up to `len`, whose entry the witness carries. -/
def next (carried : Nat → Bool) (c len : Nat) : Option Nat :=
  if c < len then
    if carried (c + 1) then some (c + 1) else next carried (c + 1) len
  else none
termination_by len - c

theorem next_some (carried : Nat → Bool) (len : Nat) :
    ∀ d c n, len - c = d → next carried c len = some n →
      c < n ∧ n ≤ len ∧ ∀ k, c < k → k < n → carried k = false := by
  intro d
  induction d with
  | zero =>
    intro c n hd h
    rw [next] at h
    have : ¬ c < len := by omega
    simp [this] at h
  | succ d ih =>
    intro c n hd h
    rw [next] at h
    have hc : c < len := by omega
    simp only [hc, ite_true] at h
    cases hk : carried (c + 1)
    · simp only [hk] at h
      obtain ⟨h1, h2, h3⟩ := ih (c + 1) n (by omega) h
      refine ⟨by omega, h2, fun k hk1 hk2 => ?_⟩
      by_cases e : k = c + 1
      · subst e; exact hk
      · exact h3 k (by omega) hk2
    · simp only [hk, ite_true, Option.some.injEq] at h
      subst h
      exact ⟨by omega, by omega, fun k hk1 hk2 => by omega⟩

theorem next_none (carried : Nat → Bool) (len : Nat) :
    ∀ d c, len - c = d → next carried c len = none →
      ∀ k, c < k → k ≤ len → carried k = false := by
  intro d
  induction d with
  | zero => intro c hd _ k hk1 hk2; omega
  | succ d ih =>
    intro c hd h k hk1 hk2
    rw [next] at h
    have hc : c < len := by omega
    simp only [hc, ite_true] at h
    cases hk : carried (c + 1)
    · simp only [hk] at h
      by_cases e : k = c + 1
      · subst e; exact hk
      · exact ih (c + 1) (by omega) h k (by omega) hk2
    · simp [hk] at h

theorem skips_false (tail : List Op) (s : List Nat) (c n : Nat)
    (h : ∀ k, c < k → k < n → owes tail s k = false) : skips tail s c n = false := by
  unfold skips
  rw [List.any_eq_false]
  intro k hk
  rw [List.mem_range'_1] at hk
  simp [h k (by omega) (by omega)]

/-- A witness carries every `Remove` of a member the successor names, and whatever else it
re-appends: the rule admits the first entry it carries past the cursor. -/
theorem honest_admitted (tail : List Op) (st : State) (other : Nat → Bool) (n : Nat)
    (h : next (fun k => owes tail st.members k || other k) st.cursor tail.length = some n) :
    admits .fixed tail st n = true := by
  obtain ⟨h1, h2, h3⟩ := next_some _ _ _ _ _ rfl h
  have hs : skips tail st.members st.cursor n = false :=
    skips_false tail st.members st.cursor n fun k a b => by
      have := h3 k a b
      simp only [Bool.or_eq_false_iff] at this
      exact this.1
  simp [admits, h1, h2, hs]

/-- Once the witness finds nothing past the cursor to carry, the successor owes no `Remove` past
it. -/
theorem honest_done (tail : List Op) (st : State) (other : Nat → Bool)
    (h : next (fun k => owes tail st.members k || other k) st.cursor tail.length = none) :
    ∀ k, st.cursor < k → k ≤ tail.length → owes tail st.members k = false := by
  intro k h1 h2
  have := next_none _ _ _ _ rfl h k h1 h2
  simp only [Bool.or_eq_false_iff] at this
  exact this.1

/-! ## Members -/

/-- The members a log names after its entries `l`, from those it named before them. -/
def replay (s : List Nat) (l : List Op) : List Nat := l.foldl apply s

/-- A successor's members before its first `Key` are derived from the old log at its prefix: every
member named there is the creator or added, save an account a device of which signed an entry past
the prefix (`signers`), and every account added is a member there. -/
def derived (atPrefix : List Nat) (signers : List Nat) (creator : Nat) (added : List Nat) : Bool :=
  atPrefix.contains creator &&
    added.all (atPrefix.contains ·) &&
    atPrefix.all fun m => m == creator || added.contains m || signers.contains m

/-- The old log names 0, 1 and 2 at the prefix, and a device of 2 signed the entry past it: a
successor by 0 adding 1 and 2, or 1 alone, is derived; one adding 2 alone, leaving out 1, is
not. -/
theorem omitted_refused :
    derived (replay [0] [.add 1, .add 2]) [2] 0 [1, 2] = true ∧
    derived (replay [0] [.add 1, .add 2]) [2] 0 [1] = true ∧
    derived (replay [0] [.add 1, .add 2]) [2] 0 [2] = false ∧
    derived (replay [0] [.add 1, .add 2]) [2] 0 [1, 3] = false := by
  decide

end Reappend
end Embedded
