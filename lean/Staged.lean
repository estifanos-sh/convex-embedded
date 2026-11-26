import Lean.Data.Json
import Embedded.Staging

/-!
# `lake exe staging`: the keyring staging model as an oracle

`staging gen <seed> <n>` prints a trace of `n` component calls on one audience (JSON: `domain`,
`seed`, `n`, `members` the audience starts with, `calls`), and `staging check <trace>` replays
one through `Embedded.Staging.call` under the current rule, printing one canonical line per call:
`call`, whether it landed (`ok`), the entries it appended, and each staging it changed.
`packages/embedded/bench/walker/staging.ts` prints the same lines over the component's `Staged`.

A call is `["page", gen, device, wraps, removes, fresh]` or
`["append", device, entries, wraps, takes]`, an entry `"+m"`, `"-m"` or `"kg"`, `takes` a
generation or null.
-/

open Lean Embedded.Staging

def entryJson : Op → Json
  | .add m => s!"+{m}"
  | .remove m => s!"-{m}"
  | .key g => s!"k{g}"

def entryOf (s : String) : Except String Op :=
  let n := (s.drop 1).toString.toNat!
  match s.front with
  | '+' => .ok (.add n)
  | '-' => .ok (.remove n)
  | 'k' => .ok (.key n)
  | _ => .error s!"no entry {s}"

def nats (l : List Nat) : Json := Json.arr (l.toArray.map fun n => toJson n)

def callJson : Call → Json
  | .page g d ws rs fresh => Json.arr #["page", g, d, nats ws, nats rs, fresh]
  | .append d ops ws takes =>
    Json.arr #["append", d, Json.arr (ops.map entryJson).toArray, nats ws,
      match takes with | some g => (g : Json) | none => Json.null]

def natsOf (j : Json) : Except String (List Nat) := do
  (← j.getArr?).toList.mapM fun x => x.getNat?

def callOf (j : Json) : Except String Call := do
  let a ← j.getArr?
  let at_ (i : Nat) : Json := a.getD i Json.null
  let kind ← (at_ 0).getStr?
  match kind with
  | "page" =>
    let g ← (at_ 1).getNat?
    let d ← (at_ 2).getNat?
    let ws ← natsOf (at_ 3)
    let rs ← natsOf (at_ 4)
    let fresh ← (at_ 5).getBool?
    return .page g d ws rs fresh
  | "append" =>
    let ops ← (← (at_ 2).getArr?).toList.mapM fun x => do entryOf (← x.getStr?)
    let takes := (at_ 4).getNat?.toOption
    let d ← (at_ 1).getNat?
    let ws ← natsOf (at_ 3)
    return .append d ops ws takes
  | k => throw s!"no call {k}"

def stateName : State → String
  | .live => "live" | .keyed => "keyed" | .superseded => "superseded"
  | .reaped => "reaped" | .tainted => "tainted"

def headJson (h : Head) : Json :=
  Json.mkObj [("device", h.device), ("gen", h.gen), ("removes", nats h.removes),
    ("state", stateName h.state), ("wraps", nats (h.wraps.mergeSort (· ≤ ·)))]

def changed (before after : List Head) : List Head :=
  (after.filter fun h => !before.contains h).mergeSort (fun a b => a.gen ≤ b.gen)

def line (i : Nat) (before : World) (out : Option World) : Json :=
  let after := out.getD before
  Json.mkObj [("call", i), ("entries", Json.arr ((after.log.drop before.log.length).map entryJson).toArray),
    ("ok", out.isSome), ("stagings", Json.arr ((changed before.heads after.heads).map headJson).toArray)]

/-- A linear congruential draw, so a seed names one trace on every host. -/
structure Draw where
  s : Nat

def Draw.next (d : Draw) (k : Nat) : Draw × Nat :=
  let s := (d.s * 6364136223846793005 + 1442695040888963407) % 18446744073709551616
  (⟨s⟩, (s / 65536) % (max k 1))

def MEMBERS : List Nat := [1, 2, 3, 4, 5, 6]

/-- One call drawn against the world: the members a `Key` would need wrapped are those named
after its entries, so most `Key`s land and the rest are refused for a reason the trace holds. -/
def drawCall (w : World) (fresh : Nat) (d0 : Draw) : Draw × Call × Nat := Id.run do
  let (d, kind) := d0.next 10
  let (d, device) := d.next 2
  let device := device + 1
  let lived := (w.heads.filter (·.state = .live)).map (·.gen)
  let (d, pick) := d.next (lived.length + 1)
  let (gen, fresh') := if h : pick < lived.length then (lived[pick], fresh) else (fresh, fresh + 1)
  let (d, m) := d.next MEMBERS.length
  let m := MEMBERS.getD m 1
  let (d, m2) := d.next MEMBERS.length
  let m2 := MEMBERS.getD m2 2
  let namedNow := MEMBERS.filter (named w.log)
  if kind < 4 then
    let (d, f) := d.next 2
    let (d, r) := d.next 3
    let rs := if r = 0 then [m] else []
    let ws := namedNow.filter fun x => !rs.contains x && (x ≠ m2 || r = 2)
    return (d, .page gen device ws rs (f = 0), fresh')
  else
    let (d, shape) := d.next 6
    let ops : List Op := match shape with
      | 0 => [.add (m + 6)]
      | 1 => [.remove m]
      | 2 => [.key gen, .remove m]
      | 3 => [.remove m, .add m, .key gen]
      | 4 => [.add m2, .key gen]
      | _ => [.key gen]
    let after := (w.heads.find? (·.gen = gen)).map (·.view w.log) |>.getD w.log
    let ws := ((List.range 13).filter (named (after ++ ops.filter (· matches .add _ | .remove _)))).filter
      (· ≠ 0)
    let (d, t) := d.next 2
    return (d, .append device ops ws (if t = 0 then some gen else none), fresh')

def gen (seed n : Nat) : Json := Id.run do
  let mut w := World.empty (MEMBERS.take 4)
  let mut d : Draw := ⟨seed⟩
  let mut fresh := 100
  let mut out : Array Json := #[]
  for _ in [0:n] do
    let (d', c, f') := drawCall w fresh d
    d := d'
    fresh := f'
    out := out.push (callJson c)
    w := (call .current w c).getD w
  Json.mkObj [("calls", Json.arr out), ("domain", "staging"), ("members", nats (MEMBERS.take 4)),
    ("n", n), ("seed", seed)]

def check (j : Json) : Except String (Array Json) := do
  let members ← natsOf (← j.getObjVal? "members")
  let calls ← (← (← j.getObjVal? "calls").getArr?).toList.mapM callOf
  let mut w := World.empty members
  let mut out := #[]
  for (c, i) in calls.zipIdx do
    let r := call .current w c
    out := out.push (line i w r)
    w := r.getD w
  return out

def main (args : List String) : IO UInt32 := do
  match args with
  | ["gen", seed, n] =>
    IO.println (gen seed.toNat! n.toNat!).compress
    return 0
  | ["check", path] =>
    let text ← IO.FS.readFile path
    match Json.parse text >>= check with
    | .ok lines => for l in lines do IO.println l.compress
                   return 0
    | .error e => IO.eprintln e; return 1
  | _ => IO.eprintln "usage: staging gen <seed> <n> | staging check <trace.json>"; return 2
