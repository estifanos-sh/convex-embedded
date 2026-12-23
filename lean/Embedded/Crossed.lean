/-!
# A waiting call carried across an emptying

The model of a sealed call parked or gated when its store was emptied (storage/outbox.md, Parked;
sync/reset.md, Epoch). The emptying is today's, unchanged, its keep of waiting files and pairs
included (storage/outbox.md, Kept). The outbox carries the call, and an open reloads it whether the
store was emptied or not, so nothing in the outbox tells the two apart. Today the reloaded run reads
its caller's membership from the emptied store, finds none, and its NOT_FOUND is final, since a
sealed call is never handed to the deployment (fields/sealed.yaml, Unkeyed).

- The transaction that first lays a waiting call writes the store's witness of it, uncrossed, or
  crossed for a call the emptying reopen carried in memory (storage/outbox.md, Crossed;
  `carried_crosses`); its
  records ride in that commit's frame with its batch, so a power cut keeps both or neither
  (storage/outbox.md, Order). A first lay of an id already waiting changes nothing (`lay_once`).
- A gated call's lay again on its account's binding keeps its place and its witness
  (storage/outbox.md, Parked; `relay_keeps`).
- A reload keeps a witness it finds and writes one it finds none of crossed. Only an emptying drops
  witnesses, so a relaunch never crosses a call (`relaunch_uncrossed`, `unemptied_uncrossed`) and a
  reload after an emptying always does (`emptied_crosses`, `relaid_crosses`).
- A sealed, crossed call whose handler threw after a read the store holds no evidence for
  (mutations/online.yaml, Crossed) is refused `EMBEDDED_UNHELD`, kept as a `rejected` revision with its
  arguments (`crossed_unheld`); a throw after reads all held keeps the application's error
  (`held_kept`); any other call ends as today (`unsealed_kept`, `uncrossed_kept`,
  `returned_commits`).
-/

namespace Embedded.Crossed

abbrev CallId := Nat

structure Calls where
  /-- The outbox's waiting calls, parked or gated, in their places. -/
  waiting : List CallId
  /-- The store's witness of each: `some false` from its first lay, `some true` once crossed. -/
  witness : CallId → Option Bool

inductive Turn where
  /-- The first lay of a waiting call: crossed for a call the emptying reopen carried in memory
  (sync/reset.md, Carried), uncrossed for any other. -/
  | lay (k : CallId) (crossed : Bool)
  /-- A gated call laid again in its place on its account's binding. -/
  | relay (k : CallId)
  | crash
  /-- An open's reload of every waiting call. -/
  | reload
  | emptied
  /-- The call runs, or is refused or answered: its settlement ends it. -/
  | ran (k : CallId)

def Calls.step (c : Calls) : Turn → Calls
  | .lay k crossed =>
    if k ∈ c.waiting then c
    else { waiting := c.waiting ++ [k], witness := fun x => if x = k then some crossed else c.witness x }
  | .relay _ => c
  | .crash => c
  | .reload => { c with witness := fun x =>
      if x ∈ c.waiting then some ((c.witness x).getD true) else c.witness x }
  | .emptied => { c with witness := fun _ => none }
  | .ran k => { waiting := c.waiting.filter (· ≠ k),
                witness := fun x => if x = k then none else c.witness x }

def Calls.run (c : Calls) (ts : List Turn) : Calls := ts.foldl Calls.step c

def empty : Calls := { waiting := [], witness := fun _ => none }

theorem lay_once (c : Calls) (k : CallId) (b : Bool) (h : k ∈ c.waiting) :
    c.step (.lay k b) = c := by
  simp [Calls.step, h]

theorem relay_keeps (c : Calls) (k : CallId) : c.step (.relay k) = c := rfl

/-- Laid, a power cut or a lay again, relaunched: the reload finds the witness, uncrossed. -/
theorem relaunch_uncrossed :
    (empty.run [.lay 0 false, .crash, .reload]).witness 0 = some false ∧
      (empty.run [.lay 0 false, .relay 0, .reload, .crash, .reload]).witness 0 = some false := by
  simp [Calls.run, Calls.step, empty]

/-- The turns that neither run nor empty for `k`. -/
def Kept (k : CallId) : Turn → Prop
  | .ran x => x ≠ k
  | .emptied => False
  | _ => True

def Waits (k : CallId) : Turn → Prop
  | .ran x => x ≠ k
  | _ => True

theorem waits_step (c : Calls) (k : CallId) (t : Turn) (ht : Waits k t) (hw : k ∈ c.waiting) :
    k ∈ (c.step t).waiting := by
  cases t with
  | lay x _ =>
    simp only [Calls.step]
    split
    · exact hw
    · exact List.mem_append_left _ hw
  | ran x =>
    simp only [Waits] at ht
    simp only [Calls.step]
    exact List.mem_filter.mpr ⟨hw, by simp; exact fun h => ht h.symm⟩
  | _ => exact hw

/-- With no emptying, a waiting call's uncrossed witness stays uncrossed, whatever lays, power
cuts and reloads come. -/
theorem unemptied_uncrossed (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Kept k t)
    (hw : k ∈ c.waiting) (hc : c.witness k = some false) :
    (c.run ts).witness k = some false := by
  induction ts generalizing c with
  | nil => exact hc
  | cons t rest ih =>
    have ht := h t (List.mem_cons_self ..)
    have hrest : ∀ t ∈ rest, Kept k t := fun t m => h t (List.mem_cons_of_mem _ m)
    have hwt : Waits k t := by cases t <;> simp_all [Kept, Waits]
    apply ih (c.step t) hrest (waits_step c k t hwt hw)
    cases t with
    | lay x _ =>
      simp only [Calls.step]
      split
      · exact hc
      · have : k ≠ x := fun e => by subst e; contradiction
        simp [this, hc]
    | reload => simp [Calls.step, hw, hc]
    | emptied => exact absurd ht id
    | ran x =>
      simp only [Kept] at ht
      simp [Calls.step, Ne.symm ht, hc]
    | _ => exact hc

/-- After an emptying, a reload writes a waiting call crossed, whatever lays, lays again, power
cuts, reloads and further emptyings come between. -/
theorem emptied_crosses (c : Calls) (k : CallId) (ts : List Turn) (h : ∀ t ∈ ts, Waits k t)
    (hw : k ∈ c.waiting) : ((c.step .emptied).run (ts ++ [.reload])).witness k = some true := by
  have key : ∀ (c : Calls) (ts : List Turn), (∀ t ∈ ts, Waits k t) → k ∈ c.waiting →
      (c.witness k = none ∨ c.witness k = some true) →
      k ∈ (c.run ts).waiting ∧ ((c.run ts).witness k = none ∨ (c.run ts).witness k = some true) := by
    intro c ts
    induction ts generalizing c with
    | nil => intro _ hw hc; exact ⟨hw, hc⟩
    | cons t rest ih =>
      intro hu hw hc
      have ht := hu t (List.mem_cons_self ..)
      apply ih (c.step t) (fun t m => hu t (List.mem_cons_of_mem _ m)) (waits_step c k t ht hw)
      cases t with
      | lay x _ =>
        simp only [Calls.step]
        split
        · exact hc
        · have : k ≠ x := fun e => by subst e; contradiction
          simp [this, hc]
      | reload =>
        simp only [Calls.step, hw, ↓reduceIte]
        rcases hc with hc | hc <;> simp [hc]
      | emptied => exact Or.inl rfl
      | ran x =>
        simp only [Waits] at ht
        simp only [Calls.step, Ne.symm ht, ↓reduceIte]
        exact hc
      | _ => exact hc
  obtain ⟨hw', hc⟩ := key (c.step .emptied) ts h hw (Or.inl rfl)
  have hr : (c.step .emptied).run (ts ++ [.reload]) = ((c.step .emptied).run ts).step .reload := by
    simp [Calls.run, List.foldl_append]
  rw [hr]
  generalize (c.step .emptied).run ts = d at hw' hc
  simp only [Calls.step, hw', ↓reduceIte]
  rcases hc with hc | hc <;> simp [hc]

/-- Laid, emptied, reloaded, laid again on its binding, reloaded: crossed, in its one place. -/
theorem relaid_crosses :
    let c := empty.run [.lay 0 false, .emptied, .reload, .relay 0, .reload]
    c.witness 0 = some true ∧ c.waiting = [0] := by
  simp [Calls.run, Calls.step, empty]

/-- A call the emptying reopen carried in memory, first laid after it: crossed at its first lay,
and still crossed after a power cut and a reload. -/
theorem carried_crosses :
    let c := empty.run [.lay 0 true, .crash, .reload]
    c.witness 0 = some true ∧ c.waiting = [0] := by
  simp [Calls.run, Calls.step, empty]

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
