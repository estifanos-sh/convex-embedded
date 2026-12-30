import Oracle.Standing

/-!
# `lake exe oracle staged`: a staging of claims beside the audience log, as an oracle

A trace is a list of sequences, each `name`, `accounts` as `standing`'s and `steps`, oldest first: a
candidate entry as `standing`'s; `["open"]`, a staging opened at the log's length; `["file", m, g]`,
the wrap of generation `g` of account `m`'s log; `["mark", m]`, the claim that `m` fell;
`["claim", i]`, which settles the node that entry `i` of the log made;
`["key"]`, which asks whether the staging orders a `Key` and moves nothing; or
`["heal", k, carried, left, fell]`, a successor's claims of the first `k` entries. No step writes a
staging but its own. `check` prints one line a sequence: after each step the staging, `["live", n]`
with the claims it holds or `["ended"]`, with a step's own answer, `filed` of a claim, `verdict` of
an entry, `claimed` of a node and `ordered` of a `Key`, which the log takes as an entry only when the
staging orders it, and each account's standing as the marks alone answer it: `true`, `false` or
`"unsettled"` (`docs/spec/sync/keys.yaml, Anchored, Staged, Succeeded`). `bench-core standing staged` prints the same lines
from the Rust staging.
-/

open Lean Embedded Embedded.RoomStanding Oracle.Standing

namespace Oracle.Staged

def fileJson (m g : Nat) : Json := Json.arr #["file", toJson m, toJson g]

def markJson (m : Nat) : Json := Json.arr #["mark", toJson m]

def healJson (k : Nat) (h : Heal) : Json :=
  Json.arr #["heal", toJson k, toJson h.carried, toJson h.left, toJson h.fell]

structure Run where
  log : List Entry
  stage : Stage
  nodes : List (Nat × Path) := []
  words : List (Nat × Nat) := []
  invites : List (Nat × Nat) := []
  marks : Marks := fun _ => none

def Run.path (run : Run) (node : Nat) : Path := (run.nodes.lookup node).getD []

def Run.word (run : Run) (a : Nat) : Nat := (run.words.lookup a).getD 0

/-- The nodes and marks an entry the log took leaves. A signer keeps the newest node its device
has under its account's node while that one is alive. -/
def Run.seated (logs : Nat → List AOp) (run : Run) (e : Entry) : Run :=
  let at_ := run.log.length
  let after := e :: run.log
  let from_ := run.word e.account
  let under := run.path from_
  let reused := run.nodes.find? fun n =>
    (n.2.head?.map fun q => (q.1, q.2.1)) == some (e.account, e.device) && n.2.tail == under
  let (via, nodes) :=
    match reused.filter fun n => !n.2.dead logs after with
    | some n => (n.1, run.nodes)
    | none => (at_, (at_, (e.account, e.device, e.len) :: under) :: run.nodes)
  let made := { run with log := after, nodes }
  let signed := fun (run : Run) =>
    { run with marks := run.marks.set (run.path via) (.sound after.length) }
  match e.op with
  | .root => { run with log := after, words := (e.account, 0) :: run.words }
  | .add m _ | .remove m => signed { made with words := (m, via) :: made.words }
  | .invite => signed { made with invites := (at_, via) :: made.invites }
  | .invited i =>
    { run with log := after, words := (e.account, (run.invites.lookup i).getD 0) :: run.words }
  | .key | .anchor _ => { run with log := after }

/-- One claim: its one write applied to the run (`claim_writes_one`), not the function `claim`
returns, which runs the claim again at every read. -/
def Run.claimed (logs : Nat → List AOp) (run : Run) (node : Nat) : Run :=
  let p := run.path node
  match claim logs run.log run.marks p p with
  | some m => { run with marks := run.marks.set p m }
  | none => run

def Run.stood (logs : Nat → List AOp) (run : Run) (a : Nat) : Json :=
  let p := run.path (run.word a)
  if !(stand run.log).admits.contains a then Json.bool false
  else if run.marks.alive logs run.log p then Json.bool true
  else if run.marks.fell p then Json.bool false
  else "unsettled"

def stageJson (logs : Nat → List AOp) (run : Run) : Json :=
  if run.stage.live .whole logs run.log then
    Json.arr #["live", toJson (run.stage.wraps.length + run.stage.marks.length)]
  else Json.arr #["ended"]

def Run.enter (logs : Nat → List AOp) (run : Run) (e : Entry) : Run :=
  if !taken logs run.log e || (e.op == .key && !run.stage.keys .whole logs run.log) then run
  else run.seated logs e

/-- A wrap to file: mostly a member the staging lacks, at its recipient. -/
def wrap (logs : Nat → List AOp) (run : Run) (d : Draw) : Draw × Nat × Nat :=
  let st := stand run.log
  let lacking := (List.range ACCOUNTS).filter fun a =>
    st.now logs run.log a == some .member && !run.stage.claims a
  let (d, any) := d.next 6
  let fair := any != 0 && !lacking.isEmpty
  let (d, pick) := d.next (if fair then lacking.length else ACCOUNTS)
  let m := if fair then lacking.getD pick 0 else pick
  let (d, wrong) := d.next 10
  let g := (recipient logs run.log m).getD 1
  (d, m, if wrong == 0 then g + 1 else if wrong == 1 then g - 1 else g)

/-- A mark to file: mostly a fallen account the staging lacks. -/
def mark (logs : Nat → List AOp) (run : Run) (d : Draw) : Draw × Nat :=
  let lacking := (List.range ACCOUNTS).filter fun a =>
    (stand run.log).fallen logs run.log a && !run.stage.claims a
  let (d, any) := d.next 6
  let fair := any != 0 && !lacking.isEmpty
  let (d, pick) := d.next (if fair then lacking.length else ACCOUNTS)
  (d, if fair then lacking.getD pick 0 else pick)

/-- A node to settle: mostly one that is neither alive nor fallen whose parent is, else any a
claim may name, one no entry made among them. -/
def node (logs : Nat → List AOp) (run : Run) (d : Draw) : Draw × Nat :=
  let settled := fun (p : Path) => run.marks.alive logs run.log p || run.marks.fell p
  let ready := (run.nodes.filter fun n => !settled n.2 && settled n.2.tail).map (·.1)
  let (d, any) := d.next 4
  let fair := any != 0 && !ready.isEmpty
  let (d, pick) := d.next (if fair then ready.length else run.nodes.length + 1)
  (d, if fair then ready.getD pick 0 else (run.nodes[pick]?.map (·.1)).getD run.log.length)

/-- A successor's claims of a drawn prefix: mostly the true ones, some moved, dropped or added. -/
def claims (logs : Nat → List AOp) (es : List Entry) (d : Draw) : Draw × Nat × Heal := Id.run do
  let mut d := d
  let (d', k) := d.next es.length
  d := d'
  let k := k + 1
  let mut carried := []
  let mut left := []
  let mut fell := []
  for m in List.range ACCOUNTS do
    let (d', any) := d.next 10
    d := d'
    let (d', wrong) := d.next 3
    d := d'
    let (d', past) := d.next 2
    d := d'
    let kind : Option Nat :=
      if any == 0 then some wrong
      else if any == 1 || !namedAt es k m then none
      else if stoodAt logs es k m then
        some (if past == 0 && signedPast es k m then 1 else 0)
      else some (if signedPast es k m then 1 else 2)
    match kind with
    | some 0 => carried := carried ++ [m]
    | some 1 => left := left ++ [m]
    | some _ => fell := fell ++ [m]
    | none => pure ()
  return (d, k, ⟨carried, left, fell⟩)

/-- A `Key` of a drawn member at its place. -/
def fresh (logs : Nat → List AOp) (es : List Entry) (d : Draw) : Draw × Entry :=
  let st := stand es
  let members := (List.range ACCOUNTS).filter (st.now logs es · == some .member)
  let (d, pick) := d.next members.length
  let signer := members.getD pick 0
  let len := place es signer
  let holding := (List.range DEVICES).filter (seated (logs signer) len)
  let (d, device) := d.next holding.length
  (d, ⟨signer, holding.getD device 0, len, .key⟩)

def sequence (name : Nat) (d : Draw) : Draw × Json := Id.run do
  let mut d := d
  let mut logs := []
  for _ in [0:ACCOUNTS] do
    let (d', log) := account d
    d := d'
    logs := logs ++ [log]
  let w := world logs
  let root : Entry := ⟨0, 0, BASE, .root⟩
  let mut run : Run := { log := [root], stage := opened [root], words := [(0, 0)] }
  let mut steps := #[entryJson root, Json.arr #["open"]]
  let (d', length) := d.next 24
  d := d'
  for _ in [0:length + 8] do
    let (d', roll) := d.next 16
    d := d'
    let live := run.stage.live .whole w run.log
    let complete := run.stage.keys .whole w run.log
    if roll == 0 || (!live && roll < 5) then
      run := { run with stage := opened run.log }
      steps := steps.push (Json.arr #["open"])
    else if roll == 5 then
      steps := steps.push (Json.arr #["key"])
    else if roll < 5 then
      let (d', i) := node w run d
      d := d'
      run := run.claimed w i
      steps := steps.push (Json.arr #["claim", toJson i])
    else if roll == 6 then
      let (d', k, h) := claims w run.log d
      d := d'
      steps := steps.push (healJson k h)
    else if roll < 11 && !complete then
      let (d', side) := d.next 6
      d := d'
      let fallen := (List.range ACCOUNTS).any fun a =>
        (stand run.log).fallen w run.log a && !run.stage.claims a
      if side == 0 || (fallen && side < 4) then
        let (d', m) := mark w run d
        d := d'
        run := { run with stage := run.stage.mark .whole w run.log m }
        steps := steps.push (markJson m)
      else
        let (d', m, g) := wrap w run d
        d := d'
        run := { run with stage := run.stage.file .whole w run.log m g }
        steps := steps.push (fileJson m g)
    else if roll < 11 then
      let (d', e) := fresh w run.log d
      d := d'
      run := run.enter w e
      steps := steps.push (entryJson e)
    else
      let (d', drawn, e) := next w run.log d
      d := d'
      steps := steps ++ drawn.map entryJson
      if let some e := e then run := run.enter w e
  return (d, Json.mkObj [("name", toJson s!"s{name}"),
    ("accounts", Json.arr (logs.map fun log => Json.arr (log.map aopJson).toArray).toArray),
    ("steps", Json.arr steps)])

def gen (seed n : Nat) : Json := Id.run do
  let mut d : Draw := ⟨seed⟩
  let mut out := #[]
  for i in [0:n] do
    let (d', s) := sequence i d
    d := d'
    out := out.push s
  return Json.arr out

def nats (j : Json) (i : Nat) : Except String (List Nat) := do
  (← (← j.getArr?).getD i Json.null |>.getArr?).toList.mapM (·.getNat?)

/-- One step of a trace: the run after it, and what `check` prints of it. -/
def step (logs : Nat → List AOp) (run : Run) (j : Json) : Except String (Run × Json) := do
  let line := fun (after : Run) (answer : List (String × Json)) =>
    let stood := Json.arr ((List.range ACCOUNTS).map (after.stood logs)).toArray
    (after, Json.mkObj (answer ++ [("stage", stageJson logs after), ("stood", stood)]))
  match j with
  | .arr _ =>
    match ← kind j with
    | "open" => return line { run with stage := opened run.log } []
    | "file" =>
      let stage := run.stage.file .whole logs run.log (← nat j 1) (← nat j 2)
      return line { run with stage } [("filed", toJson (stage != run.stage))]
    | "mark" =>
      let stage := run.stage.mark .whole logs run.log (← nat j 1)
      return line { run with stage } [("filed", toJson (stage != run.stage))]
    | "claim" =>
      let node ← nat j 1
      let after := run.claimed logs node
      let p := run.path node
      return line after [("claimed", toJson (after.marks p != run.marks p))]
    | "key" => return line run [("ordered", toJson (run.stage.keys .whole logs run.log))]
    | "heal" =>
      let heal : Heal := ⟨← nats j 2, ← nats j 3, ← nats j 4⟩
      return line run [("ordered", toJson (heal.ordered logs run.log (← nat j 1)))]
    | k => throw s!"unknown step {k}"
  | _ =>
    let e ← entryOf j
    let verdict := taken logs run.log e
    let after := run.enter logs e
    let ordered : List (String × Json) :=
      if e.op == .key then [("ordered", toJson (after.log.length != run.log.length))] else []
    return line after (("verdict", Json.str (if verdict then "admitted" else "refused")) :: ordered)

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  for s in ← liftExcept j.getArr? do
    let name ← liftExcept (s.getObjVal? "name")
    let logs ← liftExcept do
      (← (← s.getObjVal? "accounts").getArr?).toList.mapM fun log => do
        (← log.getArr?).toList.mapM aopOf
    let w := world logs
    let mut run : Run := { log := [], stage := opened [] }
    let mut lines : Array Json := #[]
    for each in ← liftExcept (do (← s.getObjVal? "steps").getArr?) do
      let (after, line) ← liftExcept (step w run each)
      run := after
      lines := lines.push line
    emit (Json.mkObj [("name", name), ("steps", Json.arr lines)])

end Oracle.Staged
