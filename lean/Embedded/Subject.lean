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
  | queue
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

inductive Input
  | token (a : Acct) (ok : Bool)
  | source
  | call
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
  closes : Bool := true
  source : Nat := 0
  names : Option Acct
  stirred : Bool := false
  queue : List Input := []
  token : Option Acct
  good : Bool := true
  wire : Wire := .down
  serves : Option Acct := none
  alone : Bool := false
  accepted : Bool := false
  call : Option Call := none
  deriving DecidableEq, Repr

inductive Shape
  | main
  | built
  | carried
  | single
  | told
  deriving DecidableEq, Repr

inductive Event
  | made (k : Kind) (own : Bool)
  | set
  | read (a : Acct)
  | given (a : Acct) (ok : Bool)
  | token (a : Acct) (ok : Bool)
  | failed
  | lapse
  | opened
  | dropped
  | identified
  | unread
  | lone
  | rejoined
  | answered
  | closed
  | look
  | drive
  deriving DecidableEq, Repr

structure Out where
  wire : Option (Acct × Acct) := none
  ran : Option (Acct × Acct) := none
  told : Option Answer := none
  deriving DecidableEq, Repr

def speaks (st : State) : Option Acct :=
  if st.alone then none else match st.wire with | .told a => some a | _ => none

def tell (st : State) (a : Answer) : State × Out := ({ st with call := none }, { told := some a })

def write (st : State) (c : Call) (m a : Acct) : State × Out :=
  ({ st with call := some { c with maker := .as m, place := .wire, sent := true } },
   { wire := some (m, a), ran := match st.serves with | some s => some (m, s) | none => none })

def unsent (c : Call) : Answer := if c.sent then .indeterminate else .left

def rest (st : State) (c : Call) (m : Acct) : State × Out :=
  ({ st with call := some { c with maker := .as m } }, {})

def hand (st : State) (c : Call) (m : Acct) : State × Out :=
  ({ st with call := some { c with maker := .as m, place := .queue }, queue := st.queue ++ [.call] }, {})

def giveBack (st : State) (c : Call) : State × Out :=
  ({ st with call := some { c with place := .kernel }, stirred := true }, {})

def partition (c : Call) : Acct := match c.maker with | .as a => a | .under _ => none

def Shape.compares : Shape → Bool
  | .carried | .told => true
  | _ => false

def sees (st : State) : Option Acct := if Input.source ∈ st.queue then none else speaks st

def goBuilt (st : State) (c : Call) (m : Acct) : State × Out :=
  match sees st with
  | some a => if a = m then hand st c m else tell st (unsent c)
  | none => rest st c m

def goTold (st : State) (c : Call) (m : Acct) : State × Out :=
  let offer := if speaks st = some m then hand st c m else rest st c m
  match st.names with
  | some x => if x = m then offer else tell st (unsent c)
  | none => offer

def judge (sh : Shape) (st : State) (c : Call) : State × Out :=
  match sh with
  | .main => hand st c (partition c)
  | _ =>
      let go := fun m => match sh with | .told => goTold st c m | _ => goBuilt st c m
      match c.maker with
      | .under s =>
          if s = st.source then (match st.names with | some m => go m | none => (st, {}))
          else tell st .left
      | .as m => go m

def back (sh : Shape) (st : State) : State × Out :=
  match st.call with
  | none => (st, {})
  | some c =>
      match c.place with
      | .wire =>
          if c.kind = .action then tell st .lost
          else if sh = .main ∧ c.kind ≠ .lane then ({ st with call := some { c with place := .driver } }, {})
          else ({ st with call := some { c with place := .kernel }, stirred := true }, {})
      | _ => (st, {})

def admit (st : State) (a : Acct) (ok : Bool) : Option Acct :=
  if ok then some a else if st.closes then none else st.serves

def authenticate (sh : Shape) (st : State) (a : Acct) (ok : Bool) : State × Out :=
  let st := { st with token := some a, good := ok, accepted := false }
  match st.wire with
  | .down => (st, {})
  | .owed => ({ st with wire := .told a, serves := admit st a ok }, {})
  | .told b =>
      if sh = .single ∧ b ≠ a then back sh { st with wire := .down, serves := none }
      else ({ st with wire := .told a, serves := admit st a ok }, {})

def take (sh : Shape) (st : State) (c : Call) : State × Out :=
  if sh.compares then

    match c.maker with
    | .as m => if speaks st = some m then write st c m m else giveBack st c
    | .under _ => giveBack st c
  else
    match speaks st with
    | some a => write st c (partition c) a
    | none =>
        if sh = .main ∧ c.kind = .action ∧ st.wire = .down ∧ st.alone = false then tell st .offline
        else if sh ≠ .main ∧ st.wire = .down then giveBack st c
        else ({ st with call := some { c with place := .driver } }, {})

def pop (sh : Shape) (st : State) : State × Out :=
  match st.queue with
  | [] => (st, {})
  | i :: later =>
      let st := { st with queue := later }
      match i with
      | .source =>
          if sh = .single then ({ st with token := none, accepted := false }, {})
          else ({ st with token := none, accepted := false,
                          wire := match st.wire with | .down => .down | _ => .owed }, {})
      | .token a ok => authenticate sh st a ok
      | .call =>
          match st.call with
          | some c => if c.place = .queue then take sh st c else (st, {})
          | none => (st, {})

def maker (sh : Shape) (st : State) (k : Kind) (own : Bool) : Maker :=
  match sh with
  | .main => .as st.stands
  | _ =>
      if own ∨ k = .forward ∨ k = .lane ∨ st.source = 0 then .as st.stands
      else (match st.names with | some a => .as a | none => .under st.source)

def moved (sh : Shape) (st : State) : State × Out :=
  match st.call with
  | none => (st, {})
  | some c =>
      if sh = .main ∧ c.kind ≠ .lane ∧ c.maker ≠ .as st.stands ∧ (c.kind = .forward ∨ c.sent = false)
      then tell st .left else (st, {})

def env (sh : Shape) (st : State) : Event → State × Out
  | .made k own =>
      match st.call with
      | some _ => (st, {})
      | none =>
          if own ∧ st.names ≠ some st.stands then (st, {})
          else ({ st with call := some ⟨k, maker sh st k own, .kernel, false⟩, stirred := true }, {})
  | .set => ({ st with source := st.source + 1, names := none, queue := st.queue ++ [.source] }, {})
  | .read a => ({ st with names := some a }, {})
  | .given a ok => ({ st with queue := st.queue ++ [.token a ok] }, {})
  | .token a ok => ({ st with names := some a, queue := st.queue ++ [.token a ok] }, {})
  | .failed =>
      let st := { st with wire := .down, serves := none, accepted := false }
      match st.call with
      | some c =>

          if sh = .main ∧ c.kind = .action ∧ c.place = .driver then tell st .failed else back sh st
      | none => (st, {})
  | .lapse => ({ st with good := false }, {})
  | .opened =>
      match st.wire with
      | .down =>
          (match st.token with
            | some a => ({ st with wire := .told a,
                                   serves := if st.good then some a else if st.closes then none else some none }, {})
            | none => ({ st with wire := .owed, serves := some none }, {}))
      | _ => (st, {})
  | .dropped => back sh { st with wire := .down, serves := none, accepted := false }
  | .identified =>
      match st.wire with
      | .told a =>
          if st.apart ∨ st.alone then (st, {})
          else if a = st.stands then ({ st with accepted := true }, {})
          else

            let next := back sh { st with stands := a, wire := .down, serves := none, accepted := false }
            if next.2.told.isSome then next else moved sh next.1
      | _ => (st, {})
  | .unread => ({ st with accepted := false }, {})
  | .lone => back sh { st with alone := true, wire := .down, serves := none, accepted := false }
  | .rejoined => ({ st with alone := false }, {})
  | .answered =>
      match st.call with
      | some c => if c.place = .wire then tell st .value else (st, {})
      | none => (st, {})
  | .closed =>
      match st.call with
      | some c => tell st (if c.sent then .indeterminate else .closed)
      | none => (st, {})
  | .look =>
      if st.stirred then
        let st := { st with stirred := false }
        match st.call with
        | some c => if c.kind ≠ .lane ∧ c.place = .kernel then judge sh st c else (st, {})
        | none => (st, {})
      else (st, {})
  | .drive => pop sh st

def mark (before st : State) : State :=
  if speaks st ≠ speaks before ∨ st.names ≠ before.names ∨ st.source ≠ before.source
  then { st with stirred := true } else st

def lane (st : State) (c : Call) : State × Out :=
  match speaks st with
  | some a =>
      if st.accepted ∧ c.maker = .as st.stands ∧ c.place ≠ .wire then write st c st.stands a
      else (st, {})
  | none => (st, {})

def settle (st : State) : State × Out :=
  match st.call with
  | none => (st, {})
  | some c =>
      if c.kind = .lane then lane st c
      else if c.place = .driver then
        (match speaks st with | some a => write st c (partition c) a | none => (st, {}))
      else (st, {})

def step (sh : Shape) (st : State) (e : Event) : State × Out :=
  let next := env sh st e
  let after := settle (mark st next.1)
  (after.1, { wire := match next.2.wire with | some w => some w | none => after.2.wire,
              ran := match next.2.ran with | some r => some r | none => after.2.ran,
              told := match next.2.told with | some a => some a | none => after.2.told })

def run (sh : Shape) (st : State) : List Event → State × List Out
  | [] => (st, [])
  | e :: es =>
      let next := step sh st e
      let later := run sh next.1 es
      (later.1, next.2 :: later.2)

def fresh : State :=
  { stands := none, names := some none, token := some none, wire := .told none,
    serves := some none, accepted := true }
def live : State :=
  { stands := some 1, source := 1, names := some (some 1), token := some (some 1),
    wire := .told (some 1), serves := some (some 1), accepted := true }
def off : State := { live with wire := .down, serves := none, accepted := false }

def wires (sh : Shape) (st : State) (es : List Event) : List (Acct × Acct) :=
  (run sh st es).2.filterMap (·.wire)
def rans (sh : Shape) (st : State) (es : List Event) : List (Acct × Acct) :=
  (run sh st es).2.filterMap (·.ran)
def tolds (sh : Shape) (st : State) (es : List Event) : List Answer :=
  (run sh st es).2.filterMap (·.told)
def held (sh : Shape) (st : State) (es : List Event) : Option Call := (run sh st es).1.call

structure Pre (st : State) : Prop where
  one : ∀ c, st.call = some c → c.place ≠ .driver
  bound : ∀ c, st.call = some c → ∀ s, c.maker = .under s →
    c.kind ≠ .lane ∧ c.sent = false ∧ c.place = .kernel
  accepted : st.accepted = true → st.wire = .told st.stands
  serves : st.closes = true → ∀ s, st.serves = some s → ∀ a, st.wire = .told a → a = s
  queued : ∀ c, st.call = some c → c.place = .queue → Input.call ∈ st.queue

macro "finish" : tactic => `(tactic| (
  (try simp_all [speaks]) <;> (try subst_vars) <;> (try (repeat' split)) <;>
    (try simp_all [speaks]) <;> (try grind)))

set_option hygiene false in
macro "opened_up" : tactic => `(tactic| (
  obtain ⟨stands, apart, closes, source, names, stirred, queue, token, good, wire, serves, alone,
    accepted, call⟩ := st
  obtain ⟨h1, h2, h3, h4, h5⟩ := h
  rcases call with _ | ⟨kind, mk, place, sent⟩))

set_option hygiene false in
macro "of_call" : tactic => `(tactic| (
  have h1' := h1 _ rfl
  have h2' := h2 _ rfl
  have h5' := h5 _ rfl
  clear h1 h2 h5
  simp only at h1' h2' h3 h4 h5'))

theorem env_closes (sh : Shape) (st : State) (e : Event) : (env sh st e).1.closes = st.closes := by
  obtain ⟨stands, apart, closes, source, names, stirred, queue, token, good, wire, serves, alone,
    accepted, call⟩ := st
  cases e <;>
    simp [env, pop, take, authenticate, judge, goTold, goBuilt, hand, rest, giveBack, back, moved,
      write, tell] <;>
    (repeat' split) <;> rfl

set_option maxHeartbeats 2000000 in
theorem env_pre (st : State) (e : Event) (h : Pre st) : Pre (env .told st e).1 := by
  opened_up
  · clear h1 h2 h5
    simp only at h3 h4
    cases e <;>
      simp [env, pop, take, authenticate, admit, judge, goTold, hand, rest, giveBack, back, moved,
        maker, write, tell, unsent, Shape.compares] <;>
      (repeat' split) <;> refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> finish
  · of_call
    cases e <;> cases place <;> cases mk <;>
      simp [env, pop, take, authenticate, admit, judge, goTold, hand, rest, giveBack, back, moved,
        maker, write, tell, unsent, Shape.compares] at h1' h2' h5' ⊢ <;>
      (repeat' split) <;> refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> finish

theorem mark_pre (before st : State) (h : Pre st) : Pre (mark before st) := by
  unfold mark
  split
  · exact ⟨h.one, h.bound, h.accepted, h.serves, h.queued⟩
  · exact h

theorem settle_pre (st : State) (h : Pre st) : Pre (settle st).1 := by
  opened_up
  · exact ⟨h1, h2, h3, h4, h5⟩
  · of_call
    cases kind <;> cases place <;> cases mk <;>
      simp [settle, lane, write, partition] at h1' h2' h5' ⊢ <;>
      (repeat' split) <;> refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> finish

theorem pre_step (st : State) (e : Event) (h : Pre st) : Pre (step .told st e).1 :=
  settle_pre _ (mark_pre st _ (env_pre st e h))

theorem env_as_maker (st : State) (e : Event) (m a : Acct)
    (hw : (env .told st e).2.wire = some (m, a)) : m = a := by
  obtain ⟨stands, apart, closes, source, names, stirred, queue, token, good, wire, serves, alone,
    accepted, call⟩ := st
  cases e <;>
    simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
      tell, Shape.compares] at hw <;>
    (repeat' split at hw) <;> finish

theorem settle_as_maker (st : State) (m a : Acct) (h : Pre st)
    (hw : (settle st).2.wire = some (m, a)) : m = a := by
  opened_up
  · simp [settle] at hw
  · of_call
    cases kind <;> cases place <;> cases mk <;>
      simp [settle, lane, write, partition] at h1' h2' hw <;>
      (repeat' split at hw) <;> finish

theorem as_maker (st : State) (e : Event) (m a : Acct) (h : Pre st)
    (hw : (step .told st e).2.wire = some (m, a)) : m = a := by
  simp only [step] at hw
  split at hw
  · next w hw' => cases hw; exact env_as_maker st e m a hw'
  · exact settle_as_maker _ m a (mark_pre st _ (env_pre st e h)) hw

set_option hygiene false in
macro "fields" : tactic => `(tactic|
  obtain ⟨stands, apart, closes, source, names, stirred, queue, token, good, wire, serves, alone,
    accepted, call⟩ := st)

theorem mark_closes (before st : State) : (mark before st).closes = st.closes := by
  unfold mark; split <;> rfl

theorem settle_closes (st : State) : (settle st).1.closes = st.closes := by
  fields
  rcases call with _ | ⟨kind, mk, place, sent⟩ <;> simp [settle, lane, write] <;> (repeat' split) <;> rfl

theorem step_closes (st : State) (e : Event) : (step .told st e).1.closes = st.closes := by
  simp only [step]
  rw [settle_closes, mark_closes, env_closes]

theorem env_ran (st : State) (e : Event) (m s : Acct) (h : Pre st) (hc : st.closes = true)
    (hr : (env .told st e).2.ran = some (m, s)) : m = s := by
  opened_up
  · simp only at hc
    cases e <;>
      simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
        tell, Shape.compares] at hr <;>
      (repeat' split at hr) <;> finish
  · of_call
    simp only at hc
    subst hc
    cases e <;> cases place <;> cases mk <;> cases wire <;> cases alone <;>
      simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
        tell, Shape.compares, speaks] at h4 hr <;>
      (repeat' split at hr) <;> finish

theorem settle_ran (st : State) (m s : Acct) (h : Pre st) (hc : st.closes = true)
    (hr : (settle st).2.ran = some (m, s)) : m = s := by
  opened_up
  · simp [settle] at hr
  · of_call
    simp only at hc
    subst hc
    cases kind <;> cases place <;> cases mk <;> cases wire <;> cases alone <;>
      simp [settle, lane, write, partition, speaks] at h1' h2' h3 h4 hr <;>
      (repeat' split at hr) <;> finish

theorem ran_as_maker (st : State) (e : Event) (m s : Acct) (h : Pre st) (hc : st.closes = true)
    (hr : (step .told st e).2.ran = some (m, s)) : m = s := by
  simp only [step] at hr
  split at hr
  · next r hr' => cases hr; exact env_ran st e m s h hc hr'
  · exact settle_ran _ m s (mark_pre st _ (env_pre st e h))
      (by rw [mark_closes, env_closes]; exact hc) hr

theorem run_as_maker (es : List Event) :
    ∀ st, Pre st → ∀ o ∈ (run .told st es).2,
      (∀ m a, o.wire = some (m, a) → m = a) ∧
      (st.closes = true → ∀ m s, o.ran = some (m, s) → m = s) := by
  induction es with
  | nil => intro st _ o ho; simp [run] at ho
  | cons e es ih =>
      intro st h o ho
      simp [run] at ho
      rcases ho with ho | ho
      · subst ho
        exact ⟨fun m a hw => as_maker st e m a h hw, fun hc m s hr => ran_as_maker st e m s h hc hr⟩
      · have := ih _ (pre_step st e h) o ho
        exact ⟨this.1, fun hc => this.2 (by rw [step_closes]; exact hc)⟩

theorem settle_told (st : State) : (settle st).2.told = none := by
  fields
  rcases call with _ | ⟨kind, mk, place, sent⟩ <;> simp [settle, lane, write] <;> (repeat' split) <;> rfl

theorem mark_call (before st : State) : (mark before st).call = st.call := by
  unfold mark; split <;> rfl

theorem settle_some (st : State) (c : Call) (hc : st.call = some c) :
    ∃ c', (settle st).1.call = some c' ∧ c'.kind = c.kind ∧
      (∀ m, c.maker = .as m → c.place ≠ .driver → c'.maker = .as m) ∧
      (c.kind ≠ .lane → c.place ≠ .driver → c' = c) := by
  fields
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  cases kind <;> cases place <;> cases mk <;> simp [settle, lane, write, partition] <;>
    (repeat' split) <;> finish

theorem settle_none (st : State) (hc : st.call = none) : (settle st).1.call = none := by
  fields
  simp only at hc
  subst hc
  simp [settle]

theorem env_told (st : State) (e : Event) (a : Answer) (ht : (env .told st e).2.told = some a) :
    (env .told st e).1.call = none := by
  fields
  rcases call with _ | ⟨kind, mk, place, sent⟩
  · cases e <;>
      simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
        tell, unsent, Shape.compares] at ht ⊢ <;>
      (repeat' split at ht) <;> finish
  · cases e <;> cases place <;> cases mk <;>
      simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
        tell, unsent, Shape.compares] at ht ⊢ <;>
      (repeat' split at ht) <;> finish

theorem env_none (st : State) (e : Event) (c : Call) (hc : st.call = some c)
    (hn : (env .told st e).1.call = none) : (env .told st e).2.told ≠ none := by
  fields
  simp only at hc
  subst hc
  obtain ⟨kind, mk, place, sent⟩ := c
  cases e <;> cases place <;> cases mk <;>
    simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
      tell, unsent, Shape.compares] at hn ⊢ <;>
    (repeat' split at hn) <;> finish

theorem env_left (st : State) (e : Event) (c : Call) (h : Pre st) (hc : st.call = some c)
    (ht : (env .told st e).2.told = some .left) :
    e = .look ∧ c.sent = false ∧
      ((∃ s, c.maker = .under s ∧ s ≠ st.source) ∨
       (∃ m x, c.maker = .as m ∧ st.names = some x ∧ x ≠ m)) := by
  opened_up
  · simp at hc
  · of_call
    simp only [Option.some.injEq] at hc
    subst hc
    cases e <;> cases place <;> cases mk <;>
      simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
        tell, unsent, Shape.compares] at h1' h2' ht ⊢ <;>
      (repeat' split at ht) <;> finish

theorem left_true (st : State) (e : Event) (c : Call) (h : Pre st) (hc : st.call = some c)
    (ht : (step .told st e).2.told = some .left) :
    e = .look ∧ c.sent = false ∧
      ((∃ s, c.maker = .under s ∧ s ≠ st.source) ∨
       (∃ m x, c.maker = .as m ∧ st.names = some x ∧ x ≠ m)) := by
  simp only [step] at ht
  split at ht
  · next a ha => cases ht; exact env_left st e c h hc ha
  · rw [settle_told] at ht; cases ht

theorem told_ends (st : State) (e : Event) (a : Answer)
    (ht : (step .told st e).2.told = some a) : (step .told st e).1.call = none := by
  simp only [step] at ht ⊢
  split at ht
  · next b hb =>
      apply settle_none
      rw [mark_call]
      exact env_told st e b hb
  · rw [settle_told] at ht; cases ht

theorem never_vanishes (st : State) (e : Event) (c : Call) (hc : st.call = some c)
    (hn : (step .told st e).1.call = none) : (step .told st e).2.told ≠ none := by
  simp only [step] at hn ⊢
  split
  · simp
  · next hnone =>
      rcases hcall : (env .told st e).1.call with _ | c1
      · exact absurd hnone (env_none st e c hc hcall)
      · obtain ⟨c', hc', _⟩ := settle_some (mark st (env .told st e).1) c1 (by rw [mark_call]; exact hcall)
        rw [hc'] at hn
        cases hn

set_option maxHeartbeats 4000000 in
theorem env_keeps (st : State) (e : Event) (c next : Call) (h : Pre st) (hc : st.call = some c)
    (hn : (env .told st e).1.call = some next) :
    next.kind = c.kind ∧ (∀ m, c.maker = .as m → next.maker = .as m) ∧
    (∀ s m, c.maker = .under s → next.maker = .as m →
      e = .look ∧ s = st.source ∧ st.names = some m) := by
  opened_up
  · simp at hc
  · of_call
    simp only [Option.some.injEq] at hc
    subst hc
    cases e <;> cases place <;> cases mk <;> cases kind <;>
      simp [env, pop, take, authenticate, judge, goTold, hand, rest, giveBack, back, moved, write,
        tell, unsent, Shape.compares] at h1' h2' hn ⊢ <;>
      (repeat' split at hn) <;> finish

theorem bound_kept (st : State) (e : Event) (c next : Call) (m : Acct) (h : Pre st)
    (hc : st.call = some c) (hm : c.maker = .as m) (hn : (step .told st e).1.call = some next) :
    next.maker = .as m := by
  simp only [step] at hn
  rcases hcall : (env .told st e).1.call with _ | c1
  · rw [settle_none _ (by rw [mark_call]; exact hcall)] at hn; cases hn
  · have hk := env_keeps st e c c1 h hc hcall
    have hp := (env_pre st e h).one c1 hcall
    obtain ⟨c', hc', _, hmk, _⟩ := settle_some (mark st (env .told st e).1) c1 (by rw [mark_call]; exact hcall)
    rw [hc'] at hn
    cases hn
    exact hmk m (hk.2.1 m hm) hp

theorem own_set (st : State) (e : Event) (c next : Call) (s : Nat) (m : Acct) (h : Pre st)
    (hc : st.call = some c) (hu : c.maker = .under s) (hn : (step .told st e).1.call = some next)
    (hm : next.maker = .as m) : e = .look ∧ s = st.source ∧ st.names = some m := by
  simp only [step] at hn
  rcases hcall : (env .told st e).1.call with _ | c1
  · rw [settle_none _ (by rw [mark_call]; exact hcall)] at hn; cases hn
  · have hk := env_keeps st e c c1 h hc hcall
    have hpre := env_pre st e h
    have hp := hpre.one c1 hcall
    obtain ⟨c', hc', _, _, hsame⟩ := settle_some (mark st (env .told st e).1) c1 (by rw [mark_call]; exact hcall)
    rw [hc'] at hn
    cases hn
    have hkind : c1.kind ≠ .lane := by
      rw [hk.1]; exact (h.bound c hc s hu).1
    rw [hsame hkind hp] at hm
    exact hk.2.2 s m hu hm

structure Waits (st : State) : Prop where
  unread : ∀ c, st.call = some c → ∀ s, c.maker = .under s → s = st.source ∧ st.names = none
  rests : ∀ c, st.call = some c → c.kind ≠ .lane → c.place = .kernel → ∀ m, c.maker = .as m →
    speaks st ≠ some m ∧ ∀ x, st.names = some x → x = m

structure Inv (st : State) : Prop where
  pre : Pre st
  waits : st.stirred = false → Waits st

theorem inv_idle (st : State) (h : Pre st) (hc : st.call = none) : Inv st := by
  refine ⟨h, fun _ => ⟨?_, ?_⟩⟩ <;> intro c hc' <;> rw [hc] at hc' <;> cases hc'

set_option maxHeartbeats 4000000 in
theorem look_waits (st : State) (h : Inv st) (hq : (env .told st .look).1.stirred = false) :
    Waits (env .told st .look).1 := by
  obtain ⟨h, hw⟩ := h
  opened_up
  · refine ⟨?_, ?_⟩ <;> simp [env] <;> (repeat' split) <;> simp
  · of_call
    cases stirred
    · obtain ⟨w1, w2⟩ := hw rfl
      have w1' := w1 _ rfl
      have w2' := w2 _ rfl
      clear w1 w2 hw
      simp only at w1' w2'
      refine ⟨?_, ?_⟩ <;> simp [env] <;> finish
    · clear hw
      cases place <;> cases mk <;> cases kind <;> cases wire <;> cases alone <;>
        simp [env, judge, goTold, hand, rest, tell, unsent, speaks] at h1' h2' hq ⊢ <;>
        (repeat' split) <;> refine ⟨?_, ?_⟩ <;> finish

theorem env_quiet (st : State) (e : Event) (hl : e ≠ .look)
    (hq : (env .told st e).1.stirred = false) :
    st.stirred = false ∧
    ∀ c, (env .told st e).1.call = some c → c.place = .kernel → st.call = some c := by
  fields
  rcases call with _ | ⟨kind, mk, place, sent⟩
  · cases e <;>
      simp [env, pop, take, authenticate, hand, rest, giveBack, back, moved, write, tell, unsent,
        Shape.compares] at hl hq ⊢ <;>
      (repeat' split at hq) <;> finish
  · cases e <;> cases place <;>
      simp [env, pop, take, authenticate, hand, rest, giveBack, back, moved, write, tell, unsent,
        Shape.compares] at hl hq ⊢ <;>
      (repeat' split at hq) <;> finish

theorem unmarked (before st : State) (hq : (mark before st).stirred = false) :
    mark before st = st ∧ speaks st = speaks before ∧ st.names = before.names ∧
      st.source = before.source := by
  unfold mark at hq ⊢
  split
  · next hc => simp [hc] at hq
  · next hc =>
      simp only [not_or, Decidable.not_not] at hc
      exact ⟨rfl, hc.1, hc.2.1, hc.2.2⟩

theorem settle_stirred (st : State) : (settle st).1.stirred = st.stirred := by
  fields
  rcases call with _ | ⟨kind, mk, place, sent⟩ <;> simp [settle, lane, write] <;> (repeat' split) <;> rfl

theorem settle_same (st : State) (c : Call) (hc : st.call = some c) (hk : c.kind ≠ .lane)
    (hp : c.place ≠ .driver) : settle st = (st, {}) := by
  simp [settle, hc, hk, hp]

theorem settle_waits (st : State) (h : Pre st) (hw : Waits st) : Waits (settle st).1 := by
  rcases hcall : st.call with _ | c
  · have hs : settle st = (st, {}) := by simp [settle, hcall]
    rw [hs]; exact hw
  · by_cases hk : c.kind = .lane
    · obtain ⟨c', hc', hkind, hmk, _⟩ := settle_some st c hcall
      refine ⟨?_, ?_⟩
      · intro d hd s hu
        rw [hc'] at hd
        cases hd
        rcases hmaker : c.maker with s' | m
        · exact absurd hk (h.bound c hcall s' hmaker).1
        · rw [hmk m hmaker (h.one c hcall)] at hu; cases hu
      · intro d hd hkd
        rw [hc'] at hd
        cases hd
        rw [hkind] at hkd
        exact absurd hk hkd
    · rw [settle_same st c hcall hk (h.one c hcall)]; exact hw

theorem inv_step (st : State) (e : Event) (h : Inv st) : Inv (step .told st e).1 := by
  refine ⟨pre_step st e h.pre, ?_⟩
  intro hq
  simp only [step] at hq ⊢
  rw [settle_stirred] at hq
  have hpre := env_pre st e h.pre
  obtain ⟨hm, hs1, hs2, hs3⟩ := unmarked st _ hq
  rw [hm] at hq ⊢
  apply settle_waits _ hpre
  by_cases hl : e = .look
  · subst hl
    exact look_waits st h hq
  · obtain ⟨hq0, hk⟩ := env_quiet st e hl hq
    obtain ⟨w1, w2⟩ := h.waits hq0
    refine ⟨?_, ?_⟩
    · intro c hc s hu
      rw [hs2, hs3]
      exact w1 c (hk c hc (hpre.bound c hc s hu).2.2) s hu
    · intro c hc hkind hp m hmk
      rw [hs1, hs2]
      exact w2 c (hk c hc hp) hkind hp m hmk

theorem inv_run (es : List Event) : ∀ st, Inv st → Inv (run .told st es).1 := by
  induction es with
  | nil => intro st h; exact h
  | cons e es ih => intro st h; exact ih _ (inv_step st e h)

theorem change_stirs (st : State) (e : Event)
    (hc : speaks (env .told st e).1 ≠ speaks st ∨ (env .told st e).1.names ≠ st.names ∨
      (env .told st e).1.source ≠ st.source) : (step .told st e).1.stirred = true := by
  simp only [step]
  rw [settle_stirred]
  unfold mark
  simp [hc]

theorem spoken_goes (st : State) (c : Call) (m : Acct) (hc : st.call = some c)
    (hk : c.kind ≠ .lane) (hp : c.place = .kernel) (hm : c.maker = .as m) (hs : st.stirred = true)
    (hw : speaks st = some m) (hn : ∀ x, st.names = some x → x = m) :
    (step .told st .look).1.call = some { c with place := .queue } ∧
    (step .told st .look).1.queue = st.queue ++ [.call] := by
  fields
  simp only at hc hs hw hn
  subst hc hs
  obtain ⟨kind, mk, place, sent⟩ := c
  simp only at hk hp hm
  subst hp hm
  cases kind <;> cases names <;> cases wire <;> cases alone <;>
    simp [step, env, judge, goTold, hand, mark, settle, speaks] at hk hw hn ⊢ <;> finish

theorem popped_goes (st : State) (c : Call) (m : Acct) (later : List Input)
    (hq : st.queue = .call :: later) (hc : st.call = some c) (hp : c.place = .queue)
    (hm : c.maker = .as m) (hw : speaks st = some m) :
    (step .told st .drive).2.wire = some (m, m) := by
  fields
  simp only at hq hc hw
  subst hq hc
  obtain ⟨kind, mk, place, sent⟩ := c
  simp only at hp hm
  subst hp hm
  cases wire <;> cases alone <;> simp [speaks] at hw
  subst hw
  simp [step, env, pop, take, write, Shape.compares, speaks]

theorem marked (before st : State) (hs : st.stirred = true) : mark before st = st := by
  unfold mark
  split
  · cases st; simp only at hs; subst hs; rfl
  · rfl

theorem popped_back (st : State) (c : Call) (m : Acct) (later : List Input)
    (hq : st.queue = .call :: later) (hc : st.call = some c) (hp : c.place = .queue)
    (hk : c.kind ≠ .lane) (hm : c.maker = .as m) (hw : speaks st ≠ some m) :
    (step .told st .drive).2.wire = none ∧
    (step .told st .drive).1.call = some { c with place := .kernel } ∧
    (step .told st .drive).1.stirred = true := by
  have henv : env .told st .drive = giveBack { st with queue := later } c := by
    fields
    simp only at hq hc hw
    subst hq hc
    obtain ⟨kind, mk, place, sent⟩ := c
    simp only at hp hm
    subst hp hm
    cases wire <;> cases alone <;> simp [env, pop, take, Shape.compares, speaks] at hw ⊢
    exact fun h => absurd h hw
  have hs : settle (giveBack { st with queue := later } c).1 =
      ((giveBack { st with queue := later } c).1, {}) :=
    settle_same _ { c with place := .kernel } rfl hk (by simp)
  simp only [step, henv]
  rw [marked st _ rfl, hs]
  exact ⟨rfl, rfl, rfl⟩

def turn (inputs : List Event) : List Event := inputs ++ [.look, .drive, .drive, .drive]

def hole : List Event :=
  turn [.made .mutation false] ++ [.opened] ++ turn [.token (some 2) true] ++ turn []

example : wires .built off hole = [(some 1, some 2)] ∧ tolds .built off hole = [] := by decide
example : wires .carried off hole = [] ∧ tolds .carried off hole = [.left] := by decide
example : wires .single off hole = [] ∧ tolds .single off (hole ++ [.opened] ++ turn []) = [.left] := by
  decide
example : wires .told off hole = [] ∧ tolds .told off hole = [.left] := by decide
example : wires .built live (turn [.token (some 2) true, .made .forward false]) = [(some 1, some 2)] ∧
    wires .told live (turn [.token (some 2) true, .made .forward false]) = [] := by decide

def early : List Event :=
  turn [.token (some 2) true, .made .mutation false] ++ turn [] ++ [.answered]

example : ∀ sh ∈ [Shape.built, .carried, .single], tolds sh live early = [.left] ∧ wires sh live early = [] := by
  decide
example : wires .told live early = [(some 2, some 2)] ∧ tolds .told live early = [.value] := by decide

def refused : List Event :=
  turn [.set] ++ turn [.made .mutation false, .token (some 2) false] ++ turn []

example : wires .told live refused = [(some 2, some 2)] ∧ rans .told live refused = [] := by decide
example : rans .told { live with closes := false } refused = [(some 2, some 1)] := by decide
def lapsed : List Event := turn [.made .mutation false] ++ [.lapse, .opened] ++ turn []

example : rans .told off lapsed = [] ∧ rans .told { off with closes := false } lapsed = [(some 1, none)] := by
  decide

def givenUp : List Event := turn [.made .mutation false] ++ turn [.given none true] ++ [.opened] ++ turn []

example : tolds .told off givenUp = [] ∧ wires .told off givenUp = [] ∧
    tolds .told off (givenUp ++ turn [.read none]) = [.left] := by decide

def apartDevice : State := { fresh with apart := true, accepted := false }
example : wires .told apartDevice ([.identified] ++ turn [.made .mutation false] ++ [.answered]) =
    [(none, none)] := by decide

def first : List Event :=
  turn [.set, .made .mutation false] ++ turn [.token (some 1) true] ++ turn [] ++ [.identified] ++
    turn [] ++ [.opened] ++ turn [] ++ [.answered]

example : wires .told fresh first = [(some 1, some 1), (some 1, some 1)] ∧
    tolds .told fresh first = [.value] := by decide

example : wires .told live (turn [.set, .made .action false] ++ turn [.token none true] ++ turn []) =
    [(none, none)] := by decide

def failed : List Event :=
  turn [.set, .made .action false] ++ [.failed] ++ turn [.token (some 1) true] ++ [.opened] ++
    turn [] ++ [.answered]

example : wires .told live failed = [(some 1, some 1)] ∧ tolds .told live failed = [.value] := by
  decide

def loneResend : List Event :=
  [.lone, .opened] ++ turn [.made .mutation false] ++ [.rejoined] ++ turn [] ++ [.answered]

example : wires .told live loneResend = [(some 1, some 1)] ∧ tolds .told live loneResend = [.value] := by
  decide

example : wires .told { live with accepted := false }
    ([.unread] ++ turn [.made .mutation false] ++ [.unread, .answered]) = [(some 1, some 1)] := by
  decide

def offline (k : Kind) : List Event :=
  turn [.made k false] ++ turn [.set] ++ turn [.token (some 2) true] ++ [.opened] ++ turn [] ++
    [.identified] ++ turn []

example : wires .main off (offline .mutation) = [(some 1, some 2)] := by decide
example : ∀ k ∈ [Kind.mutation, .action, .forward],
    wires .told off (offline k) = [] ∧ tolds .told off (offline k) = [.left] ∧
    wires .told { off with apart := true } (offline k) = [] ∧
    tolds .told { off with apart := true } (offline k) = [.left] := by decide

def resent : List Event :=
  turn [.made .mutation false] ++ [.dropped] ++ turn [.set] ++ turn [.token (some 2) true] ++
    [.opened] ++ turn []

example : wires .main live resent = [(some 1, some 1), (some 1, some 2)] := by decide
example : wires .told live resent = [(some 1, some 1)] ∧ tolds .told live resent = [.indeterminate] := by
  decide

example : wires .told off
    (turn [.made .mutation false] ++ turn [.set] ++ turn [.token (some 1) true] ++ [.opened] ++ turn []) =
    [(some 1, some 1)] := by decide
example : wires .told live (turn [.token (some 1) true, .made .mutation false] ++ turn []) =
    [(some 1, some 1)] := by decide

example : wires .told off (turn [.made .mutation false] ++ turn [.token (some 3) true] ++ [.opened] ++ turn []) = [] ∧
    tolds .told off (turn [.made .mutation false] ++ turn [.token (some 3) true] ++ [.opened] ++ turn []) =
    [.left] := by decide

example : tolds .told fresh (turn [.set, .made .mutation false] ++ turn [.set] ++ turn [.token (some 2) true]) =
    [.left] ∧
    wires .told fresh (turn [.set, .made .mutation false] ++ turn [.set] ++ turn [.token (some 2) true]) = [] := by
  decide

example : tolds .told off (turn [.made .mutation false] ++ [.closed]) = [.closed] ∧
    tolds .told live (turn [.made .mutation false] ++ [.closed]) = [.indeterminate] := by decide
example : wires .told live (turn [.made .mutation false] ++ [.dropped, .opened] ++ turn [] ++ [.answered]) =
    [(some 1, some 1), (some 1, some 1)] ∧
    tolds .told live (turn [.made .action false] ++ [.dropped, .opened] ++ turn []) = [.lost] := by
  decide

def started : State := { stands := some 1, names := none, token := none }
def start (a : Nat) : List Event :=
  turn [.made .forward false] ++ turn [.set] ++ turn [.token (some a) true] ++ [.opened] ++ turn [] ++
    [.answered]

example : tolds .told started (turn [.made .forward false]) = [] := by decide
example : wires .told started (start 1) = [(some 1, some 1)] ∧ tolds .told started (start 1) = [.value] := by
  decide
example : wires .told started (start 2) = [] ∧ tolds .told started (start 2) = [.left] := by decide

def inFlight : List Event :=
  turn [.made .action false] ++ turn [.set] ++ turn [.token (some 2) true] ++ [.answered]

example : tolds .told { live with apart := true } inFlight = [.value] ∧
    tolds .single { live with apart := true } inFlight = [.lost] := by decide

end Embedded.Subject
