/-!
# A record's outcome

What becomes of one device record from the moment it is sent until it is applied, refused typed
and kept, or replayed: one state union (`State`) and one total step (`step`), the machine the
deployment's port (`packages/embedded/src/component/outcome.ts`) is; the device's
(`crates/remote/src/driver/outcome.rs`) is its steps from the answer on, without the admission
and run the deployment alone takes, or the close and lost answer Convex's client absorbs by
sending the call again as it was (`docs/spec/sync/remote.yaml`, Stepped). The deployment takes
the record's admission (`docs/spec/mutations/admission.yaml`: Bound, Counter, Clock, Resend, Asked; the
call's cut after a reclaimed record, `docs/spec/sync/reclaim.yaml, Settled`) and its run (Verdict;
`docs/spec/mutations/settlement.yaml`, Outcomes, Oversized); the device takes the answer
(`docs/spec/sync/push.yaml`: Settles, Untyped, Refused, Closed, Stub; Unbound; `docs/spec/sync/reset.md`,
Forgotten; `docs/spec/storage/outbox.md`, Reconcile; `docs/spec/sync/reclaim.yaml`, Rotate,
Reclaimed, Taken).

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

/-- What a run is refused with (mutations/settlement.yaml, Outcomes): `EMBEDDED_REJECTED` or
`EMBEDDED_INADMISSIBLE` `limitExceeded`. -/
inductive Refusal where
  | rejected
  | limitExceeded
deriving DecidableEq, Repr

def Refusal.code : Refusal → Code
  | .rejected => .rejected
  | .limitExceeded => .inadmissible

/-- What the deployment answers a record. -/
inductive Answer where
  | applied (v : Verdict)
  | refused (c : Code)
  | acked
  | outOfOrder
  | clock
  | unbound
  /-- Its counter holds another record, of another seed (sync/reclaim.yaml, Taken). -/
  | taken
  /-- Its row's backlog does not fold in a fresh call: it waits unsent, and every record after
  it, until the row's settle passes the answer's bound (fields/log.yaml, Hold). -/
  | held
  /-- An argument its crossing prepared is not the one its run was handed: it goes again prepared
  first, its counter unspent (fields/log.yaml, Prepared; sync/push.yaml, Resent). -/
  | stale
deriving DecidableEq, Repr

/-- What a receipt holds as a settled record's outcome (`settledValidator`). -/
inductive Receipt where
  | applied (v : Verdict)
  | rejected
  | limitExceeded
deriving DecidableEq, Repr

/-- What the deployment admits a record on, in the order its facts decide (admission.yaml): its push
under another identity than its replica's (Bound); a record of its call answered past it before it
(sync/reclaim.yaml, Settled); its counter retired (at or below `acked`), its receipt holding another
claim of its seed, another record's seed (sync/reclaim.yaml, Taken), its receipt, or past the
next; at the next counter, minting below its replica's clock (Clock), its writer sealed (sync/reclaim.yaml, Sealed), or
neither. Each
is one variant, so no combination that cannot happen is written. -/
inductive Admit where
  | unbound
  | after
  | retired
  | other
  | taken
  | receipted (r : Receipt)
  | past
  | behind
  | sealed
  | next
deriving DecidableEq, Repr

/-- What the deployment's run of an admitted record did: wrote, threw with data that fits its
receipt, threw with data that does not (settlement.yaml, Oversized), or crossed a limit. -/
inductive Ran where
  | wrote (v : Verdict)
  | threw
  | oversized
  | limit
deriving DecidableEq, Repr

inductive Event where
  /-- The push lane takes the record into a call whole (or as its stub). -/
  | send
  /-- The push lane asks the record's answer (admission.yaml, Asked). -/
  | ask
  /-- The record alone passes its call's argument bound (sync/push.yaml, Refused). -/
  | past
  | admit (a : Admit)
  | ran (r : Ran)
  /-- The deployment's fold of its rows' held fields did not reach their log's end, refused none
  of its own, and their backlog is smaller than the one its last `held` answer named (fields/log.yaml, Hold):
  answered unrun, its counter unspent. A backlog not smaller is `ran .limit`. -/
  | hold
  /-- Its crossing prepared an argument other than the one its run was handed (fields/log.yaml,
  Prepared): answered unfiled, its counter unspent, unless it went prepared first, which files it
  refused (sync/push.yaml, Resent). -/
  | stale
  /-- Its row's owed key is answered: the row's settle passed the bound, or the row is gone or
  wedged (fields/log.yaml, Owed). -/
  | pass
  /-- Its answer reaches the device: `gap` when it stands at its call's front and the answer's
  `readyThrough` is more than one below its counter. -/
  | deliver (gap : Bool)
  /-- Its answer is lost on the wire: the device holds it sent. -/
  | lose
  /-- Its call, which carries it alone (sync/push.yaml, Batch), failed untyped. -/
  | fail
  /-- Its socket closed before the answer. -/
  | close
  /-- Its store was emptied and the outbox queues it again. -/
  | replay
  /-- Its replica rotated, the record moved to a fresh writer. -/
  | rotate
deriving DecidableEq, Repr

/-- What a record goes as (docs/spec/sync/push.yaml, Refused, Untyped; admission.yaml,
Asked): itself, its ask, its stub naming its call's failure and the refusal it is refused with, or
its stub past the argument bound. -/
inductive Entry where
  | pushed
  | asked
  | stub (r : Refusal)
  | oversize
  /-- Itself, prepared first (fields/log.yaml, Hold). -/
  | prepared
deriving DecidableEq, Repr

/-- On the wire: sent, admitted and running, or answered. -/
inductive Wire where
  | sent
  | live
  | answered (a : Answer)
deriving DecidableEq, Repr

inductive State where
  | queued
  /-- To go as its stub naming its call's failure, refused `r`. -/
  | stub (r : Refusal)
  /-- On the wire as `entry`. -/
  | wire (entry : Entry) (w : Wire)
  | applied (v : Verdict)
  | refused (c : Code)
  /-- The deployment holds no admission of records it answered: the store resets, and the
  outbox replays it. -/
  | forgotten
  /-- Its replication ended typed, the record held queued in its store. -/
  | ended
  /-- Held unsent, and every record after it, on its row's owed key. -/
  | parked
  /-- To go again prepared first (sync/push.yaml, Resent). -/
  | prepared
deriving DecidableEq, Repr

inductive Effect where
  /-- The deployment answers it unrun, as `a`. -/
  | answer (a : Answer)
  /-- The deployment answers it from its receipt (sync/push.yaml, Lost). -/
  | receipted
  /-- The deployment answers it `clock`, with its replica's clock. -/
  | clocked
  /-- The deployment runs it. -/
  | admitted
  /-- The deployment refuses it unrun with `c`, spending its counter and writing its receipt. -/
  | refuse (c : Code)
  /-- The deployment writes the receipt of its run. -/
  | receipt
  | apply (v : Verdict)
  /-- Kept as a `rejected` revision with its code (mutations/revisions.yaml, Archive). -/
  | archive (c : Code)
  /-- The replica is reclaimed through the answer's `readyThrough`. -/
  | reclaim
  /-- The replica rotates before it goes again, the record and every later one moved to the
  fresh writer (sync/reclaim.yaml, Taken). -/
  | remint
  | reclock
  /-- It goes again, and every record after it in its call. -/
  | resend
  | unbind
  | unask
  | forget
  /-- It goes as its stub naming its call's failure. -/
  | stubbed
  /-- It goes as its ask. -/
  | asks
  /-- It goes as its stub past the argument bound. -/
  | oversize
  /-- It goes again prepared first, and every record after it in its call. -/
  | prepare
  /-- It goes prepared first. -/
  | prepares
  | push
  /-- Replication ends with the stub's failure. -/
  | end_
  | replayed
  | renamed
  /-- It and every record after it wait unsent, its row's key `(row, B)` added to the owed
  watch. -/
  | owe
deriving DecidableEq, Repr

def State.final : State → Bool
  | .applied _ | .refused _ => true
  | _ => false

def Receipt.answer : Receipt → Answer
  | .applied v => .applied v
  | .rejected => .refused .rejected
  | .limitExceeded => .refused .inadmissible

/-- docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend, Asked; sync/reclaim.yaml,
Settled, Sealed; sync/push.yaml, Refused, Untyped: an ask runs nothing and is
answered past the counters admitted; a stub is refused unrun, spending its counter. -/
def admitted : Entry → Admit → State × List Effect
  | e, .unbound => (.wire e (.answered .unbound), [.answer .unbound])
  | e, .after | e, .past => (.wire e (.answered .outOfOrder), [.answer .outOfOrder])
  | e, .retired => (.wire e (.answered .acked), [.answer .acked])
  | e, .other => (.wire e (.answered (.refused .reclaimed)), [.answer (.refused .reclaimed)])
  | e, .taken => (.wire e (.answered .taken), [.answer .taken])
  | e, .receipted r => (.wire e (.answered r.answer), [.receipted])
  | .asked, .behind | .asked, .sealed | .asked, .next =>
    (.wire .asked (.answered .outOfOrder), [.answer .outOfOrder])
  | e, .behind => (.wire e (.answered .clock), [.clocked])
  | e, .sealed => (.wire e (.answered (.refused .reclaimed)), [.answer (.refused .reclaimed)])
  | .pushed, .next => (.wire .pushed .live, [.admitted])
  | .prepared, .next => (.wire .prepared .live, [.admitted])
  | .stub r, .next => (.wire (.stub r) (.answered (.refused r.code)), [.refuse r.code])
  | .oversize, .next =>
    (.wire .oversize (.answered (.refused .inadmissible)), [.refuse .inadmissible])

/-- docs/spec/mutations/admission.yaml, Verdict; mutations/settlement.yaml, Oversized. -/
def Ran.answer : Ran → Answer
  | .wrote v => .applied v
  | .threw => .refused .rejected
  | .oversized | .limit => .refused .inadmissible

/-- docs/spec/sync/push.yaml, Settles; mutations/admission.yaml, Unbound, Asked;
sync/reset.md, Forgotten; sync/reclaim.yaml, Reclaimed, Taken: an answer that does not admit an
asked record pushes it whole from then on; a record the deployment did not
settle goes again, and every later one with it (`resend`), a record whose counter holds another's
under a fresh writer (`remint`). -/
def delivered (gap : Bool) : Entry → Answer → State × List Effect
  | _, .applied v => (.applied v, [.apply v])
  | _, .refused .reclaimed | _, .acked => (.refused .reclaimed, [.archive .reclaimed, .reclaim])
  | _, .refused c => (.refused c, [.archive c])
  | .asked, .outOfOrder | .asked, .clock | .asked, .unbound => (.queued, [.unask, .resend])
  | _, .outOfOrder => match gap with
    | true => (.forgotten, [.forget])
    | false => (.queued, [.resend])
  | _, .clock => (.queued, [.reclock, .resend])
  | _, .unbound => (.queued, [.unbind, .resend])
  | _, .taken => (.queued, [.remint, .resend])
  | _, .held => (.parked, [.owe])
  | _, .stale => (.prepared, [.prepare])

def step : State → Event → State × List Effect
  | .queued, .send => (.wire .pushed .sent, [.push])
  | .queued, .ask => (.wire .asked .sent, [.asks])
  | .stub r, .send | .stub r, .ask => (.wire (.stub r) .sent, [.stubbed])
  | .prepared, .send | .prepared, .ask => (.wire .prepared .sent, [.prepares])
  | .wire .pushed .sent, .past => (.wire .oversize .sent, [.oversize])
  | .wire entry .sent, .admit a => admitted entry a
  | .wire entry .live, .ran r => (.wire entry (.answered r.answer), [.receipt])
  | .wire entry .live, .hold => (.wire entry (.answered .held), [.answer .held])
  | .wire .prepared .live, .stale => (.wire .prepared (.answered (.refused .rejected)), [.receipt])
  | .wire entry .live, .stale => (.wire entry (.answered .stale), [.answer .stale])
  | .wire entry (.answered a), .deliver gap => delivered gap entry a
  | .wire entry (.answered _), .lose => (.wire entry .sent, [])
  | .wire (.stub _) _, .fail => (.ended, [.end_])
  | .wire _ _, .fail => (.stub .rejected, [.stubbed])
  | .wire (.stub r) _, .close => (.stub r, [])
  | .wire .prepared _, .close => (.prepared, [])
  | .wire _ _, .close => (.queued, [])
  | .parked, .pass => (.queued, [.resend])
  | .queued, .replay | .stub _, .replay | .wire _ _, .replay | .forgotten, .replay
  | .ended, .replay | .parked, .replay | .prepared, .replay => (.queued, [.replayed])
  | .queued, .rotate | .stub _, .rotate | .ended, .rotate | .parked, .rotate | .prepared, .rotate =>
    (.queued, [.renamed])
  | s, _ => (s, [])

/-! ## Laws -/

theorem final_absorbing (s : State) (e : Event) (h : s.final = true) : step s e = (s, []) := by
  cases s <;> simp [State.final] at h <;> cases e <;> rfl

theorem admitted_wire (entry : Entry) (a : Admit) : ∃ w, (admitted entry a).1 = .wire entry w := by
  cases entry <;> cases a <;> exact ⟨_, rfl⟩

theorem delivered_applied (gap : Bool) (entry : Entry) (a : Answer) (v : Verdict)
    (h : (delivered gap entry a).1 = .applied v) : Effect.apply v ∈ (delivered gap entry a).2 := by
  cases entry <;> cases a <;> (try rename_i c; cases c) <;> cases gap <;> simp_all [delivered]

theorem delivered_refused (gap : Bool) (entry : Entry) (a : Answer) (c : Code)
    (h : (delivered gap entry a).1 = .refused c) : Effect.archive c ∈ (delivered gap entry a).2 := by
  cases entry <;> cases a <;> (try rename_i c'; cases c') <;> cases gap <;> simp_all [delivered]

/-- A step from an unsettled state into a settled one delivers an answer. -/
theorem settles_by_delivery (s : State) (e : Event) (h : s.final = false)
    (h' : (step s e).1.final = true) :
    ∃ entry a gap, s = .wire entry (.answered a) ∧ e = .deliver gap := by
  cases s with
  | applied _ | refused _ => simp [State.final] at h
  | queued | stub _ | forgotten | ended | parked | prepared =>
    cases e <;> (try rename_i b; cases b) <;> simp_all [step, State.final]
  | wire entry w =>
    cases w with
    | sent =>
      cases e with
      | admit a =>
        obtain ⟨w, hw⟩ := admitted_wire entry a
        simp only [step, hw, State.final] at h'
        cases h'
      | fail => cases entry <;> simp_all [step, State.final]
      | close => cases entry <;> simp_all [step, State.final]
      | past => cases entry <;> simp_all [step, State.final]
      | _ => simp_all [step, State.final]
    | live =>
      cases e with
      | fail => cases entry <;> simp_all [step, State.final]
      | close => cases entry <;> simp_all [step, State.final]
      | stale => cases entry <;> simp_all [step, State.final]
      | _ => simp_all [step, State.final]
    | answered a =>
      cases e with
      | deliver gap => exact ⟨entry, a, gap, rfl, rfl⟩
      | fail => cases entry <;> simp_all [step, State.final]
      | close => cases entry <;> simp_all [step, State.final]
      | _ => simp_all [step, State.final]

/-- An applied record's writes apply in the step that settles it. -/
theorem kept_applied (s : State) (e : Event) (v : Verdict) (h : s.final = false)
    (h' : (step s e).1 = .applied v) : Effect.apply v ∈ (step s e).2 := by
  obtain ⟨entry, a, gap, rfl, rfl⟩ := settles_by_delivery s e h (by rw [h']; rfl)
  cases entry <;> exact delivered_applied gap _ a v h'

/-- A refused record is archived with its typed code in the step that settles it. -/
theorem kept_refused (s : State) (e : Event) (c : Code) (h : s.final = false)
    (h' : (step s e).1 = .refused c) : Effect.archive c ∈ (step s e).2 := by
  obtain ⟨entry, a, gap, rfl, rfl⟩ := settles_by_delivery s e h (by rw [h']; rfl)
  cases entry <;> exact delivered_refused gap _ a c h'

/-- No answer leaves a record unsettled and unheld: it settles, or waits queued to go again,
waits on its store's replay, waits on its row's owed key, or goes again prepared first. -/
theorem delivered_held (gap : Bool) (entry : Entry) (a : Answer) :
    (delivered gap entry a).1.final = true ∨ (delivered gap entry a).1 = .queued ∨
      (delivered gap entry a).1 = .forgotten ∨ (delivered gap entry a).1 = .parked ∨
      (delivered gap entry a).1 = .prepared := by
  cases entry <;> cases a <;> (try rename_i c; cases c) <;> cases gap <;>
    simp [delivered, State.final]

/-- A record whose counter holds another record is never refused: it goes again, moved to a
fresh writer, with every later one (sync/reclaim.yaml, Taken). -/
theorem taken_kept (gap : Bool) (entry : Entry) :
    delivered gap entry .taken = (.queued, [.remint, .resend]) := by
  cases entry <;> rfl

/-- A held record writes no receipt, spends no counter, and goes again, with every record after
it, once its row's key is answered (fields/log.yaml, Hold, Owed). -/
theorem held_waits (gap : Bool) (entry : Entry) :
    step (.wire entry .live) .hold = (.wire entry (.answered .held), [.answer .held]) ∧
      delivered gap entry .held = (.parked, [.owe]) ∧ step .parked .pass = (.queued, [.resend]) :=
  ⟨by cases entry <;> rfl, by cases entry <;> rfl, rfl⟩

/-- A stale record spends no counter and goes again prepared first, and a record that went
prepared first is never answered stale: its mismatch is filed refused, its counter spent, so the
stale path ends after one resend (fields/log.yaml, Hold; sync/push.yaml, Resent). -/
theorem stale_once (gap : Bool) (entry : Entry) :
    step (.wire .pushed .live) .stale = (.wire .pushed (.answered .stale), [.answer .stale]) ∧
      delivered gap entry .stale = (.prepared, [.prepare]) ∧
      step .prepared .send = (.wire .prepared .sent, [.prepares]) ∧
      step (.wire .prepared .live) .stale =
        (.wire .prepared (.answered (.refused .rejected)), [.receipt]) :=
  ⟨rfl, by cases entry <;> rfl, rfl, rfl⟩

/-- A waiting record goes again only on its key's answer, its store's replay or a rotation. -/
theorem waiting_rests (e : Event) (h : e ≠ .pass) (h' : e ≠ .replay) (h'' : e ≠ .rotate) :
    step .parked e = (.parked, []) := by
  cases e <;> simp_all [step]

/-- A run's answer, kept as its receipt, is the answer a resend of the same claim meets. -/
def Ran.receipt : Ran → Receipt
  | .wrote v => .applied v
  | .threw => .rejected
  | .oversized | .limit => .limitExceeded

theorem resend_answers_first (r : Ran) (entry : Entry) :
    admitted entry (.receipted r.receipt) = (.wire entry (.answered r.answer), [.receipted]) := by
  cases entry <;> cases r <;> rfl

/-- A record fails alone at most twice before its replication ends typed: once as itself, its
stub taking its place, once as its stub. -/
theorem fail_bounded (w w' : Wire) (r' : Refusal) :
    step (.wire .pushed w) .fail = (.stub .rejected, [.stubbed]) ∧
      step (.wire (.stub r') w') .fail = (.ended, [.end_]) := by
  refine ⟨?_, ?_⟩ <;> cases w <;> cases w' <;> rfl

/-- An ended record goes again only when its store replays it or its replica rotates. -/
theorem ended_rests (e : Event) (h : e ≠ .replay) (h' : e ≠ .rotate) : step .ended e = (.ended, []) := by
  cases e <;> simp_all [step]

end Embedded.Outcome
