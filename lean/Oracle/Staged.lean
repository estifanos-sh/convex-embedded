import Oracle.Standing

/-!
# `lake exe oracle staged`: a staging of wraps beside the audience log, as an oracle

A trace is a list of sequences, each `name`, `accounts` as `standing`'s and `steps`, oldest first: a
candidate entry as `standing`'s, or `["file", m, g]`, the wrap of generation `g` of account `m`'s log
filed ahead of a `Key`. `check` prints one line a sequence: after each step the staging, `["live", n]`
with the wraps it holds or `["ended"]`, with a step's own answer, `filed` of a wrap, `verdict` of an
entry, and `ordered` of a `Key`, which the log takes only when the staging orders it, the next
staging opening empty (`docs/spec/sync/keys.yaml, Staged`). `bench-core standing staged` prints the
same lines from the Rust staging.
-/

open Lean Embedded Embedded.RoomStanding Oracle.Standing

namespace Oracle.Staged

def fileJson (m g : Nat) : Json := Json.arr #["file", toJson m, toJson g]

def stageJson : Stage → Json
  | .live wraps => Json.arr #["live", toJson wraps.length]
  | .ended => Json.arr #["ended"]

def held : Stage → Nat → Bool
  | .live wraps, m => wraps.any (·.1 == m)
  | .ended, _ => false

structure Run where
  log : List Entry
  stage : Stage

def Run.enter (logs : Nat → List AOp) (run : Run) (e : Entry) : Run :=
  if !admitted logs run.log e then run
  else match e.op with
    | .key =>
      if run.stage.keys logs run.log then ⟨e :: run.log, .live []⟩ else run
    | _ => ⟨e :: run.log, run.stage.carry .whole logs run.log e⟩

/-- A wrap to file: mostly a member the staging lacks, at its recipient. -/
def wrap (logs : Nat → List AOp) (run : Run) (d : Draw) : Draw × Nat × Nat :=
  let st := replay .closed logs run.log
  let lacking :=
    (List.range ACCOUNTS).filter fun a => st.now a == some .member && !held run.stage a
  let (d, any) := d.next 6
  let fair := any != 0 && !lacking.isEmpty
  let (d, pick) := d.next (if fair then lacking.length else ACCOUNTS)
  let m := if fair then lacking.getD pick 0 else pick
  let (d, wrong) := d.next 10
  let g := (recipient logs run.log m).getD 1
  (d, m, if wrong == 0 then g + 1 else if wrong == 1 then g - 1 else g)

/-- A `Key` of a drawn member at its place. -/
def fresh (logs : Nat → List AOp) (es : List Entry) (d : Draw) : Draw × Entry :=
  let st := replay .closed logs es
  let members := (List.range ACCOUNTS).filter (st.now · == some .member)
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
  let mut run : Run := ⟨[root], .live []⟩
  let mut steps := #[entryJson root]
  let (d', length) := d.next 24
  d := d'
  for _ in [0:length + 8] do
    let (d', roll) := d.next 8
    d := d'
    let complete := run.stage.keys w run.log
    if roll < 4 && !complete then
      let (d', m, g) := wrap w run d
      d := d'
      run := { run with stage := run.stage.file w run.log m g }
      steps := steps.push (fileJson m g)
    else if roll < 4 then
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

/-- One step of a trace: the run after it, and what `check` prints of it. -/
def step (logs : Nat → List AOp) (run : Run) (j : Json) : Except String (Run × Json) := do
  match j with
  | .arr _ =>
    let m ← nat j 1
    let g ← nat j 2
    let stage := run.stage.file logs run.log m g
    return ({ run with stage }, Json.mkObj
      [("filed", toJson (stage != run.stage)), ("stage", stageJson stage)])
  | _ =>
    let e ← entryOf j
    let verdict := admitted logs run.log e
    let after := run.enter logs e
    let ordered : List (String × Json) :=
      if e.op == .key then [("ordered", toJson (verdict && run.stage.keys logs run.log))] else []
    return (after, Json.mkObj
      ([("verdict", Json.str (if verdict then "admitted" else "refused")),
        ("stage", stageJson after.stage)] ++
        ordered))

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  for s in ← liftExcept j.getArr? do
    let name ← liftExcept (s.getObjVal? "name")
    let logs ← liftExcept do
      (← (← s.getObjVal? "accounts").getArr?).toList.mapM fun log => do
        (← log.getArr?).toList.mapM aopOf
    let w := world logs
    let mut run : Run := ⟨[], .live []⟩
    let mut lines : Array Json := #[]
    for each in ← liftExcept (do (← s.getObjVal? "steps").getArr?) do
      let (after, line) ← liftExcept (step w run each)
      run := after
      lines := lines.push line
    emit (Json.mkObj [("name", name), ("steps", Json.arr lines)])

end Oracle.Staged
