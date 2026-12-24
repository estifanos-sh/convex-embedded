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
  ends that (`emptied_crosses`); nothing else crosses one (`unemptied_uncrossed`).
- A first lay of an id already waiting changes nothing (`lay_once`), and a gated call's lay again
  on its account's binding keeps its place and its witness (`relay_keeps`). A call the emptying's
  reopen carried in memory is crossed at its first lay (`carried_crosses`).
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

/-- Whether a waiting call crossed an emptying, as an open reads it. -/
def Calls.crossed (c : Calls) (k : CallId) : Bool := (c.witness k).getD (!c.barrier k)

def set (f : CallId → α) (k : CallId) (a : α) : CallId → α := fun x => if x = k then a else f x

inductive Turn where
  /-- The first lay of a parked or gated call: crossed for a call the emptying reopen carried in
  memory (sync/reset.md, Carried), uncrossed for any other. -/
  | lay (k : CallId) (crossed : Bool)
  /-- A gated call laid again in its place on its account's binding. -/
  | relay (k : CallId)
  /-- The deployment decides the call, laid before or, crossed or not, for the first time. -/
  | forward (k : CallId) (crossed : Bool)
  | crash
  /-- An open puts every waiting call back. -/
  | reload
  | emptied
  /-- The call runs, or is refused or answered: its settlement ends it. -/
  | ran (k : CallId)

def Calls.step (c : Calls) : Turn → Calls
  | .lay k crossed =>
    if k ∈ c.waiting then c
    else { waiting := c.waiting ++ [k], decided := set c.decided k false,
           barrier := set c.barrier k false, witness := set c.witness k (some crossed) }
  | .relay _ => c
  | .forward k crossed =>
    let crossed := if k ∈ c.waiting then c.crossed k else crossed
    { waiting := if k ∈ c.waiting then c.waiting else c.waiting ++ [k],
      decided := set c.decided k true, barrier := set c.barrier k true,
      witness := set c.witness k (if crossed then some true else none) }
  | .crash => c
  | .reload => { c with
      barrier := fun x => if x ∈ c.waiting ∧ c.decided x then true else c.barrier x,
      witness := fun x =>
        if x ∈ c.waiting ∧ c.barrier x = false then some ((c.witness x).getD true)
        else c.witness x }
  | .emptied => { c with barrier := fun _ => false, witness := fun _ => none }
  | .ran k => { waiting := c.waiting.filter (· ≠ k), decided := set c.decided k false,
                barrier := set c.barrier k false, witness := set c.witness k none }

def Calls.run (c : Calls) (ts : List Turn) : Calls := ts.foldl Calls.step c

def empty : Calls :=
  { waiting := [], decided := fun _ => false, barrier := fun _ => false, witness := fun _ => none }

theorem lay_once (c : Calls) (k : CallId) (b : Bool) (h : k ∈ c.waiting) :
    c.step (.lay k b) = c := by
  simp [Calls.step, h]

theorem relay_keeps (c : Calls) (k : CallId) : c.step (.relay k) = c := rfl

/-- The turns that do not settle `k`. -/
def Waits (k : CallId) : Turn → Prop
  | .ran x => x ≠ k
  | _ => True

theorem waits_step (c : Calls) (k : CallId) (t : Turn) (ht : Waits k t) (hw : k ∈ c.waiting) :
    k ∈ (c.step t).waiting := by
  cases t with
  | lay x _ => simp only [Calls.step]; split <;> simp [hw]
  | forward x _ => simp only [Calls.step]; split <;> simp [hw]
  | ran x => simpa [Calls.step, hw] using fun h => ht h.symm
  | _ => exact hw

/-- No turn but an emptying or its settlement moves whether a waiting call crossed. -/
theorem crossed_step (c : Calls) (k : CallId) (t : Turn) (ht : Waits k t) (hw : k ∈ c.waiting)
    (he : t ≠ .emptied) : (c.step t).crossed k = c.crossed k := by
  cases t with
  | lay x _ =>
    by_cases hx : x ∈ c.waiting
    · simp [Calls.step, hx]
    · have : k ≠ x := fun e => hx (e ▸ hw)
      simp [Calls.step, hx, Calls.crossed, set, this]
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
  | emptied => exact absurd rfl he
  | _ => rfl

/-- With no emptying, a waiting call no emptying crossed stays uncrossed, whatever lays, forwards,
power cuts and opens come. -/
theorem unemptied_uncrossed (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Waits k t)
    (he : .emptied ∉ ts) (hw : k ∈ c.waiting) (hc : c.crossed k = false) :
    (c.run ts).crossed k = false := by
  induction ts generalizing c with
  | nil => exact hc
  | cons t rest ih =>
    have ht := h t (List.mem_cons_self ..)
    have hne : t ≠ .emptied := fun e => he (e ▸ List.mem_cons_self ..)
    exact ih (c.step t) (fun t m => h t (List.mem_cons_of_mem _ m))
      (fun m => he (List.mem_cons_of_mem _ m)) (waits_step c k t ht hw)
      ((crossed_step c k t ht hw hne).trans hc)

/-- After an emptying a waiting call is crossed, whatever lays, forwards, power cuts, opens and
further emptyings come before its settlement. -/
theorem emptied_crosses (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Waits k t)
    (hw : k ∈ c.waiting) : ((c.step .emptied).run ts).crossed k = true := by
  have key : ∀ (ts : List Turn) (c : Calls), (∀ t ∈ ts, Waits k t) → k ∈ c.waiting →
      c.crossed k = true → (c.run ts).crossed k = true := by
    intro ts
    induction ts with
    | nil => intro _ _ _ hc; exact hc
    | cons t rest ih =>
      intro c hu hw hc
      have ht := hu t (List.mem_cons_self ..)
      apply ih (c.step t) (fun t m => hu t (List.mem_cons_of_mem _ m)) (waits_step c k t ht hw)
      by_cases he : t = .emptied
      · subst he; simp [Calls.step, Calls.crossed]
      · exact (crossed_step c k t ht hw he).trans hc
  exact key ts _ h hw (by simp [Calls.step, Calls.crossed])

/-- Laid, emptied, put back, laid again on its binding, put back: crossed, in its one place. -/
theorem relaid_crosses :
    let c := empty.run [.lay 0 false, .emptied, .reload, .relay 0, .reload]
    c.crossed 0 = true ∧ c.waiting = [0] := by
  simp [Calls.run, Calls.step, empty, Calls.crossed, set]

/-- A call the emptying reopen carried in memory, first laid after it: crossed at its first lay,
and still crossed after a power cut and an open. -/
theorem carried_crosses :
    let c := empty.run [.lay 0 true, .crash, .reload]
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
