/-!
# A row under its writes

The model of the device's write store (`docs/spec/sync/pages.yaml`, Applied, Rejected, Release;
`docs/spec/mutations/settlement.yaml`, Atomic): one row, the queue of records over it, its copy,
one page and the deployment's history of the row. `lean/Embedded/Pending.lean` is the push lane's
half; here a record is what it does to this row.

A record is `queued`, `refused`, `applied` or `cut`; a copy is a `row`, `gone` or `unmade`. A record
that writes only other rows has no effect here, and still holds the records behind it from release.
The deployment runs the oldest unapplied record, leaving the row in any way it likes, and another
client may change or delete it. A page is subscribed or not; a transition reaches any version
between the device's and the deployment's, and subscribing again answers the page whole. A schema
change cuts every unapplied record. A lost answer or a restart is a delayed `reply`.

After every event a row on which only applied writes stand shows `advanced` of its copy; a cut
record stands on no row.

Proved of the design:

- the invariant holds after any events, and no applied record the session has passed is left waiting
  (`inv_after`, `passed_released`);
- on a live page, once no record stands on the row it is the deployment's, unless `Uncarried`
  (`released_row`, `listed_row`);
- an edit or a delete that is refused and taken back leaves the row, whenever no record stands on
  it, as if never made; and at once, where none waits behind it, what the writes ahead of it make
  of the copy (`taken_back`, `filed_shows`, `refused_insert`). While a later write waits, the
  refused write's fields still show (`later_keeps_refused_shown`);
- a transition and the answer to the pending call end in the same state in either order, save a
  `gone` copy's last row and a copy's stamp (`transition_order`, `transition_order_gone`,
  `transition_order_stamp`);
- the shown row moves only on a write of the app, a schema change, an answer to a record standing on
  it and a transition, the last two only once no queued or refused write stands on it
  (`still_shown`, `other_answer_shown`, `held_shown`).

The two rules the design replaced depend on the order: a landing that leaves the shown row while any
record stands (`transition_order_shown`), and one that reshows it only when a transition lands
(`transition_order_queued`, `transition_order_cut`).

The proofs are in `lean/Embedded/Copies/Invariant.lean`, `lean/Embedded/Copies/Released.lean`,
`lean/Embedded/Copies/TakeBack.lean` and `lean/Embedded/Copies/Order.lean`, the cases in
`lean/Embedded/Copies/Cases.lean`.

The three that fail, each on one trace: release without its third case (`noThird_fails`),
settlement releasing nothing (`noSettleRelease_fails`), release always writing the effect
(`alwaysApply_fails`).

Two choices the rules leave open are made here:

- a schema change keeps what a row with no copy shows, save one whose own insert is cut: `advanced`
  alone reads an applied, unreleased insert as no row;
- a transition tells a page a row is gone only where the page listed it.

Not modelled: room frames, `QueuedBases`, the images a revision keeps, more than one page, a schema
change's replay of the writes it does not cut.
-/

namespace Embedded.Copies

variable {R : Type}

inductive Eff (R : Type) where
  | ins
  | write (f : R → R)
  | del

inductive Phase where
  | queued
  | refused
  | applied (at_ : Nat)
  | cut
  deriving DecidableEq, Repr

structure Entry (R : Type) where
  /-- `none`: the record writes other rows only. -/
  eff : Option (Eff R)
  /-- The row an insert made. -/
  image : Option R := none
  phase : Phase := .queued
  /-- Ghost: the record `taken_back` takes back. No rule reads it. -/
  taken : Bool := false

inductive Copy (R : Type) where
  | row (at_ : Option Nat) (r : R)
  | gone (at_ : Nat) (last : R)
  | unmade
  deriving DecidableEq, Repr

def Copy.ver : Copy R → Nat
  | .row (some v) _ => v
  | .row none _ => 0
  | .gone v _ => v
  | .unmade => 0

def Copy.row? : Copy R → Option R
  | .row _ r => some r
  | _ => none

def onRow : Eff R → R → Option R
  | .ins, r => some r
  | .write f, r => some (f r)
  | .del, _ => none

def onCopy (at_ : Nat) (e : Eff R) : Copy R → Copy R
  | .row _ r => match onRow e r with
    | some r => .row (some at_) r
    | none => .gone at_ r
  | c => c

def restamp (at_ : Nat) : Copy R → Copy R
  | .row _ r => .row (some at_) r
  | c => c

def Entry.unanswered (e : Entry R) : Bool := e.phase == .queued || e.phase == .refused

def Entry.settled (e : Entry R) : Bool :=
  match e.phase with
  | .applied _ => true
  | _ => false

def Entry.inserts (e : Entry R) : Bool :=
  match e.eff with
  | some .ins => true
  | _ => false

/-- The record has a `PendingByDoc` entry for the row: a cut one wrote none. -/
def Entry.touches (e : Entry R) : Bool := e.eff.isSome && e.phase != .cut

def stands (es : List (Entry R)) : Bool := es.any Entry.touches

def advance (c : Copy R) (e : Entry R) : Copy R :=
  match e.phase, e.eff with
  | .applied v, some f => if v ≤ c.ver then c else onCopy v f c
  | _, _ => c

inductive Reply where
  | applied (at_ : Nat) (made : Bool)
  | refused
  deriving DecidableEq, Repr

structure World (R : Type) where
  live : Bool
  /-- The page's last answer holds the row. -/
  listed : Bool
  /-- Some answer has held it: a row inserted here and not this is `Uncarried`. -/
  carried : Bool
  /-- This device inserted it. -/
  mine : Bool := false
  ver : Nat := 0
  /-- The deployment's changes of the row with their versions, newest first. -/
  hist : List (Nat × Option R)
  /-- The version the session has answered through. -/
  through : Nat := 0
  shown : Option R
  copy : Option (Copy R) := none
  es : List (Entry R) := []
  wire : Option Reply := none

def start (live : Bool) (row : Option R) : World R :=
  { live, listed := row.isSome, carried := row.isSome, hist := [(0, row)], shown := row }

def rowIn (hist : List (Nat × Option R)) (v : Nat) : Option R :=
  (hist.find? fun h => decide (h.1 ≤ v)).bind (·.2)

def changed (hist : List (Nat × Option R)) (a b : Nat) : Bool :=
  hist.any fun h => decide (a < h.1) && decide (h.1 ≤ b)

def advanced (w : World R) : Option R :=
  w.copy.bind fun c => (w.es.foldl advance c).row?

/-- Some record stands on the row, and every one that does is applied. A cut record stands on none.
    -/
def appliedOnly (es : List (Entry R)) : Bool :=
  stands es && es.all fun e => !e.touches || e.settled

/-- The shown row where only applied writes stand. A row with no copy is this device's own insert,
which keeps what it shows. -/
def reshow (w : World R) : World R :=
  if appliedOnly w.es && w.copy.isSome then { w with shown := advanced w } else w

/-- The design; the three that fail: release without its third case, settlement that releases
nothing, and a release that always writes the effect; and the two rules the design replaced, a
landing that leaves the shown row while any record stands, and one that reshows it where only
    applied
writes stand, a cut record counting against that. -/
inductive Rule where
  | design
  | noThird
  | noSettleRelease
  | alwaysApply
  | keepShown
  | onLand
  deriving DecidableEq, Repr

/-- Lets one applied record of this row go; `rest` is the queue behind it. -/
def letGo (rule : Rule) (w : World R) (f : Eff R) (v : Nat) (rest : List (Entry R)) : World R :=
  let copy := w.copy.map fun c =>
    if v ≤ c.ver then c
    else if (w.live && w.listed && rule != .alwaysApply) || rule == .noThird then
      restamp w.through c
    else onCopy v f c
  if stands rest then { w with copy := copy }
  else { w with copy := none, shown := match copy with | some c => c.row? | none => w.shown }

def releaseFrom (rule : Rule) : List (Entry R) → World R → World R
  | [], w => { w with es := [] }
  | e :: rest, w =>
    match e.phase with
    | .applied v =>
      if v ≤ w.through then
        releaseFrom rule rest (match e.eff with | some f => letGo rule w f v rest | none => w)
      else { w with es := e :: rest }
    | _ => { w with es := e :: rest }

def release (rule : Rule) (w : World R) : World R := releaseFrom rule w.es w

/-- The record a commit appends: only an insert keeps the row it made. -/
def written (f : Eff R) (next : Option R) : Entry R :=
  { eff := some f, image := match f with | .ins => next | _ => none }

def commit (w : World R) (f : Eff R) (next : Option R) : World R :=
  let queued := w.es.any fun e => e.unanswered && e.touches
  let copy := match w.copy, w.shown with
    | none, some r => if queued then none else some (.row none r)
    | c, _ => c
  { w with copy := copy, shown := next, es := w.es ++ [written f next] }

/-- The answer that files a refusal: the record's row goes back where nothing later stands. -/
def takeBack (w : World R) (e : Entry R) (es later : List (Entry R)) : World R :=
  if e.eff.isNone then { w with es := es }
  else if stands later then
    { w with es := es, copy := if e.inserts then some .unmade else w.copy }
  else
    { w with es := es, shown := advanced { w with es := es },
             copy := if stands es then w.copy else none }

def settle (rule : Rule) (w : World R) : World R :=
  match w.wire, w.es.dropWhile Entry.settled with
  | some reply, e :: later =>
    let front := w.es.takeWhile Entry.settled
    let w := { w with wire := none }
    match reply with
    | .applied v made =>
      if e.phase = .cut then { w with es := front ++ later }
      else if e.inserts && !made then
        if stands later then { w with es := front ++ later, copy := some .unmade }
        else { w with es := front ++ later, copy := none, shown := none }
      else
        let copy :=
          if e.inserts && stands later && w.copy.isNone then e.image.map (.row none) else w.copy
        let w := { w with es := front ++ { e with phase := .applied v } :: later, copy := copy }
        if rule = .noSettleRelease then w else release rule w
    | .refused =>
      match e.phase with
      | .queued => { w with es := front ++ { e with phase := .refused } :: later }
      | .cut => { w with es := front ++ later }
      | _ => takeBack w e (front ++ later) later
  | _, _ => w

/-- What a page's answer leaves in `Copies` of a row writes stand on. -/
def landed (w : World R) (v : Nat) : Option R → Option (Copy R)
  | some r => some (.row (some v) r)
  | none => match w.copy with
    | some (.row _ r) => some (.gone v ((advanced w).getD r))
    | c => c

def Rule.reshows : Rule → Bool
  | .keepShown | .onLand => false
  | _ => true

def page (rule : Rule) (w : World R) (v : Nat) : World R :=
  let row := rowIn w.hist v
  let x := { w with listed := row.isSome, carried := w.carried || row.isSome,
                    copy := if stands w.es then landed w v row else w.copy }
  { x with shown :=
      if stands w.es then
        if rule == .onLand && w.es.all (fun e => e.eff.isNone || e.settled) then advanced x
        else w.shown
      else row }

/-- A transition to `v`; `whole` is a page's first answer after it is subscribed again. -/
def land (rule : Rule) (w : World R) (v : Nat) (whole : Bool) : World R :=
  let sent := w.live && (whole || changed w.hist w.through v) &&
    ((rowIn w.hist v).isSome || w.listed)
  release rule { (if sent then page rule w v else w) with through := v }

def cutEntry (e : Entry R) : Entry R := if e.unanswered then { e with phase := .cut } else e

/-- A schema change carries `advanced` of a row with no write to replay. A row with no copy keeps
what it shows, save one whose own insert is cut. -/
def cut (w : World R) : World R :=
  let es := w.es.map cutEntry
  match w.copy with
  | some _ =>
    { w with es := es, shown := advanced { w with es := es },
             copy := if stands es then w.copy else none }
  | none =>
    { w with es := es,
             shown := if w.es.any (fun e => e.inserts && e.unanswered) then none else w.shown }

/-- The deployment runs the oldest unapplied record; `x` is what it leaves of the row. -/
def run (w : World R) (x : Option (Option R)) : World R :=
  match w.wire, w.es.find? (!·.settled) with
  | none, some e =>
    let v := w.ver + 1
    let w := { w with ver := v }
    if e.inserts then
      match rowIn w.hist (v - 1), x with
      | none, some (some r) =>
        { w with hist := (v, some r) :: w.hist, wire := some (.applied v true) }
      | _, _ => { w with wire := some (.applied v false) }
    else
      match rowIn w.hist (v - 1), x with
      | some _, some y => { w with hist := (v, y) :: w.hist, wire := some (.applied v true) }
      | _, _ => { w with wire := some (.applied v true) }
  | _, _ => w

inductive Event (R : Type) where
  | insert (r : R)
  | write (f : R → R)
  | delete
  /-- A record of other rows. -/
  | elsewhere
  | run (x : Option (Option R))
  | refuse
  | reply
  /-- Another client's change or delete. -/
  | other (x : Option R)
  /-- A change of other rows: the deployment's version alone moves. -/
  | tick
  | land (v : Nat)
  | unsubscribe
  | subscribe (v : Nat)
  | cut

/-- What an event does, before the shown row is derived. -/
def act (rule : Rule) (w : World R) : Event R → World R
  | .insert r =>
    if !w.mine && w.hist.all (·.2.isNone) && w.shown.isNone && !stands w.es && w.copy.isNone then
      { commit w .ins (some r) with mine := true }
    else w
  | .write f =>
    match w.shown with
    | some r => commit w (.write f) (some (f r))
    | none => w
  | .delete =>
    match w.shown with
    | some _ => commit w .del none
    | none => w
  | .elsewhere => { w with es := w.es ++ [{ eff := none }] }
  | .run x => run w x
  | .refuse =>
    if w.wire.isNone && w.es.any (!·.settled) then { w with wire := some .refused } else w
  | .reply => settle rule w
  | .other x =>
    match rowIn w.hist w.ver with
    | some _ => { w with ver := w.ver + 1, hist := (w.ver + 1, x) :: w.hist }
    | none => w
  | .tick => { w with ver := w.ver + 1 }
  | .land v => if w.through < v ∧ v ≤ w.ver then land rule w v false else w
  | .unsubscribe => { w with live := false }
  | .subscribe v =>
    if w.live = false ∧ w.through ≤ v ∧ v ≤ w.ver then
      land rule { w with live := true } v true
    else w
  | .cut => cut w

def step (rule : Rule) (w : World R) (e : Event R) : World R :=
  if rule.reshows then reshow (act rule w e) else act rule w e

def after (rule : Rule) (w : World R) (es : List (Event R)) : World R :=
  es.foldl (step rule) w

end Embedded.Copies
