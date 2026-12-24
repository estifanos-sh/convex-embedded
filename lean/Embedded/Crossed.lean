/-!
# A waiting call carried across an emptying

The model of a waiting call when its store was emptied (storage/outbox.md, Parked, Forwarded;
sync/reset.md, Epoch): one that waits to run on its device, parked or gated, or one the deployment
decides, forwarded. The outbox carries the call and its mark across the emptying, and an open puts
it back whether the store was emptied or not, so nothing in the outbox tells the two apart. The
store does, by two records only an emptying loses: the call's witness, and beside a forwarded call
the barrier it waits at. A call is crossed when its witness says so, or when it has neither record
(`Calls.crossed`): a witness is written uncrossed at a parked call's first lay, and a forwarded
call, whose barrier record already tells it from a carried one, keeps one only once crossed.

- An emptying crosses every waiting call, whatever it waits for, and only the call's settlement
  ends that (`emptied_crosses`). A clear (sync/auth/partitions.yaml, Clear) crosses each call that
  waits to run on its device, and with nothing queued each forwarded one (`cleared_crosses`). Nothing
  else crosses a waiting one (`uncleared_uncrossed`).
- A call's lay writes whether the store holds the landing the call names (runtime/kernel.yaml,
  Passed): one that names a landing let go, before it was made or by an emptying or a clear while it
  waited in memory, is crossed at its first lay, so an open never names that landing again
  (`passed_crosses`, `carried_crosses`). A lay of a call either record tells changes nothing
  (`lay_once`), one after a clear took its witness leaves it crossed (`cleared_relaid`), and a gated
  call's lay again on its account's binding keeps its place and its witness (`relay_keeps`).
- An open puts a forwarded call whose barrier record is gone at a barrier again, and writes its
  witness, crossed, in that transaction. The barrier record alone would read as a call no emptying
  crossed (`placed_uncrossed`).
- The deployment runs an uncrossed forward at its head, where a field its argument writes whole
  loses what another member added since (`uncrossed_drops`), and refuses a crossed one's
  (`crossed_keeps`), but answers one it already ran from its receipt, crossed or not
  (`receipt_answers`).
- A sealed, crossed call whose handler threw after a read the store holds no evidence for
  (mutations/online.yaml, Crossed) is refused `EMBEDDED_UNHELD`, kept as a `rejected` revision with its
  arguments (`crossed_unheld`); a throw after reads all held keeps the application's error
  (`held_kept`); any other call ends as today (`unsealed_kept`, `uncrossed_kept`,
  `returned_commits`).
-/

namespace Embedded.Crossed

abbrev CallId := Nat

structure Calls where
  /-- The outbox's waiting calls in their places, which an emptying carries. -/
  waiting : List CallId
  /-- The outbox's mark of a call the deployment decides, carried with it. -/
  decided : CallId → Bool
  /-- The store's record of the barrier a decided call waits at. -/
  barrier : CallId → Bool
  /-- The store's witness of a call: whether it crossed. -/
  witness : CallId → Option Bool
  /-- Whether the store holds the landing the call names, or the call names none. -/
  held : CallId → Bool

/-- Whether a waiting call crossed an emptying, as an open reads it. -/
def Calls.crossed (c : Calls) (k : CallId) : Bool := (c.witness k).getD (!c.barrier k)

def set (f : CallId → α) (k : CallId) (a : α) : CallId → α := fun x => if x = k then a else f x

inductive Turn where
  /-- A call is made, naming a landing the store holds or one it let go. -/
  | made (k : CallId) (held : Bool)
  /-- A lay of a parked or gated call: its first, or one after a clear took its witness. -/
  | lay (k : CallId)
  /-- A gated call laid again in its place on its account's binding. -/
  | relay (k : CallId)
  /-- The deployment decides the call, laid before or, crossed or not, for the first time. -/
  | forward (k : CallId) (crossed : Bool)
  | crash
  /-- An open puts every waiting call back. -/
  | reload
  | emptied
  /-- A clear, a push queued or none. -/
  | cleared (queued : Bool)
  /-- The call runs, or is refused or answered: its settlement ends it. -/
  | ran (k : CallId)

def Calls.told (c : Calls) (k : CallId) : Bool := (c.witness k).isSome || c.barrier k

def Calls.step (c : Calls) : Turn → Calls
  | .made k held => if k ∈ c.waiting then c else { c with held := set c.held k held }
  | .lay k =>
    if k ∈ c.waiting then
      if c.told k then c else { c with witness := set c.witness k (some !c.held k) }
    else { c with waiting := c.waiting ++ [k], decided := set c.decided k false,
                  barrier := set c.barrier k false, witness := set c.witness k (some !c.held k) }
  | .relay _ => c
  | .forward k crossed =>
    let crossed := if k ∈ c.waiting then c.crossed k else crossed
    { c with waiting := if k ∈ c.waiting then c.waiting else c.waiting ++ [k],
             decided := set c.decided k true, barrier := set c.barrier k true,
             witness := set c.witness k (if crossed then some true else none) }
  | .crash => c
  | .reload => { c with
      barrier := fun x => if x ∈ c.waiting ∧ c.decided x then true else c.barrier x,
      witness := fun x =>
        if x ∈ c.waiting ∧ c.barrier x = false then some ((c.witness x).getD true)
        else c.witness x }
  | .cleared true => { c with
      witness := fun x => if c.witness x = some true then some true else none,
      held := fun _ => false }
  | .emptied | .cleared false =>
    { c with barrier := fun _ => false, witness := fun _ => none, held := fun _ => false }
  | .ran k => { c with waiting := c.waiting.filter (· ≠ k), decided := set c.decided k false,
                       barrier := set c.barrier k false, witness := set c.witness k none }

def Calls.run (c : Calls) (ts : List Turn) : Calls := ts.foldl Calls.step c

def empty : Calls :=
  { waiting := [], decided := fun _ => false, barrier := fun _ => false, witness := fun _ => none,
    held := fun _ => true }

theorem lay_once (c : Calls) (k : CallId) (h : k ∈ c.waiting) (t : c.told k = true) :
    c.step (.lay k) = c := by
  simp [Calls.step, h, t]

theorem relay_keeps (c : Calls) (k : CallId) : c.step (.relay k) = c := rfl

/-- The turns that do not settle `k`. -/
def Waits (k : CallId) : Turn → Prop
  | .ran x => x ≠ k
  | _ => True

/-- The turns that let every landing go. -/
def LetsGo : Turn → Prop
  | .emptied | .cleared _ => True
  | _ => False

theorem waits_step (c : Calls) (k : CallId) (t : Turn) (ht : Waits k t) (hw : k ∈ c.waiting) :
    k ∈ (c.step t).waiting := by
  cases t with
  | made x _ => simp only [Calls.step]; split <;> simp [hw]
  | lay x =>
    simp only [Calls.step]
    split
    · split <;> exact hw
    · simp [hw]
  | forward x _ => simp only [Calls.step]; split <;> simp [hw]
  | ran x => simpa [Calls.step, hw] using fun h => ht h.symm
  | cleared queued => cases queued <;> exact hw
  | _ => exact hw

/-- A waiting call neither record tells names no landing the store holds. -/
def Told (c : Calls) (k : CallId) : Prop :=
  k ∈ c.waiting → c.witness k = none → c.barrier k = false → c.held k = false

theorem told_step (c : Calls) (k : CallId) (t : Turn) (h : Told c k) : Told (c.step t) k := by
  unfold Told at *
  cases t with
  | made x held =>
    simp only [Calls.step]
    split
    · exact h
    · rename_i out
      intro hw
      have : k ≠ x := fun e => out (e ▸ hw)
      simpa [set, this] using h hw
  | lay x =>
    simp only [Calls.step]
    by_cases hx : k = x
    · subst hx
      split
      · split
        · exact h
        · simp [set]
      · simp [set]
    · split
      · split
        · exact h
        · simpa [set, hx] using h
      · simpa [set, hx] using h
  | forward x _ =>
    by_cases hx : k = x
    · simp [Calls.step, set, hx]
    · simp only [Calls.step, set, hx, ↓reduceIte]
      split
      · exact h
      · simpa [hx] using h
  | reload =>
    simp only [Calls.step]
    intro hw hn hb
    cases hc : c.barrier k <;> simp [hw, hc] at hn hb
  | cleared queued => cases queued <;> simp [Calls.step]
  | emptied => simp [Calls.step]
  | ran x =>
    by_cases hx : k = x
    · simp [Calls.step, hx]
    · simpa [Calls.step, set, hx] using h
  | _ => exact h

theorem told_run (c : Calls) (k : CallId) (ts : List Turn) (h : Told c k) : Told (c.run ts) k := by
  induction ts generalizing c with
  | nil => exact h
  | cons t _ ih => exact ih (c.step t) (told_step c k t h)

/-- No turn but one that lets every landing go, or its settlement, moves whether a waiting call
crossed. -/
theorem crossed_step (c : Calls) (k : CallId) (t : Turn) (ht : Waits k t) (hw : k ∈ c.waiting)
    (told : Told c k) (he : ¬ LetsGo t) : (c.step t).crossed k = c.crossed k := by
  cases t with
  | made x _ => simp only [Calls.step]; split <;> rfl
  | lay x =>
    by_cases hx : k = x
    · subst hx
      simp only [Calls.step, hw, ↓reduceIte]
      split
      · rfl
      · rename_i out
        simp only [Calls.told, Bool.or_eq_true, not_or, Bool.not_eq_true,
          Option.isSome_eq_false_iff, Option.isNone_iff_eq_none] at out
        simp [Calls.crossed, set, out.1, out.2, told hw out.1 out.2]
    · simp only [Calls.step]
      split
      · split <;> simp [Calls.crossed, set, hx]
      · simp [Calls.crossed, set, hx]
  | forward x _ =>
    by_cases hx : k = x
    · subst hx
      simp only [Calls.step, hw, ↓reduceIte, Calls.crossed, set]
      cases (c.witness k).getD (!c.barrier k) <;> simp
    · simp [Calls.step, Calls.crossed, set, hx]
  | reload =>
    simp only [Calls.step, Calls.crossed, hw, true_and]
    cases c.barrier k <;> cases c.witness k <;> simp
  | ran x =>
    have : k ≠ x := fun e => ht e.symm
    simp [Calls.step, Calls.crossed, set, this]
  | emptied => exact absurd trivial he
  | cleared _ => exact absurd trivial he
  | _ => rfl

/-- A crossed waiting call stays crossed until its settlement. -/
theorem stays_crossed (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Waits k t)
    (hw : k ∈ c.waiting) (told : Told c k) (hc : c.crossed k = true) :
    (c.run ts).crossed k = true := by
  induction ts generalizing c with
  | nil => exact hc
  | cons t rest ih =>
    have ht := h t (List.mem_cons_self ..)
    apply ih (c.step t) (fun t m => h t (List.mem_cons_of_mem _ m)) (waits_step c k t ht hw)
      (told_step c k t told)
    by_cases he : LetsGo t
    · cases t with
      | emptied => simp [Calls.step, Calls.crossed]
      | cleared queued =>
        cases queued
        · simp [Calls.step, Calls.crossed]
        · simp only [Calls.step, Calls.crossed] at hc ⊢
          cases hk : c.witness k with
          | none => simpa [hk] using hc
          | some b => cases b <;> simp_all
      | _ => exact absurd he id
    · exact (crossed_step c k t ht hw told he).trans hc

/-- With no emptying and no clear, a waiting uncrossed call stays so, whatever is made, laid and
forwarded, and whatever power cuts and opens come. -/
theorem uncleared_uncrossed (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Waits k t)
    (he : ∀ t ∈ ts, ¬ LetsGo t) (hw : k ∈ c.waiting) (told : Told c k) (hc : c.crossed k = false) :
    (c.run ts).crossed k = false := by
  induction ts generalizing c with
  | nil => exact hc
  | cons t rest ih =>
    have ht := h t (List.mem_cons_self ..)
    exact ih (c.step t) (fun t m => h t (List.mem_cons_of_mem _ m))
      (fun t m => he t (List.mem_cons_of_mem _ m)) (waits_step c k t ht hw) (told_step c k t told)
      ((crossed_step c k t ht hw told (he t (List.mem_cons_self ..))).trans hc)

/-- After an emptying a waiting call is crossed, whatever comes before its settlement. -/
theorem emptied_crosses (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Waits k t)
    (hw : k ∈ c.waiting) : ((c.step .emptied).run ts).crossed k = true :=
  stays_crossed _ k ts h hw (by simp [Told, Calls.step]) (by simp [Calls.step, Calls.crossed])

/-- After a clear, a call that waits to run on its device is crossed, and with nothing queued a
forwarded one, whatever comes before its settlement. -/
theorem cleared_crosses (c : Calls) (k : CallId) (queued : Bool) (ts : List Turn)
    (h : ∀ t ∈ ts, Waits k t) (hw : k ∈ c.waiting) (hq : queued = true → c.barrier k = false) :
    ((c.step (.cleared queued)).run ts).crossed k = true := by
  refine stays_crossed _ k ts h ?_ ?_ ?_
  · cases queued <;> exact hw
  · cases queued <;> simp [Told, Calls.step]
  · cases queued
    · simp [Calls.step, Calls.crossed]
    · simp only [Calls.step, Calls.crossed, hq rfl]
      split <;> rfl

/-- A call made naming a landing let go is crossed at its first lay, whatever comes after. -/
theorem passed_crosses (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Waits k t)
    (new : k ∉ c.waiting) : (c.run ([.made k false, .lay k] ++ ts)).crossed k = true := by
  have run : c.run ([.made k false, .lay k] ++ ts) =
      ((c.step (.made k false)).step (.lay k)).run ts := rfl
  rw [run]
  exact stays_crossed _ k ts h (by simp [Calls.step, new]) (by simp [Told, Calls.step, new, set])
    (by simp [Calls.step, Calls.crossed, new, set])

/-- Laid, its witness taken by a clear, laid again in its open, put back by the next: crossed. -/
theorem cleared_relaid :
    let c := empty.run [.made 0 true, .lay 0, .cleared true, .lay 0, .crash, .reload]
    c.crossed 0 = true ∧ c.waiting = [0] := by
  simp [Calls.run, Calls.step, Calls.told, empty, Calls.crossed, set]

/-- Laid, emptied, put back, laid again on its binding, put back: crossed, in its one place. -/
theorem relaid_crosses :
    let c := empty.run [.lay 0, .emptied, .reload, .relay 0, .reload]
    c.crossed 0 = true ∧ c.waiting = [0] := by
  simp [Calls.run, Calls.step, empty, Calls.crossed, set]

/-- A call the emptying reopen carried in memory, first laid after it: crossed at its first lay,
and still crossed after a power cut and an open. -/
theorem carried_crosses :
    let c := empty.run [.emptied, .lay 0, .crash, .reload]
    c.crossed 0 = true ∧ c.waiting = [0] := by
  simp [Calls.run, Calls.step, empty, Calls.crossed, set]

/-- An open that put a forwarded call at its barrier and wrote no witness, as placing once did:
the barrier record alone reads as a call no emptying crossed. -/
theorem placed_uncrossed :
    let c := empty.run [.forward 0 false, .emptied]
    c.crossed 0 = true ∧ { c with barrier := set c.barrier 0 true }.crossed 0 = false := by
  simp [Calls.run, Calls.step, empty, Calls.crossed, set]

/-! ## The deployment's decision of a forward that writes a field whole -/

inductive Decided where
  | wrote (field : List Nat)
  | rejected (field : List Nat)
  | answered (field : List Nat)

def Decided.field : Decided → List Nat
  | .wrote field | .rejected field | .answered field => field

/-- The deployment's decision of a forward whose argument is the field's whole value. -/
def Decided.of (receipt crossed : Bool) (field value : List Nat) : Decided :=
  if receipt then .answered field else if crossed then .rejected field else .wrote value

/-- An uncrossed forward written before another member's addition takes the addition out. -/
theorem uncrossed_drops :
    3 ∈ [1, 3] ∧ 3 ∉ (Decided.of false false [1, 3] [1, 2]).field := by decide

theorem crossed_keeps (receipt : Bool) (field value : List Nat) :
    (Decided.of receipt true field value).field = field := by
  cases receipt <;> rfl

theorem receipt_answers (crossed : Bool) (field value : List Nat) :
    Decided.of true crossed field value = .answered field := rfl

/-! ## The verdict of a reloaded call's run -/

/-- A read the store holds evidence for (the row a `get` found, or a whole range, which only a local
table is), or one it does not (mutations/online.yaml, Crossed). -/
inductive Read where
  | held
  | unheld
  deriving DecidableEq

inductive Ran where
  | returned
  | threw (reads : List Read)

inductive Verdict where
  | commits
  /-- The application's error, or for a call not sealed the deployment's decision, as today. -/
  | application
  /-- `EMBEDDED_UNHELD`, kept as a `rejected` revision with its arguments. -/
  | unheld
  deriving DecidableEq

def verdict (sealed crossed : Bool) : Ran → Verdict
  | .returned => .commits
  | .threw reads => if sealed ∧ crossed ∧ .unheld ∈ reads then .unheld else .application

theorem crossed_unheld (reads : List Read) (h : Read.unheld ∈ reads) :
    verdict true true (.threw reads) = .unheld := by
  simp [verdict, h]

/-- A range that returned one row but not the second the run needs. -/
theorem partial_unheld : verdict true true (.threw [.held, .unheld]) = .unheld := by
  simp [verdict]

/-- A throw after reads all held, an absent optional row in a held range among them. -/
theorem held_kept (sealed crossed : Bool) (reads : List Read) (h : Read.unheld ∉ reads) :
    verdict sealed crossed (.threw reads) = .application := by
  simp [verdict, h]

theorem unsealed_kept (crossed : Bool) (reads : List Read) :
    verdict false crossed (.threw reads) = .application := by
  simp [verdict]

theorem uncrossed_kept (reads : List Read) : verdict true false (.threw reads) = .application := by
  simp [verdict]

theorem returned_commits (sealed crossed : Bool) : verdict sealed crossed .returned = .commits := rfl

end Embedded.Crossed
