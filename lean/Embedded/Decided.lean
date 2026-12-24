/-!
# A forward goes in plain only where its audience is known keyless

The model of the design for `docs/spec/storage/outbox.md, Forwarded, Twice, Late` where a call was
laid to be forwarded with an argument in plain, for no declaration sealed it or its audience is
keyless, and the pack that sends it seals the argument (`updated`). A device knows whether the
audience is keyless only once its keys answered, which a relaunch forgets: until then the call
waits, and keys that cannot answer refuse it (`docs/spec/mutations/online.yaml, Barrier`). One call,
one mutation id, one original writer, held by two copies of the store
(`docs/spec/sync/reclaim.yaml, Copies`).

The deployment files one receipt of the original writer and id. The old process's forward files it by
its run or its refusal, and the updated device by a refusal it sends in the forward's place, naming
no argument; whatever comes after is answered from it. It goes once the writer acknowledges the
counter after the call or ends, and from then on every frame of the call is answered reclaimed
(Late). The device tells the call refused, and sends a write made after it, only once the deployment
answered the call (`docs/spec/runtime/kernel.yaml, Barred`).

Every frame sent may arrive at any later time, any number of times, and every answer may be heard
at any later time. Not modelled: the bases a call carries, more than two copies, and a deployment
whose own data an import moved back.
-/

namespace Embedded.Decided

/-- `design`, and what it is judged against: `mute` files no refusal; `early` tells a device's
refusal before the deployment filed it; `eager` acknowledges the counter after the call while the
call waits; `bare` names no counter, so a frame is never late; `passes` sends the writes made after
the call before its answer; `converts` runs the call on the device again and sends that run as a new
push, which the queue puts after those writes; `blind` refuses wherever the pack seals the argument;
`hasty` refuses while the keys have not answered; `loose` sends while they have not. -/
inductive Rule where
  | design | mute | early | eager | bare | passes | converts | blind | hasty | loose
deriving DecidableEq, Repr

inductive Filed where
  | none | ran | refused
deriving DecidableEq, Repr

/-- `failed`: the updated device refuses it and waits on the deployment to file that. `unknown`:
ended `EMBEDDED_REPLAY_RECLAIMED`. -/
inductive Call where
  | forwarded | failed | ran | refused | unknown
deriving DecidableEq, Repr

def Call.over : Call → Bool
  | .ran | .refused | .unknown => true
  | _ => false

/-- `none`: no keys can answer, for their slot or load failed or the deployment shows this device no
keyring of the audience. -/
inductive Keys where
  | unanswered | answered | none
deriving DecidableEq, Repr

structure Copy where
  updated : Bool := false
  keys : Keys := .unanswered
  /-- Its keys were `none` once. -/
  unkeyed : Bool := false
  call : Call := .forwarded
  synced : Call := .forwarded
  /-- A refusal was sent. -/
  denies : Bool := false
  /-- What the caller was ever told, which no cut takes back. -/
  toldRan : Bool := false
  toldRefused : Bool := false
deriving DecidableEq, Repr

structure World where
  /-- The audience is keyless, for good: its members' values are plain, and the component refuses any
  other root of a row a keyless root names (`docs/spec/sync/keys.yaml, Borne`). -/
  keyless : Bool := false
  /-- A forward went in plain that the sending pack seals to a keyed audience. -/
  leaked : Bool := false
  a : Copy := {}
  b : Copy := {}
  /-- A forward was sent. -/
  sent : Bool := false
  filed : Filed := .none
  /-- The counter after the call is acknowledged, or the writer ended. -/
  gone : Bool := false
  /-- The device was removed for good. -/
  removed : Bool := false
  /-- An answer of each kind was sent. -/
  saidRan : Bool := false
  saidRefused : Bool := false
  saidGone : Bool := false
  applied : Nat := 0
  /-- The deployment applied a write made after the call. -/
  later : Bool := false
  /-- The call applied after one. -/
  swapped : Bool := false
deriving DecidableEq, Repr

def World.get (w : World) (d : Bool) : Copy := if d then w.b else w.a
def World.set (w : World) (d : Bool) (c : Copy) : World :=
  if d then { w with b := c } else { w with a := c }

inductive Op where
  /-- A forward arrives: its handler returns, or refuses. -/
  | run | deny
  /-- A device's refusal arrives. -/
  | refusal (d : Bool)
  | forward (d : Bool) | relaunch (d : Bool) | learn (d : Bool) | lose (d : Bool)
  | fail (d : Bool) | refuse (d : Bool)
  | hear (d : Bool) (as : Call) | tell (d : Bool)
  /-- A write the copy made after the call arrives. -/
  | write (d : Bool)
  | fence (d : Bool) | cut (d : Bool)
  /-- The store empties, by a component reset or not: the call is laid again from its outbox. -/
  | reset (d : Bool)
  /-- The copy acknowledges the counter after the call, or names its writer sealed. -/
  | ack (d : Bool)
  | remove
deriving DecidableEq, Repr

/-- The deployment's one transaction for any frame of the call that came to `o`. -/
def World.file (r : Rule) (w : World) (o : Filed) : World :=
  match w.filed with
  | .ran => { w with saidRan := true }
  | .refused => { w with saidRefused := true }
  | .none =>
    if w.gone ∧ r ≠ .bare then { w with saidGone := true }
    else match o with
      | .ran => { w with
          filed := .ran, saidRan := true, applied := w.applied + 1, swapped := w.swapped || w.later }
      | _ => { w with filed := if r = .mute then .none else .refused, saidRefused := true }

def Copy.lays (c : Call) : Call :=
  match c with
  | .failed => .forwarded
  | c => c

def step (r : Rule) (w : World) : Op → Option World
  | .run => if w.sent then some (w.file r .ran) else none
  | .deny => if w.sent then some (w.file r .refused) else none
  | .refusal d => if (w.get d).denies then
      some (w.file r (if r = .converts then .ran else .refused)) else none
  | .forward d => if (w.get d).call = .forwarded ∧ ((w.get d).updated = false ∨
        ((w.get d).keys = .answered ∧ w.keyless) ∨ (r = .loose ∧ (w.get d).keys = .unanswered)) then
      some { w with sent := true, leaked := w.leaked || ((w.get d).updated && !w.keyless) }
      else none
  | .relaunch d => some (w.set d { w.get d with updated := true, keys := .unanswered })
  | .learn d => some (w.set d { w.get d with keys := .answered })
  | .lose d => some (w.set d { w.get d with keys := .none, unkeyed := true })
  | .fail d => if (w.get d).updated ∧ (w.get d).call = .forwarded ∧ (r = .blind ∨
        (r = .hasty ∧ (w.get d).keys = .unanswered) ∨ (w.get d).keys = .none ∨
        ((w.get d).keys = .answered ∧ w.keyless = false)) then
      some (w.set d { w.get d with call := .failed }) else none
  | .refuse d => if (w.get d).call = .failed then
      some (w.set d { w.get d with denies := true }) else none
  | .hear d as => if (w.get d).call.over then none else match as with
    | .ran => if w.saidRan then
        some (w.set d { w.get d with call := .ran, toldRan := true }) else none
    | .refused => if w.saidRefused then
        some (w.set d { w.get d with call := .refused, toldRefused := true }) else none
    | .unknown => if w.saidGone then some (w.set d { w.get d with call := .unknown }) else none
    | _ => none
  | .tell d => if r = .early ∧ (w.get d).call = .failed then
      some (w.set d { w.get d with toldRefused := true }) else none
  | .write d => if (w.get d).call.over ∨ r = .passes ∨ (r = .converts ∧ (w.get d).denies) then
      some { w with later := true } else none
  | .fence d => some (w.set d { w.get d with synced := (w.get d).call })
  | .cut d => some (w.set d { w.get d with call := (w.get d).synced })
  | .reset d => some (w.set d { w.get d with
      call := Copy.lays (w.get d).call, synced := Copy.lays (w.get d).synced })
  | .ack d => if (w.get d).synced.over ∨ r = .eager then
      some { w with gone := true, filed := .none } else none
  | .remove => some { w with gone := true, removed := true, filed := .none }

def trace (r : Rule) : World → List Op → Option World
  | w, [] => some w
  | w, o :: os => (step r w o).bind (trace r · os)

def refuses (d : Bool) : List Op := [.relaunch d, .learn d, .fail d, .refuse d]

/-! ## What each other rule loses -/

/-- A caller hears the application's refusal, and the same frame arriving again applies. -/
example : ((trace .mute {} [.forward false, .deny, .hear false .refused, .run]).map
    fun w => (w.a.toldRefused, w.applied)) = some (true, 1) := by decide

/-- A caller hears the device's refusal of a call whose forward had run. -/
example : ((trace .early {} [.forward false, .run, .relaunch false,
    .learn false, .fail false, .tell false]).map
    fun w => (w.a.toldRefused, w.applied)) = some (true, 1) := by decide

/-- A write queued behind the call is acknowledged first, and the call that never ran is answered
reclaimed. -/
example : ((trace .eager {} (refuses false ++ [.ack false, .refusal false, .hear false .unknown])).map
    fun w => (w.a.call, w.applied, w.removed)) = some (.unknown, 0, false) := by decide

/-- A frame naming no counter runs again once the receipt went. -/
example : ((trace .bare {} [.forward false, .run, .hear false .ran, .fence false, .ack false,
    .run]).map (·.applied)) = some 2 := by decide

/-- A write made after the call goes before its answer, and the old process's forward applies the
call over it. -/
example : ((trace .passes {} ([.forward false] ++ refuses false ++ [.write false, .run])).map
    (·.swapped)) = some true := by decide

/-- The call run again on the device applies after a write its user made after it. -/
example : ((trace .converts {} (refuses false ++ [.write false, .refusal false])).map
    (·.swapped)) = some true := by decide

/-- A keyless audience's call is refused by its own device, its keys answered or not. -/
example : ((trace .blind { keyless := true } [.relaunch false, .learn false, .fail false,
    .refuse false, .refusal false, .hear false .refused]).map
    fun w => (w.a.toldRefused, w.applied)) = some (true, 0) := by decide

/-- So is one whose device relaunched and refuses before its keys answer. -/
example : ((trace .hasty { keyless := true } [.relaunch false, .fail false, .refuse false,
    .refusal false, .hear false .refused]).map
    fun w => (w.a.toldRefused, w.applied)) = some (true, 0) := by decide

/-- A device that sends before its keys answer sends in plain what the pack seals. -/
example : ((trace .loose {} [.relaunch false, .forward false]).map (·.leaked)) = some true := by
  decide

/-! ## The design -/

/-- The forward ran, its answer was lost and the app updated: the refusal is answered from the
forward's receipt, and late frames of both change nothing. -/
example : ((trace .design {} ([.forward false, .run] ++ refuses false ++ [.refusal false,
    .hear false .ran, .write false, .fence false, .ack false, .run, .refusal false])).map
    fun w => (w.a.call, w.applied, w.swapped)) = some (.ran, 1, false) := by decide

/-- The forward never arrived: the call ends refused, and the forward arriving late applies
nothing. -/
example : ((trace .design {} ([.forward false] ++ refuses false ++ [.refusal false,
    .hear false .refused, .write false, .run, .fence false, .ack false, .run])).map
    fun w => (w.a.call, w.applied, w.swapped)) = some (.refused, 0, false) := by decide

/-- Keys that cannot load refuse the call, which the deployment files. -/
example : ((trace .design { keyless := true } [.forward false, .relaunch false, .lose false,
    .fail false, .refuse false, .refusal false, .hear false .refused, .run]).map
    fun w => (w.a.call, w.applied)) = some (.refused, 0) := by decide

/-- A keyless audience's call relaunches, waits for its keys and runs. -/
example : ((trace .design { keyless := true } [.relaunch false, .learn false, .forward false, .run,
    .hear false .ran]).map fun w => (w.a.call, w.applied, w.leaked)) = some (.ran, 1, false) := by
  decide

/-- Whether a device hands the deployment a call whose own run met a row it lacks, or threw, its
pack sealing an argument of it or not (`docs/spec/runtime/kernel.yaml, Decided`). Where it does not,
the call ends on the device: nothing is laid and nothing is sent. -/
def decides (r : Rule) (keyless sealed : Bool) (keys : Keys) : Bool :=
  !sealed || r = .loose || (r ≠ .blind && keyless && keys = .answered)

/-- The call as a copy lays it to be forwarded. -/
def Copy.laid (sealed : Bool) : Copy := if sealed then { updated := true, keys := .answered } else {}

/-- A rule that hands over no call with a sealed argument refuses one a keyless audience leaves
plain. -/
example : decides .blind true true .answered = false := by decide

/-- One that asks nothing hands over a keyed audience's, in plain. -/
example : decides .loose false true .answered = true := by decide

/-- A call whose argument a keyless audience leaves plain is handed over once the keys answered. -/
theorem handed (sealed : Bool) : decides .design true sealed .answered = true := by
  cases sealed <;> decide

/-- Every call the device hands over, and what comes after. -/
inductive Reach : World → Prop where
  | decided {k s : Bool} {keys : Keys} : decides .design k s keys = true →
      Reach { keyless := k, a := Copy.laid s, b := Copy.laid s }
  | step {w v : World} (o : Op) : Reach w → step .design w o = some v → Reach v

structure Own (w : World) (c other : Copy) : Prop where
  ran : c.toldRan = true → w.applied = 1
  refused : c.toldRefused = true → w.applied = 0 ∧ (w.filed = .refused ∨ w.gone = true)
  call : c.call = .refused → c.toldRefused = true
  did : c.call = .ran → c.toldRan = true
  held : c.synced = .refused → c.toldRefused = true
  kept : c.synced = .ran → c.toldRan = true
  order : c.synced.over = true → c.call.over = true
  denied : c.denies = true ∨ c.call = .failed ∨ c.synced = .failed →
    w.keyless = false ∨ c.unkeyed = true
  none : c.keys = .none → c.unkeyed = true
  lost : c.call = .unknown ∨ c.synced = .unknown →
    w.gone = true ∧ (w.removed = true ∨ other.synced.over = true)

structure Inv (w : World) : Prop where
  most : w.applied ≤ 1
  used : w.filed = .ran → w.applied = 1 ∧ w.gone = false
  not : w.filed = .refused → w.applied = 0 ∧ w.gone = false
  fresh : w.filed = .none → w.gone = false → w.applied = 0 ∧ w.saidRan = false ∧
    w.saidRefused = false
  ran : w.saidRan = true → w.applied = 1
  refused : w.saidRefused = true → w.applied = 0 ∧ (w.filed = .refused ∨ w.gone = true)
  late : w.saidGone = true → w.gone = true
  goes : w.gone = true → w.removed = true ∨ w.a.synced.over = true ∨ w.b.synced.over = true
  past : w.later = true → w.filed ≠ .none ∨ w.gone = true
  kept : w.swapped = false
  plain : w.leaked = false
  a : Own w w.a w.b
  b : Own w w.b w.a

set_option maxHeartbeats 0 in
theorem step_inv {w v : World} (i : Inv w) (o : Op) (h : step .design w o = some v) : Inv v := by
  obtain ⟨i1, i2, i3, i4, i5, i6, i7, i8, i9, i10, i11, ⟨a1, a2, a3, a4, a5, a6, a7, a8, a9, a10⟩,
    ⟨b1, b2, b3, b4, b5, b6, b7, b8, b9, b10⟩⟩ := i
  cases o <;> (try rename_i d; cases d) <;> (try rename_i as; cases as) <;>
    simp only [step, World.get, World.set, World.file, Bool.false_eq_true, ite_true, ite_false,
      reduceCtorEq, ne_eq, not_false_eq_true, false_and, and_true, or_false] at h <;>
    (repeat' split at h) <;>
    (try simp only [Option.some.injEq, reduceCtorEq] at h) <;> (try subst h) <;>
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩,
      ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩⟩ <;>
    (try simp only [Copy.lays] at *) <;> grind [Call.over]

theorem reach_inv {w : World} (h : Reach w) : Inv w := by
  induction h with
  | @decided k s keys d =>
    cases k <;> cases s <;> cases keys <;> simp [decides] at d <;>
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩,
      ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩⟩ <;> simp [Call.over, Copy.laid]
  | step o _ e i => exact step_inv i o e

/-- In any order of forward runs, refusals, relaunches, cuts, resets, seals and a removal, over both
copies, the call applies at most once. -/
theorem once {w : World} (h : Reach w) : w.applied ≤ 1 := (reach_inv h).most

/-- The call never applies after a write either copy made after it. -/
theorem ordered {w : World} (h : Reach w) : w.swapped = false := (reach_inv h).kept

/-- No forward carries in plain an argument its pack seals to a keyed audience. -/
theorem covered {w : World} (h : Reach w) : w.leaked = false := (reach_inv h).plain

/-- A device refuses a call whose argument a keyless audience leaves plain only where no keys could
answer it. -/
theorem honest {w : World} (h : Reach w) (k : w.keyless = true) (d : Bool)
    (l : (w.get d).unkeyed = false) : (w.get d).denies = false := by
  have i := reach_inv h
  cases d
  · have := i.a.denied; simp_all [World.get]
  · have := i.b.denied; simp_all [World.get]

/-- A caller told the call ran is told the truth, for good. -/
theorem told_ran {w : World} (h : Reach w) (d : Bool) (t : (w.get d).toldRan = true) :
    w.applied = 1 := by
  have i := reach_inv h
  cases d
  · exact i.a.ran t
  · exact i.b.ran t

/-- A caller told the call was refused is told the truth, for good: no frame of it applies, before
or after. -/
theorem told_refused {w : World} (h : Reach w) (d : Bool) (t : (w.get d).toldRefused = true) :
    w.applied = 0 := by
  have i := reach_inv h
  cases d
  · exact (i.a.refused t).1
  · exact (i.b.refused t).1

/-- A copy's call ends reclaimed only where its device was removed or the other copy had ended the
call first. -/
theorem known {w : World} (h : Reach w) (d : Bool) (t : (w.get d).call = .unknown) :
    w.removed = true ∨ (w.get !d).synced.over = true := by
  have i := reach_inv h
  cases d
  · exact (i.a.lost (.inl t)).2
  · exact (i.b.lost (.inl t)).2

/-- What ends the call once a session reaches the deployment. -/
def next (w : World) (d : Bool) : List Op :=
  let ends : List Op := [.refuse d, .refusal d, .hear d (match w.filed with
    | .ran => .ran
    | .refused => .refused
    | .none => if w.gone then .unknown else .refused)]
  let goes : List Op := [.forward d, .run, .hear d (match w.filed with
    | .ran => .ran
    | .refused => .refused
    | .none => if w.gone then .unknown else .ran)]
  match (w.get d).call with
  | .forwarded => .relaunch d :: .learn d :: if w.keyless then goes else .fail d :: ends
  | .failed => ends
  | _ => []

/-- From every state, whatever the other copy did, those events end the call: of them only `learn`,
the keys' answer, is no answer of the deployment to the call or step of the device's own. -/
theorem ends {w : World} (d : Bool) :
    ∃ v, trace .design w (next w d) = some v ∧ (v.get d).call.over = true := by
  obtain ⟨k, lk, ⟨u1, k1, q1, c1, s1, n1, r1, f1⟩, ⟨u2, k2, q2, c2, s2, n2, r2, f2⟩, sent, filed, gone,
    rem, x, y, z, ap, l, sw⟩ := w
  cases d
  · cases k <;> cases filed <;> cases gone <;> cases c1 <;>
      simp [next, trace, step, World.get, World.set, World.file, Call.over]
  · cases k <;> cases filed <;> cases gone <;> cases c2 <;>
      simp [next, trace, step, World.get, World.set, World.file, Call.over]

end Embedded.Decided
