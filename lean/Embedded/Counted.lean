/-! docs/spec/sync/pages.yaml, Restated; docs/spec/sync/peers.yaml, Switched, Answered -/
namespace Counted

inductive Ev where
  | land
  | restate
  | reconnect
  | decide
  deriving DecidableEq, Repr

inductive Rule where
  | today
  | early
  | designed
  deriving DecidableEq, Repr

structure W where
  link : Nat := 1
  landed : Option Nat := none
  owed : Bool := true
  barred : Bool := false
  deriving DecidableEq, Repr

def current (w : W) : Bool := w.landed == some w.link

def counted (rule : Rule) (w : W) : Bool :=
  match rule with
  | .today | .early => !w.owed
  | .designed => current w

def decide' (rule : Rule) (w : W) : W :=
  if current w && !counted rule w then { w with barred := true } else w

def step (rule : Rule) (w : W) : Ev → W
  | .land =>
    let w := { w with landed := some w.link, owed := false }
    if rule = .early then decide' rule w else w
  | .restate => if rule = .designed then w else { w with owed := true }
  | .reconnect => { w with link := w.link + 1, owed := true }
  | .decide => decide' rule w

def run (rule : Rule) (es : List Ev) : W := es.foldl (step rule) {}

def events : List Ev := [.land, .restate, .reconnect, .decide]

def schedules : Nat → List (List Ev)
  | 0 => [[]]
  | n + 1 => (schedules n).flatMap fun rest => events.map (· :: rest)

theorem today_bars : (run .today [.land, .restate, .decide]).barred = true := by decide

theorem early_bars : (run .early [.land, .restate, .decide]).barred = true := by decide

theorem designed_decide (w : W) : decide' .designed w = w := by
  unfold decide' counted
  cases current w <;> simp

theorem designed_step (w : W) (e : Ev) : (step .designed w e).barred = w.barred := by
  cases e <;> simp [step, designed_decide]

theorem designed_run (es : List Ev) (w : W) :
    (es.foldl (step .designed) w).barred = w.barred := by
  induction es generalizing w with
  | nil => rfl
  | cons e es ih => rw [List.foldl_cons, ih, designed_step]

theorem designed_never_bars :
    (schedules 8).all (fun s => !(run .designed s).barred) = true :=
  List.all_eq_true.2 fun s _ => by simp [run, designed_run]

theorem designed_is_current :
    (schedules 8).all (fun s => counted .designed (run .designed s) == current (run .designed s))
      = true :=
  List.all_eq_true.2 fun _ _ => by simp [counted]

def Agree (a b : W) : Prop :=
  a.link = b.link ∧ a.landed = b.landed ∧ a.owed = !current b ∧
    ∀ n, b.landed = some n → n ≤ b.link

theorem decide_keeps (r : Rule) (w : W) :
    (decide' r w).link = w.link ∧ (decide' r w).landed = w.landed ∧
      (decide' r w).owed = w.owed := by
  unfold decide'
  split <;> exact ⟨rfl, rfl, rfl⟩

theorem agree_step {a b : W} (h : Agree a b) {e : Ev} (he : e ≠ .restate) :
    Agree (step .today a e) (step .designed b e) := by
  obtain ⟨hl, hk, ho, hb⟩ := h
  cases e with
  | restate => exact absurd rfl he
  | land => refine ⟨?_, ?_, ?_, ?_⟩ <;> simp [step, current, hl]
  | reconnect =>
    have fresh : b.landed ≠ some (b.link + 1) := fun h => by
      have := hb _ h
      omega
    refine ⟨by simp [step, hl], by simp [step, hk], by simp [step, current, fresh], ?_⟩
    intro n h
    exact Nat.le_succ_of_le (hb n h)
  | decide =>
    have kept := decide_keeps .today a
    have same : step .designed b .decide = b := designed_decide b
    rw [same]
    exact ⟨kept.1.trans hl, kept.2.1.trans hk, kept.2.2.trans ho, hb⟩

theorem agree_run (s : List Ev) (hs : Ev.restate ∉ s) {a b : W} (h : Agree a b) :
    Agree (s.foldl (step .today) a) (s.foldl (step .designed) b) := by
  induction s generalizing a b with
  | nil => exact h
  | cons e es ih =>
    exact ih (fun m => hs (List.mem_cons_of_mem _ m))
      (agree_step h (fun he => hs (he ▸ List.mem_cons_self)))

theorem same_without_restate :
    ((schedules 8).filter (fun s => !s.contains .restate)).all
      (fun s => counted .today (run .today s) == counted .designed (run .designed s)) = true := by
  refine List.all_eq_true.2 fun s hs => ?_
  have none : Ev.restate ∉ s := by simpa using (List.mem_filter.1 hs).2
  have start : Agree {} {} := ⟨rfl, rfl, rfl, fun n h => by cases h⟩
  obtain ⟨_, _, owed, _⟩ := agree_run s none start
  simp [counted, run, owed]

end Counted
