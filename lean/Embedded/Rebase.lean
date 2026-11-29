/-!
# A call's base, refolded over its window alone

The model of `docs/spec/fields/base.yaml, Device` as a held field computes `B(V, client)` for a
write whose base predates what the device holds now (`crates/storage/src/held/containers/read.rs`,
`base`). The device holds a head and its pending records in rank order, and its view is the fold
of those records over the head. The base is the fold, over the head with every landing past `V`
taken back (the ground), of each record the client saw: every pending record but those another
client committed, or another member placed, past `V` (`unseen`), and every record a landing past
`V` folded (`landed`), which left the pending list.

A record's fold reads a set of locations and changes nothing else, and what it writes there
depends only on what it reads there (`Rec.frame`, `Rec.confined`: in the store a location is a
container, whose fold reads no other). The window's locations `p` are those a landing past `V`
changed and those an unseen or landed record reads, closed so that every record reads either
only locations of `p` or none (`Apart`). Then `rebase_window` proves the base equal to the view
off `p`, and on `p` to the fold over the ground of the seen records that read `p`: undoing the
window is setting its locations back to the ground, and refolding it folds only the records that
read them. Every other record is read from the view as it stands, so the base costs the window's
records and landings, not every pending record. `rebase_empty`: a call with no window is diffed
against the view itself (base.yaml, Device: "a field with no row filed after `V`").

The undo journal this costs is the landings' alone (`Landed::undo` and `replaced`, kept already):
a pending record keeps nothing more, for a record is never taken back from the view, only left
out of the window's refold.
-/

namespace Embedded.Rebase

/-- Each location's value. -/
abbrev State := Nat → Int

/-- A record's fold: the locations it reads, and the state after it. It changes no location it
does not read, and what it leaves at those it reads depends only on them. -/
structure Rec where
  reads : List Nat
  run : State → State
  frame : ∀ s ℓ, ℓ ∉ reads → run s ℓ = s ℓ
  confined : ∀ s t, (∀ ℓ ∈ reads, s ℓ = t ℓ) → ∀ ℓ ∈ reads, run s ℓ = run t ℓ

/-- Records folded in the order given. -/
def fold (s : State) (l : List Rec) : State := l.foldl (fun s r => r.run s) s

/-- Two states alike at every location `q` holds. -/
def Agree (q : Nat → Bool) (s t : State) : Prop := ∀ ℓ, q ℓ = true → s ℓ = t ℓ

/-- Whether a record reads any location `q` holds. -/
def touches (q : Nat → Bool) (r : Rec) : Bool := r.reads.any q

/-- A record reads only locations `q` holds, or none. -/
def Apart (q : Nat → Bool) (r : Rec) : Prop :=
  r.reads.all q = true ∨ r.reads.all (fun ℓ => !q ℓ) = true

theorem Agree.trans {q : Nat → Bool} {s t u : State} (a : Agree q s t) (b : Agree q t u) :
    Agree q s u := fun ℓ h => (a ℓ h).trans (b ℓ h)

theorem Agree.symm {q : Nat → Bool} {s t : State} (a : Agree q s t) : Agree q t s :=
  fun ℓ h => (a ℓ h).symm

/-- A record reading none of `q` leaves `q` as it was. -/
theorem run_off {q : Nat → Bool} (r : Rec) (h : r.reads.all (fun ℓ => !q ℓ) = true) (s : State) :
    Agree q (r.run s) s := by
  intro ℓ hq
  apply r.frame
  intro hm
  have := List.all_eq_true.mp h ℓ hm
  simp [hq] at this

/-- A record reading only `q` leaves two states alike there alike. -/
theorem run_on {q : Nat → Bool} (r : Rec) (h : r.reads.all q = true) {s t : State}
    (a : Agree q s t) : Agree q (r.run s) (r.run t) := by
  intro ℓ hq
  by_cases hm : ℓ ∈ r.reads
  · exact r.confined s t (fun ℓ' hm' => a ℓ' (List.all_eq_true.mp h ℓ' hm')) ℓ hm
  · rw [r.frame s ℓ hm, r.frame t ℓ hm]
    exact a ℓ hq

theorem fold_on {q : Nat → Bool} :
    ∀ (zs : List Rec), (∀ z ∈ zs, z.reads.all q = true) →
      ∀ {s t : State}, Agree q s t → Agree q (fold s zs) (fold t zs)
  | [], _, _, _, a => a
  | z :: zs, h, _, _, a =>
    fold_on zs (fun y hy => h y (List.mem_cons_of_mem z hy))
      (run_on z (h z (List.mem_cons_self ..)) a)

theorem all_of_touches {q : Nat → Bool} {r : Rec} (d : Apart q r) (t : touches q r = true) :
    r.reads.all q = true := by
  rcases d with d | d
  · exact d
  · exfalso
    obtain ⟨ℓ, hm, hq⟩ := List.any_eq_true.mp t
    have := List.all_eq_true.mp d ℓ hm
    simp [hq] at this

theorem off_of_not_touches {q : Nat → Bool} {r : Rec} (t : touches q r = false) :
    r.reads.all (fun ℓ => !q ℓ) = true := by
  apply List.all_eq_true.mpr
  intro ℓ hm
  have := List.any_eq_false.mp t ℓ hm
  simpa using this

/-- Folding a list of records leaves `q` as folding only those that read it does. -/
theorem fold_touching {q : Nat → Bool} :
    ∀ (xs : List Rec), (∀ x ∈ xs, Apart q x) →
      ∀ (s : State), Agree q (fold s xs) (fold s (xs.filter (touches q)))
  | [], _, _ => fun _ _ => rfl
  | x :: xs, d, s => by
    have dx := d x (List.mem_cons_self ..)
    have ds : ∀ y ∈ xs, Apart q y := fun y hy => d y (List.mem_cons_of_mem x hy)
    cases ht : touches q x with
    | true =>
      simp only [List.filter_cons, ht, ite_true]
      exact fold_touching xs ds (x.run s)
    | false =>
      simp only [List.filter_cons, ht]
      refine (fold_touching xs ds (x.run s)).trans ?_
      apply fold_on
      · intro y hy
        have hy' := List.mem_filter.mp hy
        exact all_of_touches (ds y hy'.1) hy'.2
      · exact run_off x (off_of_not_touches ht) s

/-- Two folds alike at `q` when they start alike there and fold alike the records that read it. -/
theorem fold_alike {q : Nat → Bool} (xs ys : List Rec) (dx : ∀ x ∈ xs, Apart q x)
    (dy : ∀ y ∈ ys, Apart q y) {s t : State} (a : Agree q s t)
    (same : xs.filter (touches q) = ys.filter (touches q)) :
    Agree q (fold s xs) (fold t ys) := by
  refine (fold_touching xs dx s).trans ?_
  refine Agree.trans ?_ (fold_touching ys dy t).symm
  rw [← same]
  apply fold_on
  · intro y hy
    have hy' := List.mem_filter.mp hy
    exact all_of_touches (dx y hy'.1) hy'.2
  · exact a

/-- Where a record stands for a call at `V`: pending and seen by the call, pending but committed
or placed past `V` by another (`unseen`), or folded by a landing past `V` (`landed`). -/
inductive Seen where
  | pending
  | unseen
  | landed
deriving DecidableEq, Repr

/-- Whether the view folds it: every pending record. -/
def Seen.viewed : Seen → Bool
  | .landed => false
  | _ => true

/-- Whether the base folds it: every record the call saw. -/
def Seen.based : Seen → Bool
  | .unseen => false
  | _ => true

/-- The view: the pending records over the head `h`, in rank order. -/
def view (h : State) (rs : List (Rec × Seen)) : State :=
  fold h ((rs.filter (fun e => e.2.viewed)).map Prod.fst)

/-- `B(V, client)`: the records the call saw over the ground `g`, the head with every landing
past `V` taken back. -/
def base (g : State) (rs : List (Rec × Seen)) : State :=
  fold g ((rs.filter (fun e => e.2.based)).map Prod.fst)

/-- The base as the device computes it: the view off the window's locations `p`; on them, the
seen records that read them folded again over the ground. -/
def rebased (p : Nat → Bool) (g h : State) (rs : List (Rec × Seen)) : State := fun ℓ =>
  if p ℓ then fold g ((rs.filter (fun e => e.2.based && touches p e.1)).map Prod.fst) ℓ
  else view h rs ℓ

theorem filter_map_fst (rs : List (Rec × Seen)) (f : Rec × Seen → Bool) (q : Rec → Bool) :
    ((rs.filter f).map Prod.fst).filter q = (rs.filter (fun e => f e && q e.1)).map Prod.fst := by
  rw [List.filter_map, List.filter_filter]
  congr 1
  apply List.filter_congr
  intro e _
  simp [Function.comp, Bool.and_comm]

theorem apart_not {p : Nat → Bool} {r : Rec} (d : Apart p r) : Apart (fun ℓ => !p ℓ) r := by
  rcases d with d | d
  · right; simpa using d
  · left; exact d

/-- docs/spec/fields/base.yaml, Device: the window refolded over the ground, the view elsewhere,
is the base, for every rank order of the records, every head and every ground. The hypotheses
are what the window's closure holds: the ground differs from the head only on `p` (each landing
past `V` changed only its locations), every record reads only `p` or none of it, and an unseen or
landed record reads only `p`. -/
theorem rebase_window (p : Nat → Bool) (g h : State) (rs : List (Rec × Seen))
    (ground : Agree (fun ℓ => !p ℓ) g h)
    (apart : ∀ e ∈ rs, Apart p e.1)
    (window : ∀ e ∈ rs, e.2 = .pending ∨ e.1.reads.all p = true) :
    rebased p g h rs = base g rs := by
  funext ℓ
  unfold rebased
  have ab : ∀ x ∈ (rs.filter (fun e => e.2.based)).map Prod.fst, Apart p x := by
    intro x hx
    obtain ⟨e, he, rfl⟩ := List.mem_map.mp hx
    exact apart e (List.mem_filter.mp he).1
  cases hp : p ℓ with
  | true =>
    simp only [ite_true]
    rw [← filter_map_fst]
    exact (fold_touching _ ab g ℓ hp).symm
  | false =>
    simp only [Bool.false_eq_true, ite_false]
    have av : ∀ x ∈ (rs.filter (fun e => e.2.viewed)).map Prod.fst, Apart p x := by
      intro x hx
      obtain ⟨e, he, rfl⟩ := List.mem_map.mp hx
      exact apart e (List.mem_filter.mp he).1
    have same :
        ((rs.filter (fun e => e.2.viewed)).map Prod.fst).filter (touches (fun ℓ => !p ℓ)) =
          ((rs.filter (fun e => e.2.based)).map Prod.fst).filter (touches (fun ℓ => !p ℓ)) := by
      rw [filter_map_fst, filter_map_fst]
      congr 1
      apply List.filter_congr
      intro e he
      cases ht : touches (fun ℓ => !p ℓ) e.1 with
      | false => simp
      | true =>
        have pend : e.2 = .pending := by
          rcases window e he with w | w
          · exact w
          · exfalso
            obtain ⟨ℓ', hm, hq⟩ := List.any_eq_true.mp ht
            have := List.all_eq_true.mp w ℓ' hm
            simp_all
        simp [pend, Seen.viewed, Seen.based]
    have := fold_alike _ _
      (fun x hx => apart_not (av x hx)) (fun x hx => apart_not (ab x hx)) ground.symm same
    exact this ℓ (by simp [hp])

/-- A call with no window, no landing past `V` and no record it did not see, is diffed against
the view as it stands. -/
theorem rebase_empty (h : State) (rs : List (Rec × Seen)) (none : ∀ e ∈ rs, e.2 = .pending) :
    base h rs = view h rs := by
  unfold base view
  congr 2
  apply List.filter_congr
  intro e he
  simp [none e he, Seen.viewed, Seen.based]

/-! ## An instance: sums at locations

Two locations, a record adding to one or copying one into another; `p` holds location 0, so a
record of location 1 alone folds in the view and nowhere else. -/

/-- A record adding `k` to location `loc`. -/
def add (loc : Nat) (k : Int) : Rec where
  reads := [loc]
  run s ℓ := if ℓ = loc then s ℓ + k else s ℓ
  frame s ℓ h := by simp_all
  confined s t a ℓ h := by
    have : ℓ = loc := by simpa using h
    subst this
    simp [a ℓ h]

def sample : List (Rec × Seen) :=
  [(add 0 1, .landed), (add 1 5, .pending), (add 0 2, .pending), (add 0 4, .unseen),
    (add 1 7, .pending)]

def head : State := fun ℓ => if ℓ = 0 then 3 else 0
def ground : State := fun _ => 0

example : (base ground sample 0, base ground sample 1) = (3, 12) := by decide
example : (rebased (fun ℓ => ℓ == 0) ground head sample 0, rebased (fun ℓ => ℓ == 0) ground head sample 1) =
    (3, 12) := by decide
example : (view head sample 0, view head sample 1) = (9, 12) := by decide

end Embedded.Rebase
