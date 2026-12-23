/-!
# A nested call's meter is its own frame

The model of the device's meter (`docs/spec/runtime/dispatch.yaml, Foreseen`;
`docs/spec/mutations/nested.yaml, Rollback`).

There is one primitive, a `Charge`: what the application asks by it, what it spends, what it reserves
for the push after the handler, what it gives back of that, and what stands in the frame once it
passed. It is checked against the state reached (`charge`). One refused counts what Convex counts of
it, and nothing after it runs. An act is a plain list of charges (`Op.charges`).

Two numbers are held to two limits, and one cannot stand for both (`both`). What the application
asked, as plain Convex would count it, is held to the limits calls were handed: Embedded's modules,
contexts, seats and answers ask nothing (`granted`), so no such limit refuses them (`close_ours`).
All that was spent, with what the push still owes, is held to Convex's.

Index ranges alone are not added up. A range read joins those it meets (`merge`), as Convex keeps
them, so a wider read may leave fewer, and one read again adds none and is held to the limit all the
same. They are kept twice: those plain Convex would have read, and those the transaction did.

A call has a frame of its own. It starts on its caller's numbers and no facts, asks its callers'
facts and writes its own alone. It joins its caller where it answered, or where its value's
validator alone refused it; it is dropped where it threw, at whichever `Boundary`; and it ends the
run where it is `lost`.

`copied` proves that asking callers' frames is having copied them, `tried_once` that a refused seat
costs no later call, `falls` that what is spent never falls and what the push owes falls only by the
flush a held value cancels, `rises` that in a nested call neither does, and `cost_le` that a run
costs what its charges, acts and calls number. That the numbers are right is not proved here:
`Embedded.Flat` works them out from a log and shares no code with this file, `Embedded.Framed.Cases`
and `lake exe search` put the same trees to both, and `Embedded.Framed.Cases` holds what the push
owes to what whole pushes spent on the bench deployment.

What the push owes changes in four events, each said by a fact. A record turns mixed, and then
settles each row it holds, reading it once more, whatever it read before. A nested call writes a
row, which the push reads again unless the record's own function reads it first. A held value waits
that a row the run inserted lacks, which a seat before a call writes instead, and which a value set
back to what the row holds cancels. And a row, field, prefix or member is the first.
-/

namespace Embedded.Framed

/-- One of each kind Convex tells apart. Bytes written are counted as documents written are, a
schedule's bytes and a file's as the schedule and the file. Index ranges are not added up but
merged (`Span`), so an `Amount` holds only those Embedded reads of its own tables; how many the push
reads after the handler is not modelled, so Convex's limit holds those of the run alone. A file read is left out: it is checked as one written is, is
remembered as an index range is, once a file and past a throw, and asks all it spends. -/
inductive Metric where
  | documentsRead | bytesRead | documentsWritten | filesWritten | functionsScheduled
  | databaseQueries
deriving DecidableEq, Repr

def Metric.all : List Metric :=
  [.documentsRead, .bytesRead, .documentsWritten, .filesWritten, .functionsScheduled,
    .databaseQueries]

/-- Whether an amount past the limit is counted all the same: Convex counts a read and a write, then
checks them, and checks a file and a schedule before it counts them. -/
def Metric.counted : Metric → Bool
  | .filesWritten | .functionsScheduled => false
  | _ => true

/-- Whether a throw gives it back (convex-backend `rollback_subtransaction`). -/
def Metric.restored : Metric → Bool
  | .documentsWritten | .filesWritten => true
  | _ => false

abbrev Amount := Metric → Nat

def nothing : Amount := fun _ => 0

def Amount.and (a b : Amount) : Amount := fun m => a m + b m

def when (b : Bool) (a : Amount) : Amount := if b then a else nothing

def once (b : Bool) : Nat := if b then 1 else 0

/-- A row read, its bytes its own: here its name, so that no two rows weigh alike. -/
def oneRead (row : Nat) : Amount
  | .documentsRead => 1
  | .bytesRead => row
  | _ => 0

def oneWrite : Amount
  | .documentsWritten => 1
  | _ => 0

/-- `n` index ranges of Embedded's own tables. -/
def ranges (n : Nat) : Amount
  | .databaseQueries => n
  | _ => 0

/-- A range of an index, both ends in it. -/
structure Span where
  index : Nat
  low : Nat
  high : Nat
deriving DecidableEq, Repr

/-- A row's place in its table's index by id, a function's module in Convex's own, and the module
the transaction reads for a schedule, which names the function's own where a call reads its
transport's; any index past those is the application's. -/
def Span.row (row : Nat) : Span := ⟨0, row, row⟩
def Span.module (module : Nat) : Span := ⟨1, module, module⟩
def Span.job (module : Nat) : Span := ⟨2, module, module⟩

def Span.meets (a b : Span) : Bool := a.index == b.index && a.low ≤ b.high && b.low ≤ a.high

/-- Ranges, no two of which meet, with one more: it and those it meets become one, so there may then
be fewer. Each it meets is found beside it and is gone after, so what this costs a run is a lookup a
range read. -/
def merge (spans : List Span) (x : Span) : List Span :=
  let met := spans.filter x.meets
  ⟨x.index, met.foldl (min · ·.low) x.low, met.foldl (max · ·.high) x.high⟩ ::
    spans.filter (!x.meets ·)

/-- What the push does after the handler: documents written and read, bytes read and functions
scheduled. Its bytes are in the 256 a component's row is declared at, and a row weighs its name. -/
def push (written read bytes jobs : Nat) : Amount
  | .documentsWritten => written
  | .documentsRead => read
  | .bytesRead => bytes
  | .functionsScheduled => jobs
  | _ => 0

/-- What a call was the first in the run to do, or, where a fact says whether something is owed, the
last to say. -/
inductive Fact where
  | born (row : Nat)
  | prefix (pre : Nat)
  | sat (member : Nat)
  | fence (row : Nat)
  /-- A row's collaborative field written. -/
  | field (row field : Nat)
  /-- The first field placed, and the first held of a row the run did not insert. -/
  | placed
  | chunked
  /-- A row the run did not insert has a held field, which the push settles. -/
  | held (row : Nat)
  /-- Whether the push reads the row again, for a nested call wrote it last. -/
  | again (row : Nat) (owed : Bool)
  /-- Whether the push writes a held value into a row the run inserted. -/
  | flush (row : Nat) (owed : Bool)
deriving DecidableEq, Repr

/-- What the push does of a record (`docs/spec/fields/log.yaml, Hold`): it appends to the log of the
one row a pure record writes, and settles each row of a mixed one. -/
inductive Record where
  | pure (row : Option Nat)
  | mixed
deriving DecidableEq, Repr

/-- A row in a function's memory (`packages/embedded/src/server/cached.ts, Cached`): on the snapshot
the record's own run reads uncharged, inserted with no creation time yet, read in the transaction, or
written by a call since. -/
inductive Entry where
  | stood | inserted | read | gone
deriving DecidableEq, Repr

/-- A collaborative value that waits for its seat, whether it differs from what the row holds, and
whether the device holds its field as chunks. -/
structure Wait where
  row : Nat
  field : Nat
  value : Nat
  differs : Bool
  held : Bool
deriving DecidableEq, Repr

/-- The only primitive. -/
structure Charge where
  /-- What plain Convex counts of the application's own act, which alone is held to what a call was
  handed, and the index ranges it reads. One it already read adds none and is held all the same. -/
  asks : Amount := nothing
  scans : List Span := []
  /-- What the transaction counts of it, and the index ranges it reads there: none for a row the
  function holds, or has on its snapshot. -/
  spends : Amount := nothing
  reads : List Span := []
  reserves : Amount := nothing
  releases : Amount := nothing
  /-- What the push owes again where this is refused: a row's read, given back to a write that then
  did not land. -/
  owes : Amount := nothing
  facts : List Fact := []
  record : Option Record := none
  /-- The value a seat leaves each field at, by row and field. -/
  stored : List ((Nat × Nat) × Nat) := []
  fences : Nat := 0
  /-- What the function then remembers of a row, and the row it wrote. -/
  knows : List (Nat × Entry) := []
  wrote : List Nat := []
  /-- Rows the application asked for that the transaction reads before the next call starts. -/
  later : List Nat := []
  /-- Collaborative values that wait for their seat. -/
  waits : List Wait := []
  /-- The row it inserts. Convex reads its id's place as it mints it, and counts that no range, so no
  read of the row by its id is one, whoever makes it and whether or not the insert stood. -/
  born : List Nat := []

/-- The rows whose collaborative values wait to be patched, first written first, each with the
values that differ, by field and whether it is held; or that one was refused, past which the call
starts no call and answers nothing. -/
inductive Seats where
  | queued (rows : List (Nat × List (Nat × Nat × Bool)))
  | refused
deriving DecidableEq, Repr

/-- A Convex function's own memory, which it shares with no other. -/
structure Own where
  nested : Bool
  knows : List (Nat × Entry) := []
  wrote : List Nat := []

/-- The facts of one call, newest first. -/
structure Facts where
  list : List Fact := []
  stored : List ((Nat × Nat) × Nat) := []

structure State where
  /-- What plain Convex would have counted of the application so far, and the index ranges it would
  have read, which a throw forgets no more than Convex does. -/
  asked : Amount := nothing
  scanned : List Span := []
  /-- What the transaction counted, and the index ranges it read. -/
  spent : Amount := nothing
  read : List Span := []
  /-- The rows inserted, which a throw forgets no more than a range. -/
  born : List Nat := []
  reserved : Amount := nothing
  released : Amount := nothing
  fenced : Nat := 0
  record : Record := .pure none
  facts : Facts := {}
  seats : Seats := .queued []
  own : Own

/-- The range a read of a row by its id counts: none of a row the transaction inserted. -/
def State.at (s : State) (row : Nat) : List Span := if s.born.contains row then [] else [.row row]

/-- With what the push is yet to do. -/
def State.total (s : State) : Amount := fun m => s.spent m + s.reserved m - s.released m

/-- An amount with the index ranges beside it. -/
def Amount.with (a : Amount) (spans : List Span) : Amount
  | .databaseQueries => a .databaseQueries + spans.length
  | m => a m

/-- The most of each metric: what was handed to the calls in force, of what the application asked;
Convex's own, of all that is spent with what the push owes. -/
structure Limits where
  handed : Metric → Option Nat
  convex : Metric → Option Nat

def under (limit : Option Nat) (n : Nat) : Bool :=
  match limit with
  | none => true
  | some most => decide (n ≤ most)

/-- Whether every metric is within Convex's limits. -/
def Limits.hold (limits : Limits) (s : State) : Bool :=
  Metric.all.all fun m => under (limits.convex m) (s.total.with s.read m)

/-- A field's new value put with its row's. -/
def queue (w : Wait) :
    List (Nat × List (Nat × Nat × Bool)) → List (Nat × List (Nat × Nat × Bool))
  | [] => [(w.row, if w.differs then [(w.field, w.value, w.held)] else [])]
  | (r, fs) :: rest =>
    if r = w.row then
      (r, (if w.differs then [(w.field, w.value, w.held)] else []) ++
        fs.filter (·.1 != w.field)) :: rest
    else (r, fs) :: queue w rest

def Seats.wait (seats : Seats) (w : Wait) : Seats :=
  match seats with
  | .queued rows => .queued (queue w rows)
  | .refused => .refused

/-- A row with no value put among them, unless it is there. -/
def Seats.ask (seats : Seats) (row : Nat) : Seats :=
  match seats with
  | .queued rows => .queued (if rows.any (·.1 == row) then rows else rows ++ [(row, [])])
  | .refused => .refused

/-- Whether a held value waits that the row does not hold. Past a refused seat nothing waits. -/
def Seats.holds (seats : Seats) (row : Nat) : Bool :=
  match seats with
  | .queued rows => ((rows.lookup row).getD []).any (·.2.2)
  | .refused => false

/-- A charge that passed. -/
def State.pass (s : State) (c : Charge) : State where
  asked := s.asked.and c.asks
  scanned := c.scans.foldl merge s.scanned
  spent := s.spent.and c.spends
  read := c.reads.foldl merge s.read
  reserved := s.reserved.and c.reserves
  released := s.released.and c.releases
  fenced := s.fenced + c.fences
  record := c.record.getD s.record
  facts := ⟨c.facts ++ s.facts.list, c.stored ++ s.facts.stored⟩
  seats := c.waits.foldl .wait (c.later.foldl .ask s.seats)
  born := c.born ++ s.born
  own := { s.own with knows := c.knows ++ s.own.knows, wrote := c.wrote ++ s.own.wrote }

/-- A charge refused: what Convex counts of it, and what the push then owes again. A write that what
the call was handed does not grant is never made, for what it asks is known before; a read is, for
only its rows say what it asks. -/
def State.refuse (s : State) (c : Charge) (granted : Bool) : State :=
  { s with
    asked := s.asked.and fun m => if m.counted then c.asks m else 0
    scanned := c.scans.foldl merge s.scanned
    spent := s.spent.and fun m => if m.counted && (granted || !m.restored) then c.spends m else 0
    read := c.reads.foldl merge s.read
    reserved := s.reserved.and c.owes }

/-- Whether what the calls in force were handed grants what the application asks, each metric of what
the act adds to it: one already past refuses no act that asks none of it. Of index ranges it is how
many are left once those the act reads merged. -/
def Limits.grants (limits : Limits) (s : State) (c : Charge) : Bool :=
  Metric.all.all fun m =>
    c.asks.with c.scans m == 0 ||
      under (limits.handed m) ((s.pass c).asked.with (s.pass c).scanned m)

/-- Whether the state a charge reaches is within Convex's limits, each of what the charge adds. -/
def Limits.admit (limits : Limits) (s : State) (c : Charge) : Bool :=
  Metric.all.all fun m =>
    (c.spends.with c.reads m == 0 && c.reserves m == 0) ||
      under (limits.convex m) ((s.pass c).total.with (s.pass c).read m)

def charge (limits : Limits) (s : State) (c : Charge) : State × Bool :=
  if limits.grants s c && limits.admit s c then (s.pass c, true)
  else (s.refuse c (limits.grants s c), false)

/-- Charges in order, none past the first refused. -/
def charges (limits : Limits) (s : State) : List Charge → State × Bool
  | [] => (s, true)
  | c :: rest =>
    let (s, passed) := charge limits s c
    if passed then charges limits s rest else (s, false)

/-- Charges asked for together, each whatever became of the others. -/
def together (limits : Limits) (s : State) : List Charge → State × Bool
  | [] => (s, true)
  | c :: rest =>
    let (s, passed) := charge limits s c
    let (s, others) := together limits s rest
    (s, passed && others)

/-- What a handler calls. -/
inductive Op where
  /-- Reads, writes, schedules and files that leave no fact here, one after another, its schedules of
  functions of module `job`, no function's here by default. -/
  | spend (all : List Amount) (job : Nat := 9)
  /-- Reads a range of one of the application's indexes, and no row of it. -/
  | scan (span : Span)
  | get (row : Nat)
  /-- Of a row whose id the writer's prefix `pre` minted, `filed` where a collaborative field may name
  its table: one writer's prefix mints for tables of both kinds. -/
  | insert (row pre : Nat) (filed : Bool)
  /-- A row Embedded reads for its lineage, for a value names it. Plain Convex reads nothing. -/
  | name (row : Nat)
  | sit (member : Nat)
  | fence (row : Nat)
  | place (row field value : Nat)
  /-- A collaborative field written that the device holds as chunks. -/
  | hold (row field value : Nat)
  | patch (row : Nat)

/-- What a collaborative write of a row makes of a record: a second row's turns it mixed. -/
def Record.names (record : Record) (row : Nat) : Option Record :=
  match record with
  | .pure none => some (.pure (some row))
  | .pure (some r) => if r = row then none else some .mixed
  | .mixed => none

section
variable (callers : List Facts) (s : State)

/-- Whether the call or one of its callers did it: one lookup a frame. -/
def seen (a : Fact) : Bool := s.facts.list.contains a || callers.any (·.list.contains a)

/-- The value a seat last left a field at, 0 until one did. -/
def stored (field : Nat × Nat) : Nat :=
  ((s.facts.stored ++ callers.flatMap (·.stored)).lookup field).getD 0

/-- Whether the last to say so left it owed. -/
def owes (fact : Bool → Fact) : Bool :=
  (s.facts.list ++ callers.flatMap (·.list)).find? (fun a => a == fact true || a == fact false) ==
    some (fact true)

/-- A row read into the function's memory. The record's own read of a row a nested call wrote is the
one its push would make. -/
def rowRead (row : Nat) : Charge :=
  let pays := !s.own.nested && owes callers s (.again row)
  { spends := oneRead row
    reads := s.at row
    releases := when pays (oneRead row)
    facts := if pays then [.again row false] else []
    knows := [(row, .read)] }

/-- A row as the function has it. -/
def fetch (row : Nat) : List Charge :=
  match s.own.knows.lookup row with
  | some .gone => [rowRead callers s row]
  | some _ => []
  | none => if s.own.nested then [rowRead callers s row] else [{ knows := [(row, .stood)] }]

/-- Whether the function has a row on its snapshot alone, which the transaction has yet to read. -/
def stands (row : Nat) : Bool :=
  !s.born.contains row &&
    match s.own.knows.lookup row with
    | some entry => entry == .stood
    | none => !s.own.nested

/-- A row the application reads, on the first of the charges that have the function hold it, if any:
plain Convex counts it whether the function held it or not. One a collaborative write names from the
snapshot is read as its value is seated, or before the next call where it has none, for a call counts
what the transaction read before it. -/
def rowAsked (row : Nat) (cs : List Charge) (later : Bool := false) : List Charge :=
  { cs.headD {} with
      asks := oneRead row
      scans := s.at row
      later := if later && stands s row then [row] else [] } :: cs.tail

/-- What the push is found to read as the record turns mixed: the row it held while pure. -/
def turned : Amount :=
  match s.record with
  | .pure (some row) => when (seen callers s (.held row)) (oneRead row)
  | _ => nothing

/-- Whether a nested call's write of a row is the first the record's own function did not see. -/
def unseen (row : Nat) : Bool := s.own.nested && !owes callers s (.again row)

/-- A row patched: Convex reads it, then writes it. -/
def rowPatch (row : Nat) : List Charge :=
  let again := unseen callers s row
  [{ spends := oneRead row, reads := s.at row },
    { spends := oneWrite
      reserves := (turned callers s).and (when again (oneRead row))
      record := some .mixed
      facts := if again then [.again row true] else []
      knows := [(row, if s.own.knows.lookup row = some .inserted then .inserted else .read)]
      wrote := [row] }]

/-- A row its collaborative values are patched into, which stands for the push's own flush of them. -/
def rowSeat (row : Nat) (left : List (Nat × Nat × Bool)) : List Charge :=
  let flush := !s.own.nested && owes callers s (.flush row)
  [{ spends := oneRead row, reads := s.at row, releases := when flush (oneRead row) },
    { spends := oneWrite
      releases := when flush oneWrite
      owes := when flush (oneRead row)
      facts := if flush then [.flush row false] else []
      stored := left.map fun (field, value, _) => ((row, field), value)
      knows := [(row, if s.own.knows.lookup row = some .inserted then .inserted else .read)]
      wrote := [row] }]

/-- A row that waits with no value to patch: read where the transaction has yet to. -/
def rowStood (row : Nat) : List Charge := if stands s row then [rowRead callers s row] else []

/-- Amounts spent in order, a schedule reading its function's module each time, which plain Convex
has loaded where a call loaded it or the function is of its caller's module, the first to schedule or
store turning the record mixed, and each file's upload row read by the push. -/
def spends (job : Nat) (turn : Amount) : List Amount → List Charge
  | [] => []
  | a :: rest =>
    if a .functionsScheduled == 0 && a .filesWritten == 0 then
      { asks := a, spends := a } :: spends job turn rest
    else { asks := a
           scans := if a .functionsScheduled = 0 then [] else [.module job]
           spends := a
           reads := if a .functionsScheduled = 0 then [] else [.job job]
           reserves := (push 0 (a .filesWritten) (2 * a .filesWritten) 0).and turn
           record := some .mixed } :: spends job nothing rest

/-- An act's charges. -/
def Op.charges : Op → List Charge
  | .spend all job => spends job (turned callers s) all
  | .scan span => [{ scans := [span], reads := [span] }]
  | .get row =>
    rowAsked s row (if s.own.knows.lookup row = some .read then [] else [rowRead callers s row])
  | .insert row pre filed =>
    let first := !seen callers s (.prefix pre)
    let again := unseen callers s row
    [{ asks := oneWrite
       spends := oneWrite
       reserves := ((push (1 + once filed + once first) (once first) (once first) 0).and
         (when again (oneRead row))).and (turned callers s)
       record := some .mixed
       facts := .born row :: (if first then [.prefix pre] else []) ++
         if again then [.again row true] else []
       knows := [(row, .inserted)]
       wrote := [row]
       born := [row] }]
  | .name row => fetch callers s row
  | .sit m =>
    if seen callers s (.sat m) then []
    else [{ reserves := (push 0 10 160 0).and (turned callers s)
            record := some .mixed
            facts := [.sat m] }]
  | .fence row =>
    if seen callers s (.born row) || seen callers s (.fence row) then []
    else
      let one := s.fenced % 8192 == 0
      [{ reserves := (push (1 + once one) 0 0 (once one)).and (turned callers s)
         record := some .mixed
         facts := [.fence row]
         fences := 1 }]
  | .place row field value =>
    let first := !seen callers s (.field row field)
    let one := first && !seen callers s .placed
    let again := unseen callers s row
    rowAsked s row (fetch callers s row) true ++ [{
      asks := oneWrite
      reserves := ((push (4 * once first) (5 * once first + once one) (16 * once first + once one)
        (once one)).and (when again (oneRead row))).and
          (when (s.record.names row == some .mixed) (turned callers s))
      record := s.record.names row
      facts := (if first then [.field row field] else []) ++ (if one then [.placed] else []) ++
        if again then [.again row true] else []
      wrote := [row]
      waits := [⟨row, field, value, stored callers s (row, field) != value, false⟩] }]
  | .hold row field value =>
    let born := seen callers s (.born row)
    let first := !seen callers s (.field row field)
    let logs := first && !born
    let one := logs && !seen callers s .chunked
    let new := !born && !seen callers s (.held row)
    let mixes := s.record.names row == some .mixed
    let settles := new && (mixes || s.record == .mixed)
    let wait : Wait := ⟨row, field, value, stored callers s (row, field) != value, true⟩
    let waits := (s.seats.wait wait).holds row
    let owed := owes callers s (.flush row)
    let flush := born && !s.own.nested && waits && !owed
    let cancels := !s.own.nested && owed && s.seats != .refused && !waits
    let again := unseen callers s row
    rowAsked s row (fetch callers s row) true ++ [{
      asks := oneWrite
      reserves := ((((push (4 * once logs + 2 * once one) (once logs + once one)
        (16 * once logs + once one) (once one)).and
          (when settles (oneRead row))).and
          (when flush ((oneRead row).and oneWrite))).and
          (when again (oneRead row))).and
          (when mixes (turned callers s))
      releases := when cancels ((oneRead row).and oneWrite)
      record := s.record.names row
      facts := (if first then [.field row field] else []) ++ (if one then [.chunked] else []) ++
        (if new then [.held row] else []) ++
        (if flush || cancels then [.flush row waits] else []) ++
        if again then [.again row true] else []
      wrote := [row]
      waits := [wait] }]
  | .patch row =>
    rowAsked s row (fetch callers s row) ++ { asks := oneWrite } :: rowPatch callers s row

/-- A nested call asked for, whose module plain Convex reads by its index range; one past its ranges
starts no call. What Embedded reads to load it is the call's own. A record that calls is mixed. -/
def turn (module : Nat) : Charge :=
  { scans := [.module module], reserves := turned callers s, record := some .mixed }

end

/-- The rows waiting, all fetched together, then patched in turn
(`packages/embedded/src/server/recorder.ts, Recorder`). It is tried once: a call one of whose rows
was refused is refused again with nothing more asked or spent. -/
def settle (limits : Limits) (callers : List Facts) (s : State) : State × Bool :=
  match s.seats with
  | .refused => (s, false)
  | .queued rows =>
    let (t, fetched) :=
      together limits { s with seats := .queued [] } (rows.flatMap fun w => fetch callers s w.1)
    let (t, seated) :=
      if fetched then
        charges limits t (rows.flatMap fun w =>
          if w.2.isEmpty then rowStood callers t w.1 else rowSeat callers t w.1 w.2)
      else (t, false)
    ({ t with seats := if seated then .queued [] else .refused }, seated)

/-- Where a call that threw stopped. -/
inductive Boundary where
  /-- Before anything was charged for it: its name, kind, placement, depth, arguments or limits. -/
  | start
  /-- Its caller's seats, past Convex's limit now or before, or the caller past the ranges it was
  handed. -/
  | caller
  /-- Its room, its module's load or its context, past a limit. -/
  | room
  /-- Its handler threw. -/
  | body
  /-- Its value past what Convex lets a function return: nothing is seated. -/
  | value
  /-- Its seats, past a limit in force. -/
  | seat
  /-- The rest of its answer, past a limit in force. -/
  | rest
  /-- All a record spent, where its handler caught what passed Convex's limit. -/
  | spent
deriving DecidableEq, Repr

inductive Outcome where
  | answered
  /-- It answered a value its validator refuses, or as a second page: its caller sees a throw, and
  what it did stays. -/
  | invalid
  | threw (at_ : Boundary)
  /-- The run ends with it, whatever a caller catches. -/
  | lost
deriving DecidableEq, Repr

/-- What a call's own arguments and value decide of it. -/
inductive Fate where
  | start | sound | value | carried | invalid
deriving DecidableEq, Repr

structure Call where
  /-- What it is handed of each metric, over what the application asked as it starts. -/
  handed : Metric → Option Nat := fun _ => none
  /-- Its module, the record's own function's by default. -/
  module : Nat := 0
  /-- What Embedded spends for it: loading its module, its context, and its answer past its seats. -/
  load : Amount := nothing
  context : Amount := nothing
  crossing : Amount := nothing
  fate : Fate := .sound
  caught : Bool := true

inductive Tree where
  | done
  | throw
  | lost
  | op : Op → (caught : Bool) → Tree → Tree
  | call : Call → (body rest : Tree) → Tree

structure End where
  outcome : Outcome
  state : State

/-- The limits a call runs under. -/
def Limits.within (limits : Limits) (c : Call) (from_ : Amount) : Limits :=
  { limits with handed := fun m =>
      match c.handed m, limits.handed m with
      | none, most => most
      | some a, none => some (from_ m + a)
      | some a, some most => some (min most (from_ m + a)) }

/-- A call that returned, checked in the deployment's order: its value, its seats, the rest of its
answer, what it carried and, once it joined, its validator. What it asked is not looked at again: one
that caught a refusal answers. -/
def close (limits : Limits) (callers : List Facts) (c : Call) (e : End) : End :=
  if e.outcome = .answered then
    if c.fate = .value then { e with outcome := .threw .value }
    else
      let (s, seated) := settle limits callers e.state
      if !seated then ⟨.threw .seat, s⟩
      else
        let (s, crossed) := charge limits s { spends := c.crossing }
        if !crossed then ⟨.threw .rest, s⟩
        else ⟨match c.fate with | .carried => .lost | .invalid => .invalid | _ => .answered, s⟩
  else e

/-- A call's own state on its caller's numbers. -/
def State.enter (s : State) : State :=
  { s with facts := {}, seats := .queued [], own := { nested := true } }

/-- What it takes to start a call, on its settled caller: room under Convex's limits for its
module's load and its context together, asked before either is spent. Neither is the application's,
so what it is handed counts from what was asked. -/
def Call.starts (c : Call) (limits : Limits) (settled : State × Bool) :
    State × Except Boundary Limits :=
  let (s, seated) := settled
  if c.fate = .start then (s, .error .start)
  else if !seated then (s, .error .caller)
  else if !limits.admit s { spends := c.load.and c.context } then (s, .error .room)
  else
    let s := s.pass { spends := c.load }
    (s.pass { spends := c.context }, .ok (limits.within c (s.asked.with s.scanned)))

def Call.settles (c : Call) (limits : Limits) (callers : List Facts) (s : State) : State × Bool :=
  if c.fate = .start then (s, true)
  else
    let (s, seated) := settle limits callers s
    if seated then charge limits s (turn callers s c.module) else (s, false)

/-- What an answered call wrote, its caller reads again and wrote too: one entry a row the call
wrote, nothing of the caller's walked. -/
def Own.join (own child : Own) : Own :=
  { own with
    knows := child.wrote.map (·, .gone) ++ own.knows
    wrote := child.wrote ++ own.wrote }

/-- A caller past a call that answered: its numbers went on from the caller's, and its facts go
before the caller's, which are neither read nor copied. -/
def State.join (s e : State) : State :=
  { e with
    facts := ⟨e.facts.list ++ s.facts.list, e.facts.stored ++ s.facts.stored⟩
    own := s.own.join e.own }

/-- A caller past a call that threw: as the call found it, but for what a throw does not restore. -/
def State.back (s e : State) : State :=
  { s with
    asked := fun m => if m.restored then s.asked m else e.asked m
    scanned := e.scanned
    spent := fun m => if m.restored then s.spent m else e.spent m
    read := e.read
    born := e.born }

/-- The meter: `callers` are the frames under the call's, innermost first, which it only asks. -/
def framed (limits : Limits) (callers : List Facts) (s : State) : Tree → End
  | .done => ⟨.answered, s⟩
  | .throw => ⟨.threw .body, s⟩
  | .lost => ⟨.lost, s⟩
  | .op o caught rest =>
    let (s, passed) := charges limits s (o.charges callers s)
    if passed || caught then framed limits callers s rest else ⟨.threw .body, s⟩
  | .call c body rest =>
    let settled := c.settles limits callers s
    let s := settled.1
    let e : End := match c.starts limits settled with
      | (t, .error at_) => ⟨.threw at_, t⟩
      | (t, .ok within) =>
        close within (s.facts :: callers) c (framed within (s.facts :: callers) t.enter body)
    match e.outcome with
    | .answered => framed limits callers (s.join e.state) rest
    | .invalid =>
      if c.caught then framed limits callers (s.join e.state) rest
      else ⟨.threw .body, s.join e.state⟩
    | .threw _ =>
      if c.caught then framed limits callers (s.back e.state) rest
      else ⟨.threw .body, s.back e.state⟩
    | .lost => ⟨.lost, s.back e.state⟩

/-- A record's run before it spent anything, its module read. -/
def State.first : State := { scanned := [.module 0], own := { nested := false } }

/-- A record's run, held to all it spent once its handler returned, before its push goes on. -/
def run (convex : Metric → Option Nat) (t : Tree) : End :=
  let limits : Limits := { handed := fun _ => none, convex }
  let e := framed limits [] .first t
  if e.outcome = .answered ∧ limits.hold e.state = false then { e with outcome := .threw .spent }
  else e

/-! ## What holds of every tree -/

def upto (metric : Metric) (most : Nat) : Metric → Option Nat := fun m =>
  if m = metric then some most else none

/-- Why there are two limits. A record inserts one row: its handler writes 1 document and its push 2
more. A call handed 1 write does it and the deployment answers, for the push comes after the call;
under a limit of 2 for the whole record the deployment refuses it. One number for the insert would be
at most 1 and past 2. -/
theorem both :
    let insert := Tree.op (.insert 1 1 false) false .done
    let call := Tree.call { handed := upto .documentsWritten 1, caught := false } insert .done
    (run (fun _ => none) call).outcome = .answered ∧
      (run (upto .documentsWritten 2) insert).outcome = .threw .body := by decide

/-- The facts of several calls as those of one. -/
def one (callers : List Facts) : Facts :=
  ⟨callers.flatMap (·.list), callers.flatMap (·.stored)⟩

theorem seen_one (callers : List Facts) (s : State) (a : Fact) :
    seen callers s a = (s.facts.list.contains a || (one callers).list.contains a) := by
  have each : callers.any (·.list.contains a) = (one callers).list.contains a := by
    simp only [one]
    induction callers with
    | nil => rfl
    | cons f rest ih => simp_all [List.any_cons, List.flatMap_cons]
  simp only [seen, each]

section
variable {a b : List Facts} (same : one a = one b)
include same

theorem seen_same (s : State) : seen a s = seen b s := by
  funext x; rw [seen_one, seen_one, same]

theorem stored_same (s : State) : stored a s = stored b s := by
  funext x
  have : a.flatMap (·.stored) = b.flatMap (·.stored) := congrArg Facts.stored same
  simp only [stored, this]

theorem owes_same (s : State) : owes a s = owes b s := by
  funext x
  have : a.flatMap (·.list) = b.flatMap (·.list) := congrArg Facts.list same
  simp only [owes, this]

theorem fetch_same (s : State) : fetch a s = fetch b s := by
  funext row; simp only [fetch, rowRead, owes_same same]

theorem turned_same (s : State) : turned a s = turned b s := by
  simp only [turned, seen_same same]

theorem charges_same (s : State) (o : Op) : o.charges a s = o.charges b s := by
  cases o <;> simp only [Op.charges, rowPatch, rowRead, unseen, seen_same same, stored_same same,
    owes_same same, fetch_same same, turned_same same] <;> rfl

theorem settle_same (limits : Limits) (s : State) : settle limits a s = settle limits b s := by
  simp only [settle, rowSeat, rowStood, rowRead, fetch_same same, owes_same same]; rfl

theorem settles_same (limits : Limits) (s : State) (c : Call) :
    c.settles limits a s = c.settles limits b s := by
  simp only [Call.settles, settle_same same, turn, turned_same same]

end

/-- A call asks its callers only for the facts they hold between them, so asking their frames is
having copied them, whatever the limits. -/
theorem framed_same (t : Tree) : ∀ limits a b s, one a = one b →
    framed limits a s t = framed limits b s t := by
  induction t with
  | done | throw | lost => intros; rfl
  | op o caught rest ih =>
    intro limits a b s same
    simp only [framed, charges_same same, ih limits a b _ same]
  | call c body rest ihb ihr =>
    intro limits a b s same
    have over (f : Facts) : one (f :: a) = one (f :: b) := by
      simp only [one, List.flatMap_cons, Facts.mk.injEq] at *; simp only [same, and_self]
    have closes (within : Limits) (f : Facts) (e : End) :
        close within (f :: a) c e = close within (f :: b) c e := by
      simp only [close, settle_same (over f)]
    simp only [framed, settles_same same, closes,
      fun within f s => ihb within (f :: a) (f :: b) s (over f), fun s => ihr limits a b s same]

theorem copied (t : Tree) (limits : Limits) (callers : List Facts) (s : State) :
    framed limits callers s t = framed limits [one callers] s t :=
  framed_same t limits _ _ s (by simp [one])

variable (limits : Limits) (callers : List Facts) (s : State) (c : Call) (body rest : Tree)

/-- How a call ends, from its caller settled. -/
def ended : End :=
  let settled := c.settles limits callers s
  match c.starts limits settled with
  | (t, .error at_) => ⟨.threw at_, t⟩
  | (t, .ok within) =>
    close within (settled.1.facts :: callers) c
      (framed within (settled.1.facts :: callers) t.enter body)

theorem framed_call :
    framed limits callers s (.call c body rest) =
      let e := ended limits callers s c body
      let s := (c.settles limits callers s).1
      match e.outcome with
      | .answered => framed limits callers (s.join e.state) rest
      | .invalid =>
        if c.caught then framed limits callers (s.join e.state) rest
        else ⟨.threw .body, s.join e.state⟩
      | .threw _ =>
        if c.caught then framed limits callers (s.back e.state) rest
        else ⟨.threw .body, s.back e.state⟩
      | .lost => ⟨.lost, s.back e.state⟩ := rfl

/-- A run that answers is within every limit, whatever its handler and its calls caught. -/
theorem completes (convex : Metric → Option Nat) (t : Tree)
    (answered : (run convex t).outcome = .answered) :
    Limits.hold { handed := fun _ => none, convex } (run convex t).state = true := by
  simp only [run] at *
  split at answered
  · simp at answered
  · next h => rw [ite_eq_right h]; simp_all

/-! ## What a call is handed is the application's -/

/-- What asks nothing of plain Convex is refused by no limit a call was handed. -/
theorem granted (c : Charge) (asks : c.asks = nothing) (scans : c.scans = []) :
    limits.grants s c = true := by
  simp only [Limits.grants, asks, scans, List.all_eq_true]
  intro m _; cases m <;> rfl

/-- The same limits, whatever calls were handed. -/
def Limits.freed (limits : Limits) (handed : Metric → Option Nat) : Limits := { limits with handed }

theorem charge_ours (handed : Metric → Option Nat) (c : Charge) (asks : c.asks = nothing)
    (scans : c.scans = []) : charge (limits.freed handed) s c = charge limits s c := by
  simp only [charge, granted _ _ c asks scans]; rfl

theorem charges_ours (handed : Metric → Option Nat) (cs : List Charge)
    (ours : ∀ c ∈ cs, c.asks = nothing ∧ c.scans = []) :
    ∀ s, charges (limits.freed handed) s cs = charges limits s cs := by
  induction cs with
  | nil => intro; rfl
  | cons c rest ih =>
    intro s
    have own := ours c List.mem_cons_self
    simp only [charges, charge_ours limits s handed c own.1 own.2,
      ih fun c mem => ours c (List.mem_cons_of_mem _ mem)]

theorem together_ours (handed : Metric → Option Nat) (cs : List Charge)
    (ours : ∀ c ∈ cs, c.asks = nothing ∧ c.scans = []) :
    ∀ s, together (limits.freed handed) s cs = together limits s cs := by
  induction cs with
  | nil => intro; rfl
  | cons c rest ih =>
    intro s
    have own := ours c List.mem_cons_self
    simp only [together, charge_ours limits s handed c own.1 own.2,
      ih fun c mem => ours c (List.mem_cons_of_mem _ mem)]

theorem fetch_ours (row : Nat) :
    ∀ c ∈ fetch callers s row, c.asks = nothing ∧ c.scans = [] := by
  intro c mem
  simp only [fetch, rowRead] at mem
  (repeat' split at mem) <;> simp only [List.mem_singleton, List.not_mem_nil] at mem <;>
    subst mem <;> exact ⟨rfl, rfl⟩

/-- So no limit a call was handed refuses its seats, nor its answer: one whose handler answered, a
refusal caught or not, is refused by its value and by Convex alone. -/
theorem settle_ours (handed : Metric → Option Nat) :
    settle (limits.freed handed) callers s = settle limits callers s := by
  simp only [settle]
  split
  · rfl
  · next rows _ =>
    have seats (t : State) : ∀ c ∈ rows.flatMap (fun w =>
        if w.2.isEmpty then rowStood callers t w.1 else rowSeat callers t w.1 w.2),
        c.asks = nothing ∧ c.scans = [] := by
      intro c mem
      obtain ⟨w, _, mem⟩ := List.mem_flatMap.1 mem
      split at mem
      · simp only [rowStood, rowRead] at mem
        split at mem <;> simp only [List.mem_singleton, List.not_mem_nil] at mem
        subst mem; exact ⟨rfl, rfl⟩
      · simp only [rowSeat, List.mem_cons, List.not_mem_nil, or_false] at mem
        rcases mem with rfl | rfl <;> exact ⟨rfl, rfl⟩
    have fetched : ∀ c ∈ rows.flatMap (fun w => fetch callers s w.1),
        c.asks = nothing ∧ c.scans = [] := by
      intro c mem
      obtain ⟨w, _, mem⟩ := List.mem_flatMap.1 mem
      exact fetch_ours _ _ _ _ mem
    simp only [together_ours limits handed _ fetched, charges_ours limits handed _ (seats _)]

theorem close_ours (handed : Metric → Option Nat) (e : End) :
    close (limits.freed handed) callers c e = close limits callers c e := by
  simp only [close, settle_ours, charge_ours limits _ handed { spends := c.crossing } rfl rfl]

/-! ## A refused seat is tried once -/

/-- Calls one after another, each caught. -/
def many : Nat → Call → Tree → Tree → Tree
  | 0, _, _, rest => rest
  | n + 1, c, body, rest => .call { c with caught := true } body (many n c body rest)

theorem back_self : s.back s = s := by
  obtain ⟨spent, _⟩ := s
  simp only [State.back, ite_self]

/-- Past a refused seat every call is refused before it starts, however many its handler catches and
however many rows and fields waited: nothing more is asked, spent or changed. -/
theorem tried_once (n : Nat) (refused : s.seats = .refused) :
    framed limits callers s (many n c body rest) = framed limits callers s rest := by
  induction n with
  | zero => rfl
  | succ n ih =>
    have settled : settle limits callers s = (s, false) := by simp only [settle, refused]
    simp only [many, framed, Call.settles, Call.starts, settled]
    by_cases start : c.fate = .start
    · simp only [start, ite_true, back_self]; exact ih
    · simp only [start, ite_false, Bool.false_eq_true, Bool.not_false, ite_true, back_self]
      exact ih

/-- Nor does the call answer. -/
theorem never_answers (e : End) (body : e.outcome = .answered) (refused : e.state.seats = .refused)
    (sound : c.fate ≠ .value) : close limits callers c e = ⟨.threw .seat, e.state⟩ := by
  have settled : settle limits callers e.state = (e.state, false) := by simp only [settle, refused]
  simp [close, body, sound, settled]

/-! ## What may fall -/

/-- Of every metric, what is spent and what that comes to with the push are at least what they
were. -/
def Rises (s t : State) : Prop := ∀ m, s.spent m ≤ t.spent m ∧ s.total m ≤ t.total m

theorem Rises.refl (s : State) : Rises s s := fun _ => ⟨Nat.le_refl _, Nat.le_refl _⟩

theorem Rises.trans {s t u : State} (a : Rises s t) (b : Rises t u) : Rises s u :=
  fun m => ⟨Nat.le_trans (a m).1 (b m).1, Nat.le_trans (a m).2 (b m).2⟩

/-- A charge gives back no more than it spends. -/
def Charge.fair (c : Charge) : Prop := ∀ m, c.releases m ≤ c.spends m

theorem charge_rises (c : Charge) (fair : c.fair) : Rises s (charge limits s c).1 := by
  intro m
  have := fair m
  simp only [charge]
  split <;> simp only [State.pass, State.refuse, State.total, Amount.and] <;>
    (repeat' split) <;> omega

theorem charges_rise (cs : List Charge) (fair : ∀ c ∈ cs, c.fair) :
    ∀ s : State, Rises s (charges limits s cs).1 := by
  induction cs with
  | nil => intro s; exact .refl s
  | cons c rest ih =>
    intro s
    have first := charge_rises limits s c (fair c List.mem_cons_self)
    simp only [charges]
    split
    · exact first.trans (ih (fun c m => fair c (List.mem_cons_of_mem _ m)) _)
    · exact first

theorem together_rises (cs : List Charge) (fair : ∀ c ∈ cs, c.fair) :
    ∀ s : State, Rises s (together limits s cs).1 := by
  induction cs with
  | nil => intro s; exact .refl s
  | cons c rest ih =>
    intro s
    exact (charge_rises limits s c (fair c List.mem_cons_self)).trans
      (ih (fun c m => fair c (List.mem_cons_of_mem _ m)) _)

theorem when_le (b : Bool) (a : Amount) (m : Metric) : when b a m ≤ a m := by
  simp only [when]; split
  · exact Nat.le_refl _
  · exact Nat.zero_le _

theorem fetch_fair (row : Nat) : ∀ c ∈ fetch callers s row, c.fair := by
  intro c mem m
  simp only [fetch, rowRead] at mem
  (repeat' split at mem) <;> simp only [List.mem_singleton, List.not_mem_nil] at mem <;>
    subst mem <;> first | exact when_le _ _ _ | exact Nat.zero_le _

theorem rowPatch_fair (row : Nat) : ∀ c ∈ rowPatch callers s row, c.fair := by
  intro c mem m
  simp only [rowPatch, List.mem_cons, List.not_mem_nil, or_false] at mem
  rcases mem with rfl | rfl <;> exact Nat.zero_le _

theorem rowSeat_fair (row : Nat) (left : List (Nat × Nat × Bool)) :
    ∀ c ∈ rowSeat callers s row left, c.fair := by
  intro c mem m
  simp only [rowSeat, List.mem_cons, List.not_mem_nil, or_false] at mem
  rcases mem with rfl | rfl <;> exact when_le _ _ _

theorem spends_fair (job : Nat) (all : List Amount) :
    ∀ turn, ∀ c ∈ spends job turn all, c.fair := by
  induction all with
  | nil => intro _ c mem; simp only [spends, List.not_mem_nil] at mem
  | cons a rest ih =>
    intro turn c mem
    simp only [spends] at mem
    split at mem <;> rcases List.mem_cons.1 mem with rfl | mem
    · intro; exact Nat.zero_le _
    · exact ih _ c mem
    · intro; exact Nat.zero_le _
    · exact ih _ c mem

theorem asking_fair (row : Nat) (cs : List Charge) (later : Bool) (fair : ∀ c ∈ cs, c.fair) :
    ∀ c ∈ rowAsked s row cs later, c.fair := by
  intro c mem
  cases cs with
  | nil => simp only [rowAsked, List.headD, List.tail, List.mem_singleton] at mem
           subst mem; intro; exact Nat.zero_le _
  | cons one rest =>
    simp only [rowAsked, List.headD, List.tail, List.mem_cons] at mem
    rcases mem with rfl | mem
    · exact fair one List.mem_cons_self
    · exact fair c (List.mem_cons_of_mem _ mem)

/-- An act but a hold gives back no more than it spends. -/
theorem op_fair (o : Op) (other : ∀ row field value, o ≠ .hold row field value) :
    ∀ c ∈ o.charges callers s, c.fair := by
  intro c mem
  cases o <;> simp only [Op.charges, List.mem_append] at mem
  case patch =>
    rcases mem with mem | mem
    · exact asking_fair _ _ _ _ (fetch_fair _ _ _) _ mem
    · rcases List.mem_cons.1 mem with rfl | mem
      · intro; exact Nat.zero_le _
      · exact rowPatch_fair _ _ _ _ mem
  case hold => exact absurd rfl (other _ _ _)
  case place =>
    rcases mem with mem | mem
    · exact asking_fair _ _ _ _ (fetch_fair _ _ _) _ mem
    · simp only [List.mem_singleton] at mem; subst mem; intro; exact Nat.zero_le _
  case spend => exact spends_fair _ _ _ c mem
  case name => exact fetch_fair _ _ _ c mem
  case get =>
    refine asking_fair _ _ _ _ (fun c mem => ?_) c mem
    split at mem
    · simp only [List.not_mem_nil] at mem
    · simp only [List.mem_singleton] at mem; subst mem; intro; exact when_le _ _ _
  all_goals
    (repeat' split at mem) <;> simp only [List.mem_singleton, List.not_mem_nil] at mem <;>
      subst mem <;> intro <;> exact Nat.zero_le _

theorem settle_rises : Rises s (settle limits callers s).1 := by
  simp only [settle]
  split
  · exact .refl _
  · next rows _ =>
    have fetched : Rises s (together limits { s with seats := .queued [] }
        (rows.flatMap fun w => fetch callers s w.1)).1 :=
      together_rises limits _ (by
        intro c mem
        obtain ⟨w, _, mem⟩ := List.mem_flatMap.1 mem
        exact fetch_fair _ _ _ _ mem) { s with seats := .queued [] }
    split
    · refine fetched.trans (charges_rise limits _ ?_ _)
      intro c mem
      obtain ⟨w, _, mem⟩ := List.mem_flatMap.1 mem
      split at mem
      · simp only [rowStood] at mem
        split at mem <;> simp only [List.mem_singleton, List.not_mem_nil] at mem
        subst mem; intro; exact when_le _ _ _
      · exact rowSeat_fair _ _ _ _ _ mem
    · exact fetched

theorem settles_rises : Rises s (c.settles limits callers s).1 := by
  have settled := settle_rises limits callers s
  have turned := settled.trans (charge_rises limits _ (turn callers (settle limits callers s).1 c.module)
    fun _ => Nat.zero_le _)
  simp only [Call.settles]
  (repeat' split) <;> first | exact .refl _ | exact turned | exact settled

theorem spends_rises (a : Amount) : Rises s (charge limits s { spends := a }).1 :=
  charge_rises limits s _ fun _ => Nat.zero_le _

theorem pass_rises (a : Amount) : Rises s (s.pass { spends := a }) := by
  intro m; simp only [State.pass, State.total, Amount.and, nothing]; omega

theorem close_rises (e : End) : Rises e.state (close limits callers c e).state := by
  have settled := settle_rises limits callers e.state
  have crossed := settled.trans (spends_rises limits _ c.crossing)
  simp only [close]
  (repeat' split) <;> first | exact .refl _ | exact settled | exact crossed

theorem starts_rises (settled : State × Bool) : Rises settled.1 (c.starts limits settled).1 := by
  simp only [Call.starts]
  (repeat' split) <;>
    first | exact .refl _ | exact (pass_rises _ c.load).trans (pass_rises _ c.context)

theorem ended_rises (rises : ∀ limits callers s, s.own.nested = true →
      Rises s (framed limits callers s body).state) :
    Rises (c.settles limits callers s).1 (ended limits callers s c body).state := by
  have started := starts_rises limits c (c.settles limits callers s)
  simp only [ended]
  split
  · next h => rw [h] at started; exact started
  · next h =>
    rw [h] at started
    exact started.trans (.trans (rises _ _ (State.enter _) rfl) (close_rises _ _ _ _))

/-- As `Rises`, but that the total may be less by up to `gives`. -/
def Falls (gives : Amount) (s t : State) : Prop :=
  ∀ m, s.spent m ≤ t.spent m ∧ s.total m ≤ t.total m + gives m

theorem Rises.falls {s t : State} (rose : Rises s t) (gives : Amount) : Falls gives s t :=
  fun m => ⟨(rose m).1, Nat.le_trans (rose m).2 (Nat.le_add_right ..)⟩

theorem Falls.trans {a b : Amount} {s t u : State} (one : Falls a s t) (two : Falls b t u) :
    Falls (a.and b) s u := fun m => by
  have := one m; have := two m; simp only [Amount.and]; omega

/-- What an act may give back past what it spends: the flush a held value cancels, which only the
record's own function owes. -/
def Op.cancels (nested : Bool) : Op → Amount
  | .hold row _ _ => when (!nested) ((oneRead row).and oneWrite)
  | _ => nothing

/-- And what a function's own acts may, none of its calls' among them. -/
def Tree.cancels (nested : Bool) : Tree → Amount
  | .done | .throw | .lost => nothing
  | .op o _ rest => (o.cancels nested).and (rest.cancels nested)
  | .call _ _ rest => rest.cancels nested

/-- A nested call's acts cancel nothing. -/
theorem cancels_none : ∀ t : Tree, t.cancels true = nothing := by
  intro t
  induction t with
  | done | throw | lost => rfl
  | op o _ rest ih =>
    funext m; cases o <;> simp [Tree.cancels, Op.cancels, ih, Amount.and, nothing, when]
  | call _ _ rest _ ih => exact ih

theorem last_falls (gives : Amount) (c : Charge) (cancels : ∀ m, c.releases m ≤ gives m)
    (cs : List Charge) (fair : ∀ c ∈ cs, c.fair) :
    ∀ s : State, Falls gives s (charges limits s (cs ++ [c])).1 := by
  induction cs with
  | nil =>
    intro s m
    have := cancels m
    simp only [List.nil_append, charges, charge]
    split <;> simp only [State.pass, State.refuse, State.total, Amount.and, ite_true, ite_false,
      Bool.false_eq_true] <;> (repeat' split) <;> omega
  | cons first rest ih =>
    intro s m
    have one := charge_rises limits s first (fair first List.mem_cons_self) m
    simp only [List.cons_append, charges]
    split
    · have := ih (fun c mem => fair c (List.mem_cons_of_mem _ mem)) (charge limits s first).1 m
      omega
    · dsimp only; omega

theorem op_falls (o : Op) :
    Falls (o.cancels s.own.nested) s (charges limits s (o.charges callers s)).1 := by
  by_cases held : ∃ row field value, o = .hold row field value
  · obtain ⟨row, field, value, rfl⟩ := held
    refine last_falls limits _ _ ?_ _ (asking_fair s row _ true (fetch_fair callers s row)) s
    intro m
    simp only [Op.cancels, when]
    cases s.own.nested <;> simp <;> split <;> simp [nothing]
  · exact (charges_rise limits _
      (op_fair callers s o fun row field value same => held ⟨row, field, value, same⟩) s).falls _

theorem charge_own (c : Charge) : (charge limits s c).1.own.nested = s.own.nested := by
  simp only [charge]; split <;> rfl

theorem charges_own (cs : List Charge) : ∀ s : State,
    (charges limits s cs).1.own.nested = s.own.nested := by
  induction cs with
  | nil => intro; rfl
  | cons c rest ih =>
    intro s; simp only [charges]; split
    · exact (ih _).trans (charge_own ..)
    · exact charge_own ..

theorem together_own (cs : List Charge) : ∀ s : State,
    (together limits s cs).1.own.nested = s.own.nested := by
  induction cs with
  | nil => intro; rfl
  | cons c rest ih => intro s; exact (ih _).trans (charge_own ..)

theorem settles_own : (c.settles limits callers s).1.own.nested = s.own.nested := by
  have settled : (settle limits callers s).1.own.nested = s.own.nested := by
    simp only [settle]
    split
    · rfl
    · split
      · exact (charges_own ..).trans (together_own limits _ _)
      · exact together_own limits _ _
  simp only [Call.settles]
  (repeat' split) <;> first | rfl | exact (charge_own ..).trans settled | exact settled

/-- What a call spent never falls, whatever it and its own calls do, refuse, throw or catch, but for
the index ranges a wider one merges, which are kept beside it. That with what the push still owes
falls by no more than the flushes its own holds may cancel. -/
theorem falls (t : Tree) : ∀ limits callers s,
    Falls (t.cancels s.own.nested) s (framed limits callers s t).state := by
  induction t with
  | done | throw | lost => intros; exact (Rises.refl _).falls _
  | op o caught rest ih =>
    intro limits callers s
    have one := op_falls limits callers s o
    have next := ih limits callers (charges limits s (o.charges callers s)).1
    rw [charges_own] at next
    simp only [framed, Tree.cancels]
    split
    · exact one.trans next
    · intro m; have := one m; simp only [Amount.and]; omega
  | call c body rest ihb ihr =>
    intro limits callers s
    have within : ∀ limits callers s, s.own.nested = true →
        Rises s (framed limits callers s body).state := by
      intro limits callers s nested m
      have := ihb limits callers s m
      rw [nested, cancels_none] at this
      simpa [nothing] using this
    have ran := ended_rises limits callers s c body within
    have settled := settles_rises limits callers s c
    have own := settles_own limits callers s c
    have joined : Rises s ((c.settles limits callers s).1.join
        (ended limits callers s c body).state) := settled.trans ran
    have back : Rises s ((c.settles limits callers s).1.back
        (ended limits callers s c body).state) := by
      refine settled.trans fun m => ?_
      have r := ran m
      simp only [State.back, State.total] at *
      split <;> omega
    have after (t : State) (rose : Rises s t) (same : t.own.nested = s.own.nested) :
        Falls (rest.cancels s.own.nested) s (framed limits callers t rest).state := by
      intro m
      have one := rose m
      have next := ihr limits callers t m
      rw [same] at next
      omega
    rw [framed_call]
    dsimp only [Tree.cancels]
    (repeat' split) <;>
      first
        | exact joined.falls _
        | exact back.falls _
        | exact after _ joined own
        | exact after _ back own

/-- So nothing falls in a nested call but index ranges, and any other limit of Convex's, once past in
it, stays past. -/
theorem rises (t : Tree) (nested : s.own.nested = true) :
    Rises s (framed limits callers s t).state := by
  intro m
  have := falls t limits callers s m
  rw [nested, cancels_none] at this
  simpa [nothing] using this

/-! ## What a run costs -/

/-- What settling a row takes: its fetch, with the entry and the fact it asks, the fact and the entry
its patch asks, its two charges, and each field's value put. -/
def Seats.work : Seats → Nat
  | .queued rows => (rows.map fun w => 7 + w.2.length).sum
  | .refused => 0

/-- The charges made, the one refused among them. -/
def tried (limits : Limits) (s : State) : List Charge → Nat
  | [] => 0
  | c :: rest =>
    let (s, passed) := charge limits s c
    1 + if passed then tried limits s rest else 0

/-- The entries, index ranges and facts an act looks up, a fact once a frame. -/
def Op.asks : Op → Nat
  | .spend _ _ | .scan _ => 1
  | .sit _ => 2
  | .name _ => 2
  | .get _ | .insert _ _ _ | .fence _ => 3
  | .patch _ => 7
  | .place _ _ _ => 8
  | .hold _ _ _ => 12

/-- What a frame holds, and what waits: all a join may put in its caller's. -/
def State.size (s : State) : Nat :=
  s.facts.list.length + s.facts.stored.length + s.own.wrote.length + s.seats.work

/-- A settling: one look at the seats, and every row's, were none refused. -/
def settleCost (s : State) : Nat := 1 + s.seats.work

/-- A call's cost past its body: its own settling as it returned, and its join. -/
def closeCost (limits : Limits) (callers : List Facts) (c : Call) (e : End) : Nat :=
  (if e.outcome = .answered ∧ c.fate ≠ .value then settleCost e.state else 0) *
      (callers.length + 1) +
    match (close limits callers c e).outcome with
    | .answered | .invalid => (close limits callers c e).state.size
    | _ => 0

/-- What a run does besides its handlers' own work: every charge made and every lookup in every
frame, those of refused acts, seats and calls among them, and every fact a join moves. A call's own
are six: the fact and the charge that turn its caller mixed, its room, its load, its context and its
answer. -/
def cost (limits : Limits) (callers : List Facts) (s : State) : Tree → Nat
  | .done | .throw | .lost => 0
  | .op o caught rest =>
    let (t, passed) := charges limits s (o.charges callers s)
    (o.asks + tried limits s (o.charges callers s)) * (callers.length + 1) +
      if passed || caught then cost limits callers t rest else 0
  | .call c body rest =>
    let settled := c.settles limits callers s
    let e := ended limits callers s c body
    let above := settled.1.facts :: callers
    6 + (if c.fate = .start then 0 else settleCost s) * (callers.length + 1) +
      (match c.starts limits settled with
        | (_, .error _) => 0
        | (t, .ok within) =>
          cost within above t.enter body +
            closeCost within above c (framed within above t.enter body)) +
      match e.outcome with
      | .answered => cost limits callers (settled.1.join e.state) rest
      | .invalid => if c.caught then cost limits callers (settled.1.join e.state) rest else 0
      | .threw _ => if c.caught then cost limits callers (settled.1.back e.state) rest else 0
      | .lost => 0

/-- An act of N charges is N, and every act and call is one more. -/
def Op.size : Op → Nat
  | .spend all _ => 1 + all.length
  | _ => 1

def Tree.size : Tree → Nat
  | .done | .throw | .lost => 0
  | .op o _ rest => o.size + rest.size
  | .call _ body rest => 1 + body.size + rest.size

/-- The calls a tree is deep, at most 7 under a record's run (nested.yaml, Depth). -/
def Tree.depth : Tree → Nat
  | .done | .throw | .lost => 0
  | .op _ _ rest => rest.depth
  | .call _ body rest => max (body.depth + 1) rest.depth

/-- The most a charge adds to its frame, what waits among it. -/
def Charge.adds (c : Charge) : Nat :=
  c.facts.length + c.stored.length + c.wrote.length + 7 * c.later.length + 8 * c.waits.length

def Charge.queued (c : Charge) : Nat := 7 * c.later.length + 8 * c.waits.length

theorem tried_le (cs : List Charge) : ∀ s : State, tried limits s cs ≤ cs.length := by
  induction cs with
  | nil => intro; exact Nat.le_refl _
  | cons c rest ih =>
    intro s
    have := ih (charge limits s c).1
    simp only [tried, List.length_cons]
    split <;> omega

theorem queue_work (w : Wait) : ∀ rows,
    (Seats.queued (queue w rows)).work ≤ (Seats.queued rows).work + 8 := by
  intro rows
  induction rows with
  | nil => cases h : w.differs <;> simp [queue, Seats.work, h]
  | cons one rest ih =>
    obtain ⟨r, fs⟩ := one
    have := List.length_filter_le (fun x : Nat × Nat × Bool => x.1 != w.field) fs
    simp only [queue, Seats.work] at *
    split
    · cases h : w.differs <;> simp <;> omega
    · simp only [List.map_cons, List.sum_cons]; omega

theorem waits_work (ws : List Wait) : ∀ seats : Seats,
    (ws.foldl .wait seats).work ≤ seats.work + 8 * ws.length := by
  induction ws with
  | nil => intro; exact Nat.le_refl _
  | cons w rest ih =>
    intro seats
    have next := ih (seats.wait w)
    have one : (seats.wait w).work ≤ seats.work + 8 := by
      cases seats
      · exact queue_work ..
      · exact Nat.zero_le _
    simp only [List.foldl_cons, List.length_cons]; omega

theorem asks_work (rows : List Nat) : ∀ seats : Seats,
    (rows.foldl .ask seats).work ≤ seats.work + 7 * rows.length := by
  induction rows with
  | nil => intro; exact Nat.le_refl _
  | cons row rest ih =>
    intro seats
    have next := ih (seats.ask row)
    have one : (seats.ask row).work ≤ seats.work + 7 := by
      cases seats with
      | refused => exact Nat.zero_le _
      | queued rows => simp only [Seats.ask]; split <;> simp [Seats.work]
    simp only [List.foldl_cons, List.length_cons]; omega

theorem charge_adds (c : Charge) :
    (charge limits s c).1.seats.work ≤ s.seats.work + c.queued ∧
      (charge limits s c).1.size ≤ s.size + c.adds := by
  have := waits_work c.waits (c.later.foldl .ask s.seats)
  have := asks_work c.later s.seats
  simp only [charge, Charge.queued, Charge.adds]
  split
  · simp only [State.pass, State.size, List.length_append]; omega
  · simp only [State.refuse, State.size]; omega

theorem charges_adds (cs : List Charge) : ∀ s : State,
    (charges limits s cs).1.seats.work ≤ s.seats.work + (cs.map Charge.queued).sum ∧
      (charges limits s cs).1.size ≤ s.size + (cs.map Charge.adds).sum := by
  induction cs with
  | nil => intro; exact ⟨Nat.le_refl _, Nat.le_refl _⟩
  | cons c rest ih =>
    intro s
    have one := charge_adds limits s c
    have := ih (charge limits s c).1
    simp only [charges, List.map_cons, List.sum_cons]
    split
    · omega
    · dsimp only; omega

theorem together_adds (cs : List Charge) : ∀ s : State,
    (together limits s cs).1.size ≤ s.size + (cs.map Charge.adds).sum := by
  induction cs with
  | nil => intro; exact Nat.le_refl _
  | cons c rest ih =>
    intro s
    have one := (charge_adds limits s c).2
    have := ih (charge limits s c).1
    simp only [together, List.map_cons, List.sum_cons]; omega

theorem fetch_adds (row : Nat) : (fetch callers s row).length ≤ 1 ∧
    ((fetch callers s row).map Charge.queued).sum = 0 ∧
      ((fetch callers s row).map Charge.adds).sum ≤ 1 := by
  simp only [fetch, rowRead]
  (repeat' split) <;> simp [Charge.queued, Charge.adds]

theorem asking_adds (row : Nat) (cs : List Charge) (later : Bool) (few : cs.length ≤ 1) :
    (rowAsked s row cs later).length = 1 ∧
      ((rowAsked s row cs later).map Charge.queued).sum ≤ (cs.map Charge.queued).sum + 7 ∧
      ((rowAsked s row cs later).map Charge.adds).sum ≤ (cs.map Charge.adds).sum + 7 := by
  match cs, few with
  | [], _ => simp only [rowAsked]; split <;> simp [Charge.queued, Charge.adds]
  | [_], _ => simp only [rowAsked]; split <;> simp [Charge.queued, Charge.adds] <;> omega
  | _ :: _ :: _, few => simp at few

theorem rowPatch_adds (row : Nat) :
    ((rowPatch callers s row).map Charge.queued).sum = 0 ∧
      ((rowPatch callers s row).map Charge.adds).sum ≤ 2 := by
  simp only [rowPatch]
  split <;> simp [Charge.queued, Charge.adds]

theorem rowSeat_adds (row : Nat) (left : List (Nat × Nat × Bool)) :
    ((rowSeat callers s row left).map Charge.adds).sum ≤ 2 + left.length := by
  simp only [rowSeat]
  split <;> simp [Charge.adds] <;> omega

theorem spends_adds (job : Nat) (all : List Amount) :
    ∀ turn, (spends job turn all).length = all.length ∧
      ((spends job turn all).map Charge.queued).sum = 0 ∧
        ((spends job turn all).map Charge.adds).sum = 0 := by
  induction all with
  | nil => intro; exact ⟨rfl, rfl, rfl⟩
  | cons a rest ih =>
    intro turn
    simp only [spends]
    split
    · have := ih turn; simp [Charge.queued, Charge.adds] at *; omega
    · have := ih nothing; simp [Charge.queued, Charge.adds] at *; omega

theorem some_le {α : Type} (b : Bool) (a : α) : (if b = true then [a] else []).length ≤ 1 := by
  split <;> simp

theorem op_adds (o : Op) :
    o.asks + tried limits s (o.charges callers s) ≤ 14 * o.size ∧
      (charges limits s (o.charges callers s)).1.seats.work ≤ s.seats.work + 15 ∧
      (charges limits s (o.charges callers s)).1.size ≤ s.size + 22 := by
  have asked := tried_le limits (o.charges callers s) s
  have added := charges_adds limits (o.charges callers s) s
  have some : (o.charges callers s).length ≤ 3 + o.size ∧
      ((o.charges callers s).map Charge.queued).sum ≤ 15 ∧
      ((o.charges callers s).map Charge.adds).sum ≤ 22 := by
    cases o
    case spend all job =>
      have := spends_adds job all (turned callers s)
      simp only [Op.charges, Op.size]
      omega
    case place row field value =>
      have := fetch_adds callers s row
      have := asking_adds s row _ true (fetch_adds callers s row).1
      simp only [Op.charges, List.map_append, List.sum_append, List.length_append, Op.size,
        List.map_cons, List.map_nil, List.sum_cons, List.sum_nil, Charge.adds, Charge.queued,
        List.length_cons, List.length_nil] at *
      have a := some_le (!seen callers s (.field row field)) (Fact.field row field)
      have b := some_le (!seen callers s (.field row field) && !seen callers s .placed) Fact.placed
      have c := some_le (unseen callers s row) (Fact.again row true)
      omega
    case hold row field value =>
      have := fetch_adds callers s row
      have := asking_adds s row _ true (fetch_adds callers s row).1
      simp only [Op.charges, List.map_append, List.sum_append, List.length_append, Op.size,
        List.map_cons, List.map_nil, List.sum_cons, List.sum_nil, Charge.adds, Charge.queued,
        List.length_cons, List.length_nil] at *
      refine ⟨by omega, by omega, ?_⟩
      (repeat' split) <;> simp only [List.length_cons, List.length_nil] <;> omega
    case patch row =>
      have := fetch_adds callers s row
      have := asking_adds s row _ false (fetch_adds callers s row).1
      have := rowPatch_adds callers s row
      have two : (rowPatch callers s row).length = 2 := rfl
      have none : Charge.queued { asks := oneWrite } = 0 ∧ Charge.adds { asks := oneWrite } = 0 :=
        ⟨rfl, rfl⟩
      simp only [Op.charges, List.map_append, List.sum_append, List.length_append, Op.size,
        List.map_cons, List.sum_cons, List.length_cons] at *
      omega
    case insert row pre filed =>
      simp only [Op.charges, Op.size]
      (repeat' split) <;> simp [Charge.adds, Charge.queued]
    case name row =>
      have := fetch_adds callers s row
      simp only [Op.charges, Op.size]; omega
    case get row =>
      simp only [Op.charges, rowRead, Op.size, rowAsked]
      (repeat' split) <;> simp [Charge.adds, Charge.queued]
    all_goals
      simp only [Op.charges, Op.size]
      (repeat' split) <;> simp [Charge.adds, Charge.queued]
  have asks : o.asks ≤ 12 := by cases o <;> simp [Op.asks]
  have size : 1 ≤ o.size := by cases o <;> simp [Op.size]
  have few : o.asks + (o.charges callers s).length ≤ 14 * o.size := by
    cases o
    case spend all job =>
      have := (spends_adds job all (turned callers s)).1
      simp only [Op.charges, Op.asks, Op.size]; omega
    case place row field value | hold row field value =>
      have := (asking_adds s row _ true (fetch_adds callers s row).1).1
      simp only [Op.charges, Op.asks, Op.size, List.length_append, List.length_cons,
        List.length_nil]; omega
    case patch row =>
      have := (asking_adds s row _ false (fetch_adds callers s row).1).1
      have two : (rowPatch callers s row).length = 2 := rfl
      simp only [Op.charges, Op.asks, Op.size, List.length_append, List.length_cons]; omega
    all_goals simp only [Op.asks, Op.size] at *; omega
  omega

theorem settle_adds :
    (settle limits callers s).1.seats.work = 0 ∧ (settle limits callers s).1.size ≤ s.size := by
  simp only [settle]
  split
  · next refused => simp [refused, Seats.work]
  · next rows waiting =>
    refine ⟨by split <;> split <;> rfl, ?_⟩
    have fetches : ∀ rows : List (Nat × List (Nat × Nat × Bool)),
        ((rows.flatMap fun w => fetch callers s w.1).map Charge.adds).sum ≤ rows.length := by
      intro rows
      induction rows with
      | nil => exact Nat.le_refl _
      | cons w rest ih =>
        have := (fetch_adds callers s w.1).2.2
        simp only [List.flatMap_cons, List.map_append, List.sum_append, List.length_cons]; omega
    have seats (t : State) : ∀ rows : List (Nat × List (Nat × Nat × Bool)),
        ((rows.flatMap fun w =>
          if w.2.isEmpty then rowStood callers t w.1 else rowSeat callers t w.1 w.2).map
          Charge.adds).sum + rows.length ≤ (rows.map fun w => 7 + w.2.length).sum := by
      intro rows
      induction rows with
      | nil => exact Nat.le_refl _
      | cons w rest ih =>
        have := rowSeat_adds callers t w.1 w.2
        simp only [List.flatMap_cons, List.map_append, List.sum_append, List.map_cons,
          List.sum_cons, List.length_cons]
        split
        · have : ((rowStood callers t w.1).map Charge.adds).sum ≤ 1 := by
            simp only [rowStood, rowRead]
            (repeat' split) <;> simp [Charge.adds]
          omega
        · omega
    have fetched := together_adds limits (rows.flatMap fun w => fetch callers s w.1)
      { s with seats := .queued [] }
    have few := fetches rows
    have seated := (charges_adds limits (rows.flatMap fun w =>
      if w.2.isEmpty then rowStood callers (together limits { s with seats := .queued [] }
        (rows.flatMap fun w => fetch callers s w.1)).1 w.1
      else rowSeat callers (together limits { s with seats := .queued [] }
        (rows.flatMap fun w => fetch callers s w.1)).1 w.1 w.2) (together limits
          { s with seats := .queued [] } (rows.flatMap fun w => fetch callers s w.1)).1).2
    have := seats (together limits { s with seats := .queued [] }
      (rows.flatMap fun w => fetch callers s w.1)).1 rows
    have start : State.size { s with seats := .queued [] } +
        (rows.map fun w => 7 + w.2.length).sum = s.size := by
      simp [State.size, waiting, Seats.work]
    have lose (t : State) (b : Bool) :
        State.size { t with seats := if b then .queued [] else .refused } ≤ t.size := by
      cases b <;> simp [State.size, Seats.work]
    split
    · refine Nat.le_trans (lose _ _) ?_
      omega
    · refine Nat.le_trans (lose _ _) ?_
      dsimp only; omega

theorem settles_adds :
    (if c.fate = .start then 0 else settleCost s) + (c.settles limits callers s).1.seats.work ≤
        1 + s.seats.work ∧
      (c.settles limits callers s).1.size ≤ s.size := by
  simp only [Call.settles, settleCost]
  split
  · dsimp only; omega
  · have := settle_adds limits callers s
    have turned := charge_adds limits (settle limits callers s).1
      (turn callers (settle limits callers s).1 c.module)
    have none : Charge.queued (turn callers (settle limits callers s).1 c.module) = 0 ∧
      Charge.adds (turn callers (settle limits callers s).1 c.module) = 0 := ⟨rfl, rfl⟩
    split <;> (try dsimp only) <;> omega

theorem close_adds (e : End) :
    (if e.outcome = .answered ∧ c.fate ≠ .value then settleCost e.state else 0) +
        (close limits callers c e).state.seats.work ≤ 1 + e.state.seats.work ∧
      (close limits callers c e).state.size ≤ e.state.size := by
  have settled := settle_adds limits callers e.state
  have crossed := charge_adds limits (settle limits callers e.state).1 { spends := c.crossing }
  have none : Charge.queued { spends := c.crossing } = 0 ∧
    Charge.adds { spends := c.crossing } = 0 := ⟨rfl, rfl⟩
  by_cases answered : e.outcome = .answered <;> by_cases value : c.fate = .value <;>
    simp only [close, answered, value, settleCost, ne_eq, not_true, not_false_eq_true, and_true,
      and_false, ite_true, ite_false] <;>
    (repeat' split) <;> (try dsimp only) <;> constructor <;> omega

/-- What a call starts holds nothing of its caller's. -/
theorem enter_size : s.enter.size = 0 ∧ s.enter.seats.work = 0 := ⟨rfl, rfl⟩

theorem join_size (e : State) :
    (s.join e).size ≤ s.size + e.size ∧ (s.join e).seats.work = e.seats.work := by
  simp only [State.join, State.size, Own.join, List.length_append, and_true]; omega

theorem back_size (e : State) :
    (s.back e).size = s.size ∧ (s.back e).seats.work = s.seats.work := ⟨rfl, rfl⟩

theorem ended_ok (t : State) (within : Limits)
    (ok : c.starts limits (c.settles limits callers s) = (t, .ok within)) :
    ended limits callers s c body =
      close within ((c.settles limits callers s).1.facts :: callers) c
        (framed within ((c.settles limits callers s).1.facts :: callers) t.enter body) := by
  simp only [ended, ok]

theorem ended_error (t : State) (at_ : Boundary)
    (error : c.starts limits (c.settles limits callers s) = (t, .error at_)) :
    ended limits callers s c body = ⟨.threw at_, t⟩ := by simp only [ended, error]

/-- A frame holds what its call and those that joined it did, never what a caller did. -/
theorem holds_le (t : Tree) : ∀ limits callers s,
    (framed limits callers s t).state.size ≤ s.size + 22 * t.size := by
  induction t with
  | done | throw | lost => intros; exact Nat.le_refl _
  | op o caught rest ih =>
    intro limits callers s
    have one := (op_adds limits callers s o).2.2
    have size : 1 ≤ o.size := by cases o <;> simp [Op.size]
    simp only [framed, Tree.size]
    split
    · refine Nat.le_trans (ih ..) ?_
      omega
    · dsimp only; omega
  | call c body rest ihb ihr =>
    intro limits callers s
    have start := (settles_adds limits callers s c).2
    rw [framed_call]
    cases ok : c.starts limits (c.settles limits callers s) with
    | mk t starts =>
      cases starts with
      | error at_ =>
        simp only [ended_error _ _ _ _ _ _ _ ok, Tree.size]
        split
        · refine Nat.le_trans (ihr ..) ?_
          simp only [back_size]; omega
        · simp only [back_size]; omega
      | ok within =>
        have call : (ended limits callers s c body).state.size ≤ 22 * body.size := by
          rw [ended_ok _ _ _ _ _ _ _ ok]
          refine Nat.le_trans (close_adds ..).2 (Nat.le_trans (ihb ..) ?_)
          simp only [enter_size]; omega
        have joined := (join_size (c.settles limits callers s).1
          (ended limits callers s c body).state).1
        simp only [Tree.size]
        (repeat' split) <;>
          first
            | (simp only [back_size]; omega)
            | (dsimp only; omega)
            | (refine Nat.le_trans (ihr ..) ?_; simp only [back_size]; omega)
            | (refine Nat.le_trans (ihr ..) ?_; omega)

/-- One call's part of the bound: `l` lookups a frame probed, `b` and `r` the size of its body and
of what follows, and what waits before and after each. -/
theorem call_le
    {l b r db dr settles before settled ran left closes joins joined go after next : Nat}
    (start : settles + settled ≤ 1 + before)
    (body : ran + (l + 1) * left ≤ 29 * b * (l + 1 + 2 * db))
    (close : closes + joined ≤ 1 + left)
    (moved : joins ≤ 22 * b)
    (rest : go + l * after ≤ 29 * r * (l + 2 * dr) + l * next)
    (goes : next ≤ settled ∨ next ≤ joined) :
    6 + settles * l + (ran + (closes * (l + 1) + joins)) + go + l * after ≤
      29 * (1 + b + r) * (l + 2 * max (db + 1) dr) + l * before := by
  have one := Nat.mul_le_mul_left l start
  have two := Nat.mul_le_mul_left (l + 1) close
  have deep : 29 * b * (l + 1 + 2 * db) + 29 * b ≤ 29 * b * (l + 2 * max (db + 1) dr) := by
    rw [← Nat.mul_succ]; exact Nat.mul_le_mul_left _ (by omega)
  have wide : 29 * r * (l + 2 * dr) ≤ 29 * r * (l + 2 * max (db + 1) dr) :=
    Nat.mul_le_mul_left _ (by omega)
  have this : l * next ≤ l * settled + (l + 1) * joined := by
    rcases goes with h | h
    · exact Nat.le_trans (Nat.mul_le_mul_left l h) (Nat.le_add_right ..)
    · refine Nat.le_trans (Nat.mul_le_mul (Nat.le_succ l) h) (Nat.le_add_left ..)
  have lone : 6 + l + (l + 1) ≤ 29 * (l + 2 * max (db + 1) dr) := by omega
  have split : 29 * (1 + b + r) * (l + 2 * max (db + 1) dr) =
      29 * (l + 2 * max (db + 1) dr) + 29 * b * (l + 2 * max (db + 1) dr) +
        29 * r * (l + 2 * max (db + 1) dr) := by
    rw [Nat.mul_add 29, Nat.mul_add 29, Nat.add_mul, Nat.add_mul]
  rw [split]
  simp only [Nat.mul_add, Nat.mul_one, Nat.mul_comm settles l, Nat.mul_comm closes] at *
  omega

/-- What a run costs, and what it leaves waiting, is bounded by its charges, acts and calls, the
frames under it and the calls it is deep, whatever passes, is refused or is caught. -/
theorem costs (t : Tree) : ∀ limits callers s,
    cost limits callers s t +
        (callers.length + 1) * (framed limits callers s t).state.seats.work ≤
      29 * t.size * (callers.length + 1 + 2 * t.depth) + (callers.length + 1) * s.seats.work := by
  induction t with
  | done | throw | lost => intros; simp [cost, framed]
  | op o caught rest ih =>
    intro limits callers s
    have one := op_adds limits callers s o
    have size : 1 ≤ o.size := by cases o <;> simp [Op.size]
    have asked := Nat.mul_le_mul_right (callers.length + 1) one.1
    have waits := Nat.mul_le_mul_left (callers.length + 1) one.2.1
    have next := ih limits callers (charges limits s (o.charges callers s)).1
    have all : (14 * o.size + 15) * (callers.length + 1) ≤
        29 * o.size * (callers.length + 1 + 2 * rest.depth) :=
      Nat.mul_le_mul (by omega) (by omega)
    simp only [cost, framed, Tree.size, Tree.depth, Nat.mul_add 29, Nat.add_mul (29 * o.size)]
    have comm := Nat.mul_comm 15 (callers.length + 1)
    simp only [Nat.mul_add (callers.length + 1) s.seats.work, Nat.add_mul (14 * o.size)] at waits all
    split <;> (try dsimp only) <;> omega
  | call c body rest ihb ihr =>
    intro limits callers s
    have start := (settles_adds limits callers s c).1
    have still (x : Nat) : 0 + (callers.length + 1) * x ≤
        29 * rest.size * (callers.length + 1 + 2 * rest.depth) + (callers.length + 1) * x := by
      omega
    simp only [cost, framed_call, Tree.size, Tree.depth]
    cases ok : c.starts limits (c.settles limits callers s) with
    | mk t starts =>
      cases starts with
      | error at_ =>
        simp only [ended_error _ _ _ _ _ _ _ ok]
        have bound {go after : Nat}
            (h : go + (callers.length + 1) * after ≤
              29 * rest.size * (callers.length + 1 + 2 * rest.depth) +
                (callers.length + 1) * (c.settles limits callers s).1.seats.work) :=
          call_le (b := body.size) (db := body.depth) (ran := 0) (left := 0) (closes := 0)
            (joined := 0) (joins := 0) start (Nat.zero_le _) (Nat.zero_le _) (Nat.zero_le _) h
            (.inl (Nat.le_refl _))
        by_cases caught : c.caught = true
        · simp only [caught, ite_true]
          exact Nat.le_trans (by simp only [Nat.zero_mul, Nat.add_zero]; exact Nat.le_refl _)
            (bound (ihr limits callers ((c.settles limits callers s).1.back t)))
        · simp only [caught, ite_false, Bool.false_eq_true]
          exact Nat.le_trans (by simp only [Nat.zero_mul, Nat.add_zero]; exact Nat.le_refl _)
            (bound (still (c.settles limits callers s).1.seats.work))
      | ok within =>
        have deep := ihb within ((c.settles limits callers s).1.facts :: callers) t.enter
        have sized := holds_le body within ((c.settles limits callers s).1.facts :: callers) t.enter
        simp only [ended_ok _ _ _ _ _ _ _ ok, closeCost]
        generalize cost within _ _ body = ran at *
        generalize framed within _ _ body = e at *
        have shut := close_adds within ((c.settles limits callers s).1.facts :: callers) c e
        generalize close within _ c e = f at *
        generalize (if e.outcome = .answered ∧ c.fate ≠ .value then settleCost e.state else 0) =
          closes at *
        have small : f.state.size ≤ 22 * body.size := by
          simp only [enter_size] at sized; omega
        have deep : ran + (callers.length + 1 + 1) * e.state.seats.work ≤
            29 * body.size * (callers.length + 1 + 1 + 2 * body.depth) := by
          simpa [enter_size] using deep
        have bound {joins go after next : Nat} (moved : joins ≤ 22 * body.size)
            (h : go + (callers.length + 1) * after ≤
              29 * rest.size * (callers.length + 1 + 2 * rest.depth) +
                (callers.length + 1) * next)
            (goes : next ≤ (c.settles limits callers s).1.seats.work ∨
              next ≤ f.state.seats.work) :=
          call_le start deep shut.1 moved h goes
        have joined := ihr limits callers ((c.settles limits callers s).1.join f.state)
        have back := ihr limits callers ((c.settles limits callers s).1.back f.state)
        cases f.outcome <;> simp only
        case answered => exact bound small joined (.inr (Nat.le_refl _))
        case invalid =>
          by_cases caught : c.caught = true <;>
            simp only [caught, ite_true, ite_false, Bool.false_eq_true]
          · exact bound small joined (.inr (Nat.le_refl _))
          · exact bound small (still _) (.inr (Nat.le_refl _))
        case threw =>
          by_cases caught : c.caught = true <;>
            simp only [caught, ite_true, ite_false, Bool.false_eq_true]
          · exact bound (Nat.zero_le _) back (.inl (Nat.le_refl _))
          · exact bound (Nat.zero_le _) (still _) (.inl (Nat.le_refl _))
        case lost => exact bound (Nat.zero_le _) (still _) (.inl (Nat.le_refl _))

/-- A record's whole run: a constant number of charges, lookups and moves for each charge its acts
ask, act and call, for Convex holds the depth to 7. -/
theorem cost_le (t : Tree) (shallow : t.depth ≤ 7) : cost limits [] .first t ≤ 435 * t.size := by
  have := costs t limits [] .first
  have deep := Nat.mul_le_mul_left (29 * t.size) (show 1 + 2 * t.depth ≤ 15 by omega)
  have none : State.first.seats.work = 0 := rfl
  simp only [List.length_nil, Nat.zero_add, none] at this
  omega

end Embedded.Framed
