/-! docs/spec/patterns.yaml, Subject -/

set_option linter.unusedSimpArgs false
set_option linter.unusedVariables false
set_option maxRecDepth 4000

namespace Embedded.Subject

abbrev Acct := Option Nat

inductive Kind
  | mutation
  | action
  | forward
  | lane
  deriving DecidableEq, Repr

inductive At
  | kernel
  | driver
  | wire
  deriving DecidableEq, Repr

inductive Maker
  | under (set : Nat)
  | as (a : Acct)
  deriving DecidableEq, Repr

inductive Wire
  | down
  | owed
  | told (a : Acct)
  deriving DecidableEq, Repr

inductive Answer | value | left | offline | lost | indeterminate | closed | failed
  deriving DecidableEq, Repr

structure Call where
  kind : Kind
  maker : Maker
  place : At
  sent : Bool
  deriving DecidableEq, Repr

structure State where
  stands : Acct
  apart : Bool := false
  source : Nat := 0
  names : Option Acct
  token : Option Acct
  wire : Wire := .down
  alone : Bool := false
  accepted : Bool := false
  call : Option Call := none
  watch : Option Acct := none
  deriving DecidableEq, Repr

inductive Shape | main | held | told
  deriving DecidableEq, Repr

inductive Event
  | made (k : Kind) (own : Bool)
  | set
  | read (a : Acct)
  | given (a : Acct)
  | failed
  | opened
  | dropped
  | identified
  | unread
  | lone
  | rejoined
  | answered
  | watched
  | result
  | closed
  deriving DecidableEq, Repr

structure Out where
  wire : Option (Acct × Acct) := none
  shown : Option (Acct × Acct) := none
  told : Option Answer := none
  deriving DecidableEq, Repr

def speaks (st : State) : Option Acct :=
  if st.alone then none else match st.wire with | .told a => some a | _ => none

def tell (st : State) (a : Answer) : State × Out := ({ st with call := none }, { told := some a })

def write (st : State) (c : Call) (m a : Acct) : State × Out :=
  ({ st with call := some { c with maker := .as m, place := .wire, sent := true } },
   { wire := some (m, a) })

def unsent (c : Call) : Answer := if c.sent then .indeterminate else .left

def lane (st : State) (c : Call) : State × Out :=
  match speaks st with
  | some a =>
      if st.accepted ∧ c.maker = .as st.stands ∧ c.place ≠ .wire then write st c st.stands a
      else (st, {})
  | none => (st, {})

def partition (c : Call) : Acct := match c.maker with | .as a => a | .under _ => none

def handMain (st : State) (c : Call) : State × Out :=
  match speaks st with
  | some a => write st c (partition c) a
  | none =>
      if c.kind = .action ∧ st.wire = .down ∧ st.alone = false then tell st .offline
      else ({ st with call := some { c with place := .driver } }, {})

def handHeld (st : State) (c : Call) : State × Out :=
  match speaks st with
  | some a => if st.accepted then write st c (partition c) a else (st, {})
  | none => (st, {})

def go (st : State) (c : Call) (m : Acct) : State × Out :=
  match speaks st with
  | some a => if a = m then write st c m a else tell st (unsent c)
  | none => ({ st with call := some { c with maker := .as m } }, {})

def judge (st : State) (c : Call) : State × Out :=
  match c.maker with
  | .under s =>
      if s = st.source then (match st.names with | some m => go st c m | none => (st, {}))
      else tell st .left
  | .as m => go st c m

def hand (sh : Shape) (st : State) (c : Call) : State × Out :=
  match c.kind with
  | .lane => lane st c
  | _ =>
      match c.place with
      | .kernel => (match sh with | .main => handMain st c | .held => handHeld st c | .told => judge st c)
      | .driver =>

          (match speaks st with | some a => write st c (partition c) a | none => (st, {}))
      | .wire => (st, {})

def maker (sh : Shape) (st : State) (k : Kind) (own : Bool) : Maker :=
  match sh with
  | .told =>
      if own ∨ k = .forward ∨ k = .lane ∨ st.source = 0 then .as st.stands
      else (match st.names with | some a => .as a | none => .under st.source)
  | _ => .as st.stands

def back (sh : Shape) (st : State) : State × Out :=
  match st.call with
  | none => (st, {})
  | some c =>
      match c.place with
      | .wire =>
          if c.kind = .action then tell st .lost
          else if sh = .main ∧ c.kind ≠ .lane then ({ st with call := some { c with place := .driver } }, {})
          else ({ st with call := some { c with place := .kernel } }, {})
      | _ => (st, {})

def moved (sh : Shape) (st : State) : State × Out :=
  match st.call with
  | none => (st, {})
  | some c =>
      if c.kind = .lane ∨ c.maker = .as st.stands then (st, {})
      else match sh with
        | .main => if c.kind = .forward ∨ c.sent = false then tell st .left else (st, {})
        | .held => tell st (unsent c)
        | .told => (match c.maker with | .as _ => tell st (unsent c) | .under _ => (st, {}))

def env (sh : Shape) (st : State) : Event → State × Out
  | .made k own =>
      match st.call with
      | some _ => (st, {})
      | none =>
          if own ∧ st.names ≠ some st.stands then (st, {})
          else ({ st with call := some ⟨k, maker sh st k own, .kernel, false⟩ }, {})
  | .set =>
      ({ st with source := st.source + 1, names := none, token := none, accepted := false,
                 wire := match st.wire with | .down => .down | _ => .owed }, {})
  | .read a => ({ st with names := some a }, {})
  | .given a =>
      ({ st with token := some a, accepted := false,
                 wire := match st.wire with | .down => .down | _ => .told a }, {})
  | .failed =>
      let st := { st with wire := .down, accepted := false }
      match st.call with
      | some c =>

          if sh = .main ∧ c.kind = .action ∧ c.place = .driver then tell st .failed else back sh st
      | none => (st, {})
  | .opened =>
      match st.wire with
      | .down => ({ st with wire := match st.token with | some a => .told a | none => .owed }, {})
      | _ => (st, {})
  | .dropped => back sh { st with wire := .down, accepted := false }
  | .identified =>
      match st.wire with
      | .told a =>
          if st.apart ∨ st.alone then (st, {})
          else if a = st.stands then ({ st with accepted := true }, {})
          else

            let next := back sh { st with stands := a, wire := .down, accepted := false, watch := none }
            if next.2.told.isSome then next else moved sh next.1
      | _ => (st, {})
  | .unread => ({ st with accepted := false }, {})
  | .lone => back sh { st with alone := true, wire := .down, accepted := false }
  | .rejoined => ({ st with alone := false }, {})
  | .answered =>
      match st.call with
      | some c => if c.place = .wire then tell st .value else (st, {})
      | none => (st, {})
  | .watched => ({ st with watch := match st.watch with | some m => some m | none => some st.stands }, {})
  | .result =>
      match st.watch, st.wire with
      | some m, .told a =>
          (match sh with
            | .main => (st, { shown := some (m, a) })
            | .held => if st.accepted then (st, { shown := some (m, a) }) else (st, {})
            | .told => if a = m ∧ st.alone = false then (st, { shown := some (m, a) }) else (st, {}))
      | _, _ => (st, {})
  | .closed =>
      match st.call with
      | some c => tell st (if c.sent then .indeterminate else .closed)
      | none => (st, {})

def stirs (sh : Shape) (before after : State) : Event → Bool
  | .made _ _ => true
  | e =>
      match sh with
      | .main => true
      | .held => e = .opened ∨ (e = .identified ∧ before.accepted ≠ after.accepted)
      | .told =>
          speaks before ≠ speaks after ∨ before.names ≠ after.names ∨ before.source ≠ after.source

def turn (sh : Shape) (before st : State) (e : Event) : State × Out :=
  match st.call with
  | none => (st, {})
  | some c =>
      if c.kind = .lane ∨ c.place = .driver ∨ stirs sh before st e then hand sh st c else (st, {})

def step (sh : Shape) (st : State) (e : Event) : State × Out :=
  let next := env sh st e
  let after := turn sh st next.1 e
  (after.1, { wire := after.2.wire, shown := next.2.shown,
              told := match next.2.told with | some a => some a | none => after.2.told })

def run (sh : Shape) (st : State) : List Event → State × List Out
  | [] => (st, [])
  | e :: es =>
      let next := step sh st e
      let rest := run sh next.1 es
      (rest.1, next.2 :: rest.2)

def fresh : State :=
  { stands := none, names := some none, token := some none, wire := .told none, accepted := true }
def live : State :=
  { stands := some 1, source := 1, names := some (some 1), token := some (some 1),
    wire := .told (some 1), accepted := true }
def off : State := { live with wire := .down, accepted := false }

def wires (sh : Shape) (st : State) (es : List Event) : List (Acct × Acct) :=
  (run sh st es).2.filterMap (·.wire)
def showns (sh : Shape) (st : State) (es : List Event) : List (Acct × Acct) :=
  (run sh st es).2.filterMap (·.shown)
def tolds (sh : Shape) (st : State) (es : List Event) : List Answer :=
  (run sh st es).2.filterMap (·.told)
def held (sh : Shape) (st : State) (es : List Event) : Option Call := (run sh st es).1.call

structure Pre (st : State) : Prop where
  one : ∀ c, st.call = some c → c.place ≠ .driver
  bound : ∀ c, st.call = some c → ∀ s, c.maker = .under s →
    c.kind ≠ .lane ∧ c.sent = false ∧ c.place = .kernel
  accepted : st.accepted = true → st.wire = .told st.stands

structure Inv (st : State) : Prop where
  pre : Pre st
  unread : ∀ c, st.call = some c → ∀ s, c.maker = .under s → s = st.source ∧ st.names = none
  rests : ∀ c, st.call = some c → c.kind ≠ .lane → c.place = .kernel →
    ∀ m, c.maker = .as m → speaks st = none

theorem pre_none (st : State) (h : Pre st) (hc : st.call = none) : Inv st := by
  refine ⟨h, ?_, ?_⟩ <;> intro c hc' <;> rw [hc] at hc' <;> cases hc'

theorem hand_inv (st : State) (c : Call) (h : Pre st) (hc : st.call = some c) :
    Inv (hand .told st c).1 := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  obtain ⟨h1, h2, h3⟩ := h
  simp only at hc
  subst hc
  obtain ⟨kind, maker, place, sent⟩ := c
  have h1' := h1 _ rfl
  have h2' := h2 _ rfl
  simp only at h1' h2' h3
  clear h1 h2
  cases kind <;> cases place <;> cases maker <;>
    simp [hand, judge, go, lane, write, tell, unsent, speaks] at h1' h2' ⊢ <;>
    (repeat' split) <;> refine ⟨⟨?_, ?_, ?_⟩, ?_, ?_⟩ <;>
    simp_all [speaks]

set_option hygiene false in
macro "opened" : tactic => `(tactic| (
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  obtain ⟨⟨h1, h2, h3⟩, h4, h5⟩ := h
  rcases call with _ | ⟨kind, mk, place, sent⟩))

set_option hygiene false in
macro "of_call" : tactic => `(tactic| (
  have h1' := h1 _ rfl
  have h2' := h2 _ rfl
  have h4' := h4 _ rfl
  have h5' := h5 _ rfl
  clear h1 h2 h4 h5
  simp only at h1' h2' h3 h4' h5'))

macro "finish" : tactic => `(tactic| (
  (try simp_all [speaks]) <;> (try subst_vars) <;> (try (repeat' split)) <;>
    (try simp_all [speaks]) <;> (try grind)))

theorem env_pre (st : State) (e : Event) (h : Inv st) : Pre (env .told st e).1 := by
  opened
  · clear h1 h2 h4 h5
    cases e <;> simp [env, back, moved, maker, tell, unsent] <;> (repeat' split) <;>
      refine ⟨?_, ?_, ?_⟩ <;> finish
  · of_call
    cases e <;> cases place <;> cases mk <;>
      simp [env, back, moved, maker, tell, unsent] at h1' h2' ⊢ <;>
      (repeat' split) <;> refine ⟨?_, ?_, ?_⟩ <;> finish

theorem unstirred (st next : State) (e : Event) (hs : stirs .told st next e = false) :
    speaks next = speaks st ∧ next.names = st.names ∧ next.source = st.source := by
  cases e <;> simp [stirs] at hs <;> exact ⟨hs.1.symm, hs.2.1.symm, hs.2.2.symm⟩

theorem env_rest (st : State) (e : Event) (h : Inv st)
    (hs : stirs .told st (env .told st e).1 e = false) : Inv (env .told st e).1 := by
  cases e with
  | made k own => simp [stirs] at hs
  | _ =>
    obtain ⟨hs1, hs2, hs3⟩ := unstirred _ _ _ hs
    clear hs
    refine ⟨env_pre st _ h, ?_, ?_⟩
    · rw [hs2, hs3]
      clear hs1 hs2 hs3
      opened
      · clear h1 h2 h4 h5
        simp [env, back, moved, tell, unsent] <;> (repeat' split) <;> finish
      · of_call
        cases place <;> cases mk <;>
          simp [env, back, moved, tell, unsent] at h1' h2' h4' ⊢ <;>
          (repeat' split) <;> finish
    · clear hs2 hs3
      opened
      · clear h1 h2 h4 h5
        simp [env, back, moved, tell, unsent] <;> (repeat' split) <;> finish
      · of_call
        cases place <;> cases mk <;> cases wire <;> cases alone <;>
          simp [env, back, moved, tell, unsent, speaks] at h1' h2' h4' h5' hs1 ⊢ <;>
          (repeat' split) <;> finish

theorem turn_inv (st : State) (e : Event) (h : Inv st) :
    Inv (turn .told st (env .told st e).1 e).1 := by
  unfold turn
  split
  · next hc => exact pre_none _ (env_pre st e h) hc
  · next c hc =>
      split
      · exact hand_inv _ c (env_pre st e h) hc
      · next hn =>
          apply env_rest st e h
          simp only [not_or] at hn
          simpa using hn.2.2

theorem inv_step (st : State) (e : Event) (h : Inv st) : Inv (step .told st e).1 :=
  turn_inv st e h

theorem inv_run (es : List Event) : ∀ st, Inv st → Inv (run .told st es).1 := by
  induction es with
  | nil => intro st h; exact h
  | cons e es ih => intro st h; exact ih _ (inv_step st e h)

theorem hand_as_maker (st : State) (c : Call) (m a : Acct) (h : Pre st) (hc : st.call = some c)
    (hw : (hand .told st c).2.wire = some (m, a)) : m = a := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  obtain ⟨h1, h2, h3⟩ := h
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  have h1' := h1 _ rfl
  simp only at h1' h3
  clear h1 h2
  cases kind <;> cases place <;> cases mk <;> cases wire <;> cases alone <;>
    simp [hand, judge, go, lane, write, tell, unsent, speaks] at h1' hw ⊢ <;>
    (repeat' split at hw) <;> finish

theorem as_maker (st : State) (e : Event) (m a : Acct) (h : Inv st)
    (hw : (step .told st e).2.wire = some (m, a)) : m = a := by
  simp only [step, turn] at hw
  split at hw
  · simp at hw
  · next c hc =>
      split at hw
      · exact hand_as_maker _ c m a (env_pre st e h) hc hw
      · simp at hw

theorem shown_as_maker (st : State) (e : Event) (m a : Acct)
    (hw : (step .told st e).2.shown = some (m, a)) : m = a := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  simp only [step] at hw
  cases e <;> cases watch <;> cases wire <;> simp [env, back, moved, tell] at hw <;>
    (repeat' split at hw) <;> finish

theorem run_as_maker (es : List Event) :
    ∀ st, Inv st → ∀ o ∈ (run .told st es).2,
      (∀ m a, o.wire = some (m, a) → m = a) ∧ (∀ m a, o.shown = some (m, a) → m = a) := by
  induction es with
  | nil => intro st _ o ho; simp [run] at ho
  | cons e es ih =>
      intro st h o ho
      simp [run] at ho
      rcases ho with ho | ho
      · subst ho
        exact ⟨fun m a hw => as_maker st e m a h hw, fun m a hw => shown_as_maker st e m a hw⟩
      · exact ih _ (inv_step st e h) o ho

set_option hygiene false in
macro "stepped" : tactic => `(tactic| (
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  obtain ⟨⟨h1, h2, h3⟩, h4, h5⟩ := h
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  of_call))

theorem env_keeps (st : State) (e : Event) (c next : Call) (hc : st.call = some c)
    (hn : (env .told st e).1.call = some next) :
    next.kind = c.kind ∧ next.maker = c.maker ∧ next.sent = c.sent := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  cases e <;> cases place <;> cases kind <;> cases mk <;>
    simp [env, back, moved, tell, unsent] at hn ⊢ <;>
    (repeat' split at hn) <;> finish

theorem env_told (st : State) (e : Event) (a : Answer) (ht : (env .told st e).2.told = some a) :
    (env .told st e).1.call = none ∧ ∃ c, st.call = some c ∧ (a = .left → c.sent = false) := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  rcases call with _ | ⟨kind, mk, place, sent⟩
  · cases e <;> simp [env, back, moved, tell, unsent] at ht ⊢ <;> (repeat' split at ht) <;> finish
  · cases e <;> cases place <;> simp [env, back, moved, tell, unsent] at ht ⊢ <;>
      (repeat' split at ht) <;> finish

theorem env_none (st : State) (e : Event) (c : Call) (hc : st.call = some c)
    (hn : (env .told st e).1.call = none) : (env .told st e).2.told ≠ none := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  cases e <;> cases place <;> simp [env, back, moved, tell, unsent] at hn ⊢ <;>
    (repeat' split at hn) <;> finish

theorem env_read (st : State) (e : Event) (m : Acct) (h0 : st.names = none)
    (hm : (env .told st e).1.names = some m) (hs : (env .told st e).1.source = st.source) :
    e = .read m := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  simp only at h0
  subst h0
  cases e <;> simp [env, back, moved, tell, unsent] at hm hs ⊢ <;>
    (repeat' split at hm) <;> finish

theorem hand_keeps (st : State) (c next : Call) (hc : st.call = some c) (hp : c.place ≠ .driver)
    (hn : (hand .told st c).1.call = some next) :
    (∀ m, c.maker = .as m → next.maker = .as m) ∧
    (∀ s m, c.maker = .under s → next.maker = .as m → st.source = s ∧ st.names = some m) := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  cases kind <;> cases place <;> cases mk <;> cases wire <;> cases alone <;>
    simp [hand, judge, go, lane, write, tell, unsent, speaks] at hp hn ⊢ <;>
    (repeat' split at hn) <;> finish

theorem hand_told (st : State) (c : Call) (a : Answer) (ht : (hand .told st c).2.told = some a) :
    (hand .told st c).1.call = none ∧ (a = .left → (∀ s, c.maker = .under s → c.sent = false) → c.sent = false) := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  obtain ⟨kind, mk, place, sent⟩ := c
  cases kind <;> cases place <;> cases mk <;> cases wire <;> cases alone <;>
    simp [hand, judge, go, lane, write, tell, unsent, speaks] at ht ⊢ <;>
    (repeat' split at ht) <;> finish

theorem hand_none (st : State) (c : Call) (hc : st.call = some c)
    (hn : (hand .told st c).1.call = none) : (hand .told st c).2.told ≠ none := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  cases kind <;> cases place <;> cases mk <;> cases wire <;> cases alone <;>
    simp [hand, judge, go, lane, write, tell, unsent, speaks] at hn ⊢ <;>
    (repeat' split at hn) <;> finish

theorem hand_same (st : State) (c : Call) :
    (hand .told st c).1.source = st.source ∧ (hand .told st c).1.names = st.names := by
  obtain ⟨stands, apart, source, names, token, wire, alone, accepted, call, watch⟩ := st
  obtain ⟨kind, mk, place, sent⟩ := c
  cases kind <;> cases place <;> cases mk <;>
    simp [hand, judge, go, lane, write, tell, unsent] <;> (repeat' split) <;> finish

theorem turn_cases (st next : State) (e : Event) :
    (next.call = none ∧ turn .told st next e = (next, {})) ∨
    (∃ c, next.call = some c ∧ turn .told st next e = hand .told next c) ∨
    (∃ c, next.call = some c ∧ turn .told st next e = (next, {})) := by
  unfold turn
  split
  · next hc => exact Or.inl ⟨hc, rfl⟩
  · next c hc =>
      split
      · exact Or.inr (Or.inl ⟨c, hc, rfl⟩)
      · exact Or.inr (Or.inr ⟨c, hc, rfl⟩)

theorem bound_kept (st : State) (e : Event) (c next : Call) (m : Acct) (h : Inv st)
    (hc : st.call = some c) (hm : c.maker = .as m) (hn : (step .told st e).1.call = some next) :
    next.maker = .as m := by
  simp only [step] at hn
  rcases turn_cases st (env .told st e).1 e with ⟨h0, ht⟩ | ⟨c', h0, ht⟩ | ⟨c', h0, ht⟩
  · rw [ht] at hn; simp [h0] at hn
  · rw [ht] at hn
    have hk := env_keeps st e c c' hc h0
    exact (hand_keeps _ c' next h0 ((env_pre st e h).one c' h0) hn).1 m (hk.2.1.trans hm)
  · rw [ht] at hn
    simp only at hn
    rw [h0] at hn
    have hk := (env_keeps st e c c' hc h0).2.1
    cases hn
    exact hk.trans hm

theorem own_set (st : State) (e : Event) (c next : Call) (s : Nat) (m : Acct) (h : Inv st)
    (hc : st.call = some c) (hu : c.maker = .under s) (hn : (step .told st e).1.call = some next)
    (hm : next.maker = .as m) :
    e = .read m ∧ (step .told st e).1.source = s ∧ (step .told st e).1.names = some m := by
  obtain ⟨hs0, hn0⟩ := h.unread c hc s hu
  simp only [step] at hn ⊢
  rcases turn_cases st (env .told st e).1 e with ⟨h0, ht⟩ | ⟨c', h0, ht⟩ | ⟨c', h0, ht⟩
  · rw [ht] at hn; simp [h0] at hn
  · rw [ht] at hn ⊢
    have hk := env_keeps st e c c' hc h0
    obtain ⟨hs, hnm⟩ := (hand_keeps _ c' next h0 ((env_pre st e h).one c' h0) hn).2 s m (hk.2.1.trans hu) hm
    obtain ⟨h1, h2⟩ := hand_same (env .told st e).1 c'
    exact ⟨env_read st e m hn0 hnm (hs.trans hs0), h1.trans hs, h2.trans hnm⟩
  · rw [ht] at hn
    simp only at hn
    rw [h0] at hn
    have hk := (env_keeps st e c c' hc h0).2.1
    cases hn
    rw [hu, hm] at hk
    cases hk

theorem left_unsent (st : State) (e : Event) (c : Call) (h : Inv st) (hc : st.call = some c)
    (ht : (step .told st e).2.told = some .left) : c.sent = false := by
  simp only [step] at ht
  split at ht
  · next a ha =>
      cases ht
      obtain ⟨_, c0, hc0, hl⟩ := env_told st e .left ha
      rw [hc] at hc0
      cases hc0
      exact hl rfl
  · rcases turn_cases st (env .told st e).1 e with ⟨h0, hq⟩ | ⟨c', h0, hq⟩ | ⟨c', h0, hq⟩
    · rw [hq] at ht; cases ht
    · rw [hq] at ht
      have hk := env_keeps st e c c' hc h0
      have hp := env_pre st e h
      rw [← hk.2.2]
      exact (hand_told _ c' .left ht).2 rfl (fun s hs => (hp.bound c' h0 s hs).2.1)
    · rw [hq] at ht; cases ht

theorem told_ends (st : State) (e : Event) (a : Answer)
    (ht : (step .told st e).2.told = some a) : (step .told st e).1.call = none := by
  simp only [step] at ht ⊢
  split at ht
  · next b hb =>
      have h0 := (env_told st e b hb).1
      rcases turn_cases st (env .told st e).1 e with ⟨_, hq⟩ | ⟨c', h1, _⟩ | ⟨c', h1, _⟩
      · rw [hq]; exact h0
      · rw [h0] at h1; cases h1
      · rw [h0] at h1; cases h1
  · rcases turn_cases st (env .told st e).1 e with ⟨h0, hq⟩ | ⟨c', h0, hq⟩ | ⟨c', h0, hq⟩
    · rw [hq] at ht; cases ht
    · rw [hq] at ht ⊢
      exact (hand_told _ c' a ht).1
    · rw [hq] at ht; cases ht

theorem never_vanishes (st : State) (e : Event) (c : Call) (hc : st.call = some c)
    (hn : (step .told st e).1.call = none) : (step .told st e).2.told ≠ none := by
  simp only [step] at hn ⊢
  split
  · simp
  · next hnone =>
      rcases turn_cases st (env .told st e).1 e with ⟨h0, hq⟩ | ⟨c', h0, hq⟩ | ⟨c', h0, hq⟩
      · exact absurd hnone (env_none st e c hc h0)
      · rw [hq] at hn ⊢
        exact hand_none _ c' h0 hn
      · rw [hq] at hn
        simp only at hn
        rw [h0] at hn
        cases hn

theorem told_goes (st : State) (c : Call) (m : Acct) (h : Inv st) (hc : st.call = some c)
    (hk : c.kind ≠ .lane) (hp : c.place = .kernel) (hm : c.maker = .as m) (hw : st.wire = .down)
    (ha : st.alone = false) (ht : st.token = some m) :
    (step .told st .opened).2.wire = some (m, m) := by
  stepped
  simp only at hk hp hm hw ha ht
  subst hp hm hw ha ht
  cases kind <;> simp [step, turn, stirs, env, hand, judge, go, write, speaks] at hk ⊢

theorem read_goes (st : State) (c : Call) (s : Nat) (a : Acct) (h : Inv st) (hc : st.call = some c)
    (hu : c.maker = .under s) (hw : st.wire = .told a) (ha : st.alone = false) :
    (step .told st (.read a)).2.wire = some (a, a) := by
  stepped
  simp only at hu hw ha
  subst hu hw ha
  obtain ⟨hk, hs, hp⟩ := h2' s rfl
  obtain ⟨hsrc, hnm⟩ := h4' s rfl
  subst hs hp hsrc hnm
  cases kind <;> simp [step, turn, stirs, env, hand, judge, go, write, speaks] at hk ⊢

def apartDevice : State := { fresh with apart := true, accepted := false }
def plain : List Event := [.identified, .made .mutation false, .answered]

example : wires .main apartDevice plain = [(none, none)] ∧ tolds .main apartDevice plain = [.value] := by
  decide
example : wires .held apartDevice plain = [] ∧ tolds .held apartDevice plain = [] := by decide
example : wires .told apartDevice plain = [(none, none)] ∧ tolds .told apartDevice plain = [.value] := by
  decide

def first : List Event :=
  [.set, .made .mutation false, .read (some 1), .given (some 1), .identified, .opened, .answered]

example : wires .held fresh first = [] ∧ tolds .held fresh first = [.left] := by decide
example : wires .told fresh first = [(some 1, some 1), (some 1, some 1)] ∧
    tolds .told fresh first = [.value] := by decide
example : wires .told fresh
    [.set, .made .mutation false, .given (some 1), .read (some 1), .identified, .opened, .answered] =
    [(some 1, some 1), (some 1, some 1)] := by decide
example : wires .main fresh first = [(none, some 1), (none, some 1)] := by decide

def nobody : List Event := [.set, .made .action false, .read none, .given none, .identified]

example : wires .held live nobody = [] ∧ tolds .held live nobody = [.left] := by decide
example : wires .told live nobody = [(none, none)] := by decide

def failed : List Event :=
  [.set, .made .action false, .failed, .read (some 1), .given (some 1), .opened, .answered]

example : wires .main live failed = [] ∧ tolds .main live failed = [.failed] := by decide
example : wires .told live failed = [(some 1, some 1)] ∧ tolds .told live failed = [.value] := by
  decide

def loneResend : List Event := [.lone, .opened, .made .mutation false, .rejoined, .answered]

example : wires .held live loneResend = [] ∧ (held .held live loneResend).isSome = true := by decide
example : wires .told live loneResend = [(some 1, some 1)] ∧ tolds .told live loneResend = [.value] := by
  decide

def unreadable : List Event := [.unread, .made .mutation false, .unread, .answered]

example : wires .held { live with accepted := false } unreadable = [] := by decide
example : wires .told { live with accepted := false } unreadable = [(some 1, some 1)] ∧
    tolds .told { live with accepted := false } unreadable = [.value] := by decide

def offline (k : Kind) : List Event :=
  [.made k false, .set, .read (some 2), .given (some 2), .opened, .identified]

def hosted : List Kind := [.mutation, .action, .forward]

example : wires .main off (offline .mutation) = [(some 1, some 2)] ∧
    wires .main off (offline .forward) = [(some 1, some 2)] := by decide
example : ∀ k ∈ hosted, wires .told off (offline k) = [] ∧ tolds .told off (offline k) = [.left] := by
  decide
example : wires .main { off with apart := true } (offline .mutation) = [(some 1, some 2)] := by decide
example : ∀ k ∈ hosted, wires .told { off with apart := true } (offline k) = [] ∧
    tolds .told { off with apart := true } (offline k) = [.left] := by decide
example : wires .told off [.made .mutation false, .read (some 2), .given (some 2), .opened] = [] ∧
    tolds .told off [.made .mutation false, .read (some 2), .given (some 2), .opened] = [.left] := by
  decide

def resent : List Event :=
  [.made .mutation false, .dropped, .set, .read (some 2), .given (some 2), .opened]

example : wires .main live resent = [(some 1, some 1), (some 1, some 2)] := by decide
example : wires .told live resent = [(some 1, some 1)] ∧ tolds .told live resent = [.indeterminate] := by
  decide

example : wires .told off [.made .mutation false, .set, .read (some 1), .given (some 1), .opened] =
    [(some 1, some 1)] := by decide
example : wires .told live [.made .mutation false, .given (some 1), .made .action false, .answered] =
    [(some 1, some 1)] ∧
    tolds .told live [.made .mutation false, .given (some 1), .made .action false, .answered] =
    [.value] := by decide
example : tolds .told fresh [.set, .made .mutation false, .set, .read (some 2), .given (some 2)] =
    [.left] ∧
    wires .told fresh [.set, .made .mutation false, .set, .read (some 2), .given (some 2)] = [] := by
  decide
example : tolds .told off [.made .mutation false, .closed] = [.closed] ∧
    tolds .told live [.made .mutation false, .closed] = [.indeterminate] := by decide

example : wires .told live [.made .mutation false, .dropped, .opened, .answered] =
    [(some 1, some 1), (some 1, some 1)] ∧
    tolds .told live [.made .action false, .dropped, .opened] = [.lost] := by decide

example : showns .main live [.watched, .set, .given (some 2), .result] = [(some 1, some 2)] := by
  decide
example : showns .told live [.watched, .set, .given (some 2), .result] = [] ∧
    showns .told live [.watched, .result] = [(some 1, some 1)] := by decide

end Embedded.Subject
