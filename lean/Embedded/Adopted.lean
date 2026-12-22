import Embedded.Held

/-!
# A fold of the device's own records alone is adopted from those records

The model of `docs/spec/sync/driver.yaml, Adopted`. A held field's control is its state beside the
next number its fold mints (`Ctl`); a fold re-keys as it folds, so it is one function `rp` of the
control and a record, the replay a followed fold takes on the device (`crates/remote/src/held.rs`,
`follow`, which checks the next it ends at) and the deployment's finish alike. The deployment's
log is a start, the device's records in the order it wrote them, and its folds: each takes the
device's next `takes` records and lands, where it is `alone` (no other writer's record among them)
and `whole` (every verdict applied the record as sent), exactly those records, and otherwise any
records (`kept`), which the device can only pull.

The device holds a base (`held`) and its control, the count of its records the deployment folded
(`folded`, the writer's folded marker), the records it wrote and its pending list. It reads a
fold by its entry (`Log.entry`): one that went from its base, `alone` and `whole`, whose replay of
its pending records through the entry's `upto` ends at the entry's next, it adopts (`adopt`);
any other it pulls, landing the control at the fold's version as `Held.follow_same` proves a
follow does and dropping the records the marker names.

`read_inv` and `write_inv` keep the invariant (`Inv`), which `init_inv` starts and `run_inv`
carries over every history the deployment's folds allow (`Fed`): the device's control is the
deployment's at its base, and its pending records are exactly those it wrote past the folds it
read. `pending_bounded` and `run_bounded` are the bound: pending holds the records written past
the last fold read, never the device's history. `alone_adopts` says such a fold is adopted with no pull, and `read_step` and
`write_step` that each step is one of the rule's transitions. `unmoved_grows` is the rejected
variant: a fold taken by its digest with the base left in place keeps every record pending, one
more for each edit.
-/

namespace Embedded.Adopted
open Embedded.Held (Rec refold)

/-- The rule's transitions: a field's base, or the pull that ends at its answer. -/
inductive State where
  | Based (version : Nat)
  | Pulled (version : Nat) (query : Nat)
  deriving DecidableEq, Repr

inductive Input where
  | Folded (version : Nat)
  | Answered (query : Nat)
  | Wrote
  deriving DecidableEq, Repr

inductive Step : State → Input → State → Prop where
  | Based_Folded_Based {s_version : Nat} {i_version : Nat} {t_version : Nat} :
      Step (.Based s_version) (.Folded i_version) (.Based t_version)
  | Based_Folded_Pulled {s_version : Nat} {i_version : Nat} {t_version : Nat} {t_query : Nat} :
      Step (.Based s_version) (.Folded i_version) (.Pulled t_version t_query)
  | Based_Wrote_Based {s_version : Nat} {t_version : Nat} :
      Step (.Based s_version) .Wrote (.Based t_version)
  | Pulled_Answered_Based {s_version : Nat} {s_query : Nat} {i_query : Nat} {t_version : Nat} (h : s_query = i_query) :
      Step (.Pulled s_version s_query) (.Answered i_query) (.Based t_version)
  | Pulled_Folded_Pulled {s_version : Nat} {s_query : Nat} {i_version : Nat} {t_version : Nat} {t_query : Nat} :
      Step (.Pulled s_version s_query) (.Folded i_version) (.Pulled t_version t_query)
  | Pulled_Wrote_Pulled {s_version : Nat} {s_query : Nat} {t_version : Nat} {t_query : Nat} :
      Step (.Pulled s_version s_query) .Wrote (.Pulled t_version t_query)
  | Pulled_Answered_stale {s_version : Nat} {s_query : Nat} {i_query : Nat} (h : s_query ≠ i_query) :
      Step (.Pulled s_version s_query) (.Answered i_query) (.Pulled s_version s_query)

variable {S O : Type}

/-- A held field's control: its state and the next number its fold mints. -/
abbrev Ctl (S : Type) := S × Nat

/-- One fold of the field: the device's records it takes, whether it landed only those records
(`alone`), each as sent (`whole`), and what it landed otherwise. -/
structure Fold (O : Type) where
  takes : Nat
  alone : Bool
  whole : Bool
  kept : List (Rec O)

/-- The field at the deployment: its control at version 0, the device's records in the order it
wrote them, and its folds, fold `i` going from version `i` to `i + 1`. -/
structure Log (S O : Type) where
  start : Ctl S
  own : List (Rec O)
  folds : List (Fold O)

/-- The device's records the folds below version `v` took. -/
def Log.before (g : Log S O) (v : Nat) : Nat := ((g.folds.take v).map (·.takes)).sum

/-- What a fold landed: the device's records it took, where it took only those and each as sent. -/
def Fold.landed (f : Fold O) (own : List (Rec O)) (at' : Nat) : List (Rec O) :=
  if f.alone && f.whole then (own.drop at').take f.takes else f.kept

/-- The deployment's control at version `v`. -/
def Log.control (rp : Ctl S → Rec O → Ctl S) (g : Log S O) : Nat → Ctl S
  | 0 => g.start
  | v + 1 =>
    match g.folds[v]? with
    | some f => refold rp (g.control rp v) (f.landed g.own (g.before v))
    | none => g.control rp v

/-- A fold's entry on its row: its version, the version it went from, whether it landed only the
device's records as sent, the device's records it folded through, and the next its finish left. -/
structure Entry where
  version : Nat
  base : Nat
  alone : Bool
  whole : Bool
  upto : Nat
  next : Nat

def Log.entry (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (i : Nat) (f : Fold O) : Entry :=
  { version := i + 1, base := i, alone := f.alone, whole := f.whole, upto := g.before (i + 1),
    next := (g.control rp (i + 1)).2 }

/-- A device's held field: its base and control there, the writer's folded marker, the records it
wrote, its pending records, and the pulls it took. -/
structure Device (S O : Type) where
  held : Nat
  ctl : Ctl S
  folded : Nat
  wrote : Nat
  pending : List (Rec O)
  pulls : Nat

/-- The device writes its next record. -/
def Device.write (g : Log S O) (d : Device S O) : Device S O :=
  match g.own[d.wrote]? with
  | some r => { d with wrote := d.wrote + 1, pending := d.pending ++ [r] }
  | none => d

/-- The fold's records replayed from the device's own pending, numbered from its control's next. -/
def Device.replayed (rp : Ctl S → Rec O → Ctl S) (d : Device S O) (e : Entry) : Ctl S :=
  refold rp d.ctl (d.pending.take (e.upto - d.folded))

/-- Whether the device adopts the fold: it went from the device's base, landed only the device's
records as sent, and their replay ends at the entry's next. -/
def Device.adopts (rp : Ctl S → Rec O → Ctl S) (d : Device S O) (e : Entry) : Bool :=
  e.base == d.held && e.alone && e.whole && (d.replayed rp e).2 == e.next

/-- The device reads fold `i`'s entry: adopted, or pulled by its follow. -/
def Device.read (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) (i : Nat) :
    Device S O :=
  match g.folds[i]? with
  | none => d
  | some f =>
    let e := g.entry rp i f
    if e.version ≤ d.held then d
    else
      if d.adopts rp e then
        { d with held := e.version, ctl := d.replayed rp e, folded := e.upto,
                 pending := d.pending.drop (e.upto - d.folded) }
      else
        { d with held := e.version, ctl := g.control rp e.version, folded := e.upto,
                 pending := d.pending.drop (e.upto - d.folded), pulls := d.pulls + 1 }

/-- The device's control is the deployment's at its base, its marker the records the folds below
its base took, and its pending records those it wrote past them. -/
def Inv (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) : Prop :=
  d.ctl = g.control rp d.held ∧ d.folded = g.before d.held ∧ d.folded ≤ d.wrote ∧
    d.wrote ≤ g.own.length ∧ d.pending = (g.own.take d.wrote).drop d.folded

theorem before_succ (g : Log S O) {i : Nat} {f : Fold O} (h : g.folds[i]? = some f) :
    g.before (i + 1) = g.before i + f.takes := by
  simp [Log.before, List.take_add_one, h]

theorem before_le_succ (g : Log S O) (i : Nat) : g.before i ≤ g.before (i + 1) := by
  cases h : g.folds[i]? with
  | none => simp [Log.before, List.take_add_one, h]
  | some f => rw [before_succ g h]; omega

theorem before_mono (g : Log S O) {i j : Nat} (h : i ≤ j) : g.before i ≤ g.before j := by
  induction j with
  | zero => simp_all
  | succ j ih =>
    rcases Nat.lt_or_ge i (j + 1) with hl | hl
    · exact Nat.le_trans (ih (by omega)) (before_le_succ g j)
    · obtain rfl : i = j + 1 := by omega
      exact Nat.le_refl _

theorem control_succ (rp : Ctl S → Rec O → Ctl S) (g : Log S O) {i : Nat} {f : Fold O}
    (h : g.folds[i]? = some f) :
    g.control rp (i + 1) = refold rp (g.control rp i) (f.landed g.own (g.before i)) := by
  simp [Log.control, h]

/-- The device's pending records through a fold that took only its own: exactly the records the
fold took. -/
theorem taken (g : Log S O) (d : Device S O) {i : Nat} {f : Fold O} (h : g.folds[i]? = some f)
    (hd : d.folded = g.before i) (hp : d.pending = (g.own.take d.wrote).drop d.folded)
    (hw : g.before (i + 1) ≤ d.wrote) :
    d.pending.take (g.before (i + 1) - d.folded) = (g.own.drop (g.before i)).take f.takes := by
  rw [hp, hd, before_succ g h, List.drop_take, List.take_take]
  congr 1
  rw [before_succ g h] at hw
  omega

theorem read_inv (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) (i : Nat)
    (h : Inv rp g d) (hw : g.before (i + 1) ≤ d.wrote) : Inv rp g (d.read rp g i) := by
  obtain ⟨hc, hd, hf, ho, hp⟩ := h
  unfold Device.read
  cases hi : g.folds[i]? with
  | none => exact ⟨hc, hd, hf, ho, hp⟩
  | some f =>
    simp only
    split
    · exact ⟨hc, hd, hf, ho, hp⟩
    · rename_i hv
      simp only [Log.entry] at hv
      have hm : g.before d.held ≤ g.before (i + 1) := before_mono g (by omega)
      have hdrop : (d.pending.drop (g.before (i + 1) - d.folded)) =
          (g.own.take d.wrote).drop (g.before (i + 1)) := by
        rw [hp, List.drop_drop]; congr 1; omega
      split
      · rename_i hg
        simp only [Device.adopts, Log.entry, Bool.and_eq_true, beq_iff_eq] at hg
        obtain ⟨⟨⟨hb, hal⟩, hwh⟩, -⟩ := hg
        subst hb
        refine ⟨?_, rfl, hw, ho, hdrop⟩
        simp only [Device.replayed, Log.entry]
        rw [control_succ rp g hi, taken g d hi hd hp hw, hc]
        simp [Fold.landed, hal, hwh]
      · exact ⟨rfl, rfl, hw, ho, hdrop⟩

theorem write_inv (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O)
    (h : Inv rp g d) : Inv rp g (d.write g) := by
  obtain ⟨hc, hd, hf, ho, hp⟩ := h
  unfold Device.write
  cases hr : g.own[d.wrote]? with
  | none => exact ⟨hc, hd, hf, ho, hp⟩
  | some r =>
    have hl : d.wrote < g.own.length := by
      rcases Nat.lt_or_ge d.wrote g.own.length with hl | hl
      · exact hl
      · simp [List.getElem?_eq_none hl] at hr
    dsimp only
    refine ⟨hc, hd, by dsimp only; omega, by dsimp only; omega, ?_⟩
    rw [List.take_add_one, hr, hp, Option.toList_some,
      List.drop_append_of_le_length (by simp; omega)]

/-- **Pending records stay bounded.** A device's pending records are the ones it wrote past the
folds it read, never its history. -/
theorem pending_bounded (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O)
    (h : Inv rp g d) : d.pending.length = d.wrote - g.before d.held := by
  obtain ⟨-, hd, -, ho, hp⟩ := h
  rw [hp, hd]
  simp
  omega

/-- **A fold of the device's own records alone is adopted, never pulled.** Read from the base it
went from, it moves the base with no pull. -/
theorem alone_adopts (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) {f : Fold O}
    (h : Inv rp g d) (hi : g.folds[d.held]? = some f) (ha : f.alone = true) (hwh : f.whole = true)
    (hw : g.before (d.held + 1) ≤ d.wrote) :
    (d.read rp g d.held).pulls = d.pulls ∧ (d.read rp g d.held).held = d.held + 1 := by
  obtain ⟨hc, hd, hf, ho, hp⟩ := h
  have hl : refold rp d.ctl (d.pending.take (g.before (d.held + 1) - d.folded)) =
      g.control rp (d.held + 1) := by
    rw [control_succ rp g hi, taken g d hi hd hp hw, hc]
    simp [Fold.landed, ha, hwh]
  simp [Device.read, hi, Log.entry, Device.adopts, Device.replayed, ha, hwh, hl,
    Nat.not_succ_le_self]

/-- A device that holds the field at version 0 and has written nothing. -/
def Device.init (g : Log S O) : Device S O :=
  { held := 0, ctl := g.start, folded := 0, wrote := 0, pending := [], pulls := 0 }

theorem init_inv (rp : Ctl S → Rec O → Ctl S) (g : Log S O) : Inv rp g (Device.init g) := by
  simp [Inv, Device.init, Log.control, Log.before]

/-- What reaches the device: its next write, or the entry of fold `i`. -/
inductive Ev where
  | write
  | read (i : Nat)

def Device.step (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) : Ev → Device S O
  | .write => d.write g
  | .read i => d.read rp g i

def Device.run (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) (es : List Ev) :
    Device S O :=
  es.foldl (Device.step rp g) d

/-- The deployment folds only records the device wrote: each fold it reads took records the
device had written by then. -/
def Fed (rp : Ctl S → Rec O → Ctl S) (g : Log S O) : Device S O → List Ev → Prop
  | _, [] => True
  | d, .write :: es => Fed rp g (d.write g) es
  | d, .read i :: es => g.before (i + 1) ≤ d.wrote ∧ Fed rp g (d.read rp g i) es

theorem run_inv (rp : Ctl S → Rec O → Ctl S) (g : Log S O) :
    ∀ (es : List Ev) (d : Device S O), Inv rp g d → Fed rp g d es → Inv rp g (d.run rp g es)
  | [], _, h, _ => h
  | .write :: es, d, h, hf => run_inv rp g es (d.write g) (write_inv rp g d h) hf
  | .read i :: es, d, h, ⟨hw, hf⟩ => run_inv rp g es (d.read rp g i) (read_inv rp g d i h hw) hf

/-- **Over every history the device's base is the deployment's and its pending records are those
written past the folds it read.** -/
theorem run_bounded (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (es : List Ev)
    (hf : Fed rp g (Device.init g) es) :
    let d := (Device.init g).run rp g es
    d.ctl = g.control rp d.held ∧ d.pending.length = d.wrote - g.before d.held := by
  have h := run_inv rp g es _ (init_inv rp g) hf
  exact ⟨h.1, pending_bounded rp g _ h⟩

/-- Each read is the rule's `Folded`, its pull taken whole: the base moves to the read's. -/
theorem read_step (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) (i : Nat) :
    Step (.Based d.held) (.Folded (i + 1)) (.Based (d.read rp g i).held) := .Based_Folded_Based

theorem write_step (g : Log S O) (d : Device S O) :
    Step (.Based d.held) .Wrote (.Based (d.write g).held) := .Based_Wrote_Based

/-! ## The rejected variant: a fold taken by its digest, its base unmoved -/

/-- A fold of the device's own records taken by its value's digest, its base and pending kept. -/
def Device.unmoved (rp : Ctl S → Rec O → Ctl S) (g : Log S O) (d : Device S O) (i : Nat) :
    Device S O :=
  match g.folds[i]? with
  | some f => if f.alone then d else d.read rp g i
  | none => d

/-- Three edits of one row, each folded alone and read: adopted, nothing stays pending and nothing
is pulled; taken by its digest, every record stays pending and the base stays at 0, so the next
write rebases over all three landings (`docs/spec/fields/merge.yaml, Holds`). -/
theorem unmoved_grows :
    let rp : Ctl Nat → Rec Nat → Ctl Nat := fun (s, n) r => (s + r.counter, n + 1)
    let g : Log Nat Nat :=
      { start := (0, 0), own := [⟨1, 0, 1, []⟩, ⟨2, 0, 2, []⟩, ⟨3, 0, 3, []⟩],
        folds := List.replicate 3 { takes := 1, alone := true, whole := true, kept := [] } }
    let d : Device Nat Nat := { held := 0, ctl := (0, 0), folded := 0, wrote := 0, pending := [],
                                pulls := 0 }
    let adopted := (((((d.write g).read rp g 0).write g).read rp g 1).write g).read rp g 2
    let unmoved := (((((d.write g).unmoved rp g 0).write g).unmoved rp g 1).write g).unmoved rp g 2
    adopted.pending.length = 0 ∧ adopted.pulls = 0 ∧ adopted.held = 3 ∧
      adopted.ctl = g.control rp 3 ∧ unmoved.pending.length = 3 ∧ unmoved.held = 0 := by
  decide

/-- A verdict that corrected the device's record: the fold is not `whole`, so the device pulls it
and holds the deployment's control, where a replay of its own record would hold another. -/
theorem corrected_pulled :
    let rp : Ctl Nat → Rec Nat → Ctl Nat := fun (s, n) r => (s + r.counter, n + 1)
    let g : Log Nat Nat :=
      { start := (0, 0), own := [⟨1, 0, 1, []⟩],
        folds := [{ takes := 1, alone := true, whole := false, kept := [⟨1, 0, 5, []⟩] }] }
    let d : Device Nat Nat := { held := 0, ctl := (0, 0), folded := 0, wrote := 0, pending := [],
                                pulls := 0 }
    let r := (d.write g).read rp g 0
    r.pulls = 1 ∧ r.ctl = g.control rp 1 ∧ r.pending = [] ∧
      refold rp d.ctl [⟨1, 0, 1, []⟩] ≠ g.control rp 1 := by
  decide

end Embedded.Adopted
