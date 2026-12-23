import Embedded.Framed.Cases

/-!
Puts every small tree, then random large ones, to `Embedded.Framed` and to `Embedded.Flat`: under no
limit, and under each limit of one metric at a time from 0 to what the tree comes to, at most 13.
Prints how many runs end apart, and the first of them.

`lake exe search` takes half a minute, `lake exe search all` far longer; `lake exe search random
<seed> <n>` draws n trees of up to 25 acts and calls.
-/

open Embedded Embedded.Framed

def file : Amount
  | .filesWritten => 1
  | _ => 0

def Metric.name (m : Metric) : String := ((reprStr m).splitOn ".").getLast!

def showOp : Op → String
  | .spend all => "spend" ++ reprStr (all.map fun a => Metric.all.map a)
  | .get row => s!"get {row}"
  | .insert row pre => s!"insert {row} {pre}"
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
    let costs := reprStr ([c.load, c.context, c.crossing].map fun a => Metric.all.map a)
    (if c.caught then "?" else "") ++ s!"({String.join handed}{reprStr c.fate} {costs}: " ++
      showTree body ++ ") " ++ showTree rest

/-- The tree with its inserts numbered from `next`, and row 9 as the last one inserted, or row 1. -/
def number (t : Tree) (next last : Nat) : Tree × Nat × Nat :=
  match t with
  | .op o caught rest =>
    let named row := if row = 9 then last else row
    let (o, next, last) := match o with
      | .insert _ pre => (.insert next pre, next + 1, next)
      | .get row => (.get (named row), next, last)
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

structure Tally where
  trees : Nat := 0
  runs : Nat := 0
  apart : Nat := 0
  answered : Nat := 0
  threw : Nat := 0

def judge (tally : IO.Ref Tally) (t : Tree) : IO Unit := do
  let (t, _, _) := number t 10 1
  let compare (convex : Metric → Option Nat) (limit : String) : IO Verdict := do
    let design := t.design convex
    let reference := t.reference convex
    tally.modify fun y => { y with
      runs := y.runs + 1
      answered := y.answered + once (reference.2.2 = .answered)
      threw := y.threw + once (reference.2.2 = .threw) }
    if design ≠ reference then
      if (← tally.get).apart < 12 then
        IO.println s!"APART {limit} {showTree t} design {repr design} reference {repr reference}"
      tally.modify fun y => { y with apart := y.apart + 1 }
    pure reference
  tally.modify fun y => { y with trees := y.trees + 1 }
  let (spent, owed, _) ← compare (fun _ => none) "unlimited"
  for (m, spent, owed) in Metric.all.zip (spent.zip owed) do
    for most in List.range (min (spent + owed + 1) 14) do
      let _ ← compare (upto m most) s!"{Metric.name m}<={most}"

def report (name : String) (visit : (Tree → IO Unit) → IO Unit) : IO Unit := do
  let tally ← IO.mkRef ({} : Tally)
  visit (judge tally)
  let y ← tally.get
  IO.println s!"{name}: {y.trees} trees, {y.runs} runs, {y.answered} answered, {y.threw} threw, \
    {y.apart} apart"
  (← IO.getStdout).flush

def ends : List Tree := [.done, .throw, .lost]

def allOps : List Op := [
  .get 1, .get 9, .patch 1, .patch 9, .hold 1 1 1, .hold 1 1 0, .hold 9 2 1, .hold 2 1 1,
  .place 1 1 1, .place 1 2 1, .insert 0 1, .insert 0 2, .sit 1, .fence 1, .fence 9,
  .spend [oneRead 1, oneRead 2], .spend [oneRead 3, oneWrite, oneJob], .spend [oneJob],
  .spend [file, oneJob]]

def allCalls : List Call :=
  [({} : Call), { caught := false }, { fate := .value }, { fate := .invalid },
    { fate := .carried }, { fate := .start },
    { load := oneRead 5, context := oneRead 6, crossing := (oneRead 7).and oneWrite }] ++
  [Metric.documentsRead, .documentsWritten].flatMap (fun m =>
    [0, 1, 2].map fun n => { handed := upto m n }) ++
  [{ handed := upto .functionsScheduled 0 }, { handed := upto .bytesRead 2 },
    { handed := upto .documentsRead 1, load := oneRead 5, context := oneRead 6
      crossing := oneRead 7 }]

def someOps : List Op := [
  .get 1, .patch 1, .hold 1 1 1, .hold 2 1 1, .place 1 1 1, .insert 0 1, .hold 9 1 1, .sit 1,
  .spend [oneRead 1, oneRead 2], .spend [oneJob]]

def someCalls : List Call := [
  {}, { caught := false }, { handed := upto .documentsRead 1 },
  { handed := upto .documentsWritten 1 }]

def fewOps : List Op := [.get 1, .patch 1, .hold 1 1 1, .sit 1, .insert 0 1]

def fewCalls : List Call := [
  {}, { handed := upto .documentsRead 1 }, { handed := upto .documentsWritten 1 }]

/-- A linear congruential draw, so that a seed names its trees. -/
def draw (seed : IO.Ref UInt64) (n : Nat) : IO Nat := do
  seed.modify fun s => s * 6364136223846793005 + 1442695040888963407
  return ((← seed.get) >>> 33).toNat % n

def pick {α : Type} (seed : IO.Ref UInt64) (first : α) (rest : List α) : IO α :=
  return (first :: rest).getD (← draw seed (rest.length + 1)) first

partial def random (seed : IO.Ref UInt64) (depth size : Nat) : IO Tree := do
  if size = 0 then return if (← draw seed 5) = 0 then .throw else .done
  let kind ← draw seed 100
  if kind < 8 then return if kind = 0 then .lost else if kind < 4 then .throw else .done
  if kind < 35 && depth < 7 then
    let c ← pick seed {} allCalls
    let c := { c with caught := (← draw seed 4) != 0 }
    let metric ← pick seed .documentsRead [.documentsWritten, .bytesRead, .functionsScheduled]
    let most ← draw seed 9
    let c := if (← draw seed 2) = 0 then c else { c with handed := upto metric most }
    let inside ← draw seed size
    return .call c (← random seed (depth + 1) inside) (← random seed depth (size - 1 - inside))
  let row ← pick seed 1 [2, 3, 9]
  let field := (← draw seed 2) + 1
  let value ← draw seed 3
  let o ← pick seed (.get row) [
    .patch row, .hold row field value, .hold row field value, .place row field value,
    .insert 0 field, .sit field, .fence row, .spend [oneRead 1, oneRead 2, oneWrite],
    .spend [oneJob, oneRead 1], .spend [file, oneJob]]
  return .op o ((← draw seed 3) = 0) (← random seed depth (size - 1))

def main : List String → IO Unit
  | ["random", seed, n] => do
    let state ← IO.mkRef seed.toNat!.toUInt64
    report s!"{n} random trees of up to 25, seed {seed}" fun visit => do
      for _ in List.range n.toNat! do visit (← random state 0 (3 + (← draw state 23)))
  | args => do
    for n in [0, 1, 2] do
      report s!"every tree of {n}, {allOps.length} acts and {allCalls.length} calls"
        (each ends allOps allCalls n)
    report "every tree of 3, 10 acts and 4 calls" (each [.done, .throw] someOps someCalls 3)
    if args = ["all"] then
      report "every tree of 3, whole alphabet" (each ends allOps allCalls 3)
      report "every tree of 4, 5 acts and 3 calls" (each [.done, .throw] fewOps fewCalls 4)
