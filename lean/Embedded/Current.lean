/-!
docs/spec/queries/watches.yaml, Upgraded: which rows a run read and did not return let the device's
run answer online.

The deployment's answer carries nothing of such a row, so what the store holds of it is as new as
whatever last told the device: an answer that returned it, or the device's own insert of it. The
rule that asked only whether some page lists the row and none in use returns it let a row no page
ever listed through: the device's own, once its insert was released (`unlisted_stale`). The rule
here takes a row only where a page in use returns it or its insert is unreleased, and then the store
holds the deployment's row at the landed version under the device's pending writes (`current_true`),
so the run over the store is the run over that (`run_true`).
-/

namespace Embedded.Current

/-- A table: what stands at each id. -/
abbrev Db := Nat → Option Nat

def Db.set (db : Db) (i : Nat) (v : Nat) : Db := fun j => if j = i then some v else db j

/-- A write of this device its pages have not answered yet. -/
structure Write where
  id : Nat
  val : Nat
  /-- It makes the row. -/
  makes : Bool
  /-- The deployment ran it. -/
  applied : Bool
deriving DecidableEq, Repr

def over (ws : List Write) (db : Db) : Db := ws.foldl (fun db w => db.set w.id w.val) db

structure State where
  /-- The deployment's rows now. -/
  host : Db
  /-- Its rows at the version the device's pages last answered. -/
  landed : Db
  /-- The rows the device holds, its pending writes over them. -/
  store : Db
  /-- The unreleased writes, oldest first. -/
  pending : List Write
  /-- The rows a page in use returns, as it last answered. -/
  listed : Nat → Bool

/-- The insert that made row `i` is unreleased. -/
def State.made (s : State) (i : Nat) : Bool := s.pending.any fun w => w.id == i && w.makes

inductive Step : State → State → Prop
  /-- Another caller writes a row the deployment holds, or makes one the device did not mint. -/
  | host (s : State) (i v : Nat) (known : (s.host i).isSome ∨ s.made i = false) :
      Step s { s with host := s.host.set i v }
  /-- The device makes a row under an id of its own. -/
  | insert (s : State) (i v : Nat) (fresh : s.host i = none ∧ s.landed i = none ∧ s.store i = none)
      (first : ∀ w ∈ s.pending, w.id ≠ i) (unlisted : s.listed i = false) :
      Step s { s with
        store := s.store.set i v
        pending := s.pending ++ [⟨i, v, true, false⟩] }
  /-- The device writes a row it holds. -/
  | patch (s : State) (i v : Nat) (held : (s.store i).isSome) :
      Step s { s with
        store := s.store.set i v
        pending := s.pending ++ [⟨i, v, false, false⟩] }
  /-- The deployment runs the device's oldest write it has not run. -/
  | push (s : State) (ran rest : List Write) (w : Write) (split : s.pending = ran ++ w :: rest)
      (done : ∀ r ∈ ran, r.applied = true) (next : w.applied = false) :
      Step s { s with
        host := s.host.set w.id w.val
        pending := ran ++ { w with applied := true } :: rest }
  /-- The pages answer, all at one version: each row a page returns is written, and every write the
  deployment ran is released. A row no page returns stays as the store held it. -/
  | land (s : State) (returned : Nat → Bool) (stands : ∀ i, returned i = true → (s.host i).isSome) :
      Step s
        { s with
          landed := s.host
          store := fun i => if returned i
            then over (s.pending.filter (!·.applied)) s.host i else s.store i
          pending := s.pending.filter (!·.applied)
          listed := returned }

/-- A device that holds nothing. -/
def empty (host : Db) : State := ⟨host, host, fun _ => none, [], fun _ => false⟩

inductive Reach (host : Db) : State → Prop
  | empty : Reach host (empty host)
  | step {s t : State} : Reach host s → Step s t → Reach host t

/-- What the device should show of a row: the deployment's at the landed version, under the
device's unreleased writes. -/
def State.truth (s : State) : Db := over s.pending s.landed

/-- The rule: a page in use returns the row, or its insert is unreleased. -/
def State.current (s : State) (i : Nat) : Bool := s.listed i || s.made i

theorem over_append (ws : List Write) (w : Write) (db : Db) :
    over (ws ++ [w]) db = (over ws db).set w.id w.val := by simp [over]

/-- A write to another row, or an equal start, leaves a row as it was. -/
theorem over_at (ws : List Write) {a b : Db} {i : Nat} (h : a i = b i) :
    over ws a i = over ws b i := by
  induction ws generalizing a b with
  | nil => exact h
  | cons w ws ih =>
    apply ih
    simp only [Db.set]
    split
    · rfl
    · exact h

/-- Marking a write as run moves nothing it wrote. -/
theorem over_marked (ran rest : List Write) (w : Write) (db : Db) :
    over (ran ++ { w with applied := true } :: rest) db = over (ran ++ w :: rest) db := by
  simp [over]

/-- What holds of every reachable state. -/
structure Good (s : State) : Prop where
  /-- A row that is current is the deployment's under the device's writes. -/
  true_ : ∀ i, s.current i = true → s.store i = s.truth i
  /-- A made row was in no answer yet. -/
  unseen : ∀ i, s.made i = true → s.landed i = none
  /-- An insert the deployment has not run made a row it does not hold. -/
  unrun : ∀ w ∈ s.pending, w.makes = true → w.applied = false → s.host w.id = none
  /-- A row's writes run in order, so none runs before its insert. -/
  ordered : s.pending.Pairwise fun a b => b.applied = true → a.applied = true
  /-- The insert of a row is its first write. -/
  first : s.pending.Pairwise fun a b => b.makes = true → a.id ≠ b.id

theorem over_only (ws : List Write) (db : Db) (i : Nat) :
    over ws db i = over (ws.filter (·.id == i)) db i := by
  induction ws generalizing db with
  | nil => rfl
  | cons w ws ih =>
    by_cases h : w.id = i
    · rw [List.filter_cons_of_pos (by simpa using h)]
      exact ih _
    · rw [List.filter_cons_of_neg (by simpa using h)]
      show over ws (db.set w.id w.val) i = _
      rw [ih]
      exact over_at _ (by simp [Db.set, Ne.symm h])

/-- Every write to a row whose insert has not run is unrun. -/
theorem Good.behind {s : State} (g : Good s) {w v : Write} (hw : w ∈ s.pending)
    (makes : w.makes = true) (unrun : w.applied = false) (hv : v ∈ s.pending) (same : v.id = w.id) :
    v.applied = false := by
  have both := g.ordered.and g.first
  generalize s.pending = ws at hw hv both
  induction ws with
  | nil => simp at hw
  | cons a ws ih =>
    rw [List.pairwise_cons] at both
    rcases List.mem_cons.mp hw with rfl | inw
    · rcases List.mem_cons.mp hv with rfl | inv
      · exact unrun
      · have := (both.1 v inv).1
        cases h : v.applied with
        | false => rfl
        | true => simp [this h] at unrun
    · rcases List.mem_cons.mp hv with rfl | inv
      · exact absurd same ((both.1 w inw).2 makes)
      · exact ih inw inv both.2

theorem good_empty (host : Db) : Good (empty host) := by
  constructor <;> simp [empty, State.current, State.made]

theorem made_iff (s : State) (i : Nat) :
    s.made i = true ↔ ∃ w ∈ s.pending, w.id = i ∧ w.makes = true := by
  simp [State.made]

theorem Good.step {s t : State} (g : Good s) (h : Step s t) : Good t := by
  cases h with
  | host i v known =>
    refine ⟨g.true_, g.unseen, ?_, g.ordered, g.first⟩
    intro w hw makes unrun
    have none := g.unrun w hw makes unrun
    have : w.id ≠ i := by
      rintro rfl
      rcases known with some | free
      · simp [none] at some
      · have := (made_iff s w.id).mpr ⟨w, hw, rfl, makes⟩
        simp [free] at this
    simpa [Db.set, this] using none
  | insert i v fresh first unlisted =>
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro j hj
      simp only [State.truth, over_append, Db.set]
      split
      · rfl
      · rename_i ne
        apply g.true_ j
        simpa [State.current, State.made, Ne.symm ne] using hj
    · intro j hj
      by_cases ne : j = i
      · exact ne ▸ fresh.2.1
      · apply g.unseen j
        simpa [State.made, Ne.symm ne] using hj
    · intro w hw makes unrun
      rcases List.mem_append.mp hw with hw | hw
      · exact g.unrun w hw makes unrun
      · simp only [List.mem_singleton] at hw
        subst hw
        exact fresh.1
    · exact List.pairwise_append.mpr ⟨g.ordered, by simp, by simp⟩
    · exact List.pairwise_append.mpr ⟨g.first, by simp, by simpa using first⟩
  | patch i v held =>
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro j hj
      simp only [State.truth, over_append, Db.set]
      split
      · rfl
      · apply g.true_ j
        simpa [State.current, State.made] using hj
    · intro j hj
      apply g.unseen j
      simpa [State.made] using hj
    · intro w hw makes unrun
      rcases List.mem_append.mp hw with hw | hw
      · exact g.unrun w hw makes unrun
      · simp only [List.mem_singleton] at hw
        simp [hw] at makes
    · exact List.pairwise_append.mpr ⟨g.ordered, by simp, by simp⟩
    · exact List.pairwise_append.mpr ⟨g.first, by simp, by simp⟩
  | push ran rest w split done next =>
    have ordered := g.ordered
    have firsts := g.first
    rw [split] at ordered firsts
    rw [List.pairwise_append, List.pairwise_cons] at ordered firsts
    have made : ∀ j, State.made { s with
        host := s.host.set w.id w.val
        pending := ran ++ { w with applied := true } :: rest } j = s.made j := by
      intro j
      simp [State.made, split]
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro j hj
      simp only [State.truth, over_marked, ← split]
      apply g.true_ j
      simpa only [State.current, made] using hj
    · intro j hj
      exact g.unseen j (made j ▸ hj)
    · intro x hx makes unrun
      rcases List.mem_append.mp hx with hx | hx
      · simp [done x hx] at unrun
      · rcases List.mem_cons.mp hx with rfl | hx
        · simp at unrun
        · have ne := firsts.2.1.1 x hx makes
          have := g.unrun x (by simp [split, hx]) makes unrun
          simpa [Db.set, Ne.symm ne] using this
    · refine List.pairwise_append.mpr ⟨ordered.1, List.pairwise_cons.mpr ⟨by simp, ordered.2.1.2⟩, ?_⟩
      intro a ha b _ _
      exact done a ha
    · refine List.pairwise_append.mpr
        ⟨firsts.1, List.pairwise_cons.mpr ⟨firsts.2.1.1, firsts.2.1.2⟩, ?_⟩
      intro a ha b hb
      rcases List.mem_cons.mp hb with rfl | hb
      · exact firsts.2.2 a ha w (by simp)
      · exact firsts.2.2 a ha b (by simp [hb])
  | land returned stands =>
    have kept : ∀ {w}, w ∈ s.pending.filter (!·.applied) → w ∈ s.pending ∧ w.applied = false := by
      intro w hw
      simpa using hw
    refine ⟨?_, ?_, ?_, ?_, ?_⟩
    · intro j hj
      simp only [State.truth]
      by_cases r : returned j = true
      · simp [r]
      · simp only [r]
        have made : ∃ w ∈ s.pending.filter (!·.applied), w.id = j ∧ w.makes = true := by
          simp only [State.current, Bool.or_eq_true] at hj
          exact (made_iff _ j).mp (hj.resolve_left r)
        obtain ⟨w, hw, rfl, makes⟩ := made
        have ⟨mem, unrun⟩ := kept hw
        have known : s.made w.id = true := (made_iff s w.id).mpr ⟨w, mem, rfl, makes⟩
        have was := g.true_ w.id (by simp [State.current, known])
        have all : (s.pending.filter (!·.applied)).filter (·.id == w.id)
            = s.pending.filter (·.id == w.id) := by
          rw [List.filter_filter]
          apply List.filter_congr
          intro x hx
          by_cases same : x.id = w.id
          · simp [same, g.behind mem makes unrun hx same]
          · simp [same]
        simp only [Bool.false_eq_true, ite_false]
        rw [was]
        show over s.pending s.landed w.id = over (s.pending.filter (!·.applied)) s.host w.id
        rw [over_only s.pending s.landed w.id,
          over_only (s.pending.filter (!·.applied)) s.host w.id, all]
        exact over_at _ ((g.unseen _ known).trans (g.unrun w mem makes unrun).symm)
    · intro j hj
      obtain ⟨w, hw, rfl, makes⟩ := (made_iff _ j).mp hj
      have ⟨mem, unrun⟩ := kept hw
      exact g.unrun w mem makes unrun
    · intro w hw makes unrun
      exact g.unrun w (kept hw).1 makes unrun
    · exact g.ordered.filter _
    · exact g.first.filter _

theorem Reach.good {host : Db} {s : State} (h : Reach host s) : Good s := by
  induction h with
  | empty => exact good_empty host
  | step _ step ih => exact ih.step step

/-- **A current row is the deployment's at the landed version, under the device's writes.** -/
theorem current_true {host : Db} {s : State} (h : Reach host s) (i : Nat)
    (c : s.current i = true) : s.store i = s.truth i := h.good.true_ i c

/-- A handler: each row it reads may turn on those before it. -/
inductive Handler (α : Type)
  | give (a : α)
  | read (i : Nat) (k : Option Nat → Handler α)

variable {α : Type}

def exec : Handler α → Db → α × List Nat
  | .give a, _ => (a, [])
  | .read i k, db => let rest := exec (k (db i)) db; (rest.1, i :: rest.2)

/-- **A run whose every row is current answers what the deployment's rows under the device's writes
answer.** -/
theorem run_true {host : Db} {s : State} (h : Reach host s) (q : Handler α)
    (all : ∀ i ∈ (exec q s.store).2, s.current i = true) : exec q s.store = exec q s.truth := by
  induction q with
  | give => rfl
  | read i k ih =>
    have here := current_true h i (all i (by simp [exec]))
    have rest := ih (s.store i) fun j hj => all j (by simp [exec, hj])
    simp only [exec]
    rw [← here, rest]

/-! ## The rule it replaces -/

/-- A row some page listed, none in use returning it, is not current; a row no page ever listed is. -/
def unlisted (ever : Nat → Bool) (s : State) (i : Nat) : Bool := s.listed i || !ever i


theorem stale_reached : ∃ s, Reach (fun _ => none) s ∧ s.store 0 = some 1 ∧ s.truth 0 = some 2
    ∧ s.pending = [] ∧ s.listed = fun _ => false := by
  let a := empty fun _ => none
  have ha : Reach (fun _ => none) a := .empty
  have hb := ha.step (.insert a 0 1 ⟨rfl, rfl, rfl⟩ (by simp [a, empty]) rfl)
  have hc := hb.step (.push _ [] [] ⟨0, 1, true, false⟩ rfl (by simp) rfl)
  have hd := hc.step (.host _ 0 2 (.inl rfl))
  have he := hd.step (.land _ (fun _ => false) (by simp))
  exact ⟨_, he, rfl, rfl, rfl, rfl⟩

/-- **The row the old rule let through shows a value the deployment no longer holds.** -/
theorem unlisted_stale : ∃ s, Reach (fun _ => none) s ∧ unlisted (fun _ => false) s 0 = true
    ∧ s.current 0 = false ∧ s.store 0 ≠ s.truth 0 := by
  obtain ⟨s, h, held, true_, none, listed⟩ := stale_reached
  refine ⟨s, h, by simp [unlisted], ?_, by simp [held, true_]⟩
  simp [State.current, State.made, none, listed]

end Embedded.Current
