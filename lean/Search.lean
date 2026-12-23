import Embedded.Framed.Cases

/-!
Puts every small tree, then random large ones, to `Embedded.Framed` and to `Embedded.Flat`: under no
limit, and under each limit of one metric at a time from 0 to the most its acts and calls could come
to were none refused or undone (`Tree.most`), which is read off the tree and not off either model.
Prints how many runs end apart, and the first of them.

`lake exe search` takes some minutes, `lake exe search all` far longer, with drawn limits; `lake exe search random
<seed> <n>` draws n trees of up to 25 acts and calls, and 12 limits of each metric.
-/

open Embedded Embedded.Framed

def file : Amount
  | .filesWritten => 1
  | _ => 0

def Metric.name (m : Metric) : String := ((reprStr m).splitOn ".").getLast!

def showOp : Op → String
  | .spend all job => s!"spend {job} " ++ reprStr (all.map fun a => Metric.all.map a)
  | .scan x => s!"scan {x.index} {x.low}-{x.high}"
  | .get row => s!"get {row}"
  | .insert row pre filed => s!"insert {row} {pre} {filed}"
  | .name row => s!"name {row}"
  | .sit m => s!"sit {m}"
  | .fence row => s!"fence {row}"
  | .place row field value => s!"place {row} {field} {value}"
  | .hold row field value => s!"hold {row} {field} {value}"
  | .patch row => s!"patch {row}"

/-- `?` before what is caught, `!` where it throws, `$` where it is lost. -/
def showTree : Tree → String
  | .done => "."
  | .throw => "!"
  | .lost => "$"
  | .op o caught rest => (if caught then "?" else "") ++ showOp o ++ "; " ++ showTree rest
  | .call c body rest =>
    let handed := Metric.all.filterMap fun m => (c.handed m).map fun n => s!"{Metric.name m}<={n} "
    let handed := if c.module = 0 then handed else s!"module {c.module} " :: handed
    let costs := reprStr ([c.load, c.context, c.crossing].map fun a => Metric.all.map a)
    (if c.caught then "?" else "") ++ s!"({String.join handed}{reprStr c.fate} {costs}: " ++
      showTree body ++ ") " ++ showTree rest

/-- The tree with its inserts numbered from `next`, and row 9 as the last one inserted, or row 1. -/
def number (t : Tree) (next last : Nat) : Tree × Nat × Nat :=
  match t with
  | .op o caught rest =>
    let named row := if row = 9 then last else row
    let (o, next, last) := match o with
      | .insert _ pre filed => (.insert next pre filed, next + 1, next)
      | .get row => (.get (named row), next, last)
      | .name row => (.name (named row), next, last)
      | .fence row => (.fence (named row), next, last)
      | .place row field value => (.place (named row) field value, next, last)
      | .hold row field value => (.hold (named row) field value, next, last)
      | .patch row => (.patch (named row), next, last)
      | o => (o, next, last)
    let (rest, next, last) := number rest next last
    (.op o caught rest, next, last)
  | .call c body rest =>
    let (body, next, last) := number body next last
    let (rest, next, last) := number rest next last
    (.call c body rest, next, last)
  | t => (t, next, last)

/-- Every tree of `n` of these acts and calls, each act caught and not. -/
partial def each (ends : List Tree) (ops : List Op) (calls : List Call) (n : Nat)
    (visit : Tree → IO Unit) : IO Unit :=
  if n = 0 then ends.forM visit
  else do
    for o in ops do
      each ends ops calls (n - 1) fun rest => do
        visit (.op o false rest)
        visit (.op o true rest)
    for c in calls do
      for inside in List.range n do
        each ends ops calls inside fun body =>
          each ends ops calls (n - 1 - inside) fun rest => visit (.call c body rest)

/-- The most an act or a call may spend and leave to the push, of any run it is in. -/
def Embedded.Framed.Op.most : Op → Amount
  | .spend all _ => all.foldl (init := nothing) fun sum a =>
      sum.and ((a.and (ranges (a .functionsScheduled))).and
        (push 0 (a .filesWritten) (2 * a .filesWritten) 0))
  | .scan _ => ranges 1
  | .get row | .name row => (oneRead row).and (ranges 1)
  | .insert row _ _ => oneWrite.and ((push 3 1 1 0).and (oneRead row))
  | .sit _ => push 0 10 160 0
  | .fence _ => push 2 0 0 1
  | .place row _ _ => (push 5 11 (17 + 5 * row) 1).and (ranges 1)
  | .hold row _ _ => (push 8 9 (17 + 7 * row) 1).and (ranges 1)
  | .patch row => (push 1 3 (3 * row) 0).and (ranges 1)

def Embedded.Framed.Tree.most : Tree → Amount
  | .done | .throw | .lost => nothing
  | .op o _ rest => o.most.and rest.most
  | .call c body rest => (c.load.and (c.context.and c.crossing)).and (body.most.and rest.most)

structure Tally where
  trees : Nat := 0
  runs : Nat := 0
  apart : Nat := 0
  answered : Nat := 0
  threw : Nat := 0

def judge (limits : Nat → IO (List Nat)) (tally : IO.Ref Tally) (t : Tree) : IO Unit := do
  let (t, _, _) := number t 10 1
  let compare (convex : Metric → Option Nat) (limit : String) : IO Verdict := do
    let design := t.design convex
    let reference := t.reference convex
    tally.modify fun y => { y with
      runs := y.runs + 1
      answered := y.answered + once (reference.2.2.2 = .answered)
      threw := y.threw + once (reference.2.2.2 = .threw) }
    if design ≠ reference then
      if (← tally.get).apart < 12 then
        IO.println s!"APART {limit} {showTree t} design {repr design} reference {repr reference}"
        (← IO.getStdout).flush
      tally.modify fun y => { y with apart := y.apart + 1 }
    pure reference
  tally.modify fun y => { y with trees := y.trees + 1 }
  let unlimited ← compare (fun _ => none) "unlimited"
  for m in Metric.all do
    let most := t.most m
    for limit in (← limits most) do
      let ended ← compare (upto m limit) s!"{Metric.name m}<={limit}"
      if limit = most && ended ≠ unlimited then
        throw <| IO.userError s!"{Metric.name m} of {showTree t} comes to more than {most}"

def report (name : String) (visit : (Tree → IO Unit) → IO Unit)
    (limits : Nat → IO (List Nat) := fun most => return List.range (most + 1)) : IO Unit := do
  let tally ← IO.mkRef ({} : Tally)
  visit (judge limits tally)
  let y ← tally.get
  IO.println s!"{name}: {y.trees} trees, {y.runs} runs, {y.answered} answered, {y.threw} threw, \
    {y.apart} apart"
  (← IO.getStdout).flush

def ends : List Tree := [.done, .throw, .lost]

/-- A device holds a field as chunks or whole, so no field is both held and placed. -/
def allOps : List Op := [
  .get 1, .get 9, .name 1, .name 9, .patch 1, .patch 9, .hold 1 1 1, .hold 1 1 0, .hold 9 2 1, .hold 9 2 0,
  .hold 2 1 1, .place 1 3 1, .place 1 4 1, .insert 0 1 false, .insert 0 1 true, .insert 0 2 false, .sit 1, .fence 1, .fence 9,
  .spend [oneRead 1, oneRead 2], .spend [oneRead 3, oneWrite, oneJob], .spend [oneJob],
  .spend [oneJob] 0, .spend [file, oneJob] 1, low, high, over]

def allCalls : List Call :=
  [({} : Call), { caught := false }, { fate := .value }, { fate := .invalid },
    { fate := .carried }, { fate := .start },
    { load := (oneRead 5).and (ranges 1), context := (oneRead 6).and (ranges 1)
      crossing := (oneRead 7).and oneWrite },
    { handed := upto .documentsRead 0, context := oneRead 6 }, { module := 1 },
    { module := 1, handed := upto .databaseQueries 0 }] ++
  [Metric.documentsRead, .documentsWritten, .databaseQueries].flatMap (fun m =>
    [0, 1, 2].map fun n => { handed := upto m n }) ++
  [{ handed := upto .functionsScheduled 0 }, { handed := upto .bytesRead 2 },
    { handed := upto .documentsRead 1, load := oneRead 5, context := oneRead 6
      crossing := oneRead 7 }]

def someOps : List Op := [
  low, high, over,
  .get 1, .name 1, .patch 1, .hold 1 1 1, .hold 2 1 1, .place 1 3 1, .insert 0 1 true, .hold 9 1 1,
  .hold 9 1 0, .sit 1,
  .spend [oneRead 1, oneRead 2], .spend [oneJob]]

def someCalls : List Call := [
  {}, { caught := false }, { handed := upto .documentsRead 1 },
  { handed := upto .documentsWritten 1 }, { handed := upto .databaseQueries 0 }]

def fewOps : List Op := [.get 1, .patch 1, .hold 1 1 1, .hold 9 1 1, .hold 9 1 0, .insert 0 1 true]

def fewCalls : List Call := [
  {}, { handed := upto .documentsRead 1 }, { handed := upto .documentsWritten 1 }]

/-- What gives the last row inserted a value, and takes it back, a row whose seat a limit may refuse
before it, and a write, which Convex counts where it refuses it, so that no seat then writes. -/
def lastOps : List Op := [
  .hold 9 1 1, .hold 9 1 0, .hold 9 2 1, .place 9 3 1, .hold 2 1 1, .spend [oneWrite]]

/-- A linear congruential draw, so that a seed names its trees. -/
def draw (seed : IO.Ref UInt64) (n : Nat) : IO Nat := do
  seed.modify fun s => s * 6364136223846793005 + 1442695040888963407
  return ((← seed.get) >>> 33).toNat % n

def pick {α : Type} (seed : IO.Ref UInt64) (first : α) (rest : List α) : IO α :=
  return (first :: rest).getD (← draw seed (rest.length + 1)) first

/-- The most and `n` drawn limits up to it. -/
def some (seed : IO.Ref UInt64) (n most : Nat) : IO (List Nat) :=
  return most :: (← (List.range n).mapM fun _ => draw seed (most + 1))

partial def random (seed : IO.Ref UInt64) (depth size : Nat) : IO Tree := do
  if size = 0 then return if (← draw seed 5) = 0 then .throw else .done
  let kind ← draw seed 100
  if kind < 8 then return if kind = 0 then .lost else if kind < 4 then .throw else .done
  if kind < 35 && depth < 7 then
    let c ← pick seed {} allCalls
    let c := { c with caught := (← draw seed 4) != 0 }
    let metric ← pick seed .documentsRead [.documentsWritten, .bytesRead,
      .functionsScheduled, .databaseQueries]
    let c := { c with module := (← draw seed 3) }
    let most ← draw seed 9
    let c := if (← draw seed 2) = 0 then c else { c with handed := upto metric most }
    let inside ← draw seed size
    return .call c (← random seed (depth + 1) inside) (← random seed depth (size - 1 - inside))
  let row ← pick seed 1 [2, 3, 9]
  let field := (← draw seed 2) + 1
  let value ← draw seed 3
  let filed := (← draw seed 2) = 0
  let lower ← draw seed 8
  let o ← pick seed (.get row) [
    .name row, .patch row, .hold row field value, .hold row field value, .place row (field + 2) value,
    .insert 0 field filed, .sit field, .fence row, .spend [oneRead 1, oneRead 2, oneWrite],
    .spend [oneJob, oneRead 1] (← draw seed 3), .spend [file, oneJob] (← draw seed 3),
    .scan ⟨3, lower, lower + (← draw seed 4)⟩]
  return .op o ((← draw seed 3) = 0) (← random seed depth (size - 1))

def main : List String → IO Unit
  | ["random", seed, n] => do
    let state ← IO.mkRef seed.toNat!.toUInt64
    report s!"{n} random trees of up to 25, seed {seed}" (limits := some state 12) fun visit => do
      for _ in List.range n.toNat! do visit (← random state 0 (3 + (← draw state 23)))
  | args => do
    for n in [0, 1, 2] do
      report s!"every tree of {n}, {allOps.length} acts and {allCalls.length} calls"
        (each ends allOps allCalls n)
    let state ← IO.mkRef 1
    report "every tree of 4 past an insert, 6 acts and 1 call, 4 limits of each metric"
      (limits := some state 4) fun visit =>
        each [.done] lastOps [{}] 4 fun t => visit (.op (.insert 0 1 false) false t)
    report "every tree of 3, 14 acts and 5 calls" (each [.done, .throw] someOps someCalls 3)
    if args = ["all"] then
      report "every tree of 3, whole alphabet, 3 limits of each metric" (limits := some state 3)
        (each ends allOps allCalls 3)
      report "every tree of 4, 6 acts and 3 calls, 3 limits of each metric" (limits := some state 3)
        (each [.done, .throw] fewOps fewCalls 4)
