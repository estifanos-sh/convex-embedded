import Lean.Data.Json
import Std.Data.HashMap
import Embedded.Register
import Oracle.Draw

/-!
# `lake exe oracle register`: the keyed register as an oracle

`check` reads a trace, a JSON list of sequences, and prints one canonical JSON line per sequence (keys sorted): for each commit order, the deployment's fold
and the fold of a member that holds every landed record in rank order; for each device, its
placed state. A name's state is its value, the record whose put or count stands there (null for
none and for a sum's), and its floor: the principal and the rank `[L, chain, op]`. `bench/merge/src/merge/chunk/oracle.rs` and
`packages/embedded/bench/walker/chunkoracle.ts` print the same folds over the two ports.

Input, per sequence:
- `name`;
- `records`: `id`, `principal` (a string, or null for a plain record), `L`, `writer`, `frame`,
  `chain` (below 2^53: the ports read `L` and `chain` as a room rank's depth and author
  (`docs/spec/sync/peers.yaml, Ranked`), and the runner and the TypeScript port read the trace's numbers as doubles, so a wider one would part
  them from the oracle on its rounding), `ops` and `before` (the ids of the records in its causal
  past), and `rotated`, the `writer` and `frame` its push goes under once its author rotated
  (`docs/spec/sync/reclaim.yaml, Rotate`), which no rank reads;
- `orders`: commit orders, as lists of ids;
- `devices`: a device's arrival order, as a list of ids, by device name.

An op is `["put", name, value]`, `["take", name]`, `["sum", name, delta]` or
`["strip", prefix, [kept names]]`; a name is a list of JSON segments. A put of an integer is a
count. Item names `[…, "#", item, field]` follow peers.yaml Ahead: an op on an item not yet
minted waits for its mint, a hang under an unminted parent waits for the parent, a second mint
is dropped, and a strip of `[…, "#", item]` drops the item's `alive` field only.
-/

open Lean Embedded

def Embedded.Op.name : Op Json → Embedded.Name
  | .put n _ | .take n | .strip n _ | .sum n _ _ => n

namespace Oracle.Register

structure Table where
  segs : Std.HashMap String Nat := {}
  back : Array Json := #[]

def Table.intern (t : Table) (j : Json) : Table × Nat :=
  let k := j.compress
  match t.segs.get? k with
  | some n => (t, n)
  | none => ({ segs := t.segs.insert k t.back.size, back := t.back.push j }, t.back.size)

def Table.name (t : Table) (j : Json) : Except String (Table × Embedded.Name) := do
  let arr ← j.getArr?
  let mut t := t
  let mut out := #[]
  for s in arr do
    let (t', n) := t.intern s
    t := t'
    out := out.push n
  return (t, out.toList)

structure Input where
  table : Table
  records : List (Record Json)
  before : Std.HashMap Nat (List Nat)
  writers : Array String
  principals : Array String

def content (v : Json) : Content Json :=
  match v.getInt? with
  | .ok i => .count i
  | .error _ => .val v

def parseOp (t : Table) (j : Json) : Except String (Table × Op Json) := do
  let a ← j.getArr?
  let kind ← (a.getD 0 Json.null).getStr?
  let (t, n) ← t.name (a.getD 1 Json.null)
  match kind with
  | "put" => return (t, .put n (content (a.getD 2 Json.null)))
  | "take" => return (t, .take n)
  | "sum" => return (t, .sum n (← (a.getD 2 Json.null).getInt?) none)
  | "strip" =>
    let mut t := t
    let mut keep := #[]
    for k in ← (a.getD 2 (Json.arr #[])).getArr? do
      let (t', kn) ← t.name k
      t := t'
      keep := keep.push kn
    return (t, .strip n keep.toList)
  | k => throw s!"unknown op {k}"

def index (xs : List String) : Array String :=
  (xs.eraseDups.mergeSort (fun a b => decide (a ≤ b))).toArray

/-- The floor a framed count states: the greatest framed reset of its principal at its name among
`seen`, the records of its causal past and its own earlier ops
(`docs/spec/fields/conflicts.yaml, Framed`). -/
def floorSeen (seen : List (Record Json)) (p : Nat) (n : Embedded.Name) : Option (Nat × Rank) :=
  (seen.flatMap (·.at n)).foldl (fun f e => match e.who, e.act with
    | .framed q k, .reset _ =>
      if q == p && f.all (fun (_, g) => decide (g < k)) then some (q, k) else f
    | _, _ => f) none

/-- A framed record's counts, each stating the floor its author's view held. -/
def stated (past : List (Record Json)) (r : Record Json) : Record Json :=
  match r.principal with
  | none => r
  | some p =>
    { r with ops := r.ops.zipIdx.map fun (o, i) => match o with
      | .sum n d _ => .sum n d (floorSeen (past ++ [{ r with ops := r.ops.take i }]) p n)
      | o => o }

def parseInput (seq : Json) : Except String Input := do
  let rs ← (← seq.getObjVal? "records").getArr?
  let mut writers := #[]
  let mut principals := #[]
  for r in rs do
    writers := writers.push (← (← r.getObjVal? "writer").getStr?)
    match (← r.getObjVal? "principal").getStr? with
    | .ok p => principals := principals.push p
    | .error _ => pure ()
  let ws := index writers.toList
  let ps := index principals.toList
  let mut t : Table := {}
  let mut records := #[]
  let mut before : Std.HashMap Nat (List Nat) := {}
  for r in rs do
    let id ← (← r.getObjVal? "id").getNat?
    let w ← (← r.getObjVal? "writer").getStr?
    let p := match (← r.getObjVal? "principal").getStr? with
      | .ok p => ps.findIdx? (· == p)
      | .error _ => none
    let mut ops := #[]
    for o in ← (← r.getObjVal? "ops").getArr? do
      let (t', op) ← parseOp t o
      t := t'
      ops := ops.push op
    let bs ← (← r.getObjVal? "before").getArr?
    before := before.insert id (← bs.toList.mapM (·.getNat?))
    let chain ← (← r.getObjVal? "chain").getNat?
    if chain ≥ 2 ^ 53 then throw s!"record {id}: a chain of 2^53 or more"
    records := records.push {
      id, principal := p, L := ← (← r.getObjVal? "L").getNat?,
      writer := (ws.findIdx? (· == w)).getD 0, frame := ← (← r.getObjVal? "frame").getNat?,
      chain, ops := ops.toList }
  let parsed := records.toList
  let framed := parsed.map fun r =>
    let past := (before.get? r.id).getD []
    stated (parsed.filter (past.contains ·.id)) r
  return { table := t, records := framed, before, writers := ws, principals := ps }

/-! ## Items (peers.yaml Ahead), executable only -/

structure Placed where
  r : Record Json
  i : Nat
  op : Op Json

structure Items where
  hash : Option Nat
  alive : Option Nat
  parent : Option Nat
  ever : List Nat := []
  held : List (Nat × Placed) := []
  out : Array Placed := #[]

/-- The item an op addresses and the field it writes, if it is an item op. -/
def Items.of (it : Items) (o : Op Json) : Option (Nat × Option Nat) :=
  match it.hash, o.name with
  | some h, _ :: h' :: iid :: rest => if h == h' then some (iid, rest.head?) else none
  | _, _ => none

def Items.waits (it : Items) (t : Table) (field : Option Nat) (o : Op Json) : Option Nat :=
  if !(field.isSome && field == it.parent) then none else
  let v := match o with
    | .put _ (.val v) => some v
    | .put _ (.count c) => some (toJson c)
    | _ => none
  match v with
  | none => none
  | some v =>
    match t.segs.get? v.compress with
    | some a => if it.ever.contains a then none else some a
    | none => some t.back.size

partial def Items.place (it : Items) (t : Table) (p : Placed) : Items :=
  match it.of p.op with
  | none => { it with out := it.out.push p }
  | some (iid, field) =>
    let mint := match p.op with
      | .put _ _ => field.isSome && field == it.alive
      | _ => false
    if mint then
      if it.ever.contains iid then it else
      let held := (it.held.filter (·.1 == iid)).map (·.2)
      let it := { it with ever := iid :: it.ever, held := it.held.filter (·.1 != iid),
                          out := it.out.push p }
      held.foldl (fun it q => it.place t q) it
    else if !it.ever.contains iid then { it with held := it.held ++ [(iid, p)] }
    else
      match it.waits t field p.op with
      | some a => { it with held := it.held ++ [(a, p)] }
      | none =>
        match p.op, field, it.alive with
        | .strip n _, none, some al => { it with out := it.out.push { p with op := .take (n ++ [al]) } }
        | _, _, _ => { it with out := it.out.push p }

/-! ## Folding -/

def names (ops : List (Op Json)) (alive : Option Nat) : List Embedded.Name :=
  (ops.flatMap fun o => match o, alive with
    | .strip n [], some al => [o.name, n ++ [al]]
    | _, _ => [o.name]).eraseDups

def apply (s : State Json) (p : Placed) : State Json := fun n =>
  match p.op.at n with
  | some a => step (s n) ⟨p.r.who p.i, a, p.r.id⟩
  | none => s n

def placeAll (t : Table) (rs : List (Record Json)) : Array Placed :=
  let it : Items := { hash := t.segs.get? (Json.str "#").compress,
                      alive := t.segs.get? (Json.str "alive").compress,
                      parent := t.segs.get? (Json.str "parent").compress }
  let ps := rs.flatMap fun r => ((List.range r.ops.length).zip r.ops).map fun (i, o) =>
    ({ r, i, op := o } : Placed)
  (ps.foldl (fun it p => it.place t p) it).out

def contentJson : Content Json → Json
  | .none => Json.null
  | .val v => v
  | .count c => toJson c

def stateJson (inp : Input) (all : List Embedded.Name) (rs : List (Record Json)) : Json :=
  let s := (placeAll inp.table rs).foldl apply State.empty
  Json.mkObj <| all.filterMap fun n =>
    let sl := s n
    match sl.content, sl.floor with
    | .none, none => none
    | c, f =>
      let key := (Json.arr (n.toArray.map fun k => inp.table.back.getD k Json.null)).compress
      let floor := match f with
        | none => Json.null
        | some (p, r) =>
          Json.mkObj [("principal", Json.str (inp.principals.getD p "")),
            ("rank", Json.arr #[toJson r.L, toJson r.chain, toJson r.op])]
      let src := match sl.content, sl.src with
        | .none, _ | _, none => Json.null
        | _, some i => toJson i
      some (key, Json.mkObj [("value", contentJson c), ("by", src), ("floor", floor)])

/-- R3 as a check on the input: every framed record outstamps the framed records in its causal
past. -/
def absorbed (inp : Input) : Bool :=
  inp.records.all fun b => b.principal.isNone || ((inp.before.get? b.id).getD []).all fun a =>
    match inp.records.find? (·.id == a) with
    | some ra => ra.principal.isNone || decide (ra.L < b.L)
    | none => true

def rankLe (a b : Record Json) : Bool := !decide (b.rank 0 < a.rank 0)

def runSeq (seq : Json) : Except String Json := do
  let inp ← parseInput seq
  let byId := fun (i : Nat) => inp.records.find? (·.id == i)
  let all := names (inp.records.flatMap (·.ops)) (inp.table.segs.get? (Json.str "alive").compress)
  let mut orders := #[]
  for o in ← (← seq.getObjVal? "orders").getArr? do
    let ids ← (← o.getArr?).toList.mapM (·.getNat?)
    let rs := ids.filterMap byId
    orders := orders.push <| Json.mkObj [
      ("commit", toJson ids),
      ("deployment", stateJson inp all rs),
      ("rank", stateJson inp all (rs.mergeSort rankLe))]
  let mut devices := #[]
  match seq.getObjVal? "devices" with
  | .ok (.obj kvs) =>
    for (d, v) in kvs.toArray do
      let ids ← (← v.getArr?).toList.mapM (·.getNat?)
      devices := devices.push (d, stateJson inp all (ids.filterMap byId))
  | _ => pure ()
  return Json.mkObj [("name", ← seq.getObjVal? "name"), ("orders", Json.arr orders),
    ("devices", Json.mkObj devices.toList), ("absorbed", toJson (absorbed inp))]

/-! ## Generated sequences

`gen <seed> <n>` prints the `nested` sequences, then `n` drawn from the seed. -/

partial def orders : List Nat → List (List Nat)
  | [] => [[]]
  | xs => xs.flatMap fun x => (orders (xs.erase x)).map (x :: ·)

def record (id : Nat) (principal : Option String) (L : Nat) (writer : String) (frame : Nat)
    (ops : List Json) (before : List Nat := []) (chain : Nat := id)
    (rotated : Option (String × Nat) := none) : Json :=
  Json.mkObj <| [("id", toJson id), ("principal", (principal.map Json.str).getD Json.null),
    ("L", toJson L), ("writer", Json.str writer), ("frame", toJson frame), ("chain", toJson chain),
    ("ops", Json.arr ops.toArray), ("before", toJson before)] ++
    (rotated.map fun (w, f) =>
      ("rotated", Json.mkObj [("writer", Json.str w), ("frame", toJson f)])).toList

def named (segments : List String) : Json := Json.arr (segments.map Json.str).toArray

def sequence (name : String) (records : List Json) : Json :=
  let ids := (List.range records.length).map (· + 1)
  Json.mkObj [("name", Json.str name), ("records", Json.arr records.toArray),
    ("orders", Json.arr ((orders ids).map toJson).toArray), ("devices", Json.mkObj [])]

/-- A strip under a strip that outranks it, at a name between: the deeper strip's rank stands at
every name under it (docs/spec/fields/conflicts.yaml, Framed: "or of an unset at a name above
it"), so a write left under it, plain or a sum, outlives the outranked strip above. -/
def nested : List Json := [
  sequence "nested-plain" [
    record 1 (some "P") 7 "WA" 1 [Json.arr #["strip", named ["F", "k", "a"], Json.arr #[]]],
    record 2 none 0 "WZ" 1 [Json.arr #["put", named ["F", "k", "a", "n"], "w"]],
    record 3 (some "P") 5 "WB" 1 [Json.arr #["strip", named ["F", "k"], Json.arr #[]]]],
  sequence "nested-sum" [
    record 1 (some "P") 7 "WA" 1 [Json.arr #["strip", named ["F", "k", "a"], Json.arr #[]]],
    record 2 (some "P") 8 "WA" 2 [Json.arr #["sum", named ["F", "k", "a", "c"], toJson 1]] [1],
    record 3 (some "P") 5 "WB" 1 [Json.arr #["strip", named ["F", "k"], Json.arr #[]]]],
  sequence "nested-below" [
    record 1 (some "P") 3 "WA" 1 [Json.arr #["strip", named ["F", "k", "a"], Json.arr #[]]],
    record 2 none 0 "WZ" 1 [Json.arr #["put", named ["F", "k", "a", "n"], "w"]],
    record 3 (some "P") 5 "WB" 1 [Json.arr #["strip", named ["F", "k"], Json.arr #[]]]],
  sequence "nested-deep" [
    record 1 (some "P") 9 "WA" 1 [Json.arr #["strip", named ["F", "k", "a", "b"], Json.arr #[]]],
    record 2 none 0 "WZ" 1 [Json.arr #["put", named ["F", "k", "a", "b", "n"], "w"],
      Json.arr #["put", named ["F", "k", "a", "m"], "v"]],
    record 3 (some "P") 6 "WB" 1 [Json.arr #["strip", named ["F", "k", "a"], Json.arr #[]],
      Json.arr #["sum", named ["F", "k", "a", "b", "c"], toJson 2]],
    record 4 (some "P") 4 "WC" 1 [Json.arr #["strip", named ["F", "k"], Json.arr #[]]],
    record 5 (some "P") 10 "WA" 2 [Json.arr #["sum", named ["F", "k", "a", "b", "c"], toJson 1]]
      [1, 3]]]

def WRITERS : Array String := #["WA", "WB", "WC"]

/-- One op under `["F", "k", key]`: a sum counts only a `c` name and a put assigns only the key
or its `x`, so no name is both a count and a value; a plain record puts and takes alone. -/
def drawOp (d : Draw) (id : Nat) (framed : Bool) : Draw × Json := Id.run do
  let (d, kind) := d.next (if framed then 6 else 3)
  let (d, k) := d.next 3
  let (d, x) := d.next 2
  let (d, v) := d.next 4
  let key : List Json := ["F", "k", toJson k]
  let at_ : List Json := if x = 0 then key else key ++ [Json.str "x"]
  let value : Json := if v = 0 then Json.str s!"v{id}" else toJson (v + id)
  let name (n : List Json) : Json := Json.arr n.toArray
  let op : Json := match kind with
    | 0 | 1 => Json.arr #["put", name at_, value]
    | 2 => Json.arr #["take", name at_]
    | 3 => Json.arr #["sum", name (key ++ [Json.str "c"]), toJson (v + 1)]
    | 4 => Json.arr #["strip", name key, Json.arr #[]]
    | _ => Json.arr #["strip", name ["F", "k"], Json.arr #[]]
  return (d, op)

/-- One sequence of three to eight records by three writers. A writer's causal past is every
record it has seen, merged now and then from another writer's; a framed record outstamps every
framed record in it (R3), and two writers that saw the same past stamp alike. Each record's chain
is drawn apart from its writer, its id in the low bits, so no two framed records share a rank
(P2) and a stamp tie orders by a chain the writers' order does not predict. A writer rotates now
and then: its records from then on are pushed under a fresh writer and frame, as the ones it
still had queued are (`docs/spec/sync/reclaim.yaml, Rotate`), while devices placed them as
written. The commit orders are the creation order and five drawn; a writer's device is what it
has seen. -/
def drawSequence (d : Draw) (name : String) : Draw × Json := Id.run do
  let (d, count) := d.next 6
  let mut d := d
  let mut seen : Array (List Nat) := #[[], [], []]
  let mut frames : Array Nat := #[0, 0, 0]
  let mut rotations : Array Nat := #[0, 0, 0]
  let mut stamps : Std.HashMap Nat Nat := {}
  let mut records := #[]
  for i in [0:count + 3] do
    let id := i + 1
    let (d1, w) := d.next WRITERS.size
    let (d1, sync) := d1.next 3
    let (d1, o) := d1.next WRITERS.size
    let (d1, plain) := d1.next 4
    let (d1, many) := d1.next 3
    let (d1, drawn) := d1.next 1024
    let (d1, rotate) := d1.next 4
    d := d1
    if rotate = 0 then rotations := rotations.set! w (rotations.getD w 0 + 1)
    if sync = 0 then
      let mine := seen.getD w []
      seen := seen.set! w (mine ++ (seen.getD o []).filter (!mine.contains ·))
    let before := seen.getD w []
    let framed := plain ≠ 0
    let L := if framed then 1 + (before.filterMap stamps.get?).foldl max 0 else 0
    let frame := frames.getD w 0 + 1
    frames := frames.set! w frame
    let mut ops := []
    for _ in [0:many + 1] do
      let (d2, op) := drawOp d id framed
      d := d2
      ops := ops ++ [op]
    let writer := WRITERS.getD w ""
    let turns := rotations.getD w 0
    let rotated := if turns = 0 then none else some (s!"{writer}{turns}", frame + 16 * turns)
    records := records.push (record id (if framed then some "P" else none) L writer frame ops
      before (drawn * 64 + id) rotated)
    seen := seen.set! w (before ++ [id])
    if framed then stamps := stamps.insert id L
  let ids := (List.range records.size).map (· + 1)
  let mut commits := [ids]
  for _ in [0:5] do
    let (d2, o) := d.shuffle ids
    d := d2
    commits := commits ++ [o]
  let devices := (WRITERS.toList.zip seen.toList).map fun (w, s) => (w, toJson s)
  return (d, Json.mkObj [("name", Json.str name), ("records", Json.arr records),
    ("orders", toJson commits), ("devices", Json.mkObj devices)])

def gen (seed n : Nat) : Json := Id.run do
  let mut d : Draw := ⟨seed⟩
  let mut out := nested.toArray
  for i in [0:n] do
    let (d', s) := drawSequence d s!"drawn-{seed}-{i}"
    d := d'
    out := out.push s
  return Json.arr out

def check (emit : Json → IO Unit) (trace : Json) : ExceptT String IO Unit := do
  for s in ← liftExcept trace.getArr? do
    emit (← liftExcept (runSeq s))

end Oracle.Register
