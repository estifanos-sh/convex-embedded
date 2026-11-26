import Lean.Data.Json
import Std.Data.HashMap
import Embedded.Register

/-!
# `lake exe register`: the keyed register as an oracle

Reads a JSON list of sequences on stdin and prints one canonical JSON line per sequence (keys
sorted): for each commit order, the deployment's fold and the fold of a member that holds every
landed record in rank order; for each device, its placed state.

Input, per sequence:
- `name`;
- `records`: `id`, `principal` (a string, or null for a plain record), `L`, `writer`, `frame`,
  `chain`, `ops` and `before` (the ids of the records in its causal past);
- `orders`: commit orders, as lists of ids;
- `devices`: a device's arrival order, as a list of ids, by device name.

An op is `["put", name, value]`, `["take", name]`, `["sum", name, delta]` or
`["strip", prefix, [kept names]]`; a name is a list of JSON segments. A put of an integer is a
count. Item names `[…, "#", item, field]` follow peers.yaml Ahead: an op on an item not yet
minted waits for its mint, a hang under an unminted parent waits for the parent, a second mint
is dropped, and a strip of `[…, "#", item]` drops the item's `alive` field only.
-/

open Lean Embedded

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
  | "sum" => return (t, .sum n (← (a.getD 2 Json.null).getInt?))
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
    records := records.push {
      id, principal := p, L := ← (← r.getObjVal? "L").getNat?,
      writer := (ws.findIdx? (· == w)).getD 0, frame := ← (← r.getObjVal? "frame").getNat?,
      chain := ← (← r.getObjVal? "chain").getNat?, ops := ops.toList }
  return { table := t, records := records.toList, before, writers := ws, principals := ps }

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

def Embedded.Op.name : Op Json → Embedded.Name
  | .put n _ | .take n | .strip n _ | .sum n _ => n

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
        | some (p, r) => Json.mkObj [("principal", Json.str (inp.principals.getD p "")),
            ("rank", Json.arr #[toJson r.L, Json.str (inp.writers.getD r.writer ""),
              toJson r.frame, toJson r.chain, toJson r.op])]
      let src := match sl.src with | some i => toJson i | none => Json.null
      some (key, Json.mkObj [("value", contentJson c), ("by", src), ("floor", floor)])

def resetsAt (o : Op Json) (n : Embedded.Name) : Bool :=
  match o.at n with
  | some (.reset _) => true
  | _ => false

def sumsAt (r : Record Json) : List Embedded.Name :=
  r.ops.filterMap fun | .sum n _ => some n | _ => none

/-- The narrow wait as a precondition on the commit order: a record's sum never commits before a
reset, at its name, of a record in its causal past. -/
def waited (inp : Input) : List (Record Json) → Bool
  | [] => true
  | b :: rest =>
    let past := (inp.before.get? b.id).getD []
    (rest.all fun a => !(past.contains a.id &&
      (sumsAt b).any fun n => a.ops.any fun o => resetsAt o n)) && waited inp rest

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
      ("rank", stateJson inp all (rs.mergeSort rankLe)),
      ("waited", toJson (waited inp rs))]
  let mut devices := #[]
  match seq.getObjVal? "devices" with
  | .ok (.obj kvs) =>
    for (d, v) in kvs.toArray do
      let ids ← (← v.getArr?).toList.mapM (·.getNat?)
      devices := devices.push (d, stateJson inp all (ids.filterMap byId))
  | _ => pure ()
  return Json.mkObj [("name", ← seq.getObjVal? "name"), ("orders", Json.arr orders),
    ("devices", Json.mkObj devices.toList), ("absorbed", toJson (absorbed inp))]

partial def readAll (h : IO.FS.Stream) (acc : String) : IO String := do
  let line ← h.getLine
  if line.isEmpty then return acc else readAll h (acc ++ line)

def main : IO UInt32 := do
  let text ← readAll (← IO.getStdin) ""
  match Json.parse text >>= (·.getArr?) with
  | .error e => IO.eprintln e; return 1
  | .ok seqs =>
    let out ← IO.getStdout
    for s in seqs do
      match runSeq s with
      | .ok j => out.putStrLn j.compress
      | .error e => IO.eprintln e; return 1
    return 0
