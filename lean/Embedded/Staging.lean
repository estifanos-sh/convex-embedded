/-!
# The staging of an audience generation

The executable model of `docs/spec/sync/keys.yaml, Staged` and `Paged` as the component keeps
them (`packages/embedded/src/component/staged.ts`): an audience's log of `Add`, `Remove` and
`Key` entries, and one staging head per generation, `live`, `keyed`, `superseded`, `reaped` or
`tainted`, holding the members it wrapped and a run of `Remove`s chained from the log's length
`base`. A page files wraps or extends the run; a call appends entries at the head, a `Remove`
tainting every live staging that wraps its member; a `Key` takes its staging's run, when the run
still chains from the head, and lands only while the staging wraps exactly the members the log
names past the run.

What is proved: a `Key` wraps every member the log names after it and no other; the run's
`Remove`s join the log in the step that appends their `Key`, directly before it, each member it
removes then unnamed; a live staging wraps no member a `Remove` appended since; and no staging
that left `live` is live again.
-/

namespace Embedded.Staging

/-- A staging's state, as `stagingStateValidator` lists them. -/
inductive State where
  | live | keyed | superseded | reaped | tainted
deriving DecidableEq, Repr

/-- An audience entry, by the member or generation it names. -/
inductive Op where
  | add (m : Nat)
  | remove (m : Nat)
  | key (g : Nat)
deriving DecidableEq, Repr

/-- One generation's staging: the members it wrapped, and its run of `Remove`s from `base`. -/
structure Staging where
  gen : Nat
  state : State
  wraps : List Nat
  base : Nat
  removes : List Nat
deriving DecidableEq, Repr

structure Ring where
  log : List Op
  stagings : List Staging
deriving Repr

/-- Whether `m` is named from `s` on after the entries `l`: the newest entry about it decides. -/
def namedFrom (s : Bool) : List Op → Nat → Bool
  | [], _ => s
  | .add n :: t, m => namedFrom (if n = m then true else s) t m
  | .remove n :: t, m => namedFrom (if n = m then false else s) t m
  | .key _ :: t, m => namedFrom s t m

def named (l : List Op) (m : Nat) : Bool := namedFrom false l m

/-- Every member an entry of `l` names. -/
def mentioned : List Op → List Nat
  | [] => []
  | .add n :: t => n :: mentioned t
  | .remove n :: t => n :: mentioned t
  | .key _ :: t => mentioned t

theorem namedFrom_append (s : Bool) (l₁ l₂ : List Op) (m : Nat) :
    namedFrom s (l₁ ++ l₂) m = namedFrom (namedFrom s l₁ m) l₂ m := by
  induction l₁ generalizing s with
  | nil => rfl
  | cons x t ih => cases x <;> simp [namedFrom, ih]

theorem namedFrom_mentioned (s : Bool) (l : List Op) (m : Nat) :
    namedFrom s l m = true → s = true ∨ m ∈ mentioned l := by
  induction l generalizing s with
  | nil => intro h; exact Or.inl h
  | cons x t ih =>
    intro h
    cases x with
    | add n =>
      rcases ih _ h with h' | h'
      · by_cases e : n = m
        · exact Or.inr (by simp [mentioned, e])
        · simp [e] at h'; exact Or.inl h'
      · exact Or.inr (by simp [mentioned, h'])
    | remove n =>
      rcases ih _ h with h' | h'
      · by_cases e : n = m
        · simp [e] at h'
        · simp [e] at h'; exact Or.inl h'
      · exact Or.inr (by simp [mentioned, h'])
    | key g => rcases ih _ h with h' | h'
               · exact Or.inl h'
               · exact Or.inr (by simpa [mentioned] using h')

theorem named_mentioned (l : List Op) (m : Nat) : named l m = true → m ∈ mentioned l := by
  intro h
  rcases namedFrom_mentioned false l m h with h' | h'
  · cases h'
  · exact h'

theorem named_key (l : List Op) (g m : Nat) : named (l ++ [.key g]) m = named l m := by
  simp [named, namedFrom_append, namedFrom]

theorem named_remove (l : List Op) (m : Nat) : named (l ++ [.remove m]) m = false := by
  simp [named, namedFrom_append, namedFrom]

theorem named_removes (l : List Op) (rs : List Nat) (m : Nat) (h : m ∈ rs) :
    named (l ++ rs.map .remove) m = false := by
  induction rs generalizing l with
  | nil => cases h
  | cons r t ih =>
    by_cases e : m ∈ t
    · have := ih (l ++ [.remove r]) e
      simpa using this
    · have hr : r = m := by
        rcases List.mem_cons.mp h with h | h
        · exact h.symm
        · exact absurd h e
      subst hr
      have hnot : ∀ x ∈ t, x ≠ r := fun x hx hxr => e (hxr ▸ hx)
      simp only [List.map_cons]
      show namedFrom false (l ++ Op.remove r :: t.map Op.remove) r = false
      rw [namedFrom_append]
      simp only [namedFrom, ↓reduceIte]
      clear ih h e
      induction t with
      | nil => rfl
      | cons x u ih =>
        simp only [List.map_cons, namedFrom]
        have hx : x ≠ r := hnot x (List.mem_cons_self ..)
        simp only [hx, ite_false]
        exact ih (fun y hy => hnot y (List.mem_cons_of_mem _ hy))

/-- The log a staging's `Key` lands on: its run, while the run chains from the head. -/
def taken (r : Ring) (s : Staging) : List Op :=
  if s.base = r.log.length then r.log ++ s.removes.map .remove else r.log

def find (r : Ring) (g : Nat) : Option Staging := r.stagings.find? (·.gen = g)

def replace (r : Ring) (s : Staging) : List Staging :=
  r.stagings.map fun t => if t.gen = s.gen then s else t

/-- Whether a staging wraps exactly the members `l` names, as `staged === members` and
`#file`'s check that each wrap names a member hold it. -/
def exact (l : List Op) (w : List Nat) : Bool :=
  (mentioned l).all (fun m => !named l m || w.contains m) && w.all (named l)

/-- A page of wraps `ms` of the live staging of `g`, each to a member named past its run. -/
def stageWraps (r : Ring) (g : Nat) (ms : List Nat) : Option Ring :=
  match find r g with
  | some s =>
    if s.state = .live ∧ ms.all (named (taken r s)) then
      some { r with stagings := replace r { s with wraps := s.wraps ++ ms } }
    else none
  | none => none

/-- A page of the run of `g`: a fresh run on the head, or one more page of a run that still
chains from it; each `Remove` names a member named past the run and wrapped by none of it. -/
def stageRun (r : Ring) (g : Nat) (ms : List Nat) (fresh : Bool) : Option Ring :=
  match find r g with
  | some s =>
    let s' : Staging :=
      if fresh then { s with base := r.log.length, removes := [] } else s
    if s.state = .live ∧ s'.base = r.log.length ∧ ms.Nodup ∧
        ms.all (fun m => named (taken r s') m && !s.wraps.contains m) ∧
        (∀ m ∈ ms, m ∉ s'.removes) then
      some { r with stagings := replace r { s' with removes := s'.removes ++ ms } }
    else none
  | none => none

/-- A call appending `ops` at the head: each `Remove` taints every live staging wrapping its
member. -/
def append (r : Ring) (ops : List Op) : Ring :=
  let removed := ops.filterMap fun | .remove m => some m | _ => none
  { log := r.log ++ ops
    stagings := r.stagings.map fun s =>
      if s.state = .live ∧ removed.any s.wraps.contains then { s with state := .tainted } else s }

/-- The `Key` of `g` on the log its run leaves: admitted only while its staging is live and wraps
exactly the members named there; it keys `g`, reaps every other live staging, and supersedes
the keyed one before it. -/
def key (r : Ring) (g : Nat) : Option Ring :=
  match find r g with
  | some s =>
    if s.state = .live ∧ exact (taken r s) s.wraps then
      some
        { log := taken r s ++ [.key g]
          stagings := r.stagings.map fun t =>
            if t.gen = g then { t with state := .keyed }
            else if t.state = .live then { t with state := .reaped }
            else if t.state = .keyed then { t with state := .superseded }
            else t }
    else none
  | none => none

theorem find_gen {r : Ring} {g : Nat} {s : Staging} (h : find r g = some s) : s.gen = g := by
  simpa using List.find?_some h

theorem find_mem {r : Ring} {g : Nat} {s : Staging} (h : find r g = some s) : s ∈ r.stagings :=
  List.mem_of_find?_eq_some h

/-- A `Key` wraps every member the log names after it, and only those. -/
theorem key_exact {r r' : Ring} {g : Nat} (h : key r g = some r') :
    ∃ s, find r g = some s ∧ ∀ m, named r'.log m = true ↔ m ∈ s.wraps := by
  unfold key at h
  split at h
  · rename_i s hs
    split at h
    · rename_i hc
      obtain ⟨_, hx⟩ := hc
      simp only [Option.some.injEq] at h
      subst h
      refine ⟨s, hs, fun m => ?_⟩
      simp only [named_key]
      simp only [exact, Bool.and_eq_true, List.all_eq_true] at hx
      obtain ⟨hall, hw⟩ := hx
      constructor
      · intro hn
        have := hall m (named_mentioned _ _ hn)
        simp [hn] at this
        exact this
      · intro hm
        exact hw m hm
    · cases h
  · cases h

/-- The run's `Remove`s join the log in the step that appends their `Key`, directly before it,
and every member they remove is then unnamed. -/
theorem key_run {r r' : Ring} {g : Nat} (h : key r g = some r') :
    ∃ rs : List Nat, r'.log = r.log ++ rs.map .remove ++ [.key g] ∧
      ∀ m ∈ rs, named r'.log m = false := by
  unfold key at h
  split at h
  · rename_i s _
    split at h
    · simp only [Option.some.injEq] at h
      subst h
      unfold taken
      by_cases hb : s.base = r.log.length
      · refine ⟨s.removes, by simp [hb], fun m hm => ?_⟩
        simp only [hb, ite_true, named_key]
        exact named_removes _ _ _ hm
      · exact ⟨[], by simp [hb], fun m hm => by cases hm⟩
    · cases h
  · cases h

/-- After a call, no live staging wraps a member one of its `Remove`s removed. -/
theorem append_taints (r : Ring) (ops : List Op) (m : Nat) (hm : Op.remove m ∈ ops) :
    ∀ s ∈ (append r ops).stagings, s.state = .live → m ∉ s.wraps := by
  intro s hs hl hw
  simp only [append, List.mem_map] at hs
  obtain ⟨t, _, ht⟩ := hs
  have hr : m ∈ ops.filterMap (fun | .remove m => some m | _ => none) :=
    List.mem_filterMap.mpr ⟨_, hm, rfl⟩
  by_cases c : t.state = .live ∧
      (ops.filterMap (fun | .remove m => some m | _ => none)).any t.wraps.contains = true
  · simp only [c, and_self, ite_true] at ht
    subst ht
    cases hl
  · simp only [c, ite_false] at ht
    subst ht
    apply c
    refine ⟨hl, ?_⟩
    simp only [List.any_eq_true, List.contains_iff_mem]
    exact ⟨m, hr, hw⟩

/-- A staging that left `live` stays out of it: through a call, a page or a `Key`. -/
theorem append_ended (r : Ring) (ops : List Op) (s : Staging) (hs : s ∈ (append r ops).stagings)
    (hl : s.state = .live) : ∃ t ∈ r.stagings, t.gen = s.gen ∧ t.state = .live := by
  simp only [append, List.mem_map] at hs
  obtain ⟨t, ht, e⟩ := hs
  by_cases c : t.state = .live ∧
      (ops.filterMap (fun | .remove m => some m | _ => none)).any t.wraps.contains = true
  · simp only [c, and_self, ite_true] at e
    subst e
    cases hl
  · simp only [c, ite_false] at e
    subst e
    exact ⟨_, ht, rfl, hl⟩

theorem key_ended {r r' : Ring} {g : Nat} (h : key r g = some r') (s : Staging)
    (hs : s ∈ r'.stagings) : s.state ≠ .live := by
  unfold key at h
  split at h
  · split at h
    · simp only [Option.some.injEq] at h
      subst h
      simp only [List.mem_map] at hs
      obtain ⟨t, _, e⟩ := hs
      intro hl
      by_cases a : t.gen = g
      · simp only [a, ite_true] at e; subst e; cases hl
      · by_cases b : t.state = .live
        · simp only [a, b, ite_false, ite_true] at e; subst e; cases hl
        · by_cases c : t.state = .keyed
          · simp only [a, c, ite_false, ite_true] at e; subst e; cases hl
          · simp only [a, b, c, ite_false] at e; subst e; exact b hl
    · cases h
  · cases h

/-- A `Key` leaves no staging live: the keyed one keyed, every other reaped or as it was. -/
theorem key_live {r r' : Ring} {g : Nat} (h : key r g = some r') :
    ∀ s ∈ r'.stagings, s.state ≠ .live :=
  key_ended h

/-- A page leaves every other staging as it was and its own live. -/
theorem stageWraps_live {r r' : Ring} {g : Nat} {ms : List Nat} (h : stageWraps r g ms = some r') :
    ∃ s, find r g = some s ∧ s.state = .live := by
  unfold stageWraps at h
  split at h
  · rename_i s hs
    split at h
    · rename_i hc
      exact ⟨s, hs, hc.1⟩
    · cases h
  · cases h

/-- A `Key` refused leaves the ring as it was: `none`, nothing written. -/
example :
    (key { log := [.add 1, .add 2], stagings := [⟨7, .live, [1], 0, []⟩] } 7).isNone = true := by
  decide

/-- A run that removes the unwrapped member lets the `Key` land, the `Remove` right before it. -/
example :
    ((stageRun { log := [.add 1, .add 2], stagings := [⟨7, .live, [1], 0, []⟩] } 7 [2] true).bind
      (key · 7)).map Ring.log = some [Op.add 1, Op.add 2, Op.remove 2, Op.key 7] := by
  decide

/-!
## The component's calls

The mutations `packages/embedded/src/component/keyrings.ts` `append` runs on an audience, as
transitions over the log and the stagings: a staging page (`Staged.stage`: wraps, and a run of
`Remove`s fresh on the head or chained from its tip) and an append (`Keyrings.append`: entries in
order, the call taking its staging's run when it chains from the run's tip, a re-add's `Remove`
deferred to the call's end, each `Key` through `Staged.key`). A call refused is `none`: Convex's
transaction writes nothing. `Staged` keeps one read of the live stagings a call, `cache`, which
its later steps trust; `Rule` names the two component fixes of rkeypaged2 (korvsyss), so the old
component is the same transitions with both off.
-/

/-- The component's rule: `keep`, a `Key` marks its own cached staging keyed; `one`, a device's
fresh staging reaps its earlier live one. -/
structure Rule where
  keep : Bool
  one : Bool
deriving DecidableEq, Repr

def Rule.current : Rule := ⟨true, true⟩
def Rule.old : Rule := ⟨false, false⟩

/-- A staging head: its generation, its stager's device, its state, its wraps and its run. -/
structure Head where
  gen : Nat
  device : Nat
  state : State
  wraps : List Nat
  base : Nat
  removes : List Nat
deriving DecidableEq, Repr

structure World where
  log : List Op
  heads : List Head
deriving DecidableEq, Repr

/-- One component call: a staging page, or an append whose wraps are its `Key`'s, taking the run
of `takes`'s staging. -/
inductive Call where
  | page (gen device : Nat) (wraps removes : List Nat) (fresh : Bool)
  | append (device : Nat) (ops : List Op) (wraps : List Nat) (takes : Option Nat)
deriving DecidableEq, Repr

/-- What one call holds as it runs: the log as written so far, the heads, `Staged`'s cached live
generations (`none` until read), the re-adds deferred, and the newest generation. -/
structure Pass where
  log : List Op
  heads : List Head
  cache : Option (List Nat)
  deferred : List Nat
  newest : Option Nat
deriving DecidableEq, Repr

def Head.view (h : Head) (log : List Op) : List Op :=
  if h.base = log.length then log ++ h.removes.map .remove else log

def setHead (hs : List Head) (h : Head) : List Head :=
  hs.map fun t => if t.gen = h.gen then h else t

def setState (hs : List Head) (g : Nat) (st : State) : List Head :=
  hs.map fun t => if t.gen = g then { t with state := st } else t

def lives (hs : List Head) : List Nat := (hs.filter (·.state = .live)).map (·.gen)

def Pass.read (p : Pass) : Pass × List Nat :=
  match p.cache with
  | some c => (p, c)
  | none => ({ p with cache := some (lives p.heads) }, lives p.heads)

/-- `Staged.#end`: the head patched to `st`, its cached copy no longer live. -/
def Pass.finish (p : Pass) (g : Nat) (st : State) : Pass :=
  { p with heads := setState p.heads g st, cache := p.cache.map (·.erase g) }

def stateOf (hs : List Head) (g : Nat) : Option State := (hs.find? (·.gen = g)).map (·.state)

/-- `Staged.#head`: the live staging of `g`, `d`'s own, or a fresh one on the head. -/
def Pass.open (rule : Rule) (p : Pass) (g d : Nat) : Option (Pass × Head) :=
  match p.heads.find? (·.gen = g) with
  | some h => if h.state = .live ∧ h.device = d then some (p, h) else none
  | none =>
    let p := if rule.one then
        let (p, c) := p.read
        c.foldl (fun p o =>
          if (p.heads.find? (·.gen = o)).any (·.device = d) then p.finish o .reaped else p) p
      else p
    let h : Head := ⟨g, d, .live, [], p.log.length, []⟩
    let p := { p with heads := p.heads ++ [h] }
    let (p, c) := p.read
    some ({ p with cache := some (if c.contains g then c else c ++ [g]) }, h)

/-- `Staged.#file`: each wrap to a member `log` names; one sent again is the one filed. -/
def file (log : List Op) (h : Head) (ws : List Nat) : Option Head :=
  ws.foldlM (fun h m =>
    if !named log m then none
    else if h.wraps.contains m then some h
    else some { h with wraps := h.wraps ++ [m] }) h

/-- `Staged.#run`: a page's `Remove`s, a fresh run on the head or chained from the run's tip. -/
def stage (log : List Op) (h : Head) (rs : List Nat) (fresh : Bool) : Option Head :=
  let h := if fresh then { h with base := log.length, removes := [] } else h
  if h.base ≠ log.length then none
  else rs.foldlM (fun h m =>
    if named (log ++ h.removes.map .remove) m ∧ !h.wraps.contains m
    then some { h with removes := h.removes ++ [m] } else none) h

/-- A staging page. -/
def page (rule : Rule) (w : World) (g d : Nat) (ws rs : List Nat) (fresh : Bool) : Option World := do
  guard (w.log.contains (.key g) = false)
  let (p, h) ← Pass.open rule ⟨w.log, w.heads, none, [], none⟩ g d
  let h ← if rs = [] then pure h else stage w.log h rs fresh
  let h ← file (h.view w.log) h ws
  pure ⟨w.log, setHead p.heads h⟩

def count (log : List Op) : Nat := ((mentioned log).eraseDups.filter (named log)).length

/-- `Staged.removed`: each cached live staging wrapping `m` tainted. -/
def Pass.removed (p : Pass) (m : Nat) : Pass :=
  let (p, c) := p.read
  c.foldl (fun p o =>
    if (p.heads.find? (·.gen = o)).any (·.wraps.contains m) then p.finish o .tainted else p) p

/-- `release`: a `Remove` of a named member; it taints what wraps it. -/
def Pass.release (p : Pass) (m : Nat) : Pass :=
  let named0 := named p.log m
  let p := { p with log := p.log ++ [.remove m] }
  if named0 then p.removed m else p

/-- `Staged.key`: admitted while its staging is live, `d`'s, and wraps as many as are named. -/
def Pass.key (rule : Rule) (p : Pass) (g d : Nat) (ws : List Nat) : Option Pass := do
  let (p, h) ← p.open rule g d
  let h ← file p.log h ws
  guard (h.wraps.length = count p.log)
  let p := { p with heads := setState (setHead p.heads h) g .keyed }
  let (p, c) := p.read
  let p := c.foldl (fun p o =>
    if o = g then (if rule.keep then { p with cache := p.cache.map (·.erase g) } else p)
    else p.finish o .reaped) p
  let p : Pass := match p.newest with
    | some k => if stateOf p.heads k = some State.keyed then
        { p with heads := setState p.heads k .superseded } else p
    | none => p
  pure { p with log := p.log ++ [Op.key g], newest := some g }

def readded (ops : List Op) : List Nat :=
  (ops.foldl (fun (acc : List Nat × List Nat) op => match op with
    | .remove m => (acc.1 ++ [m], acc.2)
    | .add m => (acc.1, if acc.1.contains m then acc.2 ++ [m] else acc.2)
    | .key _ => acc) ([], [])).2

/-- One entry of an append. -/
def Pass.entry (rule : Rule) (again : List Nat) (d : Nat) (ws : List Nat) (p : Pass) :
    Op → Option Pass
  | .add m =>
    if p.deferred.contains m then some { p with deferred := p.deferred.erase m, log := p.log ++ [.add m] }
    else some { p with log := p.log ++ [.add m] }
  | .remove m =>
    if again.contains m ∧ named p.log m then
      some { p with deferred := p.deferred ++ [m], log := p.log ++ [.remove m] }
    else some (p.release m)
  | .key g =>
    let p := p.deferred.foldl (fun p m => if named p.log m then p.removed m else p)
      { p with deferred := [] }
    p.key rule g d ws

/-- An append: an `Add` first of a member the log names as the call leaves it, its run taken, is
the call already landed, nothing written; a call taking a run takes it only while the run chains
from the head, and must key it. -/
def appended (rule : Rule) (w : World) (d : Nat) (ops : List Op) (ws : List Nat)
    (takes : Option Nat) : Option World := do
  let newest := (w.log.filterMap fun | .key g => some g | _ => none).getLast?
  let taken : Option (List Op × Option Nat) := match takes.bind fun g => w.heads.find? (·.gen = g) with
    | some h => if h.removes = [] then some (w.log, none)
        else if h.state = .live ∧ h.base = w.log.length then
          some (w.log ++ h.removes.map .remove, some h.gen)
        else none
    | none => some (w.log, none)
  let (log, run) ← taken
  match ops.head? with
  | some (.add m) =>
    if named log m then some w else land rule w d ops ws newest log run
  | _ => land rule w d ops ws newest log run
where
  land (rule : Rule) (w : World) (d : Nat) (ops : List Op) (ws : List Nat)
      (newest : Option Nat) (log : List Op) (run : Option Nat) : Option World := do
  let p ← ops.foldlM (Pass.entry rule (readded ops) d ws) ⟨log, w.heads, none, [], newest⟩
  guard (run.all fun g => ops.contains (.key g))
  let p := p.deferred.foldl (fun p m => if named p.log m then p.removed m else p) p
  pure ⟨p.log, p.heads⟩

def call (rule : Rule) (w : World) : Call → Option World
  | .page g d ws rs fresh => page rule w g d ws rs fresh
  | .append d ops ws takes => appended rule w d ops ws takes

/-- A sequence of calls, each refused one leaving the world as it was. -/
def calls (rule : Rule) (w : World) : List Call → World
  | [] => w
  | c :: cs => calls rule ((call rule w c).getD w) cs

def World.empty (ms : List Nat) : World := ⟨ms.map .add, []⟩

def stateOfW (w : World) (g : Nat) : Option State := stateOf w.heads g

/-! ### The three defects rkeypaged2 found, each against the old rule -/

/-- 1. A `Remove` after a `Key` in its call: the old rule taints the staging the `Key` just keyed. -/
example : stateOfW (calls .old (.empty [1, 2])
    [.append 9 [.key 5, .remove 2] [1, 2] none]) 5 = some .tainted := by decide +kernel
example : stateOfW (calls .current (.empty [1, 2])
    [.append 9 [.key 5, .remove 2] [1, 2] none]) 5 = some .keyed := by decide +kernel

/-- 2. A device restarting stagings: the old rule leaves every one live. -/
example : lives (calls .old (.empty [1, 2])
    [.page 5 9 [1] [] false, .page 6 9 [1] [] false, .page 7 9 [1] [] false]).heads
    = [5, 6, 7] := by decide +kernel
example : lives (calls .current (.empty [1, 2])
    [.page 5 9 [1] [] false, .page 6 9 [1] [] false, .page 7 9 [1] [] false]).heads
    = [7] := by decide +kernel

/-- 3. A re-key whose run removes a member it re-adds: the old device plan stages the re-add's
wrap in a page after the run, which is refused as not named. -/
example : (page .current (calls .current (.empty [1, 2]) [.page 5 9 [1] [2] true]) 5 9 [2] []
    false).isNone = true := by decide +kernel

/-- The current plan rides that wrap on the `Key`'s call, after its `Add`. Decided before the run
is taken, the `Add` of a member the log still names answered the call as already landed and the
`Key` wrote nothing: the staging stayed live (the rule before wreadd, `landed`). -/
def landedBefore (w : World) (d : Nat) (ops : List Op) (ws : List Nat) (g : Nat) : World :=
  match ops.head? with
  | some (.add m) => if named w.log m then w else (appended .current w d ops ws (some g)).getD w
  | _ => (appended .current w d ops ws (some g)).getD w

example : stateOfW (landedBefore (calls .current (.empty [1, 2]) [.page 5 9 [1] [2] true]) 9
    [.add 2, .key 5] [2] 5) 5 = some .live := by decide +kernel

/-- Decided against the log as the call leaves it, the same call keys staging 5. -/
example : stateOfW (calls .current (.empty [1, 2])
    [.page 5 9 [1] [2] true, .append 9 [.add 2, .key 5] [2] (some 5)]) 5 = some .keyed := by
  decide +kernel

/-- A retried lone `Add` of a member the log names is still answered landed, nothing written. -/
example : (appended .current (.empty [1, 2]) 9 [.add 2] [] none) = some (.empty [1, 2]) := by
  decide +kernel

/-- A re-add within one call, `Remove` then `Add`, defers the `Remove`: the staging wrapping the
member is not tainted, and the `Key` lands. -/
example : stateOfW (calls .current (.empty [1, 2])
    [.page 5 9 [1, 2] [] false, .append 9 [.remove 2, .add 2, .key 5] [] none]) 5
    = some .keyed := by decide +kernel

end Embedded.Staging
