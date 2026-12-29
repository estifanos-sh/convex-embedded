/-! docs/spec/queries/watches.yaml, Publish, Holds; docs/spec/queries.yaml, Shown, Proved, Offline, Together -/
set_option linter.unusedVariables false
set_option maxRecDepth 8192
namespace Embedded.Watches

structure Copy where
  id : Nat
  stands : Bool
  failed : Bool
  deriving DecidableEq, Repr

structure Run where
  through : Nat
  own : Bool
  deriving DecidableEq, Repr

inductive Basis where
  | unrun | reads | barred | awaited
  deriving DecidableEq, Repr

inductive Over where
  | copy | store | learn
  deriving DecidableEq, Repr

structure Facts where
  unreleased : List Nat
  online : Bool
  hidden : Bool
  hides : Bool
  owns : Bool
  rooms : Bool
  gated : Bool
  installed : Bool
  unsettled : Bool
  deriving DecidableEq, Repr

def Facts.first (f : Facts) : Option Nat := f.unreleased.head?
def Facts.last (f : Facts) : Nat := f.unreleased.getLast?.getD 0

inductive Pub where
  | nothing | copy (id : Nat) | run | owed
  deriving DecidableEq, Repr

structure Outcome where
  waiting : Bool
  upgraded : Bool
  own : Bool
  kept : Bool
  within : Bool
  returned : Bool
  deriving DecidableEq, Repr

inductive Event where
  | reached (hit beyond stored : Bool)
  | fetch
  | released (replaced : Bool)
  | answer (c : Copy) (stalled : Bool)
  | stall
  | ran (o : Option Outcome)
  | unshown
  | unlocked
  | online (stored : Option Copy) (tabled : Bool)
  | gate
  | cleared
  | scoped (hosted : Bool)
  | rerun
  deriving DecidableEq, Repr

def passed (first : Option Nat) (r : Run) : Bool :=
  match first with
  | none => true
  | some x => r.through < x

inductive State where
  | unanswered (last : Option (Copy × Option Run)) (owes : Bool)
  | device (returned : Bool) (owes : Bool)
  | landed (copy : Copy) (basis : Basis) (run : Option Run) (ahead : Bool) (owes : Option Over)
  | late (copy : Copy) (ahead : Bool)
  | uninstalled (copy : Copy) (ahead : Bool) (stored : Bool)
  deriving DecidableEq, Repr

structure Watch where
  state : State
  hosted : Bool
  first : Bool
  deriving DecidableEq, Repr

abbrev Next := Watch × List Pub

def ahead : State → Bool
  | .landed _ _ _ a _ | .late _ a | .uninstalled _ a _ => a
  | _ => false

def tell (f : Facts) (p : Pub) : List Pub :=
  if p ≠ .nothing ∧ f.online ∧ f.hides then [] else [p]

def settle (f : Facts) (w : Watch) : Watch :=
  match w.state with
  | .landed c b run a owes =>
    match b, a || !f.unreleased.isEmpty || f.owns || f.hidden, f.owns with
    | .unrun, true, _ | .awaited, _, _ | .barred, _, true =>
      { w with state := .landed c b run a (some .copy) }
    | .reads, true, _ => { w with state := .landed c b run a (some .store) }
    | _, _, _ =>
      match run with
      | some x => if !a && passed f.first x then { w with state := .landed c b none a owes } else w
      | none => w
  | .unanswered last _ => if f.online ∧ w.hosted ∧ !f.unsettled then w else { w with state := .unanswered last true }
  | .device r _ => if f.online ∧ w.hosted ∧ !f.unsettled then w else { w with state := .device r true }
  | .late .. | .uninstalled .. => w

def present (f : Facts) (w : Watch) (c : Copy) : Next :=
  match f.installed, w.state with
  | false, s => ({ w with state := .uninstalled c (ahead s) false }, [])
  | true, .landed k .unrun run a owes =>
    ({ w with state := .landed k .unrun run a (if w.first then owes else owes.or (some .learn)) },
      tell f (.copy c.id))
  | true, _ => (w, tell f (.copy c.id))

def land (f : Facts) (w : Watch) (c : Copy) (aheadIn : Bool) : Next :=
  let a := aheadIn || (ahead w.state && f.rooms)
  if f.unreleased.isEmpty && !a && !f.hidden && !f.owns then
    present f { w with state := .landed c .unrun none a none } c
  else
    ({ w with state := .landed c .unrun (match w.state with
        | .landed _ _ run _ _ => run
        | _ => none) a (some .copy) }, [])

def kept (run : Option Run) (first : Option Nat) : Option Run :=
  match run, first with
  | some r, some x => if r.through ≥ x then some { r with own := false } else none
  | _, _ => none

def withdraw (f : Facts) (w : Watch) : Next :=
  ({ w with state := .unanswered (match w.state with
      | .landed c _ run _ _ => some (c, run)
      | .late c _ | .uninstalled c _ _ => some (c, none)
      | .unanswered l _ => l
      | .device .. => none) (!w.hosted || !f.online) }, [.nothing])

def restore (w : Watch) (c : Copy) (a : Bool) (run : Option Run) : Watch :=
  { w with state := .landed c .unrun run a (some .copy) }

def unshown (f : Facts) (w : Watch) : Watch :=
  match w.state with
  | .landed c _ run a _ => restore w c a run
  | _ => settle f w

def rerun (f : Facts) (w : Watch) : Watch :=
  settle f (match w.state with
    | .landed c _ run a owes => { w with state := .landed c .awaited run a owes }
    | _ => w)

def ranLanded (f : Facts) (w : Watch) (c : Copy) (b : Basis) (run : Option Run) (a : Bool)
    (over : Over) (o : Outcome) : Next :=
  let to (b : Basis) (run : Option Run) (owes : Option Over) : Watch :=
    { w with state := .landed c b run a owes }
  let behind := a || !f.unreleased.isEmpty
  let stands (b : Basis) : Next :=
    match kept run f.first with
    | some r => (to b (some r) none, [])
    | none => present f (to b none none) c
  match over, o.waiting with
  | .copy, true | .store, true =>
    if behind then (to .awaited none none, []) else present f (to b run none) c
  | .copy, false =>
    if o.own && !o.kept then (to .reads (some ⟨f.last, true⟩) none, tell f .run)
    else if o.upgraded || c.failed || o.kept then stands .barred
    else if behind then (to .reads run (some .store), [])
    else present f (to .reads none none) c
  | .store, false =>
    match b with
    | .reads =>
      if (behind && !o.upgraded && o.within) || (o.own && !o.kept) then
        (to .reads (some ⟨f.last, o.own⟩) none, tell f .run)
      else stands .reads
    | _ => (to b run none, [])
  | .learn, _ =>
    (to (if o.waiting || o.own || o.upgraded || c.failed || o.kept then .awaited else .reads) run none, [])

def step (f : Facts) (w : Watch) : Event → Next
  | .reached hit beyond stored =>
    match w.state with
    | .landed c .unrun run a owes => (settle f { w with state := .landed c .unrun run (a || beyond) owes }, [])
    | .landed c b run a owes =>
      if hit then (settle f { w with state := .landed c b run (a || beyond) owes }, []) else (w, [])
    | .uninstalled c a s => ({ w with state := .uninstalled c (a || (hit && beyond)) (s || stored) }, [])
    | _ => if hit then (settle f w, []) else (w, [])
  | .fetch =>
    match w.state with
    | .uninstalled c a true => land f w c a
    | _ => (w, [])
  | .released replaced =>
    match w.state with
    | .landed c b (some x) a owes =>
      if x.own || !passed f.first x then (w, [])
      else if a then ({ w with state := .landed c b (some x) a (some .copy) }, [])
      else if w.hosted && replaced then ({ w with state := .landed c b none a owes }, [])
      else present f { w with state := .landed c b none a owes } c
    | _ => (w, [])
  | .answer c stalled =>
    match f.gated, stalled, w.state with
    | true, _, .unanswered last owes => ({ w with state := .unanswered (some (c, last.bind (·.2))) owes }, [])
    | true, _, .device _ owes => ({ w with state := .unanswered (some (c, none)) owes }, [])
    | true, _, _ => ({ w with state := .unanswered (some (c, none)) false }, [])
    | false, true, s => ({ w with state := .late c (ahead s) }, [.owed])
    | false, false, _ => land f w c c.stands
  | .stall =>
    match w.state with
    | .landed c _ _ a _ | .late c a | .uninstalled c a _ => ({ w with state := .late c a }, [.owed])
    | _ => (w, [])
  | .ran o =>
    match w.state, o with
    | .landed c b run a (some _), none => ({ w with state := .landed c b run a none }, [])
    | .landed c b run a (some over), some o => ranLanded f w c b run a over o
    | .unanswered last true, none => ({ w with state := .unanswered last false }, [])
    | .unanswered last true, some o =>
      if o.waiting || o.upgraded then ({ w with state := .unanswered last false }, [])
      else
        ({ w with state := if last.isSome then .unanswered last false else .device o.returned false },
          tell f .run)
    | .device r true, none => ({ w with state := .device r false }, [])
    | .device _ true, some o =>
      if o.waiting || o.upgraded then ({ w with state := .unanswered none false }, [])
      else ({ w with state := .device o.returned false }, tell f .run)
    | _, _ => (w, [])
  | .unshown => (unshown f w, [])
  | .unlocked =>
    (unshown f w, match w.state with
      | .landed _ _ (some _) _ _ => tell f .run
      | _ => [])
  | .online stored tabled =>
    match f.online, w.hosted && !f.unsettled, w.state with
    | true, true, .device false _ => ({ w with state := .unanswered none false }, [])
    | true, true, .device true _ => ({ w with state := .device true false }, [])
    | true, true, .unanswered last _ => ({ w with state := .unanswered last false }, [])
    | true, _, _ => (w, [])
    | false, _, s =>
      let w := match s, w.hosted, stored with
        | .late c _, _, _ => restore w c true none
        | .unanswered last _, true, none => { w with state := .unanswered last true }
        | .unanswered last owes, true, some c =>
          if f.gated then { w with state := .unanswered (some (c, last.bind (·.2))) owes }
          else restore w c c.stands none
        | _, _, _ => w
      (if f.hidden ∧ tabled then rerun f w else w, [])
  | .gate =>
    match f.gated, w.state with
    | true, _ => withdraw f w
    | false, .unanswered (some (c, run)) _ =>
      (restore w c c.stands (kept run f.first), if (kept run f.first).isSome then tell f .run else [])
    | false, _ => (settle f w, [])
  | .cleared => ({ w with state := .unanswered none (!w.hosted || !f.online) }, [.nothing])
  | .scoped h =>
    if w.hosted = h then (w, [])
    else
      ({ w with hosted := h, state := match w.state with
          | .unanswered _ owes => .unanswered none owes
          | s => s }, [])
  | .rerun => (rerun f w, [])

def opened (f : Facts) (hosted first : Bool) (stored : Option Copy) : Next :=
  match f.gated, stored with
  | false, some c => land f ⟨.unanswered none false, hosted, first⟩ c c.stands
  | gated, stored =>
    (⟨.unanswered (if gated then stored.map (·, none) else none) !(hosted && f.online && !f.unsettled), hosted, first⟩, [])

theorem cleared_keeps_nothing (f : Facts) (w : Watch) :
    ∃ owes, (step f w .cleared).1.state = .unanswered none owes ∧ (step f w .cleared).2 = [.nothing] :=
  ⟨_, rfl, rfl⟩

example : (step ⟨[], true, false, false, false, false, false, true, false⟩
    (withdraw ⟨[], true, false, false, false, false, true, true, false⟩
      ⟨.landed ⟨0, false, false⟩ .reads none false none, true, false⟩).1 .gate).1.state =
    .landed ⟨0, false, false⟩ .unrun none false (some .copy) := by decide
example : (step ⟨[], true, false, false, false, false, false, true, false⟩
    (step ⟨[], true, false, false, false, false, true, true, false⟩
      ⟨.landed ⟨0, false, false⟩ .reads none false none, true, false⟩ .cleared).1 .gate).1.state =
    .unanswered none false := by decide

example : opened ⟨[], true, false, false, false, false, false, true, true⟩ true false none =
    (⟨.unanswered none true, true, false⟩, []) := by decide
example : settle ⟨[], true, false, false, false, false, false, true, true⟩
    ⟨.unanswered none false, true, false⟩ = ⟨.unanswered none true, true, false⟩ := by decide
example : (step ⟨[], true, false, false, false, false, false, true, true⟩
    ⟨.unanswered none true, true, false⟩ (.online none false)).1.state = .unanswered none true := by
  decide

theorem ran_owed (f : Facts) (w : Watch) (o : Option Outcome)
    (h : match w.state with
      | .landed _ _ _ _ owes => owes = none
      | .unanswered _ owes | .device _ owes => owes = false
      | _ => True) : step f w (.ran o) = (w, []) := by
  obtain ⟨s, hosted, first⟩ := w
  cases s <;> cases o <;> simp_all [step]

def silent (f : Facts) (w : Watch) (e : Event) : Bool :=
  match w.state, (step f w e).1.state with
  | .landed c _ (some _) _ _, .landed c' _ none _ owes => c == c' && owes.isNone && (step f w e).2.isEmpty
  | _, _ => false
example : silent ⟨[], true, false, false, false, false, false, true, false⟩
    ⟨.landed ⟨0, false, false⟩ .reads (some ⟨0, true⟩) false none, true, false⟩ (.reached true false false)
    = true := by decide

inductive Key where
  | owes
  | stored
  | unrun
  | ran
  | uninstalled
  | query (q : Nat)
  | provider (p : Nat)
  | read (k : Nat)
  deriving DecidableEq, Repr

structure Filed where
  watch : Watch
  provider : Nat
  query : Nat
  reads : List Nat
  deriving DecidableEq, Repr

def keys (x : Filed) : List Key :=
  (match x.watch.state with
    | .landed _ b run _ owes =>
      (if owes.isSome then [Key.owes] else []) ++ (if b = .unrun then [.unrun] else []) ++
        (if run.isSome then [.ran] else [])
    | .unanswered _ true | .device _ true => [.owes]
    | .uninstalled _ _ true => [.stored]
    | _ => []) ++
  (match x.watch.state with
    | .uninstalled .. => [.uninstalled]
    | _ => []) ++
  (if x.watch.hosted then [.query x.query] else []) ++ [.provider x.provider] ++ x.reads.map .read

abbrev Table := List (Nat × Filed)
def woken (ks : List Key) (x : Filed) : Bool := (keys x).any fun k => ks.contains k

def wake (ks : List Key) : Table → List Nat
  | [] => []
  | (id, x) :: rest => if woken ks x then id :: wake ks rest else wake ks rest

theorem wake_all (ks : List Key) (t : Table) (id : Nat) (x : Filed) :
    (id, x) ∈ t → woken ks x = true → id ∈ wake ks t := by
  intro h hw
  induction t with
  | nil => simp at h
  | cons y rest ih =>
    obtain ⟨yid, yx⟩ := y
    simp only [wake]
    rcases List.mem_cons.mp h with heq | hin
    · cases heq; simp [hw]
    · split <;> simp [ih hin]

theorem wake_only (ks : List Key) (t : Table) (id : Nat) :
    id ∈ wake ks t → ∃ x, (id, x) ∈ t ∧ woken ks x = true := by
  induction t with
  | nil => intro h; simp [wake] at h
  | cons y rest ih =>
    obtain ⟨yid, yx⟩ := y
    intro h
    simp only [wake] at h
    split at h
    · rename_i hw
      rcases List.mem_cons.mp h with heq | hin
      · exact ⟨yx, by simp [heq], hw⟩
      · obtain ⟨x, hx, hw'⟩ := ih hin
        exact ⟨x, by simp [hx], hw'⟩
    · obtain ⟨x, hx, hw'⟩ := ih h
      exact ⟨x, by simp [hx], hw'⟩

abbrev Index := List (Key × Nat)
abbrev Rows := Nat → Option Filed

def keysOf : Option Filed → List Key
  | some x => keys x
  | none => []

def indexed (t : Rows) (ix : Index) : Prop := ∀ k id, (k, id) ∈ ix ↔ k ∈ keysOf (t id)

def put (t : Rows) (ix : Index) (id : Nat) (x' : Option Filed) : Rows × Index :=
  (fun i => if i = id then x' else t i,
    (ix.filter fun e => !(e.2 == id && (keysOf (t id)).contains e.1)) ++
      (keysOf x').map fun k => (k, id))

theorem index_kept (t : Rows) (ix : Index) (id : Nat) (x' : Option Filed) :
    indexed t ix → indexed (put t ix id x').1 (put t ix id x').2 := by
  intro hs k i
  have hki := hs k i
  by_cases hi : i = id
  · subst hi
    simp only [put, ite_true, List.mem_append, List.mem_filter, List.mem_map]
    constructor
    · rintro (⟨hin, hno⟩ | ⟨k', hk', heq⟩)
      · have := hki.mp hin
        simp_all
      · cases heq; exact hk'
    · intro h
      exact Or.inr ⟨k, h, rfl⟩
  · simp only [put, hi, ite_false, List.mem_append, List.mem_filter, List.mem_map]
    constructor
    · rintro (⟨hin, _⟩ | ⟨k', _, heq⟩)
      · exact hki.mp hin
      · cases heq; exact absurd rfl hi
    · intro h
      exact Or.inl ⟨hki.mpr h, by simp [hi]⟩

theorem late_owes_nothing (x : Filed)
    (h : (∃ c a, x.watch.state = .late c a) ∨ ∃ c a s, x.watch.state = .uninstalled c a s) :
    Key.owes ∉ keys x := by
  rcases h with ⟨c, a, h⟩ | ⟨c, a, s, h⟩
  · simp [keys, h]
  · cases s <;> simp [keys, h]

end Embedded.Watches
