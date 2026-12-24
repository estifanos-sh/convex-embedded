/-!
# Passes: a push's records share one transport and one crossing

`docs/spec/sync/push.yaml, Batch, Refused` and `docs/spec/fields/log.yaml, Hold`: how the deployment
runs the call `Batched` sends.

The deployment takes one record a call and refuses a call of more (`Batch`). That call is `push [r]`
(`lone_once`), and a writer's calls one after another are `serial`, the nested call a record that
every theorem here holds a pass to, so `closed_none` and `retired_last` are of those calls too. A
pass of several records, the rest of this model, is a sender's that carries more, which no
deployment runs.

A pass is one nested mutation. It runs the handlers of the records it takes one after another, each
on the rows as the handlers before it left them, then crosses into the component once. The crossing
judges and folds the records in order. It goes on past a record only where the next handler ran on
the state that record really leaves, so it stops after the first that is refused though its handler
returned, or that folds to something its handler did not leave, and before the first that is `stale`. A record whose
handler called a mutation ends its pass, for that call may have retired the device (`Rec.ends`).

A handler's patches wait for the crossing, so they need no undoing. An insert, a delete, a schedule,
a file and a nested call stand at once (`wrote`), and Convex undoes them only with the whole nested
call. So a pass cut short whose dropped runs wrote is rolled back, and the records it files run
again. The next pass takes at most twice what the last one filed. (A transport is generated for each
module, so the records of another module start a pass of their own; that adds passes, no runs.)

- `push_serial`: a push files exactly what one nested call a record files, outcome for outcome, and
  leaves the same state.
- `Docs.told_own`: `wrote` is what Convex's count of documents rose by while the handler ran, less
  what it rose by while the held patches went down. `Docs.number_misses`: less the number of those
  patches, it misses a write behind a patch that changes nothing, and the write stays
  (`Rec.stays`), so a crossing that goes on past it breaks `push_serial`.
- `refused_apart`: a refused record leaves no trace, and the records around it file as if it were
  never sent.
- `push_whole`: where no record ends the push (`stale`, and for a record after the first an
  `embeddedRekey` or no room, all `Verdict.stale` here), a push files every record it carries.
- `ordinary_once`: where every record folds to what its handler left or throws having written
  nothing, one pass and one crossing file them all, and each handler runs once.
- `runs_bound`: whatever is refused, a push runs at most four handlers a record it carries.
- `refused_runs`: the worst case counted, 100 records that all write and are all refused.
- `lone_once`: a push of one record never runs it twice.
- `retired_last`, `closed_none`: a record that retires its own device files and is the last of its
  push, and a closed row admits nothing after.
- `blind_told`: the crossing needs no word of which run retired: where that record ends its pass,
  closing the row it finds open files and closes the same. `placeholder_admits` and
  `unended_admits` are the two ways to let one more in.
- `text_reads`, `note_reads`, `insert_reads` and their writes: documents at 1, 8 and 100 records.

Not here: Convex's limits. A rolled-back run's reads stay spent, so a second run may not fit. Then
the push fails whole and files nothing, which `Batched.Step.fail` halves, down to a push of one
(`lone_once`). A pass takes one more record only while what it has spent fits twice, which keeps
that rare. Also assumed: a second run of a handler on the same state does what the first did, its
random draws and clock being the record's.
-/

namespace Embedded.Passes

inductive Outcome where
  | committed
  | refused
  deriving DecidableEq, Repr

/-- What the crossing makes of a run: it files, leaving `s`; or is refused; or is `stale`. -/
inductive Verdict (σ : Type) where
  | files (s : σ)
  | refuse
  | stale

/-- The documents written while a handler ran. -/
structure Docs where
  /-- The held patches of the records before it that its calls put down, each whether it changed its
  row: Convex writes no document for one that does not. -/
  flushed : List Bool
  /-- What its own calls wrote. A schedule, a file and a nested call are known apart, and count here. -/
  own : Nat

/-- What Convex's count rose by while the held patches went down. -/
def Docs.laid (d : Docs) : Nat := d.flushed.count true

/-- What Convex's count rose by while the handler ran, all the pass can see of its writes. -/
def Docs.used (d : Docs) : Nat := d.laid + d.own

/-- The pass's word for whether the handler wrote. -/
def Docs.told (d : Docs) : Bool := decide (d.laid < d.used)

/-- It says so exactly where the handler did. -/
theorem Docs.told_own (d : Docs) : d.told = decide (0 < d.own) := by
  simp [told, used]

/-- Taking off the number of patches instead, one that changes nothing hides a write. -/
theorem Docs.number_misses : ∃ d : Docs, 0 < d.own ∧ ¬ d.flushed.length < d.used :=
  ⟨⟨[false], 1⟩, by decide, by decide⟩

/-- A record's handler run on a state, and the crossing's judgment of that run. -/
structure Rec (σ : Type) where
  /-- The rows as the handler left them, or none where it threw. -/
  left : σ → Option σ
  docs : σ → Docs
  /-- The rows as its own writes leave them where it threw and nothing rolls them back. -/
  stays : σ → σ
  still : ∀ s, (docs s).own = 0 → stays s = s
  /-- Its handler called a mutation (`ctx.runMutation`), a component's or one that may reach a
  component, so it may have retired its own device: it is the last its pass runs. -/
  ends : σ → Bool
  verdict : σ → Verdict σ

variable {σ : Type} [DecidableEq σ]

/-- It wrote something only a rollback undoes, as the pass counts it. -/
def Rec.wrote (r : Rec σ) (s : σ) : Bool := (r.docs s).told

omit [DecidableEq σ] in
/-- A handler the pass takes to have written nothing leaves nothing behind. -/
theorem Rec.unwritten (r : Rec σ) (s : σ) (h : r.wrote s = false) : r.stays s = s := by
  rw [Rec.wrote, Docs.told_own] at h
  exact r.still s (by simpa using h)

/-- One nested call a record, as main runs them: what is filed, the state left, the records not
reached. A `stale` record ends the push. -/
def serial : List (Rec σ) → σ → List Outcome × σ × List (Rec σ)
  | [], s => ([], s, [])
  | r :: rs, s =>
    match r.verdict s with
    | .stale => ([], s, r :: rs)
    | .refuse => let (o, t, l) := serial rs s; (.refused :: o, t, l)
    | .files u => let (o, t, l) := serial rs u; (.committed :: o, t, l)

/-- The runs of a pass: each handler on what the one before it left. -/
def views : List (Rec σ) → σ → List (Rec σ × σ)
  | [], _ => []
  | r :: rs, v => (r, v) :: views rs ((r.left v).getD (r.stays v))

/-- The records a pass takes of `rs`: up to the first whose run ends it, that one among them. -/
def upto : List (Rec σ) → σ → List (Rec σ)
  | [], _ => []
  | r :: rs, v => if r.ends v then [r] else r :: upto rs ((r.left v).getD (r.stays v))

omit [DecidableEq σ] in
theorem upto_take (rs : List (Rec σ)) (s : σ) :
    ∃ n, upto rs s = rs.take n ∧ (rs ≠ [] → upto rs s ≠ []) := by
  induction rs generalizing s with
  | nil => exact ⟨0, rfl, fun h => absurd rfl h⟩
  | cons r rs ih =>
    simp only [upto]
    split
    · exact ⟨1, rfl, by simp⟩
    · obtain ⟨n, a, _⟩ := ih ((r.left s).getD (r.stays s))
      exact ⟨n + 1, by rw [a]; rfl, by simp⟩

inductive End where
  | all
  | short
  | stale
  deriving DecidableEq, Repr

structure Filed (σ : Type) where
  outs : List Outcome
  state : σ
  fin : End
  /-- The runs the crossing did not file as they stand. -/
  dropped : List (Rec σ × σ)
  /-- The runs it did: a rollback takes them back, so they run again. A record refused though its
  handler returned is filed from its judgment alone. -/
  stood : Nat

/-- The crossing. It sees the runs, never the state the next one should have had. -/
def cross : List (Rec σ × σ) → σ → Filed σ
  | [], s => ⟨[], s, .all, [], 0⟩
  | (r, v) :: xs, s =>
    match r.verdict v with
    | .stale => ⟨[], s, .stale, (r, v) :: xs, 0⟩
    | .refuse =>
      if r.left v = none ∧ r.wrote v = false then
        let f := cross xs (r.stays s)
        { f with outs := .refused :: f.outs, stood := f.stood + 1 }
      else ⟨[.refused], s, .short, (r, v) :: xs, 0⟩
    | .files u =>
      if r.left v = some u then
        let f := cross xs u
        { f with outs := .committed :: f.outs, stood := f.stood + 1 }
      else ⟨[.committed], u, .short, xs, 1⟩

def pass (rs : List (Rec σ)) (s : σ) : Filed σ := cross (views rs s) s

/-- Handlers run again: those whose runs stood, where a dropped run wrote. -/
def again (f : Filed σ) : Nat :=
  if f.dropped.any (fun (r, v) => r.wrote v) then f.stood else 0

/-- What `serial` files of `rs` from what a pass of its first records left. -/
theorem pass_serial (rs more : List (Rec σ)) (s : σ) :
    let f := pass rs s
    f.outs.length ≤ rs.length ∧
      (f.fin = .all → f.outs.length = rs.length) ∧
      (f.fin = .stale → serial (rs ++ more) s =
        (f.outs, f.state, (rs ++ more).drop f.outs.length)) ∧
      (f.fin ≠ .stale → rs ≠ [] → 0 < f.outs.length) ∧
      serial (rs ++ more) s =
        (let (o, t, l) := serial ((rs ++ more).drop f.outs.length) f.state; (f.outs ++ o, t, l)) := by
  induction rs generalizing s with
  | nil => simp [pass, views, cross]
  | cons r rs ih =>
    simp only [pass, views, cross]
    cases hv : r.verdict s with
    | stale => simp [serial, hv]
    | refuse =>
      by_cases h : r.left s = none ∧ r.wrote s = false
      · have i := ih s
        simp only [pass] at i
        simp only [h, and_self, ↓reduceIte, Option.getD_none, r.unwritten s h.2, List.length_cons,
          List.cons_append, List.drop_succ_cons, serial, hv]
        obtain ⟨a, b, c, d, e⟩ := i
        refine ⟨by omega, fun k => by rw [b k], fun k => ?_, fun _ _ => by omega, ?_⟩
        · rw [c k]
        · rw [e]
      · simp [h, serial, hv]
    | files u =>
      by_cases h : r.left s = some u
      · have i := ih u
        simp only [pass] at i
        simp only [h, ↓reduceIte, Option.getD_some, List.length_cons, List.cons_append,
          List.drop_succ_cons, serial, hv]
        obtain ⟨a, b, c, d, e⟩ := i
        refine ⟨by omega, fun k => by rw [b k], fun k => ?_, fun _ _ => by omega, ?_⟩
        · rw [c k]
        · rw [e]
      · simp [h, serial, hv]

structure Pushed (σ : Type) where
  outs : List Outcome
  state : σ
  left : List (Rec σ)
  runs : Nat
  passes : Nat

/-- A push: passes until every record is filed or one is `stale`, each taking at most `most`. -/
def go : Nat → Nat → List (Rec σ) → σ → Pushed σ
  | 0, _, rs, s => ⟨[], s, rs, 0, 0⟩
  | _ + 1, _, [], s => ⟨[], s, [], 0, 0⟩
  | fuel + 1, most, r :: rs, s =>
    let took := upto ((r :: rs).take most) s
    let f := pass took s
    let rest := (r :: rs).drop f.outs.length
    let ran := took.length + again f
    if f.fin = .stale then ⟨f.outs, f.state, rest, ran, 1⟩
    else
      let p := go fuel (2 * f.outs.length) rest f.state
      ⟨f.outs ++ p.outs, p.state, p.left, ran + p.runs, p.passes + 1⟩

def push (rs : List (Rec σ)) (s : σ) : Pushed σ := go rs.length rs.length rs s

theorem stood_le (xs : List (Rec σ × σ)) (s : σ) : (cross xs s).stood ≤ (cross xs s).outs.length := by
  induction xs generalizing s with
  | nil => simp [cross]
  | cons x xs ih =>
    obtain ⟨r, v⟩ := x
    simp only [cross]
    cases r.verdict v with
    | stale => simp
    | refuse =>
      by_cases h : r.left v = none ∧ r.wrote v = false
      · simpa [h] using ih (r.stays s)
      · simp [h]
    | files u =>
      by_cases h : r.left v = some u
      · simpa [h] using ih u
      · simp [h]

theorem again_le (rs : List (Rec σ)) (s : σ) :
    again (pass rs s) ≤ (pass rs s).outs.length := by
  have := stood_le (views rs s) s
  unfold again pass; split <;> omega

theorem go_serial (fuel most : Nat) (rs : List (Rec σ)) (s : σ) (hm : 0 < most ∨ rs = [])
    (hf : rs.length ≤ fuel) :
    ((go fuel most rs s).outs, (go fuel most rs s).state, (go fuel most rs s).left) = serial rs s ∧
      (go fuel most rs s).runs ≤ min most rs.length + 3 * rs.length := by
  induction fuel generalizing most rs s with
  | zero =>
    have : rs = [] := List.length_eq_zero_iff.mp (by omega)
    subst this; simp [go, serial]
  | succ fuel ih =>
    cases rs with
    | nil => simp [go, serial]
    | cons r rs =>
      have hm : 0 < most := hm.resolve_right (by simp)
      obtain ⟨n, hn, hne⟩ := upto_take ((r :: rs).take most) s
      have ht : upto ((r :: rs).take most) s ++ (r :: rs).drop (min n most) = r :: rs := by
        rw [hn, List.take_take, List.take_append_drop]
      have hl : (upto ((r :: rs).take most) s).length ≤ min most (r :: rs).length := by
        rw [hn, List.take_take, List.length_take]; omega
      have ne : upto ((r :: rs).take most) s ≠ [] := hne (by
        intro k
        have := congrArg List.length k
        simp only [List.length_take, List.length_cons, List.length_nil] at this; omega)
      obtain ⟨a, b, c, d, e⟩ := pass_serial (upto ((r :: rs).take most) s) ((r :: rs).drop (min n most)) s
      rw [ht] at c e
      have g := again_le (upto ((r :: rs).take most) s) s
      simp only [go]
      generalize hp : pass (upto ((r :: rs).take most) s) s = f at *
      by_cases hs : f.fin = .stale
      · simp only [hs, ↓reduceIte]
        exact ⟨(c hs).symm, by omega⟩
      · simp only [hs, ↓reduceIte]
        have k := d hs ne
        have hd : ((r :: rs).drop f.outs.length).length = (r :: rs).length - f.outs.length :=
          List.length_drop ..
        obtain ⟨x, y⟩ := ih (2 * f.outs.length) ((r :: rs).drop f.outs.length) f.state
          (Or.inl (by omega)) (by rw [hd]; simp only [List.length_cons] at hf ⊢; omega)
        refine ⟨?_, ?_⟩
        · rw [e, ← x]
        · rw [hd] at y
          have w : again f = 0 ∨ f.fin ≠ .all := by
            by_cases q : f.fin = .all
            · left
              have : f.dropped = [] := by
                rw [← hp] at q ⊢; exact all_drops _ _ q
              simp [again, this]
            · exact Or.inr q
          rcases w with w | w <;> omega
where
  all_drops : ∀ (xs : List (Rec σ)) (s : σ), (pass xs s).fin = .all → (pass xs s).dropped = [] := by
    intro xs
    induction xs with
    | nil => intro s _; rfl
    | cons r xs ih =>
      intro s
      simp only [pass, views, cross]
      cases r.verdict s with
      | stale => simp
      | refuse =>
        by_cases h : r.left s = none ∧ r.wrote s = false
        · simp only [h, and_self, ↓reduceIte, Option.getD_none]; exact ih (r.stays s)
        · simp [h]
      | files u =>
        by_cases h : r.left s = some u
        · simp only [h, ↓reduceIte, Option.getD_some]; exact ih u
        · simp [h]

/-- A push files what one nested call a record files, and leaves the same state and records. -/
theorem push_serial (rs : List (Rec σ)) (s : σ) :
    ((push rs s).outs, (push rs s).state, (push rs s).left) = serial rs s :=
  (go_serial _ _ rs s (by cases rs <;> simp) (Nat.le_refl _)).1

/-- At most four handlers run a record carried, whatever is refused. -/
theorem runs_bound (rs : List (Rec σ)) (s : σ) : (push rs s).runs ≤ 4 * rs.length := by
  have := (go_serial rs.length rs.length rs s (by cases rs <;> simp) (Nat.le_refl _)).2
  unfold push; omega

/-- A refused record leaves no trace: the records after it file from the state before it. -/
theorem refused_apart (r : Rec σ) (rs : List (Rec σ)) (s : σ) (h : r.verdict s = .refuse) :
    (push (r :: rs) s).outs = .refused :: (push rs s).outs ∧
      (push (r :: rs) s).state = (push rs s).state := by
  have a := push_serial (r :: rs) s
  have b := push_serial rs s
  simp only [serial, h, ← b] at a
  simp only [Prod.mk.injEq] at a
  exact ⟨a.1, a.2.1⟩

omit [DecidableEq σ] in
theorem serial_whole (rs : List (Rec σ)) (s : σ) (h : ∀ r ∈ rs, ∀ t, r.verdict t ≠ .stale) :
    (serial rs s).1.length = rs.length := by
  induction rs generalizing s with
  | nil => rfl
  | cons r rs ih =>
    have ih := fun t => ih t fun q m => h q (List.mem_cons_of_mem _ m)
    have := h r (List.mem_cons_self ..) s
    simp only [serial]
    cases k : r.verdict s <;> simp_all

/-- Where no record is `stale`, a push files every record it carries. -/
theorem push_whole (rs : List (Rec σ)) (s : σ) (h : ∀ r ∈ rs, ∀ t, r.verdict t ≠ .stale) :
    (push rs s).outs.length = rs.length := by
  have := serial_whole rs s h
  rw [← push_serial] at this; exact this

/-- A run the crossing files as it stands, or a throw that wrote nothing, that ends no pass. -/
def Rec.plain (r : Rec σ) : Prop :=
  ∀ t, r.ends t = false ∧ ((∃ u, r.verdict t = .files u ∧ r.left t = some u) ∨
    (r.verdict t = .refuse ∧ r.left t = none ∧ r.wrote t = false))

omit [DecidableEq σ] in
theorem plain_upto (rs : List (Rec σ)) (s : σ) (h : ∀ r ∈ rs, r.plain) : upto rs s = rs := by
  induction rs generalizing s with
  | nil => rfl
  | cons r rs ih =>
    simp only [upto, (h r (List.mem_cons_self ..) s).1, Bool.false_eq_true, ↓reduceIte]
    rw [ih _ fun q m => h q (List.mem_cons_of_mem _ m)]

theorem plain_all (rs : List (Rec σ)) (s : σ) (h : ∀ r ∈ rs, r.plain) :
    (pass rs s).fin = .all ∧ (pass rs s).dropped = [] := by
  induction rs generalizing s with
  | nil => exact ⟨rfl, rfl⟩
  | cons r rs ih =>
    have ih := fun t => ih t fun q m => h q (List.mem_cons_of_mem _ m)
    rcases (h r (List.mem_cons_self ..) s).2 with ⟨u, a, b⟩ | ⟨a, b, c⟩
    · simpa only [pass, views, cross, a, b, ↓reduceIte, Option.getD_some] using ih u
    · simpa only [pass, views, cross, a, b, c, and_self, ↓reduceIte, Option.getD_none] using
        ih (r.stays s)

/-- The ordinary push: one pass, one crossing, each handler once. -/
theorem ordinary_once (rs : List (Rec σ)) (s : σ) (h : ∀ r ∈ rs, r.plain) (hn : rs ≠ []) :
    (push rs s).runs = rs.length ∧ (push rs s).passes = 1 := by
  obtain ⟨r, rs, rfl⟩ := List.exists_cons_of_ne_nil hn
  obtain ⟨a, b⟩ := plain_all (r :: rs) s h
  have l := (pass_serial (r :: rs) [] s).2.1 a
  have e : ∀ n m (t : σ), go n m [] t = ⟨[], t, [], 0, 0⟩ := by intro n m t; cases n <;> rfl
  have t : (r :: rs).take (r :: rs).length = r :: rs := List.take_length ..
  have d : (r :: rs).drop (pass (r :: rs) s).outs.length = [] := by rw [l]; exact List.drop_length ..
  simp only [push, List.length_cons] at *
  simp only [go, t, plain_upto _ s h, d, e, a, again, b]
  simp

/-- A push of one record runs its handler once, whatever comes of it. -/
theorem lone_once (r : Rec σ) (s : σ) : (push [r] s).runs = 1 ∧ (push [r] s).passes = 1 := by
  have one : upto [r] s = [r] := by simp [upto]
  cases h : r.verdict s with
  | stale => simp [push, go, one, pass, views, cross, again, h]
  | refuse =>
    by_cases k : r.left s = none ∧ r.wrote s = false <;>
      simp [push, go, one, pass, views, cross, again, h, k]
  | files u =>
    by_cases k : r.left s = some u <;> simp [push, go, one, pass, views, cross, again, h, k]

/-- The worst a refusal does: every handler inserts a row and returns, and every record is refused.
Were each pass to take every record left, 100 would run 5,050 handlers. -/
def refuser : Rec Nat :=
  ⟨fun s => some (s + 1), fun _ => ⟨[], 1⟩, (· + 1), by simp, fun _ => false, fun _ => .refuse⟩

theorem refused_runs : [1, 8, 100].map (fun n => (push (List.replicate n refuser) 0).runs) =
    [1, 21, 297] := by decide +kernel

/-- One refused among 100 that insert, in the middle: those before it run twice, those after it
run once more than they file. -/
def inserter : Rec Nat :=
  ⟨fun s => some (s + 1), fun _ => ⟨[], 1⟩, (· + 1), by simp, fun _ => false, fun s => .files (s + 1)⟩

theorem refused_middle :
    (push (List.replicate 50 inserter ++ refuser :: List.replicate 49 inserter) 0).runs = 199 := by
  decide +kernel

/-! ## A record that retires its own device

The handler ends its writer's admission row with a stamp that reads as a placeholder in the
transaction that wrote it, and as a time in every later one. A crossing admits on the placeholder,
since the retiring record itself must file. Every later record of the push reads the same
placeholder. So the crossing that admits on it closes it, once, after its last record: closed at
the first settle, the row would refuse the retiring record behind it. And the retiring record ends
its pass: the crossing sees the row once, as the last run left it, never which run retired it.
-/

/-- A record of a device that its own handler may retire. Retiring is a component's mutation, so
only a rollback undoes it, and the call that reaches it ends the pass. -/
structure Act (σ : Type) extends Rec σ where
  retires : σ → Bool
  undone : ∀ s, retires s → (docs s).told
  last : ∀ s, retires s → ends s

/-- The record beside its writer's row, `true` once closed: a closed row admits nothing, and a
retiring record that files leaves it closed. -/
def Act.on (a : Act σ) : Rec (σ × Bool) where
  left := fun (s, _) => (a.left s).map (·, a.retires s)
  docs := fun (s, _) => a.docs s
  stays := fun (s, closed) => (a.stays s, closed)
  still := fun (s, _) h => by simp [a.still s h]
  ends := fun (s, _) => a.ends s
  verdict := fun (s, closed) =>
    if closed then .stale
    else match a.verdict s with
      | .files u => .files (u, a.retires s)
      | .refuse => .refuse
      | .stale => .stale

/-- A push files nothing of a device once its row is closed, in the push that closed it or later. -/
theorem closed_none (rs : List (Act σ)) (s : σ) :
    (push (rs.map Act.on) (s, true)).outs = [] ∧
      (push (rs.map Act.on) (s, true)).state = (s, true) := by
  have h := push_serial (rs.map Act.on) (s, true)
  cases rs with
  | nil => simp [push, go]
  | cons a rs =>
    simp only [List.map_cons, serial, Act.on, ↓reduceIte, Prod.mk.injEq] at h
    exact ⟨h.1, h.2.1⟩

/-- The record that retires its device files, and it is the last of its push. -/
theorem retired_last (a : Act σ) (rs : List (Act σ)) (s u : σ) (hv : a.verdict s = .files u)
    (hr : a.retires s = true) :
    (push ((a :: rs).map Act.on) (s, false)).outs = [.committed] ∧
      (push ((a :: rs).map Act.on) (s, false)).state = (u, true) ∧
      (push ((a :: rs).map Act.on) (s, false)).left = rs.map Act.on := by
  have h := push_serial ((a :: rs).map Act.on) (s, false)
  have t : serial (rs.map Act.on) (u, true) = ([], (u, true), rs.map Act.on) := by
    cases rs <;> simp [serial, Act.on]
  have v : a.on.verdict (s, false) = .files (u, true) := by simp [Act.on, hv, hr]
  simp only [List.map_cons, serial, v, t, Prod.mk.injEq] at h
  exact ⟨h.1, h.2.1, h.2.2⟩

/-- Some run of a pass retired the device: all its crossing reads of it. -/
def opened : List (Act σ) → σ → Bool
  | [], _ => false
  | a :: as, v => a.retires v || opened as ((a.left v).getD (a.stays v))

/-- The records of a pass, as `upto` takes them. -/
def taken : List (Act σ) → σ → List (Act σ)
  | [], _ => []
  | a :: as, v => if a.ends v then [a] else a :: taken as ((a.left v).getD (a.stays v))

/-- A crossing that judges each run as if its row stood, then closes the row it finds open. Where it
drops the run that retired, the rollback takes the retirement back with it (`Act.undone`). -/
def blind (as : List (Act σ)) (s : σ) : List Outcome × σ × Bool :=
  let f := pass (as.map Act.toRec) s
  (f.outs, f.state, opened as s && f.outs.length == as.length && f.outs.getLast? == some .committed)

omit [DecidableEq σ] in
theorem opened_some (as : List (Act σ)) (s : σ) (h : opened as s = true) : as ≠ [] := by
  rintro rfl; simp [opened] at h

/-- Where a retiring record ends its pass, the blind crossing files and closes what one told of
each run's retirement does. -/
theorem blind_told (as : List (Act σ)) (s : σ) :
    let f := pass ((taken as s).map Act.on) (s, false)
    blind (taken as s) s = (f.outs, f.state) := by
  induction as generalizing s with
  | nil => simp [taken, blind, pass, views, cross, opened]
  | cons a as ih =>
    by_cases e : a.ends s
    · cases hv : a.verdict s with
      | stale => simp [taken, e, blind, pass, views, cross, opened, Act.on, hv]
      | refuse =>
        by_cases h : a.left s = none ∧ (a.docs s).told = false
        · simp [taken, e, blind, pass, views, cross, opened, Act.on, Rec.wrote, hv, h]
        · simp [taken, e, blind, pass, views, cross, opened, Act.on, Rec.wrote, hv, h]
      | files u =>
        by_cases h : a.left s = some u <;>
          simp [taken, e, blind, pass, views, cross, opened, Act.on, hv, h]
    · have hr : a.retires s = false := by
        cases k : a.retires s with
        | false => rfl
        | true => exact absurd (a.last s k) e
      have i := fun t => ih t
      simp only [blind, pass, Prod.mk.injEq] at i
      have grow : ∀ (o : Outcome) (t : σ),
          (opened (taken as t) t && (o :: (cross (views ((taken as t).map Act.toRec) t) t).outs).length
              == (taken as t).length + 1 &&
            (o :: (cross (views ((taken as t).map Act.toRec) t) t).outs).getLast? ==
              some .committed) =
          (opened (taken as t) t && (cross (views ((taken as t).map Act.toRec) t) t).outs.length
              == (taken as t).length &&
            (cross (views ((taken as t).map Act.toRec) t) t).outs.getLast? == some .committed) := by
        intro o t
        cases k : opened (taken as t) t with
        | false => simp
        | true =>
          have ne := opened_some _ _ k
          have pos : 0 < (taken as t).length := List.length_pos_iff.mpr ne
          cases q : (cross (views ((taken as t).map Act.toRec) t) t).outs with
          | nil =>
            have z : ¬ (taken as t).length = 0 := by omega
            simp [ne]
          | cons x xs => simp
      cases hv : a.verdict s with
      | stale => simp [taken, e, blind, pass, views, cross, Act.on, hv]
      | refuse =>
        by_cases h : a.left s = none ∧ (a.docs s).told = false
        · obtain ⟨x, y⟩ := i s
          have g := grow .refused s
          have w := a.unwritten s h.2
          simp_all [taken, blind, pass, views, cross, Act.on, Rec.wrote, opened]
        · simp [taken, e, blind, pass, views, cross, Act.on, Rec.wrote, hv, h]
      | files u =>
        by_cases h : a.left s = some u
        · obtain ⟨x, y⟩ := i u
          have g := grow .committed u
          simp_all [taken, blind, pass, views, cross, Act.on, opened]
        · cases k : opened (taken as ((a.left s).getD (a.stays s))) ((a.left s).getD (a.stays s)) with
          | false => simp [taken, e, blind, pass, views, cross, Act.on, opened, hv, h, hr, k]
          | true =>
            have := opened_some _ _ k
            simp [taken, e, blind, pass, views, cross, Act.on, opened, hv, h, hr, k, this]

/-- Of three records the second retires the device. -/
def leaver : Act Nat :=
  ⟨⟨fun s => some (s + 1), fun _ => ⟨[], 1⟩, (· + 1), by simp, fun s => s = 1,
    fun s => .files (s + 1)⟩, (· = 1), fun _ _ => rfl, fun _ h => h⟩

/-- Main's crossing reads the placeholder as this record's, so it admits the one after it. -/
theorem placeholder_admits :
    (push ((List.replicate 3 leaver).map Act.toRec) 0).outs.length = 3 := by decide +kernel

/-- Closing the row is not enough: a pass that ran on past the retiring record files the next too,
for its one crossing reads an open row and cannot tell whose. -/
theorem unended_admits : blind (List.replicate 3 leaver) 0 = ([.committed, .committed, .committed], 3, true) := by
  decide +kernel

/-- Ended there, the pass files the retiring record and the push stops before the next. -/
theorem ended_stops :
    blind (taken (List.replicate 3 leaver) 0) 0 = ([.committed, .committed], 2, true) ∧
      (push ((List.replicate 3 leaver).map Act.on) (0, false)).outs = [.committed, .committed] := by
  decide +kernel

/-! ## Documents

Counted on main (f3183bab) for one record and split by step: what a push reads or writes once, and
what each record adds. A record adds its handler's own reads, and an insert its row and its `mints`
row. A body is read once however many records reach it, so a push over more chunks adds one a chunk.
-/

structure Cost where
  once : Nat
  each : Nat

/-- One pass over `n` records. -/
def Cost.shared (c : Cost) (n : Nat) : Nat := c.once + c.each * n

/-- One nested call and one crossing a record, as the batched push first ran them. -/
def Cost.looped (c : Cost) (n : Nat) : Nat := (c.once + c.each) * n

/-- One text field: the session, contract, admission, head and row, and three rows overwritten. -/
def textReads : Cost := ⟨8, 1⟩
def textWrites : Cost := ⟨3, 0⟩
/-- A notes block: three fields' heads and bodies, a name, a keyring; its handler reads four rows. -/
def noteReads : Cost := ⟨18, 4⟩
def noteWrites : Cost := ⟨6, 0⟩
def insertReads : Cost := ⟨4, 0⟩
def insertWrites : Cost := ⟨1, 2⟩

theorem text_reads : [1, 8, 100].map textReads.shared = [9, 16, 108] ∧
    [1, 8, 100].map textReads.looped = [9, 72, 900] := by decide

theorem note_reads : [1, 8, 100].map noteReads.shared = [22, 50, 418] ∧
    [1, 8, 100].map noteReads.looped = [22, 176, 2200] := by decide

theorem insert_reads : [1, 8, 100].map insertReads.shared = [4, 4, 4] ∧
    [1, 8, 100].map insertReads.looped = [4, 32, 400] := by decide

theorem writes : [1, 8, 100].map textWrites.shared = [3, 3, 3] ∧
    [1, 8, 100].map noteWrites.shared = [6, 6, 6] ∧
    [1, 8, 100].map insertWrites.shared = [3, 17, 201] := by decide

end Embedded.Passes
