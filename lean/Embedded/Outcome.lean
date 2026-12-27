/-!
# A record's outcome

What becomes of one device record from the moment it is sent until it is applied, refused typed
and kept, or replayed: one state union (`State`) and one total step (`step`). The deployment
answers its admission in `packages/embedded/src/component/sequenced/replicas.ts`; the device's port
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
record neither settled nor held to go again (`delivered_held`), and a resend of an applied record
is answered as it first was (`resend_answers_first`). A refused run files nothing and its call
fails with the refusal (`refused_fails`), on which nothing settles: the record goes as its stub,
on the session every record goes on, and is told refused only on the answer that files it
(`failed_pends`). An untyped failure of that stub blames nothing yet: it goes alone, and only a
stub that fails alone ends replication. So a record fails at most twice, or three times after a
refusal, before its replication ends typed, and an ended record goes again only from the store's
replay or a rotation (`fail_bounded`, `ended_rests`). `step` is a function, so the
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
  /-- Its call failed with this refusal in its error's data, filing nothing (sync/push.yaml,
  Refused). -/
  | failed (r : Refusal)
  | clock
  | unbound
  /-- Its counter holds another record, of another seed (sync/reclaim.yaml, Taken). -/
  | taken
  /-- An argument its crossing prepared is not the one its run was handed: it goes again prepared
  first, its counter unspent (fields/log.yaml, Prepared; sync/push.yaml, Resent). -/
  | stale
  /-- Its counter is filed and its handler ran, so nothing of the call stands and the call answers
  no receipt: it asks (sync/push.yaml, Refused). -/
  | filed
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
record's seed (sync/reclaim.yaml, Taken), its receipt, or past the next; at the next counter, minting below its replica's clock (Clock), its writer sealed (sync/reclaim.yaml, Sealed), or
neither. Each
is one variant, so no combination that cannot happen is written. -/
inductive Admit where
  | unbound
  | after
  | retired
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
  /-- Its crossing prepared an argument other than the one its run was handed (fields/log.yaml,
  Prepared): answered unfiled, its counter unspent, unless it went prepared first, which files it
  refused (sync/push.yaml, Resent). -/
  | stale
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
Asked): itself, its ask, its stub naming the refusal it is refused with (`unfiled` after its call
failed with that refusal, `stub` sent alone after an untyped failure), or its stub past the argument
bound. -/
inductive Entry where
  | pushed
  | asked
  | stub (r : Refusal)
  | unfiled (r : Refusal)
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
  /-- To go alone as its stub, refused `r`, after an untyped failure. -/
  | stub (r : Refusal)
  /-- Its call failed with `r`, which nothing has filed: to go as its stub, on the ordinary
  session. -/
  | unfiled (r : Refusal)
  /-- On the wire as `entry`. -/
  | wire (entry : Entry) (w : Wire)
  | applied (v : Verdict)
  | refused (c : Code)
  /-- The deployment holds no admission of records it answered: the store resets, and the
  outbox replays it. -/
  | forgotten
  /-- Its replication ended typed, the record held queued in its store. -/
  | ended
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
  /-- The deployment fails its call with its run's refusal, filing nothing. -/
  | fails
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
  /-- It goes alone as its stub. -/
  | stubbed
  /-- It goes as its stub, on the ordinary session. -/
  | files
  /-- It goes as its ask. -/
  | asks
  /-- It goes as its stub past the argument bound. -/
  | oversize
  /-- It goes again prepared first, and every record after it in its call. -/
  | prepare
  /-- It goes prepared first. -/
  | prepares
  /-- It goes as its ask, and every record after it in its call. -/
  | reask
  | push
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

/-- docs/spec/mutations/admission.yaml, Bound, Counter, Clock, Resend, Asked; sync/reclaim.yaml,
Settled, Sealed; sync/push.yaml, Refused, Untyped: an ask runs nothing and is
answered past the counters admitted; a stub is refused unrun, spending its counter. A record's
handler runs before its admission, so a record sent whole or prepared first is never answered its
receipt. -/
def admitted : Entry → Admit → State × List Effect
  | e, .unbound => (.wire e (.answered .unbound), [.answer .unbound])
  | e, .after | e, .past => (.wire e (.answered .outOfOrder), [.answer .outOfOrder])
  | e, .retired => (.wire e (.answered .acked), [.answer .acked])
  | e, .taken => (.wire e (.answered .taken), [.answer .taken])
  | .pushed, .receipted _ => (.wire .pushed (.answered .filed), [.answer .filed])
  | .prepared, .receipted _ => (.wire .prepared (.answered .filed), [.answer .filed])
  | e, .receipted r => (.wire e (.answered r.answer), [.receipted])
  | .asked, .behind | .asked, .sealed | .asked, .next =>
    (.wire .asked (.answered .outOfOrder), [.answer .outOfOrder])
  | e, .behind => (.wire e (.answered .clock), [.clocked])
  | e, .sealed => (.wire e (.answered (.refused .reclaimed)), [.answer (.refused .reclaimed)])
  | .pushed, .next => (.wire .pushed .live, [.admitted])
  | .prepared, .next => (.wire .prepared .live, [.admitted])
  | .stub r, .next => (.wire (.stub r) (.answered (.refused r.code)), [.refuse r.code])
  | .unfiled r, .next => (.wire (.unfiled r) (.answered (.refused r.code)), [.refuse r.code])
  | .oversize, .next =>
    (.wire .oversize (.answered (.refused .inadmissible)), [.refuse .inadmissible])

/-- docs/spec/mutations/admission.yaml, Verdict; mutations/settlement.yaml, Oversized. -/
def Ran.answer : Ran → Answer
  | .wrote v => .applied v
  | .threw => .failed .rejected
  | .oversized | .limit => .failed .limitExceeded

/-- docs/spec/sync/push.yaml, Settles; mutations/admission.yaml, Unbound, Asked;
sync/reset.md, Forgotten; sync/reclaim.yaml, Reclaimed, Taken: an answer that does not admit an
asked record pushes it whole from then on; a record the deployment did not
settle goes again, and every later one with it (`resend`), a record whose counter holds another's
under a fresh writer (`remint`). -/
def delivered (gap : Bool) : Entry → Answer → State × List Effect
  | _, .applied v => (.applied v, [.apply v])
  | _, .refused .reclaimed | _, .acked => (.refused .reclaimed, [.archive .reclaimed, .reclaim])
  | _, .refused c => (.refused c, [.archive c])
  -- Nothing is filed yet, so nothing is told: the record goes as its stub, which files it.
  | _, .failed r => (.unfiled r, [.files])
  | .asked, .outOfOrder | .asked, .clock | .asked, .unbound => (.queued, [.unask, .resend])
  | _, .outOfOrder => match gap with
    | true => (.forgotten, [.forget])
    | false => (.queued, [.resend])
  | _, .clock => (.queued, [.reclock, .resend])
  | _, .unbound => (.queued, [.unbind, .resend])
  | _, .taken => (.queued, [.remint, .resend])
  | _, .stale => (.prepared, [.prepare])
  | _, .filed => (.queued, [.reask, .resend])

def step : State → Event → State × List Effect
  | .queued, .send => (.wire .pushed .sent, [.push])
  | .queued, .ask => (.wire .asked .sent, [.asks])
  | .stub r, .send | .stub r, .ask => (.wire (.stub r) .sent, [.stubbed])
  | .unfiled r, .send | .unfiled r, .ask => (.wire (.unfiled r) .sent, [.files])
  | .prepared, .send | .prepared, .ask => (.wire .prepared .sent, [.prepares])
  | .wire .pushed .sent, .past => (.wire .oversize .sent, [.oversize])
  -- A run that refuses before its crossing fails its call with no counter read.
  | .wire entry .sent, .ran (.wrote _) => (.wire entry .sent, [])
  | .wire .pushed .sent, .ran r => (.wire .pushed (.answered r.answer), [.fails])
  | .wire .prepared .sent, .ran r => (.wire .prepared (.answered r.answer), [.fails])
  | .wire entry .sent, .admit a => admitted entry a
  | .wire entry .live, .ran (.wrote v) => (.wire entry (.answered (.applied v)), [.receipt])
  | .wire entry .live, .ran r => (.wire entry (.answered r.answer), [.fails])
  | .wire .prepared .live, .stale => (.wire .prepared (.answered (.failed .rejected)), [.fails])
  | .wire entry .live, .stale => (.wire entry (.answered .stale), [.answer .stale])
  | .wire entry (.answered a), .deliver gap => delivered gap entry a
  | .wire entry (.answered _), .lose => (.wire entry .sent, [])
  | .wire (.stub _) _, .fail => (.ended, [.end_])
  | .wire (.unfiled r) _, .fail => (.stub r, [.stubbed])
  | .wire _ _, .fail => (.stub .rejected, [.stubbed])
  | .wire (.stub r) _, .close => (.stub r, [])
  | .wire (.unfiled r) _, .close => (.unfiled r, [])
  | .wire .prepared _, .close => (.prepared, [])
  | .wire _ _, .close => (.queued, [])
  | .queued, .replay | .stub _, .replay | .unfiled _, .replay | .wire _ _, .replay
  | .forgotten, .replay | .ended, .replay | .prepared, .replay => (.queued, [.replayed])
  | .queued, .rotate | .stub _, .rotate | .unfiled _, .rotate | .ended, .rotate
  | .prepared, .rotate => (.queued, [.renamed])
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
  | queued | stub _ | unfiled _ | forgotten | ended | prepared =>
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
      | ran r => cases entry <;> cases r <;> simp_all [step, State.final]
      | _ => simp_all [step, State.final]
    | live =>
      cases e with
      | fail => cases entry <;> simp_all [step, State.final]
      | close => cases entry <;> simp_all [step, State.final]
      | stale => cases entry <;> simp_all [step, State.final]
      | ran r => cases r <;> simp_all [step, State.final]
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
waits on its store's replay, or goes again prepared first. -/
theorem delivered_held (gap : Bool) (entry : Entry) (a : Answer) :
    (delivered gap entry a).1.final = true ∨ (delivered gap entry a).1 = .queued ∨
      (delivered gap entry a).1 = .forgotten ∨ (delivered gap entry a).1 = .prepared ∨
      ∃ r, (delivered gap entry a).1 = .unfiled r := by
  cases entry <;> cases a <;> (try rename_i c; cases c) <;> cases gap <;>
    simp [delivered, State.final]

/-- A record whose counter holds another record is never refused: it goes again, moved to a
fresh writer, with every later one (sync/reclaim.yaml, Taken). -/
theorem taken_kept (gap : Bool) (entry : Entry) :
    delivered gap entry .taken = (.queued, [.remint, .resend]) := by
  cases entry <;> rfl

/-- A stale record spends no counter and goes again prepared first, and a record that went
prepared first is never answered stale: its mismatch is filed refused, its counter spent, so the
stale path ends after one resend (fields/log.yaml, Hold; sync/push.yaml, Resent). -/
theorem stale_once (gap : Bool) (entry : Entry) :
    step (.wire .pushed .live) .stale = (.wire .pushed (.answered .stale), [.answer .stale]) ∧
      delivered gap entry .stale = (.prepared, [.prepare]) ∧
      step .prepared .send = (.wire .prepared .sent, [.prepares]) ∧
      step (.wire .prepared .live) .stale =
        (.wire .prepared (.answered (.failed .rejected)), [.fails]) :=
  ⟨rfl, by cases entry <;> rfl, rfl, rfl⟩

/-- An applied run's answer, kept as its receipt, is the answer a call that runs nothing meets at
the same claim: an ask's, or a stub's. -/
theorem resend_answers_first (v : Verdict) (entry : Entry) (whole : entry ≠ .pushed)
    (first : entry ≠ .prepared) :
    admitted entry (.receipted (.applied v)) =
      (.wire entry (.answered (.applied v)), [.receipted]) := by
  cases entry <;> first | rfl | exact absurd rfl whole | exact absurd rfl first

/-- A record sent whole at a filed counter is told so and nothing else, settles nothing, and its
ask meets the receipt: one call more, and the answer it was first given. -/
theorem resend_asks (r : Receipt) (gap : Bool) :
    admitted .pushed (.receipted r) = (.wire .pushed (.answered .filed), [.answer .filed]) ∧
      delivered gap .pushed .filed = (.queued, [.reask, .resend]) ∧
      step .queued .ask = (.wire .asked .sent, [.asks]) ∧
      admitted .asked (.receipted r) = (.wire .asked (.answered r.answer), [.receipted]) :=
  ⟨rfl, rfl, rfl, rfl⟩

/-- A refused run files nothing: its call fails with the refusal, and no receipt is written
(sync/push.yaml, Refused). -/
theorem refused_fails (r : Ran) (h : ∀ v, r ≠ .wrote v) :
    ∃ refusal, step (.wire .pushed .live) (.ran r) =
      (.wire .pushed (.answered (.failed refusal)), [.fails]) := by
  cases r with
  | wrote v => exact absurd rfl (h v)
  | _ => exact ⟨_, rfl⟩

/-- A run that refuses before its crossing reads no counter, so a record already filed can be
answered `failed`. It is still never told refused for a committed one: its stub, on the ordinary
session or alone, meets the receipt, and settles it as its first answer would have. -/
theorem unread_meets_receipt (r : Ran) (h : ∀ v, r ≠ .wrote v) (receipt : Receipt) (gap : Bool) :
    ∃ f, step (.wire .pushed .sent) (.ran r) = (.wire .pushed (.answered (.failed f)), [.fails]) ∧
      step (.wire .prepared .sent) (.ran r) =
        (.wire .prepared (.answered (.failed f)), [.fails]) ∧
      delivered gap .pushed (.failed f) = (.unfiled f, [.files]) ∧
      admitted (.unfiled f) (.receipted receipt) =
        (.wire (.unfiled f) (.answered receipt.answer), [.receipted]) ∧
      admitted (.stub f) (.receipted receipt) =
        (.wire (.stub f) (.answered receipt.answer), [.receipted]) ∧
      (delivered gap (.unfiled f) receipt.answer).1 = (delivered gap .pushed receipt.answer).1 := by
  cases r with
  | wrote v => exact absurd rfl (h v)
  | _ => exact ⟨_, rfl, rfl, rfl, rfl, rfl, by cases receipt <;> rfl⟩

/-- A call's failure settles nothing and archives nothing: the record is told refused only when
its stub is answered, so a store that restarts before then has told nothing, runs the record
again, and meets no state of its own to keep. -/
theorem failed_pends (gap : Bool) (entry : Entry) (r : Refusal) :
    delivered gap entry (.failed r) = (.unfiled r, [.files]) ∧
      step (.unfiled r) .replay = (.queued, [.replayed]) := by
  cases entry <;> exact ⟨rfl, rfl⟩

/-- An untyped failure ends nothing until the record's stub has gone alone: a record sent whole, or
the stub of a typed refusal, goes alone as its stub first, which keeps the refusal. -/
theorem fail_bounded (w w' w'' : Wire) (r' r'' : Refusal) :
    step (.wire .pushed w) .fail = (.stub .rejected, [.stubbed]) ∧
      step (.wire (.unfiled r') w') .fail = (.stub r', [.stubbed]) ∧
      step (.wire (.stub r'') w'') .fail = (.ended, [.end_]) := by
  refine ⟨?_, ?_, ?_⟩ <;> cases w <;> cases w' <;> cases w'' <;> rfl

/-- An ended record goes again only when its store replays it or its replica rotates. -/
theorem ended_rests (e : Event) (h : e ≠ .replay) (h' : e ≠ .rotate) : step .ended e = (.ended, []) := by
  cases e <;> simp_all [step]

end Embedded.Outcome
