/-! docs/spec/patterns.yaml, Waits, Subject, Undecided, Hosted; docs/spec/storage/outbox.md, Incompatible,
Frozen -/

set_option linter.unusedSimpArgs false

namespace Embedded.Waits

abbrev Sub := Nat

inductive Kind
  | device
  | replicated
  | hosted
  | action
  deriving DecidableEq, Repr

inductive Until | turn | gate | account | key | store
  deriving DecidableEq, Repr

inductive Stage
  | waits (u : Until)
  | goes
  | sent (n : Nat)
  deriving DecidableEq, Repr

inductive Answer
  | returned | threw | left | offline | unready | closed | indeterminate | lost | storage
  deriving DecidableEq, Repr

structure Call where
  kind : Kind
  subject : Option Sub
  stage : Stage
  deriving DecidableEq, Repr

inductive Pack | absent | installs | serves
  deriving DecidableEq, Repr

structure Env where
  stands : Sub
  names : Option Sub
  reach : Option Nat
  pack : Pack
  key : Bool
  deployed : Bool
  deriving DecidableEq, Repr

structure State where
  env : Env
  call : Option Call := none
  row : Option Call := none
  pushed : Bool := false
  deriving DecidableEq, Repr

structure Shape where
  row : Bool
  binds : Bool
  retires : Bool
  leaves : Bool
  waitsOut : Bool
  served : Bool
  known : Bool

  deriving DecidableEq, Repr

def before1 : Shape := ⟨true, false, false, false, false, false, false⟩
def before2 : Shape := ⟨true, true, false, false, false, false, false⟩
def main : Shape := ⟨true, true, true, false, false, false, false⟩
def built : Shape := ⟨true, true, true, true, false, false, false⟩
def landed : Shape := ⟨false, true, true, true, true, false, true⟩
def bound : Shape := ⟨false, true, true, true, true, true, true⟩

inductive Event
  | taken (k : Kind)
  | turn (decides stores : Bool)
  | stood (s : Sub)
  | named (t : Sub)
  | retired
  | keyed | landed | installed | replaced | unpacked
  | reached (n : Nat)
  | dropped
  | answered (a : Answer)
  | closed
  | quit
  deriving DecidableEq, Repr

structure Out where
  told : Option Answer := none
  ran : Option Sub := none
  sent : Option (Sub × Nat) := none
  accepted : Bool := false
  laid : Bool := false
  deriving DecidableEq, Repr

def mutation : Kind → Bool
  | .replicated | .hosted => true
  | _ => false

def tell (st : State) (a : Answer) (ran : Option Sub := none) : State × Out :=
  ({ st with call := none, row := if a = .closed ∨ a = .left then st.row else none },
   { told := some a, ran := ran })

def waitOn (sh : Shape) (st : State) (c : Call) (u : Until) (ran : Option Sub := none) :
    State × Out :=
  let c := { c with stage := .waits u }
  if sh.row ∧ c.kind = .replicated ∧ u ≠ .turn then
    ({ st with call := some c, row := some c }, { ran := ran, laid := st.row.isNone })
  else ({ st with call := some c }, { ran := ran })

def judge (sh : Shape) (st : State) (c : Call) : State × Out :=
  match st.env.names with
  | none =>
      if c.subject ≠ none ∧ c.kind = .replicated then waitOn sh st c .account else tell st .left
  | some t =>
      if t = st.env.stands then
        match c.subject with
        | some s => waitOn sh st c (if s = t then .turn else .account)
        | none =>
            waitOn sh st
              { c with subject := if c.kind = .replicated ∨ sh.served then some t else none } .turn
      else
        match c.subject with
        | some s => waitOn sh st c (if s = t then .gate else .account)
        | none =>
            waitOn sh st
              { c with subject := if mutation c.kind ∨ sh.served then some t else none } .gate

def bind (sh : Shape) (st : State) (c : Call) : Call :=
  match c.subject with
  | some _ => c
  | none => if sh.binds then { c with subject := some st.env.stands } else c

def lane (sh : Shape) (st : State) (c : Call) : Call :=
  match c.subject with
  | some _ => c
  | none => if sh.leaves then { c with subject := some st.env.stands } else c

def hand (sh : Shape) (st : State) (c : Call) (ran : Option Sub) : State × Out :=
  let me := st.env.stands
  match st.env.reach with
  | some n =>
      ({ st with call := some { lane sh st c with stage := .sent n } },
       { ran := ran, sent := some (me, n) })
  | none => ({ st with call := some { lane sh st c with stage := .goes } }, { ran := ran })

def serve (sh : Shape) (st : State) (c : Call) (decides stores : Bool) : State × Out :=
  let me := st.env.stands
  match c.kind with
  | .action =>
      if st.env.deployed = false then tell st .offline
      else if st.env.reach.isNone ∧ sh.waitsOut = false then tell st .offline
      else hand sh st c none
  | .hosted => if st.env.deployed = false then tell st .offline else hand sh st c none
  | .device =>
      if st.env.key then tell st .returned (some me)
      else waitOn sh st (bind sh st c) .key (some me)
  | .replicated =>
      if st.env.key = false then waitOn sh st (bind sh st c) .key (some me)
      else if decides then
        if stores then
          ({ st with call := none, row := none, pushed := true },
           { told := some .returned, ran := some me, accepted := true })
        else waitOn sh st (bind sh st c) .store (some me)
      else if st.env.deployed = false then tell st .threw (some me)
      else if sh.row then
        if stores then
          let next := hand sh st c (some me)
          ({ next.1 with row := next.1.call }, { next.2 with laid := st.row.isNone })
        else tell st .storage (some me)
      else hand sh st c (some me)

def envAfter (env : Env) : Event → Env
  | .stood s => { env with stands := s, reach := none }
  | .named t => { env with names := some t }
  | .retired => { env with names := none }
  | .keyed => { env with key := true }
  | .installed => { env with pack := .serves }
  | .replaced => { env with pack := .installs }
  | .unpacked => { env with pack := .absent }
  | .reached n => { env with reach := some n }
  | .dropped | .quit => { env with reach := none }
  | _ => env

def relaunch (c : Call) : Call :=
  { c with stage := match c.stage with | .waits _ => .waits .turn | _ => .goes }

def react (sh : Shape) (st : State) (c : Call) : Event → State × Out
  | .turn decides stores =>
      match c.stage with
      | .waits .turn =>
          match st.env.pack with
          | .serves => serve sh st c decides stores
          | .installs => (st, {})
          | .absent => tell st .unready
      | _ => (st, {})
  | .stood s =>
      match c.stage with
      | .waits .turn | .waits .gate => judge sh st c
      | .waits .account =>
          if c.subject = some s then
            waitOn sh { st with env := { st.env with names := some s } } c .turn
          else (st, {})
      | .waits _ => (st, {})
      | .goes =>
          match c.subject with
          | some x => if x = s then (st, {}) else tell st .left
          | none => (st, {})
      | .sent _ =>
          if c.kind = .action then tell st .lost
          else match c.subject with
            | some x =>
                if x = s then ({ st with call := some { c with stage := .goes } }, {})
                else if sh.known then tell st .indeterminate

                else if c.kind = .replicated then tell st .left
                else ({ st with call := some { c with stage := .goes } }, {})
            | none => ({ st with call := some { c with stage := .goes } }, {})
  | .named t =>
      match c.stage with
      | .waits .turn | .waits .gate => judge sh st c
      | .waits .account => if c.subject = some t then judge sh st c else (st, {})
      | .waits _ =>
          match c.subject with
          | some s => if s = t then (st, {}) else waitOn sh st c .account
          | none => (st, {})
      | _ => (st, {})
  | .retired =>
      match c.stage with
      | .waits .turn | .waits .gate | .waits .account =>
          if sh.retires then judge sh st c else (st, {})
      | _ => (st, {})
  | .keyed => match c.stage with | .waits .key => judge sh st c | _ => (st, {})
  | .landed => match c.stage with | .waits .store => judge sh st c | _ => (st, {})
  | .reached n =>
      match c.stage with
      | .goes =>
          ({ st with call := some { c with stage := .sent n } },
           { sent := some (st.env.stands, n) })
      | _ => (st, {})
  | .dropped =>
      match c.stage with
      | .sent _ =>
          if c.kind = .action then tell st .lost
          else ({ st with call := some { c with stage := .goes } }, {})
      | _ => (st, {})
  | .answered a => match c.stage with | .sent _ => tell st a | _ => (st, {})
  | .closed => match c.stage with | .sent _ => tell st .indeterminate | _ => tell st .closed
  | _ => (st, {})

def step (sh : Shape) (st : State) (e : Event) : State × Out :=
  let st := { st with env := envAfter st.env e }
  match e with
  | .quit => ({ st with call := if sh.row then st.row.map relaunch else none }, {})
  | .taken k =>
      match st.call with
      | some _ => (st, {})
      | none => judge sh st { kind := k, subject := none, stage := .waits .turn }
  | e => match st.call with | none => (st, {}) | some c => react sh st c e

def run (sh : Shape) (st : State) : List Event → State × List Out
  | [] => (st, [])
  | e :: es =>
      let next := step sh st e
      let rest := run sh next.1 es
      (rest.1, next.2 :: rest.2)

def Stands (st : State) : Prop :=
  ∀ c, st.call = some c → ∀ s, c.subject = some s →
    (c.stage = .waits .turn ∨ c.stage = .goes ∨ ∃ n, c.stage = .sent n) → s = st.env.stands

theorem stands_empty (env : Env) : Stands { env := env } := by
  intro c h; simp at h

macro "close" h:ident : tactic => `(tactic| (
  (repeat' split at $h:ident) <;> (try (cases $h:ident)) <;> (try simp_all) <;> (try omega)))

macro "close2" h:ident : tactic => `(tactic| (
  (repeat' split at $h:ident) <;> (try (cases $h:ident)) <;> (try simp_all) <;>
    (repeat' split) <;> (try simp_all)))

@[simp] theorem waitOn_env (sh : Shape) (st : State) (c : Call) (u : Until) (ran : Option Sub) :
    (waitOn sh st c u ran).1.env = st.env := by
  unfold waitOn; dsimp only; split <;> rfl

@[simp] theorem tell_env (st : State) (a : Answer) (ran : Option Sub) :
    (tell st a ran).1.env = st.env := rfl

@[simp] theorem judge_env (sh : Shape) (st : State) (c : Call) : (judge sh st c).1.env = st.env := by
  unfold judge; repeat' split
  all_goals simp

@[simp] theorem hand_env (sh : Shape) (st : State) (c : Call) (ran : Option Sub) :
    (hand sh st c ran).1.env = st.env := by
  unfold hand; split <;> rfl

@[simp] theorem serve_env (sh : Shape) (st : State) (c : Call) (d s : Bool) :
    (serve sh st c d s).1.env = st.env := by
  unfold serve; repeat' split
  all_goals simp

theorem step_env (sh : Shape) (st : State) (e : Event) :
    (step sh st e).1.env = envAfter st.env e ∨
      ∃ s, e = .stood s ∧ (step sh st e).1.env = { envAfter st.env e with names := some s } := by
  obtain ⟨env, call, row, pushed⟩ := st
  cases call with
  | none => cases e <;> simp [step, judge_env] <;> (repeat' split) <;> simp [judge_env]
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      cases e <;> simp [step, react] <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        simp [judge_env, serve_env, waitOn, tell] <;> (repeat' split) <;> simp_all [judge_env, serve_env]

theorem step_stands (sh : Shape) (st : State) (e : Event) :
    (step sh st e).1.env.stands = (envAfter st.env e).stands := by
  rcases step_env sh st e with h | ⟨s, _, h⟩ <;> rw [h]

theorem stands_step (sh : Shape) (st : State) (e : Event) (hrow : sh.row = false)
    (hknown : sh.known = true) (h : Stands st) : Stands (step sh st e).1 := by
  intro c' hc' s hs hstage
  rw [step_stands]
  obtain ⟨env, call, row, pushed⟩ := st
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, hrow, judge, waitOn, tell] at hc' ⊢ <;> close hc'
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      have h0 := h _ rfl
      simp at h0
      cases e <;> simp [step, envAfter, hrow, hknown, react] at hc' ⊢ <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind, hrow, hknown] at hc') <;> close hc'

theorem run_stands (sh : Shape) (hrow : sh.row = false) (hknown : sh.known = true)
    (es : List Event) : ∀ st, Stands st → Stands (run sh st es).1 := by
  induction es with
  | nil => intro st h; exact h
  | cons e es ih => intro st h; exact ih _ (stands_step sh st e hrow hknown h)

theorem subject_kept (sh : Shape) (st : State) (e : Event) (hrow : sh.row = false) (c c' : Call)
    (s : Sub) (hc : st.call = some c) (hs : c.subject = some s)
    (hc' : (step sh st e).1.call = some c') : c'.subject = some s := by
  obtain ⟨env, call, row, pushed⟩ := st
  obtain ⟨kind, subject, stage⟩ := c
  simp at hc hs
  subst hc hs
  cases e <;> simp [step, envAfter, hrow, react] at hc' ⊢ <;>
    (try (rcases stage with u | _ | n <;> try cases u)) <;>
    (try simp [judge, waitOn, tell, serve, hand, lane, bind, hrow] at hc') <;> close hc'

theorem acts_as_subject (sh : Shape) (st : State) (e : Event) (c : Call) (s x : Sub)
    (h : Stands st) (hc : st.call = some c) (hs : c.subject = some s) :
    ((step sh st e).2.ran = some x → x = s) ∧
      (∀ n, (step sh st e).2.sent = some (x, n) → x = s) := by
  obtain ⟨env, call, row, pushed⟩ := st
  obtain ⟨kind, subject, stage⟩ := c
  simp at hc hs
  subst hc hs
  have h0 := h _ rfl
  simp at h0
  constructor
  · intro hx
    cases e <;> simp [step, envAfter, react] at hx <;>
      (try (rcases stage with u | _ | n <;> try cases u)) <;>
      (try simp [judge, waitOn, tell, serve, hand, lane, bind] at hx) <;> close hx
  · intro n hx
    cases e <;> simp [step, envAfter, react] at hx <;>
      (try (rcases stage with u | _ | n <;> try cases u)) <;>
      (try simp [judge, waitOn, tell, serve, hand, lane, bind] at hx) <;> close hx

theorem taken_bound (sh : Shape) (st : State) (k : Kind) (c' : Call) (hserved : sh.served = true)
    (hc : st.call = none) (hc' : (step sh st (.taken k)).1.call = some c') :
    c'.subject = st.env.names ∧ c'.subject ≠ none := by
  obtain ⟨env, call, row, pushed⟩ := st
  simp at hc
  subst hc
  simp [step, envAfter, judge, waitOn, tell, hserved] at hc' ⊢
  close hc'

def Lined (st : State) : Prop :=
  ∀ c, st.call = some c → c.subject = none → c.stage = .waits .turn ∨ c.stage = .waits .gate

theorem lined_step (sh : Shape) (st : State) (e : Event) (hrow : sh.row = false)
    (hbinds : sh.binds = true) (hleaves : sh.leaves = true) (h : Lined st) :
    Lined (step sh st e).1 := by
  intro c' hc' hs
  obtain ⟨env, call, row, pushed⟩ := st
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, hrow, judge, waitOn, tell] at hc' ⊢ <;> close hc'
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      have h0 := h _ rfl
      simp at h0
      cases e <;> simp [step, envAfter, hrow, react] at hc' ⊢ <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind, hrow, hbinds, hleaves] at hc') <;>
        close hc'

theorem row_never (sh : Shape) (st : State) (e : Event) (hrow : sh.row = false)
    (h : st.row = none) : (step sh st e).1.row = none ∧ (step sh st e).2.laid = false := by
  obtain ⟨env, call, row, pushed⟩ := st
  simp at h
  subst h
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, hrow, judge, waitOn, tell] <;> (repeat' split) <;> simp_all
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      cases e <;> simp [step, envAfter, hrow, react] <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind, hrow]) <;>
        (repeat' split) <;> simp_all

theorem quit_drops (sh : Shape) (st : State) (hrow : sh.row = false) :
    (step sh st .quit).1.call = none ∧ (step sh st .quit).1.pushed = st.pushed ∧
      (step sh st .quit).2 = {} := by
  simp [step, hrow]

theorem none_silent (sh : Shape) (st : State) (e : Event) (hrow : sh.row = false)
    (hc : st.call = none) (he : ∀ k, e ≠ .taken k) :
    (step sh st e).1.call = none ∧ (step sh st e).2 = {} := by
  obtain ⟨env, call, row, pushed⟩ := st
  simp at hc
  subst hc
  cases e <;> simp_all [step, envAfter]

theorem quit_silent (sh : Shape) (hrow : sh.row = false) (es : List Event)
    (he : ∀ e ∈ es, ∀ k, e ≠ .taken k) :
    ∀ st, st.call = none → ∀ o ∈ (run sh st es).2, o = {} := by
  induction es with
  | nil => intro st _ o ho; simp [run] at ho
  | cons e es ih =>
      intro st hc o ho
      have hstep := none_silent sh st e hrow hc (he e (by simp))
      simp [run] at ho
      rcases ho with ho | ho
      · rw [ho]; exact hstep.2
      · exact ih (fun e' h' => he e' (by simp [h'])) _ hstep.1 o ho

theorem pushed_kept (sh : Shape) (st : State) (e : Event) (h : st.pushed = true) :
    (step sh st e).1.pushed = true := by
  obtain ⟨env, call, row, pushed⟩ := st
  simp at h
  subst h
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, judge, waitOn, tell] <;> (repeat' split) <;> simp_all
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      cases e <;> simp [step, envAfter, react] <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind]) <;>
        (repeat' split) <;> simp_all

theorem accepted_pushed (sh : Shape) (st : State) (e : Event)
    (h : (step sh st e).2.accepted = true) :
    (step sh st e).1.pushed = true ∧ (step sh st e).2.told = some .returned ∧
      (step sh st e).1.call = none := by
  obtain ⟨env, call, row, pushed⟩ := st
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, judge, waitOn, tell] at h ⊢ <;> close h
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      cases e <;> simp [step, envAfter, react] at h ⊢ <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind] at h ⊢) <;> close h

theorem pushed_accepted (sh : Shape) (st : State) (e : Event) (h0 : st.pushed = false)
    (h : (step sh st e).1.pushed = true) : (step sh st e).2.accepted = true := by
  obtain ⟨env, call, row, pushed⟩ := st
  simp at h0
  subst h0
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, judge, waitOn, tell] at h ⊢ <;> close h
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      cases e <;> simp [step, envAfter, react] at h ⊢ <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind] at h ⊢) <;> close h

theorem refused_step (sh : Shape) (st : State) (decides : Bool) :
    (step sh st (.turn decides false)).1.pushed = st.pushed ∧
      (step sh st (.turn decides false)).2.accepted = false := by
  obtain ⟨env, call, row, pushed⟩ := st
  cases call with
  | none => simp [step, envAfter]
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      simp [step, envAfter, react]
      (rcases stage with u | _ | n <;> try cases u) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind]) <;>
        (repeat' split) <;> simp_all

theorem told_ends (sh : Shape) (st : State) (e : Event) (a : Answer)
    (h : (step sh st e).2.told = some a) : (step sh st e).1.call = none := by
  obtain ⟨env, call, row, pushed⟩ := st
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, judge, waitOn, tell] at h ⊢ <;> close2 h
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      cases e <;> simp [step, envAfter, react] at h ⊢ <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind] at h ⊢) <;> close2 h

theorem never_vanishes (sh : Shape) (st : State) (e : Event) (c : Call) (hc : st.call = some c)
    (h : (step sh st e).1.call = none) : e = .quit ∨ (step sh st e).2.told ≠ none := by
  obtain ⟨env, call, row, pushed⟩ := st
  obtain ⟨kind, subject, stage⟩ := c
  simp at hc
  subst hc
  cases e <;> simp [step, envAfter, react] at h ⊢ <;>
    (try (rcases stage with u | _ | n <;> try cases u)) <;>
    (try simp [judge, waitOn, tell, serve, hand, lane, bind] at h ⊢) <;> close2 h

def Named (st : State) : Prop :=
  ∀ c, st.call = some c →
    (c.stage = .waits .gate → st.env.names ≠ none) ∧
    (c.stage = .waits .account → c.subject ≠ none)

theorem named_empty (env : Env) : Named { env := env } := by
  intro c h; simp at h

theorem named_step (sh : Shape) (st : State) (e : Event) (hrow : sh.row = false)
    (hretires : sh.retires = true) (h : Named st) : Named (step sh st e).1 := by
  intro c' hc'
  obtain ⟨env, call, row, pushed⟩ := st
  cases call with
  | none =>
      cases e <;> simp [step, envAfter, hrow, judge, waitOn, tell] at hc' ⊢ <;> close2 hc'
  | some c =>
      obtain ⟨kind, subject, stage⟩ := c
      have h0 := h _ rfl
      simp at h0
      cases e <;> simp [step, envAfter, hrow, react] at hc' ⊢ <;>
        (try (rcases stage with u | _ | n <;> try cases u)) <;>
        (try simp [judge, waitOn, tell, serve, hand, lane, bind, hrow, hretires] at hc' ⊢) <;>
        close2 hc'

def ender (st : State) (c : Call) : Event :=
  match c.stage with
  | .waits .turn => if st.env.pack = .installs then .installed else .turn true true
  | .waits .gate => .stood (st.env.names.getD 0)
  | .waits .account => .stood (c.subject.getD 0)
  | .waits .key => .keyed
  | .waits .store => .landed
  | .goes => .reached 0
  | .sent _ => .answered .returned

theorem ender_moves (sh : Shape) (st : State) (c : Call) (h : Named st) (hc : st.call = some c) :
    (∀ c', (step sh st (ender st c)).1.call = some c' → c'.stage ≠ c.stage) ∨
      (st.env.pack = .installs ∧ (step sh st (ender st c)).1.env.pack = .serves) := by
  obtain ⟨⟨stands, names, reach, pack, key, deployed⟩, call, row, pushed⟩ := st
  obtain ⟨kind, subject, stage⟩ := c
  simp at hc
  subst hc
  have h0 := h _ rfl
  clear h
  (rcases stage with u | _ | n <;> try cases u) <;> cases pack <;> cases names <;>
    cases subject <;> simp at h0 <;>
    first
      | (refine Or.inr ?_; simp [ender, step, envAfter, react]; done)
      | (refine Or.inl ?_
         intro c' hc'
         ((simp [ender, step, envAfter, react, judge, waitOn, tell, serve, hand, lane, bind]
            at hc' ⊢) <;> (try close hc'))
         done)

def env0 : Env := ⟨1, some 1, none, .serves, true, true⟩
def locked : Env := { env0 with key := false }

def rans (sh : Shape) (st : State) (es : List Event) : List Sub :=
  (run sh st es).2.filterMap (·.ran)
def sents (sh : Shape) (st : State) (es : List Event) : List (Sub × Nat) :=
  (run sh st es).2.filterMap (·.sent)
def tolds (sh : Shape) (st : State) (es : List Event) : List Answer :=
  (run sh st es).2.filterMap (·.told)
def lays (sh : Shape) (st : State) (es : List Event) : Nat :=
  ((run sh st es).2.filter (·.laid)).length

def unlock : List Event :=
  [.taken .device, .turn true true, .named 2, .stood 2, .keyed, .turn true true]

example : rans before1 { env := locked } unlock = [1, 2] := by decide
example : rans landed { env := locked } unlock = [1] := by decide
example : rans landed { env := locked } (unlock ++ [.stood 1, .turn true true]) = [1, 1] ∧
    tolds landed { env := locked } (unlock ++ [.stood 1, .turn true true]) = [.returned] := by
  decide

def gateLeft : List Event := [.taken .device, .retired]

example : (run before2 { env := { env0 with names := some 2 } } gateLeft).1.call =
    some ⟨.device, none, .waits .gate⟩ ∧
    (run before2 { env := { env0 with names := some 2 } } gateLeft).1.env.names = none ∧
    tolds before2 { env := { env0 with names := some 2 } } gateLeft = [] := by decide
example : tolds landed { env := { env0 with names := some 2 } } gateLeft = [.left] := by decide

def moved : List Event := [.taken .device, .turn true true, .named 2, .retired]

example : (run before2 { env := locked } moved).1.call = some ⟨.device, some 1, .waits .account⟩ ∧
    tolds before2 { env := locked } moved = [] := by decide
example : tolds main { env := locked } moved = [.left] ∧
    tolds landed { env := locked } moved = [.left] := by decide

def forward : List Event := [.taken .replicated, .turn false true, .reached 1, .quit, .reached 2]

example : sents main { env := env0 } forward = [(1, 1), (1, 2)] := by decide
example : sents landed { env := env0 } forward = [(1, 1)] ∧
    (run landed { env := env0 } forward).1.call = none := by decide

def sealedWait : List Event := [.taken .replicated, .turn true true]

example : lays main { env := locked } sealedWait = 1 ∧
    (run main { env := locked } sealedWait).1.row ≠ none := by decide
example : lays landed { env := locked } sealedWait = 0 := by decide

def hostedSwitch : List Event := [.taken .hosted, .turn true true, .named 2, .stood 2, .reached 5]

example : sents main { env := env0 } hostedSwitch = [(2, 5)] := by decide
example : sents landed { env := env0 } hostedSwitch = [] ∧
    tolds landed { env := env0 } hostedSwitch = [.left] := by decide

def sentSwitch : List Event :=
  [.taken .hosted, .turn true true, .reached 1, .named 2, .stood 2, .reached 5]

example : sents main { env := env0 } sentSwitch = [(1, 1), (2, 5)] ∧
    sents built { env := env0 } sentSwitch = [(1, 1), (2, 5)] := by decide
example : sents landed { env := env0 } sentSwitch = [(1, 1)] ∧
    tolds landed { env := env0 } sentSwitch = [.indeterminate] := by decide

example : tolds built { env := env0 } hostedSwitch = [.left] ∧ sents built { env := env0 } hostedSwitch = [] ∧
    tolds built { env := env0 } [.taken .action, .turn true true] = [.offline] := by decide

def act : List Event := [.taken .action, .turn true true, .reached 3, .dropped, .reached 4]

example : tolds main { env := env0 } act = [.offline] ∧ sents main { env := env0 } act = [] := by
  decide
example : sents landed { env := env0 } act = [(1, 3)] ∧ tolds landed { env := env0 } act = [.lost] := by
  decide

def line : List Event := [.taken .device, .named 2, .stood 2, .installed, .turn true true]

example : rans main { env := { env0 with pack := .installs } } line = [2] ∧
    rans landed { env := { env0 with pack := .installs } } line = [2] := by decide
example : rans bound { env := { env0 with pack := .installs } } line = [] ∧
    rans bound { env := { env0 with pack := .installs } } (line ++ [.stood 1, .turn true true]) =
      [1] := by decide

def retiredWrite : List Event :=
  [.taken .replicated, .turn true true, .named 2, .retired, .quit]

example : (run landed { env := locked } retiredWrite).1 =
    { env := { locked with names := none }, call := none, row := none, pushed := false } ∧
    tolds landed { env := locked } retiredWrite = [] := by decide

def refusedStep : List Event := [.taken .replicated, .turn true false, .landed, .turn true true]

example : (run landed { env := env0 } refusedStep).2.map (·.accepted) =
    [false, false, false, true] ∧ (run landed { env := env0 } refusedStep).1.pushed = true := by
  decide

example : tolds landed { env := env0 } [.taken .replicated, .turn false true, .closed] = [.closed] ∧
    tolds landed { env := env0 } [.taken .replicated, .turn false true, .reached 1, .closed] =
      [.indeterminate] ∧
    tolds landed { env := { env0 with pack := .absent } } [.taken .device, .turn true true] =
      [.unready] ∧
    tolds landed { env := locked }
      [.taken .replicated, .turn true true, .unpacked, .keyed, .turn true true] = [.unready] ∧
    tolds landed { env := locked }
      [.taken .replicated, .turn true true, .replaced, .keyed, .turn true true, .installed,
        .turn true true] = [.returned] ∧
    tolds landed { env := { env0 with deployed := false } } [.taken .action, .turn true true] =
      [.offline] ∧
    tolds landed { env := { env0 with deployed := false } } [.taken .replicated, .turn false true] =
      [.threw] := by decide

def outboxAfter (outbox : List Nat) (id : Nat) (o : Out) : List Nat :=
  if o.accepted then outbox ++ [id] else outbox

theorem outbox_grows (outbox : List Nat) (id : Nat) (o : Out) :
    ∃ more, outboxAfter outbox id o = outbox ++ more := by
  unfold outboxAfter; split
  · exact ⟨[id], rfl⟩
  · exact ⟨[], by simp⟩

inductive Kept | run | answered | refused | waited
  deriving DecidableEq, Repr

def carry : List (Nat × Kept) → List Nat × List (Nat × Kept)
  | [] => ([], [])
  | (id, kept) :: rest =>
      match kept with
      | .run | .answered => (id :: (carry rest).1, (id, kept) :: (carry rest).2)
      | .refused => ((carry rest).1, (id, kept) :: (carry rest).2)
      | .waited => carry rest

def accepted (row : Nat × Kept) : Bool := row.2 = .run ∨ row.2 = .answered

theorem carry_replays (rows : List (Nat × Kept)) :
    (carry rows).1 = (rows.filter accepted).map (·.1) := by
  induction rows with
  | nil => rfl
  | cons row rows ih =>
      obtain ⟨id, kept⟩ := row
      cases kept <;> simp [carry, accepted, ih]

theorem carry_keeps (rows : List (Nat × Kept)) :
    (carry rows).2 = rows.filter (fun row => row.2 ≠ .waited) := by
  induction rows with
  | nil => rfl
  | cons row rows ih =>
      obtain ⟨id, kept⟩ := row
      cases kept <;> simp [carry, ih]

def refuse (rows : List (Nat × Kept)) : Option (List Nat) :=
  if rows.any (fun row => row.2 = .waited) then none else some ((rows.filter accepted).map (·.1))

def emptied (_ : List (Nat × Kept)) : List Nat := []

example : (carry [(1, .run), (2, .waited), (3, .answered), (4, .refused)]).1 = [1, 3] ∧
    refuse [(1, .run), (2, .waited), (3, .answered), (4, .refused)] = none ∧
    emptied [(1, .run), (2, .waited), (3, .answered), (4, .refused)] = [] := by decide

end Embedded.Waits
