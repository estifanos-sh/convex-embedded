/-!
# What a run of nested calls comes to, read off its log

The reference `Embedded.Framed` is held to. It imports nothing of it and shares nothing with it: it
has no frames, no running totals, no reservation taken or given back and no undo. It writes what
happened to one log, in order, and works out every answer from the whole log each time:

- what was spent of a metric is the sum of the log's spends of it, Embedded's own among them;
- what a call was handed is held to the sum of what the application asked: what plain Convex counts
  of its reads, writes, files, schedules and nested calls, measured on a local backend;
- what the push will still spend is counted afresh from the facts the log holds (`owed`);
- a call that throws strikes its own lines from the log, but for what Convex does not give back.

It is quadratic, and is only ever run on small trees.
-/

namespace Embedded.Flat

/-- Documents and bytes read, documents written, files stored, functions scheduled, and index ranges
read. -/
inductive Kind where
  | read | bytes | write | file | job | range
deriving DecidableEq, Repr

def kinds : List Kind := [.read, .bytes, .write, .file, .job, .range]

/-- Convex refuses a file and a schedule without counting them. -/
def Kind.checked : Kind → Bool
  | .file | .job => true
  | _ => false

/-- A throw takes back what it wrote and stored, and nothing it read or scheduled. -/
def Kind.undone : Kind → Bool
  | .write | .file => true
  | _ => false

/-- The keys of an index from `low` to `high`, both read. -/
structure Stretch where
  index : Nat
  low : Nat
  high : Nat
deriving DecidableEq, Repr

inductive Line where
  | spent (k : Kind) (n : Nat)
  /-- A stretch of an index the transaction read. -/
  | walked (x : Stretch)
  /-- What plain Convex counts of the application's act, and a stretch it would have read. -/
  | wants (k : Kind) (n : Nat)
  | wanted (x : Stretch)
  /-- A row inserted under a writer's prefix, `filed` where a collaborative field may name it. -/
  | insert (row pre : Nat) (filed : Bool)
  /-- A row's id minted, which no throw takes back. -/
  | minted (row : Nat)
  | sit (member : Nat)
  | fence (row : Nat)
  /-- A collaborative field written, `chunked` where the device holds it as chunks. -/
  | field (row field : Nat) (chunked : Bool)
  /-- A nested call starting, or a plain write, a schedule or a file: past any the record is mixed. -/
  | called
  | plain
  /-- The value the record's own function last gave a held field of a row the run inserted. -/
  | asked (row field value : Nat)
  /-- The value a seat left a field at. -/
  | left (row field value : Nat)
  /-- Function `fn` has the row in memory, `whole` once it read it in the transaction. -/
  | has (fn row : Nat) (whole : Bool)
  /-- Function `fn` wrote the row. -/
  | wrote (fn row : Nat)
deriving DecidableEq, Repr

/-- Newest first. -/
abbrev Log := List Line

def distinct {α : Type} [BEq α] : List α → List α
  | [] => []
  | a :: rest => if rest.contains a then distinct rest else a :: distinct rest

/-- How many unbroken pieces of index the stretches cover between them: the keys where one starts
that no other runs into. -/
def pieces (xs : List Stretch) : Nat :=
  (distinct ((xs.filter fun x => !xs.any fun y =>
    y.index == x.index && y.low < x.low && x.low ≤ y.high).map fun x => (x.index, x.low))).length

def Log.walks (log : Log) : List Stretch := log.filterMap fun | .walked x => some x | _ => none

def Log.stretches (log : Log) : List Stretch := log.filterMap fun | .wanted x => some x | _ => none

def Log.spent (log : Log) (k : Kind) : Nat :=
  (log.map fun | .spent j n => if j = k then n else 0 | _ => 0).sum +
    if k = .range then pieces log.walks else 0

def Log.wants (log : Log) (k : Kind) : Nat :=
  (log.map fun | .wants j n => if j = k then n else 0 | _ => 0).sum +
    if k = .range then pieces log.stretches else 0

/-- The fields written, each as it was first written. -/
def Log.fields (log : Log) : List (Nat × Nat × Bool) :=
  log.reverse.foldl (init := []) fun known line => match line with
    | .field row field chunked =>
      if known.any fun (r, f, _) => r == row && f == field then known
      else (row, field, chunked) :: known
    | _ => known

/-- What function `fn` has of a row: the newest line that says. A write by any other function since
is one its memory misses. -/
def Log.memory (fn row : Nat) : Log → Option (Option Bool)
  | [] => none
  | .has f r whole :: rest => if f == fn && r == row then some (some whole) else memory fn row rest
  | .wrote f r :: rest => if f != fn && r == row then some none else memory fn row rest
  | _ :: rest => memory fn row rest

/-- The value a row holds of a field: what a seat last left, 0 until one did. -/
def Log.value (log : Log) (row field : Nat) : Nat :=
  (log.findSome? fun
    | .left r f v => if r == row && f == field then some v else none
    | _ => none).getD 0

/-- The rows the run inserted that lack a value: one asked of a field since a seat last left it, and
other than what that left. -/
def Log.lacks (log : Log) : List Nat :=
  distinct (log.filterMap fun
    | .asked row field _ =>
      match log.find? fun
        | .asked r f _ | .left r f _ => r == row && f == field
        | _ => false with
      | some (.asked _ _ last) => if last == log.value row field then none else some row
      | _ => none
    | _ => none)

/-- What the push does once the handler returned, for what the log then holds: measured of whole
pushes on the bench deployment, but for what a field's log and view are declared at
(`packages/embedded/src/contract/limits.ts`). Its bytes are in the 256 of a component's row. -/
def Log.owed (log : Log) (k : Kind) : Nat :=
  let born := log.filterMap fun | .insert row _ _ => some row | _ => none
  let prefixes := distinct (log.filterMap fun | .insert _ pre _ => some pre | _ => none)
  let filed := log.countP fun | .insert _ _ filed => filed | _ => false
  let sat := distinct (log.filterMap fun | .sit m => some m | _ => none)
  let fenced := distinct (log.filterMap fun
    | .fence row => if born.contains row then none else some row
    | _ => none)
  let placed := log.fields.filter fun (_, _, chunked) => !chunked
  /- A held field of a row the run inserted is bare: the insert wrote its value. -/
  let held := log.fields.filter fun (row, _, chunked) => chunked && !born.contains row
  let mixed := !(born.isEmpty && sat.isEmpty) || (distinct (log.fields.map (·.1))).length > 1 ||
    log.any fun | .fence _ | .called | .plain => true | _ => false
  /- A mixed record's rows are settled, each read once more. A pure record appends, and reads none. -/
  let settled := if mixed then distinct (held.map (·.1)) else []
  /- A row a nested call wrote after the record's own function last had it is read again. -/
  let again := (distinct (log.filterMap fun | .wrote _ row => some row | _ => none)).filter fun row =>
    log.memory 0 row == some none
  /- A row the run inserted is read and written once more for what it lacks. -/
  let flushed := log.lacks
  let any (l : List (Nat × Nat × Bool)) : Nat := if l.isEmpty then 0 else 1
  let files := log.spent .file
  match k with
  | .write => born.length + filed + prefixes.length +
      fenced.length + (fenced.length + 8191) / 8192 +
      4 * placed.length + 4 * held.length + 2 * any held + flushed.length
  | .read => prefixes.length + 10 * sat.length + files + 5 * placed.length + any placed +
      held.length + any held + settled.length + again.length + flushed.length
  | .bytes => prefixes.length + 160 * sat.length + 2 * files + 16 * placed.length + any placed +
      16 * held.length + any held + settled.sum + again.sum + flushed.sum
  | .file | .range => 0
  | .job => any placed + any held + (fenced.length + 8191) / 8192

/-- A limit a call was handed: how much more it may ask of a kind than the log held then. -/
structure Handed where
  kind : Kind
  amount : Nat
  from_ : Nat

/-- Whether the log going from `a` to `b` is past Convex's limit, of the sums it grew, and of index
ranges wherever it read one, though it may have joined others into it. -/
def past (convex : Kind → Option Nat) (a b : Log) : Bool :=
  kinds.any fun k => (b.spent k > a.spent k || b.owed k > a.owed k ||
      (k == .range && b.walks.length > a.walks.length)) &&
    match convex k with
    | some most => decide (b.spent k + b.owed k > most)
    | none => false

/-- Whether an act that asks `asks` and reads the stretches `over` is past what a call was handed, of
the kinds it asks. Stretches count as they lie once the act read its own. -/
def denied (handed : List Handed) (log : Log) (asks : List (Kind × Nat)) (over : List Stretch) :
    Bool :=
  handed.any fun h =>
    if h.kind == .range then
      !over.isEmpty && Log.wants (over.map Line.wanted ++ log) .range > h.from_ + h.amount
    else asks.any fun (k, n) => h.kind == k && log.wants k + n > h.from_ + h.amount

/-- Where a row stands in its table's index by id, a module in Convex's, and the module a schedule
reads on the deployment, which a call there never does. -/
def rowAt (row : Nat) : Stretch := ⟨0, row, row⟩
/-- What a read of a row by its id adds: Convex counts none of an id the transaction minted, whose
place its insert already took. -/
def Log.at (log : Log) (row : Nat) : List Stretch := if log.contains (.minted row) then [] else [rowAt row]

def moduleAt (module : Nat) : Stretch := ⟨1, module, module⟩
def jobAt (module : Nat) : Stretch := ⟨2, module, module⟩

inductive Step where
  /-- Amounts spent one after another, each of several kinds at once; a schedule among them names a
  function of module `job`. -/
  | spend (all : List (List (Kind × Nat))) (job : Nat)
  /-- A stretch of an index read that holds no row. -/
  | scan (x : Stretch)
  | get (row : Nat)
  | insert (row pre : Nat) (filed : Bool)
  /-- A row read for its lineage alone, which the application never asked for. -/
  | name (row : Nat)
  | sit (member : Nat)
  | fence (row : Nat)
  | field (row field value : Nat) (chunked : Bool)
  | patch (row : Nat)

/-- What a call's own arguments and value decide of it. -/
inductive Fate where
  /-- Refused before anything is charged: its name, arguments, depth or limits. -/
  | barred
  | sound
  /-- Its value is past what a function returns. -/
  | big
  /-- It carries more than a call may, which ends the run. -/
  | heavy
  /-- Its validator refuses its value once it returned. -/
  | invalid
deriving DecidableEq, Repr

structure Called where
  handed : List (Kind × Nat) := []
  /-- Its module, 0 the record's own. -/
  module : Nat := 0
  /-- What Embedded spends for it: loading its module, its context, its answer. -/
  load : List (Kind × Nat) := []
  context : List (Kind × Nat) := []
  answer : List (Kind × Nat) := []
  fate : Fate := .sound
  caught : Bool := true

inductive Tree where
  | done
  | throw
  /-- It asked for what the deployment alone answers, which ends the run. -/
  | lost
  | step (s : Step) (caught : Bool) (rest : Tree)
  | call (c : Called) (body rest : Tree)

inductive End where
  | answered | threw | lost
deriving DecidableEq, Repr

/-- A run part-way: its log, the collaborative values not yet patched into their rows (oldest row
first), whether one was refused, and the next function's number. -/
structure Run where
  log : Log := []
  waiting : List (Nat × List (Nat × Nat)) := []
  stuck : Bool := false
  next : Nat := 1

section
variable (convex : Kind → Option Nat) (handed : List Handed) (fn : Nat)

/-- One spend, of several kinds at once: all counted, then checked, but for the kinds Convex checks
first. With it, on the way through, goes what it would leave; without it where it is refused. What it
asks of what a call was handed is counted so too, and looked at before a write is made and after a
read was. The stretches it reads stay read, refused or not: `over` as plain Convex would have, and
`walks` as the transaction does. -/
def spend (log : Log) (ks : List (Kind × Nat)) (leaves : List Line := [])
    (asks : List (Kind × Nat) := []) (over walks : List Stretch := []) : Log × Bool :=
  let lines (l : List (Kind × Nat)) := l.map fun (k, n) => Line.spent k n
  let asked (l : List (Kind × Nat)) := l.map fun (k, n) => Line.wants k n
  let read := over.map .wanted ++ walks.map .walked
  let counted := read ++ asked (asks.filter fun (k, _) => !k.checked)
  let after := leaves ++ lines ks ++ read ++ log
  if denied handed log asks over then
    (lines (ks.filter fun (k, _) => !k.checked && k != .write) ++ counted ++ log, false)
  else if past convex log after then
    (lines (ks.filter fun (k, _) => !k.checked) ++ counted ++ log, false)
  else (leaves ++ lines ks ++ read ++ asked asks ++ log, true)

/-- A row read, its bytes its own: here its name, so that no two rows weigh alike. -/
def one (row : Nat) : List (Kind × Nat) := [(.read, 1), (.bytes, row)]

/-- A row brought into the function's memory. The record's own function reads a row nobody wrote
since from its snapshot, which costs nothing. The application asks for it all the same. -/
def fetch (log : Log) (row : Nat) (asks : List (Kind × Nat) := []) (over : List Stretch := []) :
    Log × Bool :=
  let reads := spend convex handed log (one row) [.has fn row true] asks over (log.at row)
  match log.memory fn row with
  | some (some _) => spend convex handed log [] [] asks over
  | some none => reads
  | none => if fn == 0 then spend convex handed log [] [.has fn row false] asks over else reads

/-- As the application asks for it, which plain Convex reads by its id. -/
def ask (log : Log) (row : Nat) : Log × Bool :=
  fetch convex handed fn log row (one row) (log.at row)

/-- A row patched: Convex reads it, then writes it, and what the write leaves is what `lands`. The
read alone may stand for one of the push's, which `reading` says, and for none if the write does not
land. -/
def patch (log : Log) (row : Nat) (reading lands : List Line) : Log × Bool :=
  let read := .spent .read 1 :: .spent .bytes row :: (log.at row).map .walked ++ log
  if past convex log (reading ++ read) then (read, false)
  else
    let wrote := .spent .write 1 :: read
    let fresh := log.contains (.has fn row false) && log.any fun
      | .insert r _ _ => r == row
      | _ => false
    let after := lands ++ [.has fn row (!fresh || log.contains (.has fn row true)), .wrote fn row] ++
      reading ++ wrote
    if past convex (reading ++ read) after then (wrote, false) else (after, true)

/-- Whether the function has the row, and the transaction never read it. -/
def Log.stands (log : Log) (fn row : Nat) : Bool :=
  log.memory fn row == some (some false) && !log.contains (.minted row)

def wait (row field value : Nat) (differs : Bool) :
    List (Nat × List (Nat × Nat)) → List (Nat × List (Nat × Nat))
  | [] => [(row, if differs then [(field, value)] else [])]
  | (r, fs) :: rest =>
    if r == row then
      let others := fs.filter fun (f, _) => f != field
      (r, if differs then (field, value) :: others else others) :: rest
    else (r, fs) :: wait row field value differs rest

/-- Lines the log takes only if what they owe fits. -/
def note (log : Log) (lines : List Line) : Log × Bool :=
  if past convex log (lines ++ log) then (log, false) else (lines ++ log, true)

def Run.with (r : Run) (out : Log × Bool) : Run × Bool := ({ r with log := out.1 }, out.2)

def Run.step (r : Run) : Step → Run × Bool
  | .spend all job => r.with (all.foldl (init := (r.log, true)) fun (log, ok) ks =>
      let plain := ks.any fun (k, _) => k == .job || k == .file
      /- A schedule reads the module of the function it names, whether or not it was read before. -/
      let reads (x : Stretch) := if ks.any (·.1 == .job) then [x] else []
      if ok then
        spend convex handed log ks (if plain then [.plain] else []) ks (reads (moduleAt job))
          (reads (jobAt job))
      else (log, false))
  | .scan x => r.with (spend convex handed r.log [] [] [] [x] [x])
  | .get row =>
    let known := r.log.memory fn row == some (some true)
    r.with (spend convex handed r.log (if known then [] else one row)
      (if known then [] else [.has fn row true]) (one row) (r.log.at row)
      (if known then [] else r.log.at row))
  | .insert row pre filed =>
    r.with (spend convex handed r.log [(.write, 1)]
      [.has fn row false, .wrote fn row, .insert row pre filed, .minted row] [(.write, 1)])
  | .name row => r.with (fetch convex handed fn r.log row)
  | .sit m => r.with (note convex r.log [.sit m])
  | .fence row => r.with (note convex r.log [.fence row])
  | .patch row =>
    let (log, ok) := ask convex handed fn r.log row
    let (log, ok) := if ok then spend convex handed log [] [] [(.write, 1)] else (log, false)
    r.with (if ok then
        patch convex fn log row [] [.plain]
      else (log, false))
  | .field row field value chunked =>
    let (log, ok) := ask convex handed fn r.log row
    /- One the record's own function has on its snapshot alone waits with its values, if any. -/
    let r : Run := if ok && !r.stuck && log.stands fn row && !r.waiting.any (·.1 == row)
      then { r with waiting := r.waiting ++ [(row, [])] } else r
    let (log, ok) := if ok then spend convex handed log [] [] [(.write, 1)] else (log, false)
    let differs := log.value row field != value
    let bare := chunked && fn == 0 && !r.stuck &&
      log.any fun | .insert r _ _ => r == row | _ => false
    let (log, ok) :=
      if ok then
        note convex log
          ([.wrote fn row, .field row field chunked] ++
            if bare then [.asked row field value] else [])
      else (log, false)
    let waiting :=
      if ok && !r.stuck then wait row field value differs r.waiting
      else r.waiting
    ({ r with log, waiting }, ok)

/-- Every waiting row fetched, whatever becomes of the others, then each patched whose values
changed, none past one refused. -/
def Run.seat (r : Run) : Run × Bool :=
  if r.stuck then (r, false)
  else
    let (log, ok) := r.waiting.foldl (init := (r.log, true)) fun (log, ok) (row, _) =>
      let (log, one) := fetch convex handed fn log row
      (log, ok && one)
    let (log, ok) := r.waiting.foldl (init := (log, ok)) fun (log, ok) (row, fields) =>
      if !ok then (log, ok)
      else if fields.isEmpty then
        if log.stands fn row then spend convex handed log (one row) [.has fn row true] [] [] (log.at row)
        else (log, ok)
      else
        /- What it writes, the push need not: the read of it stands for the push's. -/
        let left := fields.map fun (f, v) => .left row f v
        if fn == 0 then patch convex fn log row left []
        else patch convex fn log row [] left
    ({ r with log, waiting := [], stuck := !ok }, ok)

end

/-- What a throw leaves of the lines a call added. -/
def struck (before after : Log) : Log :=
  (after.take (after.length - before.length)).filter
    (fun
      | .spent k _ | .wants k _ => !k.undone
      | .walked _ | .wanted _ | .minted _ => true
      | _ => false) ++
    before

/-- Whether a record is past Convex's limit as it returns. -/
def over (convex : Kind → Option Nat) (log : Log) : Bool :=
  kinds.any fun k => match convex k with
    | some most => decide (log.spent k + log.owed k > most)
    | none => false

/-- A function's body from one point on: its run, and how it ended. -/
def go (convex : Kind → Option Nat) (handed : List Handed) (fn : Nat) (r : Run) :
    Tree → Run × End
  | .done => (r, .answered)
  | .throw => (r, .threw)
  | .lost => (r, .lost)
  | .step s caught rest =>
    let (r, ok) := r.step convex handed fn s
    if ok || caught then go convex handed fn r rest else (r, .threw)
  | .call c body rest =>
    let threw (r : Run) := if c.caught then go convex handed fn r rest else (r, .threw)
    if c.fate = .barred then threw r
    else
      let (r, ok) := r.seat convex handed fn
      if !ok then threw r
      else
        let lines (l : List (Kind × Nat)) : Log := l.map fun (k, n) => Line.spent k n
        /- The application asks for it, which a caller past its ranges may not. -/
        let (log, ok) := spend convex handed r.log [] [.called] [] [moduleAt c.module]
        let r : Run := { r with log }
        /- Room for its load and its context together. -/
        if !ok || past convex log (lines (c.context ++ c.load) ++ log) then threw r
        else
          let log := lines c.load ++ r.log
          let within :=
            (c.handed.map fun (kind, amount) => { kind, amount, from_ := log.wants kind }) ++ handed
          let log := lines c.context ++ log
          let me := r.next
          let (b, ended) := go convex within me { log, next := me + 1 } body
          let throws (log : Log) := threw { r with log := struck r.log log, next := b.next }
          match ended with
          | .lost => (r, .lost)
          | .threw => throws b.log
          | .answered =>
            if c.fate = .big then throws b.log
            else
              let (b, ok) := b.seat convex within me
              if !ok then throws b.log
              else
                let (log, ok) := spend convex within b.log c.answer
                if !ok then throws log
                else if c.fate = .heavy then (r, .lost)
                else
                  let r := { r with log, next := b.next }
                  if c.fate = .invalid then threw r else go convex handed fn r rest

/-- A record's run: what it spent, what its push then owes, what the application asked, and how it
ends, held to all it spent as its handler returns. -/
def run (convex : Kind → Option Nat) (t : Tree) : List Nat × List Nat × List Nat × End :=
  let (r, ended) := go convex [] 0 { log := [.wanted (moduleAt 0)] } t
  (kinds.map r.log.spent, kinds.map r.log.owed, kinds.map r.log.wants,
    if ended = .answered && over convex r.log then .threw else ended)

end Embedded.Flat
