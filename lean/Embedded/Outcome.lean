/-!
# A record's outcome

What becomes of one device record from the moment it is sent until it is applied, refused typed
and kept, or replayed: one state union (`State`) and one total step (`step`), the machine the
device's port (`crates/remote/src/driver/outcome.rs`) and the deployment's
(`packages/embedded/src/component/outcome.ts`) both are. The deployment takes the record's
admission (`docs/spec/mutations/admission.yaml`: Bound, Counter, Clock, Resend, Asked; the
call's cut after a reclaimed record, `docs/spec/sync/reclaim.yaml, Settled`; a second live
copy's stale stamp, `docs/spec/fields/conflicts.yaml, Front`) and its run (Verdict;
`docs/spec/mutations/settlement.yaml`, Outcomes, Oversized); the device takes the answer
(`docs/spec/sync/push.yaml`: Settles, Untyped, Closed, Stub; Unbound; `docs/spec/sync/reset.md`,
Forgotten; `docs/spec/storage/outbox.md`, Reconcile; `docs/spec/sync/reclaim.yaml`, Rotate,
Reclaimed).

An event a state does not take changes nothing and does nothing, as a stale completion the
driver's table of operations drops.

The theorems are what `docs/spec/principles.yaml, NoLoss` asks of it: a settled record stays
settled (`final_absorbing`), every settle is kept, an applied record's writes applied and a
refused one archived with its typed code (`kept_applied`, `kept_refused`); no answer leaves a
record neither settled nor held to go again (`delivered_held`), and a resend is answered as the
record was first answered, whatever path its answer took (`resend_answers_first`); a record fails
alone at most twice before its replication ends typed, and an ended record goes again only from
the store's replay or a rotation (`fail_bounded`, `ended_rests`). `step` is a function, so the
outcome is deterministic: one state and one event name one next state and one list of effects.
-/

namespace Embedded.Outcome

/-- How an applied record's run wrote its collaborative fields (fields/merge.yaml). -/
inductive Verdict where
  | merge
  | head
  | none
deriving DecidableEq, Repr

/-- A refusal's typed code (mutations/settlement.yaml, Outcomes): `EMBEDDED_REJECTED`,
`EMBEDDED_INADMISSIBLE` `limitExceeded`, `EMBEDDED_REPLAY_RECLAIMED`. -/
inductive Code where
  | rejected
  | inadmissible
  | reclaimed
deriving DecidableEq, Repr

/-- What the deployment answers a record. -/
inductive Answer where
  | applied (v : Verdict)
  | refused (c : Code)
  | acked
  | outOfOrder
  | clock
  | unbound
deriving DecidableEq, Repr

/-- What a receipt holds as a settled record's outcome (`settledValidator`). -/
inductive Receipt where
  | applied (v : Verdict)
  | rejected
  | limitExceeded
deriving DecidableEq, Repr

/-- Where a record's counter stands against its replica's admission row: its receipt retired
(at or below `acked`), its receipt holding another claim, its receipt, the next counter, or past
it. -/
inductive Position where
  | retired
  | other
  | receipted (r : Receipt)
  | next
  | past
deriving DecidableEq, Repr

/-- The facts the deployment admits a record on: whether its push stands under its replica's
identity, whether its call already answered a record reclaimed, its position, whether it mints
below its replica's clock, and whether its stamp is at or below its replica's low. -/
structure Admit where
  bound : Bool
  after : Bool
  position : Position
  behind : Bool
  stale : Bool
deriving DecidableEq, Repr

/-- What the deployment's run of an admitted record did: wrote, threw (its data fitting the
receipt, or not), or crossed a limit. A refusal the deployment decides before the handler runs (a
field row that is no id of its table) is the run's. -/
inductive Ran where
  | wrote (v : Verdict)
  | threw (fits : Bool)
  | limit
deriving DecidableEq, Repr

inductive Event where
  /-- The push lane takes the record into a call, `over` when it alone crosses the call's
  argument bound. -/
  | send (over : Bool)
  | admit (a : Admit)
  | ran (r : Ran)
  /-- Its answer reaches the device: `gap` when it stands at its call's front and the answer's
  `readyThrough` is more than one below its counter, `asked` when the call asked its answer. -/
  | deliver (gap asked : Bool)
  /-- Its answer is lost on the wire: the device holds it sent. -/
  | lose
  /-- Its call failed untyped: whether it was the call's only record. -/
  | fail (alone : Bool)
  /-- Its socket closed before the answer: whether it was the call's only record. -/
  | close (alone : Bool)
  /-- Its store was emptied and the outbox queues it again. -/
  | replay
  /-- Its replica rotated, the record moved to a fresh writer. -/
  | rotate
deriving DecidableEq, Repr

/-- What a record goes as (docs/spec/sync/push.yaml, Stub, Untyped): itself, its stub naming its
call's failure, or its stub past the argument bound. -/
inductive Entry where
  | pushed
  | stub
  | oversize
deriving DecidableEq, Repr

/-- On the wire: sent, admitted and running, or answered. -/
inductive Wire where
  | sent
  | running
  | answered (a : Answer)
deriving DecidableEq, Repr

inductive State where
  | queued
  /-- To go alone as its stub naming its call's failure. -/
  | stub
  /-- On the wire as `entry`. -/
  | wire (entry : Entry) (w : Wire)
  | applied (v : Verdict)
  | refused (c : Code)
  /-- The deployment holds no admission of records it answered: the store resets, and the
  outbox replays it. -/
  | forgotten
  /-- Its replication ended typed, the record held queued in its store. -/
  | ended
deriving DecidableEq, Repr

inductive Effect where
  /-- The deployment runs it (or refuses it unrun). -/
  | admitted
  /-- The deployment spends its counter and writes its receipt. -/
  | receipt
  | apply (v : Verdict)
  /-- Kept as a `rejected` revision with its code (mutations/revisions.yaml, Archive). -/
  | archive (c : Code)
  /-- Its settle registers the store at the call's commit (fields/conflicts.yaml, Front). -/
  | register
  /-- The replica is reclaimed through the answer's `readyThrough`. -/
  | reclaim
  | reclock
  | resend
  | unbind
  | unask
  | forget
  /-- It goes as its stub naming its call's failure, as its stub past the argument bound, or as
  pushed. -/
  | stubbed
  | oversize
  | push
  /-- The calls after a failure carry half as many records. -/
  | halve
  /-- Replication ends with the stub's failure. -/
  | end_
  | replayed
  | renamed
deriving DecidableEq, Repr

def State.final : State → Bool
  | .applied _ | .refused _ => true
  | _ => false

def Receipt.answer : Receipt → Answer
  | .applied v => .applied v
  | .rejected => .refused .rejected
  | .limitExceeded => .refused .inadmissible

/-- docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend; sync/reclaim.yaml,
Settled; fields/conflicts.yaml, Front; sync/push.yaml, Stub, Untyped: a stub is refused unrun,
spending its counter. -/
def admitted (entry : Entry) (a : Admit) : State × List Effect :=
  let answered (x : Answer) : State := .wire entry (.answered x)
  if !a.bound then (answered .unbound, [])
  else if a.after then (answered .outOfOrder, [])
  else match a.position with
    | .retired => (answered .acked, [])
    | .other => (answered (.refused .reclaimed), [])
    | .receipted r => (answered r.answer, [])
    | .past => (answered .outOfOrder, [])
    | .next =>
      if a.behind then (answered .clock, [])
      else if a.stale then (answered (.refused .reclaimed), [])
      else match entry with
        | .pushed => (.wire entry .running, [.admitted])
        | .stub => (answered (.refused .rejected), [.receipt])
        | .oversize => (answered (.refused .inadmissible), [.receipt])

/-- docs/spec/mutations/admission.yaml, Verdict; mutations/settlement.yaml, Oversized. -/
def Ran.answer : Ran → Answer
  | .wrote v => .applied v
  | .threw true => .refused .rejected
  | .threw false | .limit => .refused .inadmissible

def registered (asked : Bool) (fx : List Effect) : List Effect :=
  if asked then fx else .register :: fx

/-- docs/spec/sync/push.yaml, Settles; mutations/admission.yaml, Unbound, Asked;
sync/reset.md, Forgotten; sync/reclaim.yaml, Reclaimed. -/
def delivered (gap asked : Bool) : Answer → State × List Effect
  | .applied v => (.applied v, registered asked [.apply v])
  | .refused .reclaimed => (.refused .reclaimed, [.archive .reclaimed, .reclaim])
  | .refused c => (.refused c, registered asked [.archive c])
  | .acked => (.refused .reclaimed, [.archive .reclaimed, .reclaim])
  | .outOfOrder =>
    if asked then (.queued, [.unask])
    else if gap then (.forgotten, [.forget])
    else (.queued, [.resend])
  | .clock => if asked then (.queued, [.unask]) else (.queued, [.reclock])
  | .unbound => if asked then (.queued, [.unask]) else (.queued, [.unbind])

def step : State → Event → State × List Effect
  | .queued, .send true => (.wire .oversize .sent, [.oversize])
  | .queued, .send false => (.wire .pushed .sent, [.push])
  | .stub, .send _ => (.wire .stub .sent, [.stubbed])
  | .wire entry .sent, .admit a => admitted entry a
  | .wire entry .running, .ran r => (.wire entry (.answered r.answer), [.receipt])
  | .wire _ (.answered a), .deliver gap asked => delivered gap asked a
  | .wire entry (.answered _), .lose => (.wire entry .sent, [])
  | .wire .stub _, .fail _ => (.ended, [.end_])
  | .wire _ _, .fail true => (.stub, [.stubbed])
  | .wire _ _, .fail false => (.queued, [.halve])
  | .wire .stub _, .close _ => (.stub, [])
  | .wire _ _, .close false => (.queued, [.halve])
  | .wire _ _, .close true => (.queued, [])
  | .queued, .replay | .stub, .replay | .wire _ _, .replay | .forgotten, .replay
  | .ended, .replay => (.queued, [.replayed])
  | .queued, .rotate | .stub, .rotate | .ended, .rotate => (.queued, [.renamed])
  | s, _ => (s, [])

/-! ## Laws -/

theorem final_absorbing (s : State) (e : Event) (h : s.final = true) : step s e = (s, []) := by
  cases s <;> simp [State.final] at h <;> cases e <;> rfl

theorem admitted_wire (entry : Entry) (a : Admit) : ∃ w, (admitted entry a).1 = .wire entry w := by
  unfold admitted
  split
  · exact ⟨_, rfl⟩
  · split
    · exact ⟨_, rfl⟩
    · split
      · exact ⟨_, rfl⟩
      · exact ⟨_, rfl⟩
      · exact ⟨_, rfl⟩
      · exact ⟨_, rfl⟩
      · split
        · exact ⟨_, rfl⟩
        · split
          · exact ⟨_, rfl⟩
          · split <;> exact ⟨_, rfl⟩

theorem delivered_applied (gap asked : Bool) (a : Answer) (v : Verdict)
    (h : (delivered gap asked a).1 = .applied v) : Effect.apply v ∈ (delivered gap asked a).2 := by
  cases a with
  | applied v' => cases asked <;> simp_all [delivered, registered]
  | refused c => cases c <;> cases asked <;> simp_all [delivered, registered]
  | acked => simp_all [delivered]
  | outOfOrder => cases gap <;> cases asked <;> simp_all [delivered]
  | clock => cases asked <;> simp_all [delivered]
  | unbound => cases asked <;> simp_all [delivered]

theorem delivered_refused (gap asked : Bool) (a : Answer) (c : Code)
    (h : (delivered gap asked a).1 = .refused c) : Effect.archive c ∈ (delivered gap asked a).2 := by
  cases a with
  | applied v' => cases asked <;> simp_all [delivered, registered]
  | refused c' => cases c' <;> cases asked <;> simp_all [delivered, registered]
  | acked => simp_all [delivered]
  | outOfOrder => cases gap <;> cases asked <;> simp_all [delivered]
  | clock => cases asked <;> simp_all [delivered]
  | unbound => cases asked <;> simp_all [delivered]

/-- A step from an unsettled state into a settled one delivers an answer. -/
theorem settles_by_delivery (s : State) (e : Event) (h : s.final = false)
    (h' : (step s e).1.final = true) :
    ∃ entry a gap asked, s = .wire entry (.answered a) ∧ e = .deliver gap asked := by
  cases s with
  | applied _ | refused _ => simp [State.final] at h
  | queued | stub | forgotten | ended =>
    cases e <;> (try rename_i b; cases b) <;> simp_all [step, State.final]
  | wire entry w =>
    cases w with
    | sent =>
      cases e with
      | admit a =>
        obtain ⟨w, hw⟩ := admitted_wire entry a
        simp only [step, hw, State.final] at h'
        cases h'
      | fail alone => cases entry <;> cases alone <;> simp_all [step, State.final]
      | close alone => cases entry <;> cases alone <;> simp_all [step, State.final]
      | _ => simp_all [step, State.final]
    | running =>
      cases e with
      | fail alone => cases entry <;> cases alone <;> simp_all [step, State.final]
      | close alone => cases entry <;> cases alone <;> simp_all [step, State.final]
      | _ => simp_all [step, State.final]
    | answered a =>
      cases e with
      | deliver gap asked => exact ⟨entry, a, gap, asked, rfl, rfl⟩
      | fail alone => cases entry <;> cases alone <;> simp_all [step, State.final]
      | close alone => cases entry <;> cases alone <;> simp_all [step, State.final]
      | _ => simp_all [step, State.final]

/-- An applied record's writes apply in the step that settles it. -/
theorem kept_applied (s : State) (e : Event) (v : Verdict) (h : s.final = false)
    (h' : (step s e).1 = .applied v) : Effect.apply v ∈ (step s e).2 := by
  obtain ⟨entry, a, gap, asked, rfl, rfl⟩ :=
    settles_by_delivery s e h (by rw [h']; rfl)
  exact delivered_applied gap asked a v h'

/-- A refused record is archived with its typed code in the step that settles it. -/
theorem kept_refused (s : State) (e : Event) (c : Code) (h : s.final = false)
    (h' : (step s e).1 = .refused c) : Effect.archive c ∈ (step s e).2 := by
  obtain ⟨entry, a, gap, asked, rfl, rfl⟩ :=
    settles_by_delivery s e h (by rw [h']; rfl)
  exact delivered_refused gap asked a c h'

/-- No answer leaves a record unsettled and unheld: it settles, or waits queued to go again, or
waits on its store's replay. -/
theorem delivered_held (gap asked : Bool) (a : Answer) :
    (delivered gap asked a).1.final = true ∨ (delivered gap asked a).1 = .queued ∨
      (delivered gap asked a).1 = .forgotten := by
  cases a with
  | applied v => simp [delivered, State.final]
  | refused c => cases c <;> simp [delivered, State.final]
  | acked => simp [delivered, State.final]
  | outOfOrder => cases gap <;> cases asked <;> simp [delivered]
  | clock => cases asked <;> simp [delivered]
  | unbound => cases asked <;> simp [delivered]

/-- A run's answer, kept as its receipt, is the answer a resend of the same claim meets. -/
def Ran.receipt : Ran → Receipt
  | .wrote v => .applied v
  | .threw true => .rejected
  | .threw false | .limit => .limitExceeded

theorem resend_answers_first (r : Ran) (entry : Entry) :
    admitted entry ⟨true, false, .receipted r.receipt, false, false⟩ =
      (.wire entry (.answered r.answer), []) := by
  cases r with
  | wrote v => rfl
  | threw fits => cases fits <;> rfl
  | limit => rfl

/-- A record fails alone at most twice before its replication ends typed: once as itself, its
stub taking its place, once as its stub. -/
theorem fail_bounded (w w' : Wire) (alone : Bool) :
    step (.wire .pushed w) (.fail true) = (.stub, [.stubbed]) ∧
      step (.wire .stub w') (.fail alone) = (.ended, [.end_]) := by
  constructor <;> cases w <;> cases w' <;> cases alone <;> rfl

/-- An ended record goes again only when its store replays it or its replica rotates. -/
theorem ended_rests (e : Event) (h : e ≠ .replay) (h' : e ≠ .rotate) : step .ended e = (.ended, []) := by
  cases e <;> simp_all [step]

end Embedded.Outcome
