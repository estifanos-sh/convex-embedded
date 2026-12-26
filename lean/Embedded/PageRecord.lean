/-!
# A held page's record

Everything one held page waits on, as one record (`Page`) and one total step (`step`): where it
stands to its scope (`Home`), its watch (`Watch`), what it holds (`Body`), its re-run (`Run`) and
whether it was told live (`Confirm`). The device's driver keeps these as sets of page ids
(`crates/remote/src/driver/rows.rs`); here each is one field, so a combination none of them means
cannot be written down, and every index and count the driver reads is a function of the records.

An event a state does not take changes nothing.

Proved: a page that is awake or lingering is never stranded, it has a live watch or a re-run
(`step_sound`); a subscription is closed only by the driver's turn or a lost connection
(`only_turn_closes`); a watch reads as taken only once its answer was looked at (`taken_by_look`);
a lingering page goes dormant only once no write of its own is pending
(`lingering_kept`). The end of the file holds the two traces the sets allow and the record does
not (`Sets`, `Mark`).
-/

namespace Embedded.PageRecord

/-- Where a page stands to its scope. -/
inductive Home where
  /-- The application holds its scope. -/
  | awake
  /-- No longer held, kept while writes are pending on it; `waiting` once they were listed. -/
  | lingers (waiting : Bool)
  /-- Kept on disk, watching nothing. -/
  | dormant
  /-- Forgotten: the record stays only while a subscription is still to close. -/
  | gone
deriving DecidableEq, Repr

/-- What the device has made of its watch's latest answer. -/
inductive Look where
  | taken
  | unseen
  /-- It waits for the session's results to reach a push. -/
  | fenced
deriving DecidableEq, Repr

inductive Watch where
  | none
  /-- No subscription, one to open. -/
  | owed
  | open (look : Look)
  /-- A subscription, and another to open in its place. -/
  | renew
  /-- A subscription to close. -/
  | close
deriving DecidableEq, Repr

structure Body where
  answered : Bool
  /-- An answer's write is queued on the store. -/
  writing : Bool
deriving DecidableEq, Repr

structure Run where
  queued : Bool
  asked : Bool
deriving DecidableEq, Repr

inductive Confirm where
  | out
  | entered
  | lived
  /-- Told live, its watch since closed: no confirmation passes until it is watched again. -/
  | stalled
deriving DecidableEq, Repr

structure Page where
  home : Home
  watch : Watch
  body : Body
  run : Run
  confirm : Confirm
deriving DecidableEq, Repr

/-- What a taken answer does to the page (`Embedded.Pages.taken`'s three ends). -/
inductive Taken where
  | held
  | rerun
  | staged
deriving DecidableEq, Repr

/-- How the latest answer stands to the page (`Embedded.Pages.Seen`). -/
inductive Seen where
  | off
  | nothing
  | fenced
  | names (end_ : Taken)
deriving DecidableEq, Repr

inductive Event where
  /-- The answer of an open, or of a split's piece, files a new record. -/
  | admit (lingers answered : Bool)
  /-- The open's own subscription is shared as its page's watch. -/
  | shared
  /-- The page is replaced by what an answer holds; `moved` when the watch names another span. -/
  | held (answered writing moved : Bool)
  /-- The driver's turn performs what the watch owes. -/
  | turn
  /-- The watch's result moved. -/
  | heard
  | look (s : Seen)
  | reach
  /-- What the watch must be asked changed: a name, a row to send again, a span. -/
  | replace
  /-- A re-run is owed with no new hold: a reconnect's refused and rekeyed pages, a rekeyed scope. -/
  | requeue
  | ask
  /-- The re-run answered; `reached` when the session's results are past the push fence. -/
  | ran (reached answered moved : Bool)
  | landed
  /-- The store took nothing of the write; the page it replaced is held again. A write with no
  page before it is `forget`. -/
  | untaken (answered moved : Bool)
  | lull (writes : Bool)
  /-- A lingering page's pending writes are read. -/
  | checked (writes : Bool)
  | rehold
  | rouse
  /-- A dormant page's row is followed: it lingers. -/
  | wake
  | forget
  | confirmed
  | lapse
  | disconnect
deriving DecidableEq, Repr

def Watch.sub : Watch → Bool
  | .open _ | .renew | .close => true
  | .none | .owed => false

def Watch.live : Watch → Bool
  | .owed | .open _ | .renew => true
  | .none | .close => false

def Watch.closed (w : Watch) : Watch := if w.sub then .close else .none

/-- Another watch is owed; a subscription held stays held until the turn closes it. -/
def Watch.renewed (w : Watch) : Watch := if w.sub then .renew else .owed

def Home.up : Home → Bool
  | .awake | .lingers _ => true
  | .dormant | .gone => false

def Confirm.applied : Confirm → Confirm
  | .out | .entered => .entered
  | .lived | .stalled => .lived

def Confirm.unwatched : Confirm → Confirm
  | .out | .entered => .out
  | .lived | .stalled => .stalled

def hold (p : Page) (answered writing moved : Bool) : Page :=
  let p := { p with body := ⟨answered, writing⟩ }
  match p.home with
  | .gone => p
  | .dormant => { p with watch := p.watch.closed }
  | .awake | .lingers _ =>
    if answered then
      { p with watch :=
          match p.watch with
          | .none | .owed => .owed
          | .open l => if moved then .renew else .open l
          | .renew => .renew
          | .close => if moved then .renew else .open .unseen }
    else
      { p with
        watch :=
          match p.watch with
          | .none => .none
          | .owed => .owed
          | .open _ | .close => .close
          | .renew => .renew
        run := { p.run with queued := true } }

def sleep (p : Page) : Page :=
  { p with
    home := .dormant
    watch := p.watch.closed
    run := { p.run with queued := false }
    confirm := .out }

def forgotten (p : Page) : Page :=
  { home := .gone
    watch := p.watch.closed
    body := ⟨false, false⟩
    run := { p.run with queued := false }
    confirm := .out }

def look (p : Page) : Seen → Page
  | .off => { p with watch := .renew }
  | .nothing => { p with watch := .open .taken }
  | .fenced => { p with watch := .open .fenced }
  | .names .held => { p with watch := .open .taken, confirm := p.confirm.applied }
  | .names .rerun =>
    { p with watch := .open .taken, run := { p.run with queued := true }, confirm := .out }
  | .names .staged =>
    { p with watch := .open .taken, body := ⟨true, true⟩, confirm := p.confirm.applied }

def step (p : Page) : Event → Page
  | .admit lingers answered =>
    if p.home = .gone then
      hold { p with home := if lingers then .lingers false else .awake } answered true true
    else p
  | .shared =>
    if p.watch = .owed then { p with watch := .open .taken, confirm := p.confirm.applied } else p
  | .held a w m => if p.home = .gone then p else hold p a w m
  | .turn =>
    match p.watch with
    | .owed | .renew => { p with watch := .open .unseen, confirm := p.confirm.unwatched }
    | .close => { p with watch := .none, confirm := p.confirm.unwatched }
    | .none | .open _ => p
  | .heard =>
    match p.watch with
    | .open _ => { p with watch := .open .unseen }
    | _ => p
  | .look s => if p.watch = .open .unseen then look p s else p
  | .reach => if p.watch = .open .fenced then { p with watch := .open .unseen } else p
  | .replace => if p.home.up then { p with watch := p.watch.renewed } else p
  | .requeue => if p.home.up then { p with run := { p.run with queued := true } } else p
  | .ask => if p.run.queued && !p.run.asked then { p with run := ⟨false, true⟩ } else p
  | .ran reached a m =>
    if p.run.asked then
      let p := { p with run := { p.run with asked := false } }
      if p.home = .gone then p
      else if reached then hold p a true m
      else if p.home.up then { p with run := { p.run with queued := true } } else p
    else p
  | .landed => { p with body := { p.body with writing := false } }
  | .untaken a m =>
    if p.body.writing then
      let p := hold p a false m
      if p.home.up then { p with run := { p.run with queued := true }, confirm := .out } else p
    else p
  | .lull writes =>
    if p.home = .awake then (if writes then { p with home := .lingers false } else sleep p) else p
  | .checked writes =>
    match p.home with
    | .lingers _ => if writes then { p with home := .lingers true } else sleep p
    | _ => p
  | .rehold =>
    match p.home with
    | .lingers _ => { p with home := .awake }
    | _ => p
  | .rouse =>
    if p.home = .dormant then hold { p with home := .awake } p.body.answered false true else p
  | .wake =>
    if p.home = .dormant then { p with home := .lingers false, watch := p.watch.renewed } else p
  | .forget => if p.home = .gone then p else forgotten p
  | .confirmed => if p.confirm = .entered then { p with confirm := .lived } else p
  | .lapse => { p with confirm := .out }
  | .disconnect =>
    let p := { p with watch := .none, confirm := p.confirm.unwatched }
    if p.home.up then
      if p.body.answered then { p with watch := .owed }
      else { p with run := { p.run with queued := true } }
    else { p with run := { p.run with queued := false } }

/-! ## Laws -/

/-- A page awake or lingering has something that will move it; one dormant or forgotten asks for
nothing; a forgotten one is not told live. -/
def Sound (p : Page) : Prop :=
  match p.home with
  | .awake | .lingers _ => p.watch.live = true ∨ p.run.queued = true ∨ p.run.asked = true
  | .dormant => p.watch.live = false ∧ p.run.queued = false
  | .gone => p.watch.live = false ∧ p.run.queued = false ∧ p.confirm = .out

theorem hold_sound (p : Page) (a w m : Bool) (h : Sound p) : Sound (hold p a w m) := by
  obtain ⟨home, watch, body, run, confirm⟩ := p
  cases home <;> cases watch <;> cases a <;> cases m <;>
    simp_all [hold, Sound, Watch.live, Watch.closed, Watch.sub]

theorem sleep_sound (p : Page) : Sound (sleep p) := by
  obtain ⟨home, watch, body, run, confirm⟩ := p
  cases watch <;> simp [sleep, Sound, Watch.live, Watch.closed, Watch.sub]

theorem forgotten_sound (p : Page) : Sound (forgotten p) := by
  obtain ⟨home, watch, body, run, confirm⟩ := p
  cases watch <;> simp [forgotten, Sound, Watch.live, Watch.closed, Watch.sub]

theorem look_sound (p : Page) (s : Seen) (h : Sound p) (o : p.watch = .open .unseen) :
    Sound (look p s) := by
  obtain ⟨home, watch, body, run, confirm⟩ := p
  subst o
  cases s <;> (try rename_i t; cases t) <;> cases home <;>
    simp_all [look, Sound, Watch.live]

theorem step_sound (p : Page) (e : Event) (h : Sound p) : Sound (step p e) := by
  cases e with
  | admit lingers answered =>
    simp only [step]
    split
    · rename_i gone
      obtain ⟨home, watch, body, run, confirm⟩ := p
      subst gone
      cases lingers <;> cases answered <;> cases watch <;>
        simp_all [hold, Sound, Watch.live]
    · exact h
  | held a w m =>
    simp only [step]
    split
    · exact h
    · exact hold_sound p a w m h
  | look s =>
    simp only [step]
    split
    · rename_i o
      exact look_sound p s h o
    · exact h
  | lull writes =>
    simp only [step]
    split
    · rename_i awake
      split
      · obtain ⟨home, watch, body, run, confirm⟩ := p
        subst awake
        simp_all [Sound]
      · exact sleep_sound p
    · exact h
  | ran reached a m =>
    obtain ⟨home, watch, body, ⟨queued, asked⟩, confirm⟩ := p
    cases asked <;> cases reached <;> cases home <;> cases watch <;> cases a <;> cases m <;>
      simp_all [step, hold, Sound, Home.up, Watch.live, Watch.closed, Watch.sub]
  | untaken a m =>
    obtain ⟨home, watch, ⟨answered, writing⟩, run, confirm⟩ := p
    cases writing <;> cases home <;> cases watch <;> cases a <;> cases m <;>
      simp_all [step, hold, Sound, Home.up, Watch.live, Watch.closed, Watch.sub]
  | rouse =>
    obtain ⟨home, watch, ⟨answered, writing⟩, run, confirm⟩ := p
    cases home <;> cases watch <;> cases answered <;>
      simp_all [step, hold, Sound, Watch.live]
  | forget =>
    simp only [step]
    split
    · exact h
    · exact forgotten_sound p
  | checked writes =>
    obtain ⟨home, watch, body, run, confirm⟩ := p
    cases home <;> cases writes <;> cases watch <;>
      simp_all [step, sleep, Sound, Watch.live, Watch.closed, Watch.sub]
  | _ =>
    obtain ⟨home, watch, ⟨answered, writing⟩, ⟨queued, asked⟩, confirm⟩ := p
    cases home <;> cases watch <;>
      simp_all [step, Sound, Home.up, Watch.live, Watch.renewed, Watch.sub] <;>
      (repeat' split) <;>
      (try simp_all [Confirm.unwatched])

theorem closed_keeps (w : Watch) (h : w.sub = true) : w.closed.sub = true := by
  cases w <;> simp_all [Watch.closed, Watch.sub]

theorem renewed_keeps (w : Watch) (h : w.sub = true) : w.renewed.sub = true := by
  cases w <;> simp_all [Watch.renewed, Watch.sub]

theorem hold_keeps (p : Page) (a w m : Bool) (h : p.watch.sub = true) :
    (hold p a w m).watch.sub = true := by
  obtain ⟨home, watch, body, run, confirm⟩ := p
  cases home <;> cases watch <;> cases a <;> cases m <;>
    simp_all [hold, Watch.closed, Watch.sub]

/-- Only the turn that performs it, or a lost connection, drops a subscription. -/
theorem only_turn_closes (p : Page) (e : Event) (h : p.watch.sub = true)
    (h' : (step p e).watch.sub = false) : e = .turn ∨ e = .disconnect := by
  refine Decidable.byContradiction fun n => ?_
  have keeps : (step p e).watch.sub = true := by
    obtain ⟨home, watch, ⟨answered, writing⟩, ⟨queued, asked⟩, confirm⟩ := p
    cases e with
    | turn => exact absurd (Or.inl rfl) n
    | disconnect => exact absurd (Or.inr rfl) n
    | admit lingers a =>
      cases home <;> cases lingers <;> cases a <;> cases watch <;>
        simp_all [step, hold, Watch.sub]
    | held a w m =>
      cases home <;> cases watch <;> cases a <;> cases m <;>
        simp_all [step, hold, Watch.closed, Watch.sub]
    | ran reached a m =>
      cases asked <;> cases reached <;> cases home <;> cases watch <;> cases a <;> cases m <;>
        simp_all [step, hold, Home.up, Watch.closed, Watch.sub]
    | untaken a m =>
      cases writing <;> cases home <;> cases watch <;> cases a <;> cases m <;>
        simp_all [step, hold, Home.up, Watch.closed, Watch.sub]
    | look s =>
      cases s <;> (try rename_i t; cases t) <;> cases watch <;> (try rename_i l; cases l) <;>
        simp_all [step, look, Watch.sub]
    | rouse =>
      simp only [step]
      split
      · exact hold_keeps _ _ _ _ h
      · exact h
    | _ =>
      simp only [step]
      (repeat' split) <;>
        first
          | exact h
          | rfl
          | exact closed_keeps _ h
          | exact renewed_keeps _ h
  rw [keeps] at h'
  exact Bool.noConfusion h'

/-- A watch reads as taken only after its answer was looked at, or shared as the open's own. -/
theorem taken_by_look (p : Page) (e : Event) (h : p.watch ≠ .open .taken)
    (h' : (step p e).watch = .open .taken) : e = .shared ∨ ∃ s, e = .look s := by
  obtain ⟨home, watch, ⟨answered, writing⟩, ⟨queued, asked⟩, confirm⟩ := p
  cases e with
  | shared => exact Or.inl rfl
  | look s => exact Or.inr ⟨s, rfl⟩
  | admit lingers a =>
    cases home <;> cases lingers <;> cases a <;> cases watch <;>
      simp_all [step, hold]
  | held a w m =>
    cases home <;> cases watch <;> cases a <;> cases m <;>
      simp_all [step, hold, Watch.closed, Watch.sub]
  | ran reached a m =>
    cases asked <;> cases reached <;> cases home <;> cases watch <;> cases a <;> cases m <;>
      simp_all [step, hold, Home.up, Watch.closed, Watch.sub]
  | untaken a m =>
    cases writing <;> cases home <;> cases watch <;> cases a <;> cases m <;>
      simp_all [step, hold, Home.up, Watch.closed, Watch.sub]
  | rouse =>
    cases home <;> cases watch <;> cases answered <;>
      simp_all [step, hold]
  | _ =>
    cases home <;> cases watch <;>
      simp [step, sleep, forgotten, Home.up, Watch.closed, Watch.renewed, Watch.sub]
        at h h' <;>
      (repeat' split at h') <;> simp_all

/-- A lingering page goes dormant only once its pending writes are read and there are none. -/
theorem lingering_kept (p : Page) (e : Event) (w : Bool) (h : p.home = .lingers w)
    (h' : (step p e).home = .dormant) : e = .checked false := by
  obtain ⟨home, watch, ⟨answered, writing⟩, ⟨queued, asked⟩, confirm⟩ := p
  subst h
  cases e with
  | checked writes =>
    cases writes
    · rfl
    · simp [step] at h'
  | admit lingers a => simp [step] at h'
  | held a w m =>
    cases watch <;> cases a <;> cases m <;> simp [step, hold] at h'
  | ran reached a m =>
    cases asked <;> cases reached <;> cases watch <;> cases a <;> cases m <;>
      simp [step, hold, Home.up] at h'
  | untaken a m =>
    cases writing <;> cases watch <;> cases a <;> cases m <;> simp [step, hold, Home.up] at h'
  | look s =>
    cases s <;> (try rename_i t; cases t) <;> cases watch <;> (try rename_i l; cases l) <;>
      simp [step, look] at h'
  | disconnect => cases answered <;> simp [step, Home.up] at h'
  | _ =>
    cases watch <;> simp [step, forgotten, Home.up] at h' <;> (repeat' split at h') <;> simp at h'

/-! ## What the sets allow -/

/-- The watch as the driver keeps it: `watches`, `unwatched` and `unheld`, with `subs` the
subscriptions the page holds on the session. -/
structure Sets where
  subs : Nat
  watch : Bool
  unwatched : Bool
  unheld : Bool
deriving DecidableEq, Repr

/-- `hold` of an answered page whose watch names another span. -/
def Sets.moved (s : Sets) : Sets := { s with unwatched := true, unheld := s.watch }

/-- `hold` of an answered page whose watch names its span: `unheld` is removed, `unwatched` stays. -/
def Sets.stays (s : Sets) : Sets := { s with unheld := false }

/-- `watched`: an owed watch closes the old one only when `unheld` names the page. -/
def Sets.turn (s : Sets) : Sets :=
  let closed := if s.watch && s.unheld then s.subs - 1 else s.subs
  if s.unwatched then ⟨closed + 1, true, false, false⟩
  else ⟨closed, s.watch && !s.unheld, false, false⟩

/-- Two holds before one turn leave the old watch subscribed for good. -/
theorem sets_leak :
    (Sets.turn (Sets.stays (Sets.moved ⟨1, true, false, false⟩))) = ⟨2, true, false, false⟩ := by
  decide

/-- The same three events on the record hold one subscription. -/
theorem record_holds_one :
    let p : Page := ⟨.awake, .open .taken, ⟨true, false⟩, ⟨false, false⟩, .lived⟩
    let q := step (step (step p (.held true false true)) (.held true false false)) .turn
    q.watch = .open .unseen := by
  decide

/-- `forget` and the turn after it, on `seats.unanswered`. -/
structure Mark where
  page : Bool
  watch : Bool
  unanswered : Bool
deriving DecidableEq, Repr

def Mark.forget (m : Mark) : Mark := { m with page := false, unanswered := false }

def Mark.turn (m : Mark) : Mark :=
  if m.watch && !m.page then { m with watch := false, unanswered := true } else m

/-- The turn that closes a forgotten page's watch files a mark nothing removes. -/
theorem mark_leak : Mark.turn (Mark.forget ⟨true, true, false⟩) = ⟨false, false, true⟩ := by
  decide

end Embedded.PageRecord
