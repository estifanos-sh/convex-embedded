/-!
docs/spec/queries/watches.yaml, Rebuilt, Stood: the device's unreleased writes apply over the deployment's
answer. Where the device cannot rebuild that result it keeps the shown answer while a write in it is
unreleased, and otherwise takes the deployment's copy.

Reads issued together are a `Handler` too: a read is given every earlier read's rows and may ignore
them, and none recorded before the first that met a write can have waited for that one.
-/

namespace Embedded.Shown

structure Row where
  id : Nat
  /-- What the index's first field holds: the parent's id, for an index by parent. -/
  under : Nat
  key : Nat := 0
  val : Nat := 0
deriving DecidableEq, Repr

abbrev Db := List Row

/-- One range as a handler names it: its first field, its keys in the order the read takes them
(descending as well as ascending), a filter on a row's value, and what in the rows it has been handed
ends it: a count for `first()` and `take(n)`, any test at all for a stream its handler breaks out of,
`none` where the handler cannot stop it, as in `collect()` and a page whose end is pinned. -/
structure Ask where
  under : Nat
  keys : List Nat
  filter : Option Nat := none
  stop : Option (List Row → Bool) := none

/-- The interval a read went through (docs/spec/runtime/dispatch.yaml, Tracked), and its filter. -/
structure Span where
  under : Nat
  filter : Option Nat
  keys : List Nat
deriving DecidableEq, Repr

/-- The rows at one key of a range that pass its filter: all that a read is handed there. -/
def cell (u : Nat) (f : Option Nat) (k : Nat) (db : Db) : List Row :=
  db.filter fun x => x.under == u && x.key == k && f.all (x.val == ·)

/-- The walk: key by key until `stop` says so. The rows, and the keys walked. -/
def walk (u : Nat) (f : Option Nat) (stop : Option (List Row → Bool)) (db : Db) :
    List Nat → List Row → List Row × List Nat
  | [], got => (got, [])
  | k :: ks, got =>
    if stop.any (· got) then (got, [])
    else
      let rest := walk u f stop db ks (got ++ cell u f k db)
      (rest.1, k :: rest.2)

def Ask.rows (a : Ask) (db : Db) : List Row := (walk a.under a.filter a.stop db a.keys []).1
def Ask.span (a : Ask) (db : Db) : Span :=
  ⟨a.under, a.filter, (walk a.under a.filter a.stop db a.keys []).2⟩

/-- Two stores hand a read the same rows at every key of a span. -/
def Same (s : Span) (a b : Db) : Prop :=
  ∀ k ∈ s.keys, cell s.under s.filter k a = cell s.under s.filter k b

theorem walk_same (u : Nat) (f : Option Nat) (stop : Option (List Row → Bool)) (a b : Db)
    (ks : List Nat) (got : List Row)
    (same : ∀ k ∈ (walk u f stop a ks got).2, cell u f k a = cell u f k b) :
    walk u f stop a ks got = walk u f stop b ks got := by
  induction ks generalizing got with
  | nil => rfl
  | cons k ks ih =>
    unfold walk at same ⊢
    split
    · rfl
    · rename_i more
      simp only [more, ite_false, Bool.false_eq_true] at same
      have here := same k (by simp)
      rw [← here]
      rw [ih (got ++ cell u f k a) fun j hj => same j (by simp [hj])]

inductive Write
  | put (x : Row)
  | delete (x : Row)

def Write.id : Write → Nat
  | .put x => x.id
  | .delete x => x.id

def Write.on (w : Write) (db : Db) : Db :=
  let rest := db.filter (·.id != w.id)
  match w with
  | .put x => x :: rest
  | .delete _ => rest

def over (ws : List Write) (db : Db) : Db := ws.foldl (fun db w => w.on db) db

/-- A handler: what it reads depends on what it read. -/
inductive Handler (α : Type)
  | give (a : α)
  | read (a : Ask) (k : List Row → Handler α)

variable {α : Type}

def exec : Handler α → Db → α × List Span
  | .give a, _ => (a, [])
  | .read a k, db =>
    let rest := exec (k (a.rows db)) db
    (rest.1, a.span db :: rest.2)

theorem exec_same (h : Handler α) (a b : Db) (same : ∀ s ∈ (exec h a).2, Same s a b) :
    exec h a = exec h b := by
  induction h with
  | give => rfl
  | read r k ih =>
    have here := walk_same r.under r.filter r.stop a b r.keys []
      (same (r.span a) (by simp [exec]))
    have rows : r.rows a = r.rows b := by unfold Ask.rows; rw [here]
    have span : r.span a = r.span b := by unfold Ask.span; rw [here]
    have rest := ih (r.rows a) fun t ht => same t (by simp [exec, ht])
    simp only [exec]
    rw [rest, rows, span]

theorem cell_write (u : Nat) (f : Option Nat) (k : Nat) {a b : Db} (w : Write)
    (h : cell u f k a = cell u f k b) : cell u f k (w.on a) = cell u f k (w.on b) := by
  have turn : ∀ db : Db, cell u f k (db.filter (·.id != w.id))
      = (cell u f k db).filter (·.id != w.id) := by
    intro db
    unfold cell
    rw [List.filter_filter, List.filter_filter]
    congr 1
    funext x
    exact Bool.and_comm _ _
  have rest : cell u f k (a.filter (·.id != w.id)) = cell u f k (b.filter (·.id != w.id)) := by
    rw [turn a, turn b, h]
  cases w with
  | put x =>
    simp only [Write.on, cell, List.filter_cons] at rest ⊢
    rw [show (Write.put x).id = x.id from rfl] at *
    rw [rest]
  | delete i => simpa [Write.on] using rest

theorem same_over {s : Span} (ws : List Write) {a b : Db} (h : Same s a b) :
    Same s (over ws a) (over ws b) := by
  induction ws generalizing a b with
  | nil => simpa [over] using h
  | cons w ws ih => exact ih fun k hk => cell_write _ _ _ w (h k hk)

/-! ## Which ranges the deployment's answer covers -/

/-- Each key of `s` was walked, under the same first field and with the same filter. -/
def covered (s : Span) (proved : List Span) : Bool :=
  s.keys.all fun k => proved.any fun t =>
    t.under == s.under && t.filter == s.filter && t.keys.contains k

/-- The rows an answer tells the device: those of the ranges its run walked. -/
def told (h : Handler α) (host : Db) : Db :=
  host.filter fun x => (exec h host).2.any fun s =>
    x.under == s.under && s.keys.contains x.key && s.filter.all (x.val == ·)

theorem told_same (h : Handler α) (host : Db) :
    ∀ s ∈ (exec h host).2, Same s (told h host) host := by
  intro s hs k hk
  unfold cell told
  rw [List.filter_filter]
  apply List.filter_congr
  intro x _
  by_cases p : (x.under == s.under && x.key == k && s.filter.all (x.val == ·)) = true
  · rw [p, Bool.true_and, List.any_eq_true]
    refine ⟨s, hs, ?_⟩
    simp only [Bool.and_eq_true, beq_iff_eq] at p ⊢
    exact ⟨⟨p.1.1, by simpa [p.1.2] using hk⟩, p.2⟩
  · simp only [Bool.not_eq_true] at p
    rw [p, Bool.false_and]

/-- **The run without the device's writes is the deployment's.** -/
theorem base (h : Handler α) (host : Db) : exec h (told h host) = exec h host :=
  (exec_same h host (told h host) fun s hs k hk => (told_same h host s hs k hk).symm).symm

theorem unbounded (u : Nat) (f : Option Nat) (a : Db) (ks : List Nat) (got : List Row) :
    (walk u f none a ks got).2 = ks := by
  induction ks generalizing got with
  | nil => rfl
  | cons k ks ih => unfold walk; simp [ih]

/-- What a run over the device's writes proves on its own: each read before the first that met a
write, and that one too where its handler cannot stop it. -/
def answered (met : Ask → Bool) : Handler α → Db → List Span
  | .give _, _ => []
  | .read a k, x =>
    if met a then (if a.stop.isNone then [a.span x] else [])
    else a.span x :: answered met (k (a.rows x)) x

/-- A read that met no write is handed what it is without them. -/
def Meets (met : List Write → Ask → Bool) : Prop :=
  ∀ ws a db, met ws a = false → a.rows (over ws db) = a.rows db ∧ a.span (over ws db) = a.span db

theorem answered_base (met : Ask → Bool) (h : Handler α) (x y : Db)
    (free : ∀ a, met a = false → a.rows x = a.rows y ∧ a.span x = a.span y) :
    ∀ s ∈ answered met h x, s ∈ (exec h y).2 := by
  induction h with
  | give => intro s hs; simp [answered] at hs
  | read a k ih =>
    intro s hs
    unfold answered at hs
    simp only [exec]
    split at hs
    · split at hs
      · rename_i none
        have none := Option.isNone_iff_eq_none.mp none
        have : a.span x = a.span y := by unfold Ask.span; rw [none, unbounded, unbounded]
        simp at hs; simp [hs, this]
      · simp at hs
    · rename_i no
      have eq := free a (by simpa using no)
      rcases List.mem_cons.mp hs with here | later
      · simp [here, eq.2]
      · rw [eq.1] at later
        exact List.mem_cons_of_mem _ (ih (a.rows y) s later)

/-- **A rebuilt result is right**: every range the run walked is covered, by whichever runs proved
it, or lies under a row made here that the answered version has nothing under. -/
theorem right (h : Handler α) (made : List Nat) (proved : List Span) (ws : List Write) (host : Db)
    (walked : ∀ s ∈ proved, s ∈ (exec h host).2) (unmade : ∀ x ∈ host, x.under ∉ made)
    (whole : ((exec h (over ws (told h host))).2.all fun s =>
      made.contains s.under || covered s proved) = true) :
    (exec h (over ws (told h host))).1 = (exec h (over ws host)).1 := by
  rw [exec_same h (over ws (told h host)) (over ws host)]
  intro s hs
  apply same_over
  intro k hk
  rcases Bool.or_eq_true _ _ ▸ List.all_eq_true.mp whole s hs with mine | cover
  · have none : ∀ db : Db, (∀ x ∈ db, x.under ∉ made) → cell s.under s.filter k db = [] := by
      intro db free
      unfold cell
      rw [List.filter_eq_nil_iff]
      intro x hx has
      simp only [Bool.and_eq_true, beq_iff_eq] at has
      exact free x hx (by simpa [has.1.1] using mine)
    rw [none (told h host) fun x hx => unmade x (List.mem_filter.mp hx).1, none host unmade]
  · obtain ⟨t, ht, w⟩ := List.any_eq_true.mp (List.all_eq_true.mp cover k hk)
    simp only [Bool.and_eq_true, beq_iff_eq, List.contains_iff_mem] at w
    have := told_same h host t (walked t ht) k w.2
    rwa [w.1.1, w.1.2] at this

/-! ## The machine -/

/-- Where a write of this device stands. Its device tells `ran` from `queued` by no event. -/
inductive Phase
  | queued
  | ran
  | heard
deriving DecidableEq, Repr

structure Own where
  n : Nat
  write : Write
  made : Bool
  phase : Phase := .queued

/-- A version of the deployment, and the writes of this device it carries. -/
abbrev Version := Db × List Nat

structure World (α : Type) where
  /-- Every version, the newest first. -/
  log : List Version
  /-- The version the held answer was read at, and how many there were then. -/
  seen : Db
  age : Nat := 0
  /-- Unreleased writes, in the order they were made. -/
  ws : List Own := []
  next : Nat := 1
  proved : List Span := []
  /-- The run without the writes was made since the last landing or restart. -/
  based : Bool := false
  /-- What stands on screen, and its record: one past the newest unreleased write in a table its run
  read, `0` for none and for the deployment's answer. -/
  shown : Option (α × Nat) := none
  /-- Runs without the writes, and landings and restarts, so far. -/
  second : Nat := 0
  begun : Nat := 1

inductive Event
  | write (w : Write)
  /-- The device makes a row. -/
  | make (x : Row)
  /-- The deployment runs write `n`; the device hears nothing. -/
  | run (n : Nat)
  | hear (n : Nat)
  | refuse (n : Nat)
  /-- Another client's write. -/
  | other (w : Write)
  /-- The answer read `back` versions ago lands. -/
  | land (back : Nat)
  | restart

def World.host (o : World α) : Version := o.log.headD ([], [])

/-- The rows made here that no push has carried. -/
def unpushed (ws : List Own) : List Nat :=
  (ws.filter fun e => e.made && e.phase == .queued).map (·.write.id)

/-- `w` hangs from a row the deployment never had: no client can name it there. -/
def orphan (ws : List Own) : Write → Bool
  | .put x => (unpushed ws).contains x.under
  | .delete _ => false

def turn (from_ to : Phase) (n : Nat) (ws : List Own) : List Own :=
  ws.map fun e => if e.n == n && e.phase == from_ then { e with phase := to } else e

def happen (o : World α) : Event → World α
  | .write w => { o with ws := o.ws ++ [⟨o.next, w, false, .queued⟩], next := o.next + 1 }
  | .make x =>
    if (o.seen :: o.log.map (·.1)).any (·.any (·.under == x.id)) then o
    else { o with ws := o.ws ++ [⟨o.next, .put x, true, .queued⟩], next := o.next + 1 }
  | .run n =>
    match o.ws.find? fun e => e.n == n && e.phase == .queued with
    | none => o
    | some e =>
      if orphan o.ws e.write then o
      else { o with
        log := (e.write.on o.host.1, n :: o.host.2) :: o.log, ws := turn .queued .ran n o.ws }
  | .hear n => { o with ws := turn .ran .heard n o.ws }
  | .refuse n => { o with ws := o.ws.filter fun e => !(e.n == n && e.phase == .queued) }
  | .other w => if orphan o.ws w then o else { o with log := (w.on o.host.1, o.host.2) :: o.log }
  | .land back =>
    match o.log.drop back with
    | [] => o
    | v :: old =>
      if old.length + 1 < o.age then o
      else { o with
        seen := v.1, age := old.length + 1, proved := [], based := false, begun := o.begun + 1
        ws := o.ws.filter fun e => !(e.phase == .heard && v.2.contains e.n) }
  | .restart => { o with proved := [], based := false, shown := none, begun := o.begun + 1 }

def World.writes (o : World α) : List Write := o.ws.map (·.write)
def World.made (o : World α) : List Nat := (o.ws.filter (·.made)).map (·.write.id)
/-- The run over the device's writes. -/
def World.mine (h : Handler α) (o : World α) : α × List Span :=
  exec h (over o.writes (told h o.seen))
def World.whole (h : Handler α) (o : World α) (proved : List Span) : Bool :=
  (o.mine h).2.all fun s => o.made.contains s.under || covered s proved

/-- What stands where the result cannot be rebuilt. -/
def World.fallen (h : Handler α) (o : World α) : α × Nat :=
  match o.shown with
  | some (v, n) => if o.ws.any (·.n < n) then (v, n) else ((exec h (told h o.seen)).1, 0)
  | none => ((exec h (told h o.seen)).1, 0)

/-- The record of the run: `near` says a write is in a table those ranges are of. -/
def World.mark (near : List Span → Write → Bool) (h : Handler α) (o : World α) : Nat :=
  (o.ws.filter fun e => near (o.mine h).2 e.write).foldl (fun m e => max m (e.n + 1)) 0

/-- The watch's run after an event. -/
def show_ (met : List Write → Ask → Bool) (near : List Span → Write → Bool) (h : Handler α)
    (o : World α) : World α :=
  let proved := o.proved ++ answered (met o.writes) h (over o.writes (told h o.seen))
  if o.whole h proved then { o with proved, shown := some ((o.mine h).1, o.mark near h) }
  else if o.based then { o with proved, shown := some (o.fallen h) }
  else
    let all := proved ++ (exec h (told h o.seen)).2
    { o with
      proved := all, based := true, second := o.second + 1
      shown := some (if o.whole h all then ((o.mine h).1, o.mark near h) else o.fallen h) }

def step (met : List Write → Ask → Bool) (near : List Span → Write → Bool) (h : Handler α)
    (o : World α) (e : Event) : World α :=
  show_ met near h (happen o e)

def runs (met : List Write → Ask → Bool) (near : List Span → Write → Bool) (h : Handler α)
    (o : World α) (es : List Event) : World α :=
  es.foldl (step met near h) o

/-! ## What holds in every order of events -/

/-- What every step keeps: the covered ranges are the answered run's, no version has a row under one
no push carried, and the second run is counted. -/
structure Sound (h : Handler α) (o : World α) : Prop where
  walked : ∀ s ∈ o.proved, s ∈ (exec h o.seen).2
  seen : ∀ x ∈ o.seen, x.under ∉ unpushed o.ws
  log : ∀ v ∈ o.log, ∀ x ∈ v.1, x.under ∉ unpushed o.ws
  once : o.second + (if o.based then 0 else 1) ≤ o.begun

theorem unpushed_sub {a b : List Own} (sub : ∀ e ∈ a, e.phase = .queued → e ∈ b) :
    ∀ i, i ∉ unpushed b → i ∉ unpushed a := by
  intro i no yes
  apply no
  simp only [unpushed, List.mem_map, List.mem_filter, Bool.and_eq_true, beq_iff_eq] at yes ⊢
  obtain ⟨e, ⟨mem, made, queued⟩, rfl⟩ := yes
  exact ⟨e, ⟨sub e mem queued, made, queued⟩, rfl⟩

theorem turn_sub {p q : Phase} (n : Nat) (ws : List Own) (moved : q ≠ .queued) :
    ∀ e ∈ turn p q n ws, e.phase = .queued → e ∈ ws := by
  intro e mem queued
  obtain ⟨d, hd, rfl⟩ := List.mem_map.mp mem
  split at queued
  · exact absurd queued moved
  · rename_i no; simpa [no] using hd

theorem on_under {w : Write} {ws : List Own} {db : Db} (named : orphan ws w = false)
    (free : ∀ x ∈ db, x.under ∉ unpushed ws) : ∀ x ∈ w.on db, x.under ∉ unpushed ws := by
  intro x hx
  cases w with
  | put y =>
    rcases List.mem_cons.mp hx with here | old
    · subst here; simpa [orphan] using named
    · exact free x (List.mem_filter.mp old).1
  | delete i => exact free x (List.mem_filter.mp hx).1

theorem happen_sound (h : Handler α) (o : World α) (e : Event) (s : Sound h o) :
    Sound h (happen o e) := by
  have host : ∀ x ∈ o.host.1, x.under ∉ unpushed o.ws := by
    unfold World.host
    cases eq : o.log with
    | nil => simp
    | cons v vs => simpa using s.log v (by simp [eq])
  have fewer : ∀ {ws : List Own}, (∀ e ∈ ws, e.phase = .queued → e ∈ o.ws) →
      (∀ x ∈ o.seen, x.under ∉ unpushed ws) ∧ (∀ v ∈ o.log, ∀ x ∈ v.1, x.under ∉ unpushed ws) :=
    fun sub => ⟨fun x hx => unpushed_sub sub _ (s.seen x hx),
      fun v hv x hx => unpushed_sub sub _ (s.log v hv x hx)⟩
  cases e with
  | write w =>
    have same : unpushed (o.ws ++ [⟨o.next, w, false, .queued⟩]) = unpushed o.ws := by
      simp [unpushed]
    exact ⟨s.walked, by simpa only [happen, same] using s.seen,
      by simpa only [happen, same] using s.log, s.once⟩
  | make x =>
    simp only [happen]
    split
    · exact s
    · rename_i free
      have grown : unpushed (o.ws ++ [⟨o.next, .put x, true, .queued⟩]) = unpushed o.ws ++ [x.id] := by
        simp [unpushed, Write.id]
      have none : ∀ db ∈ o.seen :: o.log.map (·.1), ∀ y ∈ db, y.under ≠ x.id := by
        intro db hdb y hy eq
        exact free (List.any_eq_true.mpr ⟨db, hdb, List.any_eq_true.mpr ⟨y, hy, by simp [eq]⟩⟩)
      refine ⟨s.walked, ?_, ?_, s.once⟩
      · intro y hy
        rw [grown]
        simp only [List.mem_append, List.mem_singleton, not_or]
        exact ⟨s.seen y hy, none o.seen (by simp) y hy⟩
      · intro v hv y hy
        rw [grown]
        simp only [List.mem_append, List.mem_singleton, not_or]
        exact ⟨s.log v hv y hy, none v.1 (List.mem_cons_of_mem _ (List.mem_map_of_mem hv)) y hy⟩
  | run n =>
    simp only [happen]
    split
    · exact s
    · rename_i e _
      split
      · exact s
      · rename_i named
        have sub := turn_sub (p := .queued) (q := .ran) n o.ws (by decide)
        refine ⟨s.walked, (fewer sub).1, ?_, s.once⟩
        intro v hv x hx
        rcases List.mem_cons.mp hv with here | old
        · subst here
          exact unpushed_sub sub _ (on_under (by simpa using named) host x hx)
        · exact (fewer sub).2 v old x hx
  | hear n =>
    have both := fewer (turn_sub (p := .ran) (q := .heard) n o.ws (by decide))
    exact ⟨s.walked, both.1, both.2, s.once⟩
  | refuse n =>
    have both := fewer (ws := o.ws.filter fun e => !(e.n == n && e.phase == .queued))
      fun e mem _ => (List.mem_filter.mp mem).1
    exact ⟨s.walked, both.1, both.2, s.once⟩
  | other w =>
    simp only [happen]
    split
    · exact s
    · rename_i named
      refine ⟨s.walked, s.seen, ?_, s.once⟩
      intro v hv x hx
      rcases List.mem_cons.mp hv with here | old
      · subst here; exact on_under (by simpa using named) host x hx
      · exact s.log v old x hx
  | land back =>
    simp only [happen]
    split
    · exact s
    · rename_i v old eq
      split
      · exact s
      · have both := fewer (ws := o.ws.filter fun e => !(e.phase == .heard && v.2.contains e.n))
          fun e mem _ => (List.mem_filter.mp mem).1
        have mem : v ∈ o.log := List.mem_of_mem_drop (i := back) (by simp [eq])
        refine ⟨by simp, both.2 v mem, both.2, ?_⟩
        have := s.once
        simp only [Bool.false_eq_true, ite_false]
        split at this <;> omega
  | restart =>
    refine ⟨by simp [happen], s.seen, s.log, ?_⟩
    have := s.once
    simp only [happen, Bool.false_eq_true, ite_false]
    split at this <;> omega

theorem show_sound {met : List Write → Ask → Bool} {near : List Span → Write → Bool}
    (meets : Meets met) (h : Handler α) (o : World α)
    (s : Sound h o) : Sound h (show_ met near h o) := by
  have more : ∀ t ∈ o.proved ++ answered (met o.writes) h (over o.writes (told h o.seen)),
      t ∈ (exec h o.seen).2 := by
    intro t ht
    rcases List.mem_append.mp ht with old | new
    · exact s.walked t old
    · rw [← base h o.seen]
      exact answered_base _ h _ _ (fun a no => meets _ a _ no) t new
  unfold show_
  simp only
  split
  · exact ⟨more, s.seen, s.log, s.once⟩
  · split
    · exact ⟨more, s.seen, s.log, s.once⟩
    · rename_i unbased
      refine ⟨?_, s.seen, s.log, ?_⟩
      · intro t ht
        rcases List.mem_append.mp ht with old | new
        · exact more t old
        · rwa [base h o.seen] at new
      · have := s.once
        simp only [unbased, Bool.false_eq_true, ite_false] at this
        simpa using this

theorem step_sound {met : List Write → Ask → Bool} {near : List Span → Write → Bool}
    (meets : Meets met) (h : Handler α) (o : World α)
    (e : Event) (s : Sound h o) : Sound h (step met near h o e) :=
  show_sound meets h _ (happen_sound h o e s)

/-- **Every order of events keeps it.** -/
theorem sound {met : List Write → Ask → Bool} {near : List Span → Write → Bool}
    (meets : Meets met) (h : Handler α) (o : World α)
    (es : List Event) (s : Sound h o) : Sound h (runs met near h o es) := by
  induction es generalizing o with
  | nil => exact s
  | cons e es ih => exact ih _ (step_sound meets h o e s)

theorem start (h : Handler α) (host : Db) :
    Sound h ({ log := [(host, [])], seen := host } : World α) :=
  ⟨by simp, by simp [unpushed], by simp [unpushed], by simp⟩

/-- **The second run happens at most once for each landing or restart.** -/
theorem once {met : List Write → Ask → Bool} {near : List Span → Write → Bool}
    (meets : Meets met) (h : Handler α) (host : Db)
    (es : List Event) :
    let o := runs met near h { log := [(host, [])], seen := host } es
    o.second ≤ o.begun := by
  have := (sound (near := near) meets h _ es (start h host)).once
  exact Nat.le_trans (Nat.le_add_right _ _) this

/-- **What stands on screen after a run is one of three**: the query over the answered version and
the device's writes; the answer that stood, a write in it still unreleased; or the deployment's own
answer. `limit` is the one premise the device cannot see: another client wrote under a row made here
whose push ran and whose result the device has not. -/
theorem stands {met : List Write → Ask → Bool} {near : List Span → Write → Bool}
    (meets : Meets met) (h : Handler α) (o : World α)
    (s : Sound h o) (limit : ∀ x ∈ o.seen, x.under ∉ o.made) :
    (show_ met near h o).shown = some ((exec h (over o.writes o.seen)).1, o.mark near h) ∨
      (∃ v n, o.shown = some (v, n) ∧ (∃ e ∈ o.ws, e.n < n) ∧ (show_ met near h o).shown = some (v, n)) ∨
      (show_ met near h o).shown = some ((exec h o.seen).1, 0) := by
  have proved := (show_sound (near := near) meets h o s).walked
  have rebuilt : ∀ p : List Span, (∀ t ∈ p, t ∈ (exec h o.seen).2) → o.whole h p = true →
      (o.mine h).1 = (exec h (over o.writes o.seen)).1 :=
    fun p walked whole => right h o.made p o.writes o.seen walked limit whole
  have fell : (∃ v n, o.shown = some (v, n) ∧ (∃ e ∈ o.ws, e.n < n) ∧ o.fallen h = (v, n)) ∨
      o.fallen h = ((exec h o.seen).1, 0) := by
    unfold World.fallen
    split
    · rename_i v n eq
      split
      · rename_i has
        obtain ⟨e, mem, lt⟩ := List.any_eq_true.mp has
        exact .inl ⟨v, n, eq, ⟨e, mem, by simpa using lt⟩, rfl⟩
      · exact .inr (by rw [base])
    · exact .inr (by rw [base])
  unfold show_ at proved ⊢
  simp only at proved ⊢
  split
  · rename_i whole
    simp only [whole, ite_true] at proved
    exact .inl (by rw [rebuilt _ proved whole])
  · rename_i part
    split
    · rcases fell with ⟨v, n, a, b, c⟩ | c
      · exact .inr (.inl ⟨v, n, a, b, by simp [c]⟩)
      · exact .inr (.inr (by simp [c]))
    · rename_i unbased
      simp only [part, unbased, ite_false, Bool.false_eq_true] at proved
      simp only
      split
      · rename_i whole
        exact .inl (by rw [rebuilt _ proved whole])
      · rcases fell with ⟨v, n, a, b, c⟩ | c
        · exact .inr (.inl ⟨v, n, a, b, by simp [c]⟩)
        · exact .inr (.inr (by simp [c]))

/-- **The limit needs a push that ran unheard**: while every row made here waits for its push, the
premise of `stands` holds by itself. -/
theorem unseen (h : Handler α) (o : World α) (s : Sound h o)
    (waits : ∀ e ∈ o.ws, e.made = true → e.phase = .queued) : ∀ x ∈ o.seen, x.under ∉ o.made := by
  intro x hx mem
  apply s.seen x hx
  simp only [World.made, unpushed, List.mem_map, List.mem_filter, Bool.and_eq_true, beq_iff_eq] at mem ⊢
  obtain ⟨e, ⟨he, made⟩, eq⟩ := mem
  exact ⟨e, ⟨he, made, waits e he made⟩, eq⟩

/-- **The keep ends with the writes**: with none unreleased, the deployment's answer stands. -/
theorem ends {met : List Write → Ask → Bool} {near : List Span → Write → Bool}
    (meets : Meets met) (h : Handler α) (o : World α)
    (s : Sound h o) (none : o.ws = []) :
    ∃ n, (show_ met near h o).shown = some ((exec h o.seen).1, n) := by
  rcases stands (near := near) meets h o s (by simp [World.made, none]) with a | ⟨v, n, _, ⟨e, mem, _⟩, _⟩ | c
  · exact ⟨_, by simpa [World.writes, none, over] using a⟩
  · simp [none] at mem
  · exact ⟨_, c⟩

/-- **A run that met no table of a waiting write leaves no record**: no queue of writes elsewhere
holds its answer. -/
theorem unrelated (near : List Span → Write → Bool) (h : Handler α) (o : World α)
    (far : ∀ e ∈ o.ws, near (o.mine h).2 e.write = false) : o.mark near h = 0 := by
  unfold World.mark
  rw [List.filter_eq_nil_iff.mpr fun e mem => by simp [far e mem]]
  rfl

/-- **Later writes do not extend a keep**: it ends once each write below its number is released. -/
theorem fixed (h : Handler α) (o : World α) (v : α) (n : Nat) (eq : o.shown = some (v, n))
    (past : ∀ e ∈ o.ws, n ≤ e.n) : o.fallen h = ((exec h o.seen).1, 0) := by
  have no : (o.ws.any (·.n < n)) = false := by
    rw [List.any_eq_false]
    intro e mem
    have := past e mem
    simp; omega
  simp [World.fallen, eq, no, base]

/-! ## Traces -/

/-- Any waiting write is met by every read: the coarsest `met`, and the fewest proved ranges. -/
def any_ (ws : List Write) (_ : Ask) : Bool := !ws.isEmpty

theorem any_meets : Meets any_ := by
  intro ws a db no
  cases ws with
  | nil => exact ⟨rfl, rfl⟩
  | cons => simp [any_] at no

/-- The table a range is of: tasks under `5` and past it, else a table for each first field. -/
def table (u : Nat) : Nat := min u 5
def Write.table : Write → Nat
  | .put x | .delete x => Shown.table x.under
def near_ (ranges : List Span) (w : Write) : Bool := ranges.any (Shown.table ·.under == w.table)

def upTo (n : Nat) : Option (List Row → Bool) := some fun got => n ≤ got.length

def all : List Nat := [0, 1, 2, 3]
def flag (v : Nat) : Row := ⟨1, 0, 0, v⟩
def at_ (host : Db) : World α := { log := [(host, [])], seen := host }
def screen (h : Handler α) (host : Db) (es : List Event) : Option α :=
  (runs any_ near_ h (at_ host) (.restart :: es)).shown.map (·.1)

/-- Row `1`'s value, and once it is `1` how many rows stand under `5`. -/
def counted : Handler (Nat × Nat) :=
  .read ⟨0, all, none, upTo 1⟩ fun flag =>
    if flag.any (·.val == 1) then .read ⟨5, all, none, none⟩ fun rows => .give (1, rows.length)
    else .give (0, 0)

/-- **Reds 232 to 234**: the write turns the query to a range no answer covered. The copy stands, and
the unruled run would count none where the deployment holds one. -/
theorem turned_copy :
    let host := [flag 0, ⟨9, 5, 0, 0⟩]
    screen counted host [.write (.put (flag 1))] = some (0, 0) ∧
      (exec counted (over [.put (flag 1)] (told counted host))).1 = (1, 0) ∧
      (exec counted (over [.put (flag 1)] host)).1 = (1, 1) := by decide

/-- A range covered once is not covered after the landing that turned the query from it. -/
theorem landed_copy :
    let host := [flag 1, ⟨9, 5, 0, 0⟩]
    let away := [.other (.put (flag 0)), .other (.put ⟨10, 5, 1, 0⟩), .land 0]
    screen counted host (away ++ [.write (.put (flag 1))]) = some (0, 0) := by decide

/-- The page under `2`, found by another field than its id, and how many rows stand under it. -/
def found : Handler (Option Nat) :=
  .read ⟨2, all, none, upTo 1⟩ fun page =>
    match page with
    | [] => .give none
    | p :: _ => .read ⟨p.id, all, none, none⟩ fun rows => .give (some rows.length)

def page : Row := ⟨5, 2, 0, 0⟩
def block (i : Nat) : Row := ⟨i, 5, i - 8, 0⟩

/-- **A page made here stays**, over another answer, more typing, and an open again offline; the
refusal of its push takes it, and a delete by another client once the push is released. -/
theorem page_stays :
    let made := [.make page, .write (.put (block 8)), .other (.put (flag 3)), .land 0]
    screen found [] made = some (some 1) ∧
      screen found [] (made ++ [.write (.put (block 9))]) = some (some 2) ∧
      screen found [] (made ++ [.restart]) = some (some 1) ∧
      screen found [] (made ++ [.refuse 2, .refuse 1]) = some none ∧
      screen found [] (made ++ [.run 1, .run 2, .other (.delete page), .land 0]) = some (some 1) ∧
      screen found [] (made ++ [.run 1, .run 2, .other (.delete page), .hear 1, .hear 2, .land 0])
        = some none := by decide

/-- **The limit** (docs/spec/queries/watches.yaml, Unseen): the push of the page ran, its result was lost and another client wrote under it.
A write that turns the query to the page counts it empty until each write in that answer is released,
the page's own release not enough; while the push waits, no client can have written there. -/
theorem lost_wrong :
    let theirs := [.other (.put (block 8)), .land 0, .write (.put (flag 1))]
    let lost := [.make page, .run 1] ++ theirs
    screen counted [flag 0] lost = some (1, 0) ∧
      (exec counted (over [.put (flag 1)] [block 8, page, flag 0])).1 = (1, 1) ∧
      screen counted [flag 0] (lost ++ [.hear 1, .land 0]) = some (1, 0) ∧
      screen counted [flag 0] (lost ++ [.hear 1, .run 2, .hear 2, .land 0]) = some (1, 1) ∧
      screen counted [flag 0] ([.make page] ++ theirs) = some (1, 0) := by decide

/-- The first row under `5`: `first()`. -/
def first : Handler (List Nat) := .read ⟨5, all, none, upTo 1⟩ fun rows => .give (rows.map (·.id))
/-- The first two rows under `5`: `take(2)`. -/
def two : Handler (List Nat) := .read ⟨5, all, none, upTo 2⟩ fun rows => .give (rows.map (·.id))

/-- A delete under `first()` opens keys no answer walked: the copy stands until the next. -/
theorem deleted_copy :
    let host : Db := [block 8, block 9]
    screen first host [.write (.delete (block 8))] = some [8] ∧
      screen first host [.write (.delete (block 8)), .run 1, .hear 1, .land 0] = some [9] := by decide

/-- A stream its handler breaks out of at the first done row. -/
def stream : Handler (List Nat) :=
  .read ⟨5, all, none, some fun got => got.any (·.val == 1)⟩ fun rows => .give (rows.map (·.id))

/-- **A read its handler can stop proves nothing once it met a write**, whether a count stops it or a
row's value: the write takes it past where the deployment's run ended. The stream's copy stands,
where the unruled run would end at the last row the device was told of. -/
theorem stopped_wrong :
    let host : Db := [block 8, ⟨9, 5, 1, 1⟩, block 10, block 11]
    let ws := [Write.put (block 9)]
    (exec first (over [.delete (block 8)] (told first host))).2 ≠ (exec first (told first host)).2 ∧
      (exec stream (over ws (told stream host))).2 ≠ (exec stream (told stream host)).2 ∧
      (exec stream (over ws (told stream host))).1.length = 2 ∧
      (exec stream (over ws host)).1.length = 4 ∧
      (screen stream host [.write (.put (block 9))]).map (·.length) = some 2 ∧
      (runs any_ near_ stream (at_ host) [.restart, .write (.put (block 9))]).shown.map (·.2)
        = some 0 := by decide

/-- The first row under `5` and its value. -/
def headed : Handler (List (Nat × Nat)) :=
  .read ⟨5, all, none, upTo 1⟩ fun rows => .give (rows.map fun x => (x.id, x.val))

/-- **A queue of writes elsewhere holds nothing**: the list rebuilt beside it has no record, so when a
delete in the list ends the rebuilding, another client's change still stands as it lands. -/
theorem queue_apart :
    let host : Db := [block 9, block 10]
    let apart := [.write (.put ⟨2, 3, 0, 0⟩), .other (.put (flag 1)), .land 0,
      .write (.delete (block 9))]
    screen headed host apart = some [(9, 0)] ∧
      screen headed host (apart ++ [.other (.put ⟨9, 5, 1, 7⟩), .land 0]) = some [(9, 7)] := by decide

/-- **The second run and `take(n)`**: none for the inserts that follow an answer, one when an answer
lands over a waiting write, however many writes follow. -/
theorem taken_once :
    let host : Db := [block 9, block 10]
    let count (es : List Event) := (runs any_ near_ two (at_ host) (.restart :: es)).second
    let w (i : Nat) := Event.write (.put (block i))
    count [] = 0 ∧ count [w 8, .write (.delete (block 8)), w 8] = 0 ∧
      count [w 8, .other (.put (flag 1)), .land 0] = 1 ∧
      count [w 8, .other (.put (flag 1)), .land 0, .write (.delete (block 8)), w 8, w 8] = 1 := by decide

/-- The value of row `1`, then the first row under `7` of that value: each write turns the filter. -/
def labelled : Handler (Nat × List Nat) :=
  .read ⟨0, all, none, upTo 1⟩ fun flag =>
    let v := (flag.map (·.val)).sum
    .read ⟨7, all, some v, none⟩ fun rows => .give (v, rows.map (·.id))

/-- **The device always one write ahead**: each new copy stands as it lands. -/
theorem ahead_copies :
    let w (v : Nat) := Event.write (.put (flag v))
    let go := [w 1, w 2, .run 1, .hear 1, .land 0]
    screen labelled [flag 0] go = some (1, []) ∧
      screen labelled [flag 0] (go ++ [w 3, .run 2, .hear 2, .land 0]) = some (2, []) := by decide

/-- **A kept answer**: another client turns the query from the range while this device's write that
turns it there waits. The answer that stood stays, until the write is refused or released; an open
again, which has no record, takes the copy. -/
theorem keep_holds :
    let host := [flag 1, ⟨9, 5, 0, 0⟩]
    let kept := [.write (.put (flag 1)), .other (.put (flag 0)), .land 0]
    screen counted host kept = some (1, 1) ∧
      screen counted host (kept ++ [.write (.put (flag 1)), .land 0]) = some (1, 1) ∧
      screen counted host (kept ++ [.refuse 1]) = some (0, 0) ∧
      screen counted host (kept ++ [.restart]) = some (0, 0) ∧
      screen counted host (kept ++ [.run 1, .hear 1, .land 0]) = some (1, 1) := by decide

/-- **Heard is not released**: an answer read before the write ran lands after its result, and the
write stays on screen. -/
theorem older_stays :
    let wrote := [.write (.put ⟨9, 5, 1, 7⟩), .other (.put (flag 1)), .run 1, .hear 1]
    screen headed [block 9] (wrote ++ [.land 1]) = some [(9, 7)] ∧
      screen headed [block 9] (wrote ++ [.land 1, .land 0]) = some [(9, 7)] := by decide

/-- **A limit of the keep**: of two writes in a kept answer the later is refused. What it wrote stays
on screen until the earlier one is released, where Convex's client drops it at once. -/
theorem refused_stays :
    let host := [flag 1, ⟨9, 5, 0, 0⟩]
    let kept := [.write (.put (flag 1)), .write (.put (block 8)), .other (.put (flag 0)), .land 0]
    screen counted host (kept ++ [.refuse 2]) = some (1, 2) ∧
      screen counted host (kept ++ [.refuse 2, .run 1, .hear 1, .land 0]) = some (1, 1) ∧
      screen counted host (kept ++ [.refuse 2, .refuse 1]) = some (0, 0) := by decide

end Embedded.Shown
