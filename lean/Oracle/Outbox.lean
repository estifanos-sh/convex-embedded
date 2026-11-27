import Lean.Data.Json
import Embedded.Outbox
import Oracle.Draw

/-!
# `lake exe oracle outbox`: what a store's calls survive, as an oracle

`gen <seed> <n>` prints a trace of a store's life up to its `n`th call: calls, answers to live
ones (at most eight live at once, as a deployment answers), fences, reopens, and the faults the
store's files meet, each followed by a reopen: a power cut keeping some of the frames appended
since the last fence, the next one torn now and then; rot of the last frame but one, once three
frames were appended since the last reopen (so a batch before the rot is one the store replays,
and it is refused corrupt and emptied); and a full disk for a few ops, until space returns.
`check <trace>` steps `Embedded.Outbox.Box` and prints one line per op (each reopen's survivors
through `liveOnce`, which `liveOnce_eq` proves the model's `live`): a call's or an answer's
`answered`, `ok`, `refused` (withdrawn whole, `docs/spec/storage/outbox.md, Withdrawn`) or, for
an answer to a call that is not live, `absent` (`docs/spec/storage/outbox.md, Stale`), and
after each reopen the calls it finds live in queue order and whether its store was emptied; a rot
after an append that compacted finds no frame to strike and prints `compacted`. The drawn trace
holds no `compact` op: `bench-store trace <trace> mark <out>` writes it again with one after each
append the real store compacted on, the trace both the oracle and the port then read.
`bench/store/src/trace.rs` prints the same lines over the real store.

The trace: `domain`, `seed`, `n` and `ops`, each `["call", c]`, `["ack", c]`, `["sync"]`,
`["cut", k, torn]`, `["rot"]`, `["full"]`, `["free"]`, `["reopen"]` or `["compact"]`.
-/

open Lean Embedded.Outbox

namespace Oracle.Outbox

def opJson : Op → Json
  | .call c => Json.arr #["call", toJson c]
  | .ack c => Json.arr #["ack", toJson c]
  | .sync => Json.arr #["sync"]
  | .cut k torn => Json.arr #["cut", toJson k, toJson torn]
  | .rot => Json.arr #["rot"]
  | .full => Json.arr #["full"]
  | .free => Json.arr #["free"]
  | .reopen => Json.arr #["reopen"]
  | .compact => Json.arr #["compact"]

def opOf (j : Json) : Except String Op := do
  let a ← j.getArr?
  let nat (i : Nat) : Except String Nat := (a.getD i Json.null).getNat?
  match ← (a.getD 0 Json.null).getStr? with
  | "call" => return .call (← nat 1)
  | "ack" => return .ack (← nat 1)
  | "sync" => return .sync
  | "cut" => return .cut (← nat 1) (← (a.getD 2 Json.null).getBool?)
  | "rot" => return .rot
  | "full" => return .full
  | "free" => return .free
  | "reopen" => return .reopen
  | "compact" => return .compact
  | k => throw s!"no op {k}"

def answered (i : Nat) (kind : String) (c : Nat) (word : String) : Json :=
  Json.mkObj [("step", toJson i), (kind, toJson c), ("answered", Json.str word)]

def full (b : Box) : String := if b.full then "refused" else "ok"


/-- The line op `i` prints over `b`, the box before it. -/
def line (i : Nat) (b : Box) : Op → Json
  | .call c => answered i "call" c (full b)
  | .ack c => answered i "ack" c (if b.holds c then full b else "absent")
  | .sync | .full | .compact => Json.mkObj [("step", toJson i)]
  | .rot =>
    if b.rots then
      Json.mkObj [("step", toJson i), ("live", toJson (liveOnce (b.step .rot).log)),
        ("emptied", toJson true)]
    else Json.mkObj [("step", toJson i), ("error", "compacted")]
  | op =>
    Json.mkObj [("step", toJson i), ("live", toJson (liveOnce (b.step op).log)),
      ("emptied", toJson (op == .rot))]

/-! ## The generator -/

/-- Most calls live at once: past it the next op answers one. -/
def LIVE : Nat := 8

structure Gen where
  d : Draw
  b : Box := {}
  ops : Array Op := #[]
  calls : Nat := 0
  /-- The log's length at the last reopen, and the ops the disk has been full for. -/
  opened : Nat := 0
  filled : Nat := 0
  /-- The box's survivors, kept as each op moves them. -/
  live : List Nat := []

def Gen.run (g : Gen) (op : Op) : Gen :=
  let b := g.b.step op
  let reopened := match op with
    | .cut .. | .rot | .free | .reopen => true
    | _ => false
  let live := match op with
    | .call c => if g.b.full then g.live else g.live ++ [c]
    | .ack c => if g.b.full then g.live else g.live.erase c
    | .cut .. | .rot => liveOnce b.log
    | _ => g.live
  { g with b, live, ops := g.ops.push op,
           calls := g.calls + (match op with | .call _ => 1 | _ => 0),
           opened := if reopened then b.log.length else g.opened,
           filled := if b.full then g.filled + 1 else 0 }

/-- An answer to one of the four oldest live calls. -/
def Gen.ack (g : Gen) : Gen :=
  let live := g.live
  let (d, k) := g.d.next (min 4 live.length)
  { g with d }.run (.ack (live.getD k 0))

def Gen.step (g : Gen) : Gen :=
  let (d, r) := g.d.next 100
  let g := { g with d }
  let live := g.live
  if g.b.full then
    if g.filled ≥ 3 || r ≥ 70 then g.run .free
    else if r < 50 || live.isEmpty then g.run (.call g.calls)
    else g.ack
  else if live.length ≥ LIVE then g.ack
  else if r < 40 then g.run (.call g.calls)
  else if r < 62 then (if live.isEmpty then g.run (.call g.calls) else g.ack)
  else if r < 74 then g.run .sync
  else if r < 80 then
    let past := g.b.log.length - g.b.durable
    let (d, k) := g.d.next (past + 1)
    let (d, t) := d.next 2
    { g with d }.run (.cut k (k < past && t == 0))
  else if r < 84 then
    if g.b.log.length ≥ g.opened + 3 then g.run .rot else g.run .sync
  else if r < 86 then g.run .full
  else if r < 90 then g.run .reopen
  else g.run (.call g.calls)

def gen (seed n : Nat) : Json := Id.run do
  let mut g : Gen := { d := ⟨seed⟩ }
  for _ in [0:20 * n + 20] do
    if g.calls ≥ n then break
    g := g.step
  Json.mkObj [("domain", "outbox"), ("seed", toJson seed), ("n", toJson n),
    ("ops", Json.arr (g.ops.map opJson))]

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  let ops ← liftExcept ((← (← j.getObjVal? "ops").getArr?).toList.mapM opOf)
  let mut b : Box := {}
  for (op, i) in ops.zipIdx do
    emit (line i b op)
    b := b.step op

end Oracle.Outbox
