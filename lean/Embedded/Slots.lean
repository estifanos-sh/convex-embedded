import Std.Data.HashSet

/-!
# The pool's slots under process ends and power cuts

A pool is `slots` files, each naming one segment id in its header or free, and it refuses a store
two of whose slots name one (`docs/spec/storage/lsm.yaml`, Pooled; `crates/lsm/src/pool.rs`). A job
takes the next id and the first slot free in memory, and writes its header. A job that finishes
orders its slot, then the manifest names it; as a merge it drops every older segment and retires
each. A job that fails retires its output. An open orders the manifest, then deletes (truncate,
order) every name the manifest lacks. A publish is a write and an order of the manifest's file,
taken as one step.

An order covers its own file alone (`docs/spec/storage/lsm.yaml`, Filed); `wide` covers every
file, under which none of the rules below is refused at 3 slots, 4 plans and 2 cuts. A power cut
picks a moment: later events are gone, and an earlier header or truncate no order covers is whole,
torn (a header: a free slot) or lost on its own.

The product is `unique`: a retire truncates with no order, the manifest holds the next id and a
plan publishes it passed before its file is created (`docs/spec/storage/lsm.yaml`, Manifest). The
others number a job one past the newest id the manifest names, so an id no manifest named is given
again: `today` retires as `unique` does, and `ordered` retires as a delete (truncate, then order).
A process that ends between a delete's two steps leaves `ordered` what `today` leaves.

Refused: two slots name one id at an open, or a named id has no slot. Not modelled: a torn publish,
a store deleted and made again in one pool, more than two jobs at once, a full pool.

The guards run 2 slots, 4 plans and 2 cuts, where `today` and `ordered` are refused and `unique`
holds over every state. Other bounds run as
`#eval explore { rule := .unique, slots := 3, plans := 4, cuts := 2, wide := false } 3000000`
appended to this file, which answers the states seen, whether the cap stopped it and the first
refusal.
-/

namespace Embedded.Slots

inductive Rule where
  | today | ordered | unique
  deriving BEq, Hashable, Repr, Inhabited

/-- `none` is the manifest's file, `some s` slot `s`. -/
abbrev Tag := Option Nat

structure Man where
  named : List Nat
  next : Nat
  deriving BEq, Hashable, Repr, Inhabited

inductive Ev where
  | name (slot id : Nat)
  | clear (slot : Nat)
  | order (t : Tag)
  | publish (m : Man)
  deriving BEq, Hashable, Repr, Inhabited

structure Disk where
  slots : List (Option Nat)
  man : Man
  deriving BEq, Hashable, Repr, Inhabited

inductive Act where
  | ev (e : Ev)
  | free (slot : Nat)
  deriving BEq, Hashable, Repr, Inhabited

structure Mem where
  names : List (Option Nat)
  next : Nat
  jobs : List Nat
  todo : List Act
  deriving BEq, Hashable, Repr, Inhabited

structure World where
  base : Disk
  hist : List Ev
  disk : Disk
  mem : Mem
  plans : Nat
  cuts : Nat
  deriving BEq, Hashable, Repr, Inhabited

structure Config where
  rule : Rule
  slots : Nat
  plans : Nat
  cuts : Nat
  wide : Bool

inductive Land where
  | whole | torn | lost

def Disk.apply (d : Disk) (e : Ev) (l : Land) : Disk :=
  match l, e with
  | .lost, _ => d
  | .whole, .name s id => { d with slots := d.slots.set s (some id) }
  | .torn, .name s _ => { d with slots := d.slots.set s none }
  | _, .clear s => { d with slots := d.slots.set s none }
  | _, .publish m => { d with man := m }
  | _, _ => d

def covered (wide : Bool) (slot : Nat) (rest : List Ev) : Bool :=
  rest.any fun e => match e with
    | .order t => wide || t == some slot
    | _ => false

def outcomes (wide : Bool) (d : Disk) : List Ev → List Disk
  | [] => [d]
  | e :: rest =>
    match e with
    | .name s _ =>
      if covered wide s rest then outcomes wide (d.apply e .whole) rest
      else [Land.whole, .torn, .lost].flatMap fun l => outcomes wide (d.apply e l) rest
    | .clear s =>
      if covered wide s rest then outcomes wide (d.apply e .whole) rest
      else [Land.whole, .lost].flatMap fun l => outcomes wide (d.apply e l) rest
    | _ => outcomes wide (d.apply e .whole) rest

def refused (d : Disk) : Option String :=
  let held := d.slots.filterMap id
  if held.eraseDups.length != held.length then some "two slots name one segment" else
  if d.man.named.any fun id => !held.contains id then some "a named segment has no slot" else none

def retire (r : Rule) (slot : Nat) : List Act :=
  match r with
  | .ordered => [.ev (.clear slot), .ev (.order (some slot)), .free slot]
  | _ => [.ev (.clear slot), .free slot]

def delete (slot : Nat) : List Act := [.ev (.clear slot), .ev (.order (some slot)), .free slot]

def reopen (c : Config) (d : Disk) (w : World) : World :=
  let stray := (List.range d.slots.length).filter fun s =>
    match d.slots.getD s none with
    | some id => !d.man.named.contains id
    | none => false
  let next := if c.rule == .unique then d.man.next else d.man.named.foldl max 0 + 1
  { w with
    disk := d
    mem := { names := d.slots, next, jobs := [], todo := .ev (.order none) :: stray.flatMap delete }
    cuts := w.cuts + 1 }

def exec (w : World) : Act → World
  | .free s => { w with mem := { w.mem with names := w.mem.names.set s none } }
  | .ev e =>
    let names := match e with
      | .name s id => w.mem.names.set s (some id)
      | _ => w.mem.names
    { w with disk := w.disk.apply e .whole, hist := w.hist ++ [e], mem := { w.mem with names } }

def begun (c : Config) (w : World) : List World :=
  let man := w.disk.man
  let run (acts : List Act) (mem : Mem) (plans : Nat) : List World :=
    match acts with
    | a :: rest => [exec { w with mem := { mem with todo := rest }, plans } a]
    | [] => []
  let slotOf (id : Nat) : Nat := (w.mem.names.findIdx? (· == some id)).getD 0
  let plan := if w.plans < c.plans && w.mem.jobs.length < 2 then
      match w.mem.names.findIdx? (·.isNone) with
      | some s =>
        let id := w.mem.next
        let first := if c.rule == .unique then
            [Act.ev (.publish { man with next := id + 1 }), .ev (.order none)] else []
        run (first ++ [.ev (.name s id)]) { w.mem with next := id + 1, jobs := w.mem.jobs ++ [id] } (w.plans + 1)
      | none => []
    else []
  let fail := w.mem.jobs.flatMap fun j =>
    run (retire c.rule (slotOf j)) { w.mem with jobs := w.mem.jobs.filter (· != j) } w.plans
  let finish := w.mem.jobs.flatMap fun j => [false, true].flatMap fun merge =>
    let dropped := if merge then man.named.filter (· < j) else []
    let named := j :: man.named.filter fun id => !dropped.contains id
    run ([.ev (.order (some (slotOf j))), .ev (.publish { man with named }), .ev (.order none)]
          ++ dropped.flatMap fun id => retire c.rule (slotOf id))
        { w.mem with jobs := w.mem.jobs.filter (· != j) } w.plans
  plan ++ fail ++ finish

def cut (c : Config) (w : World) : List (Disk × World) :=
  if w.cuts ≥ c.cuts then [] else
  let powered := ((List.range (w.hist.length + 1)).flatMap fun k =>
    outcomes c.wide w.base (w.hist.take k)).eraseDups
  (w.disk, reopen c w.disk w) :: powered.map fun d => (d, reopen c d { w with base := d, hist := [] })

def start (c : Config) : World :=
  let d : Disk := { slots := List.replicate c.slots none, man := { named := [], next := 1 } }
  { base := d, hist := [], disk := d, mem := { names := d.slots, next := 1, jobs := [], todo := [] },
    plans := 0, cuts := 0 }

def explore (c : Config) (cap : Nat) : Nat × Bool × Option (String × World × Disk) := Id.run do
  let mut seen : Std.HashSet World := {start c}
  let mut work : Array World := #[start c]
  let mut at' := 0
  while at' < work.size do
    if seen.size ≥ cap then return (seen.size, true, none)
    let w := work[at']!
    at' := at' + 1
    for (d, r) in cut c w do
      if let some why := refused d then return (seen.size, false, some (why, w, d))
      if !seen.contains r then
        seen := seen.insert r
        work := work.push r
    let ran := match w.mem.todo with
      | a :: rest => [exec { w with mem := { w.mem with todo := rest } } a]
      | [] => begun c w
    for r in ran do
      if !seen.contains r then
        seen := seen.insert r
        work := work.push r
  return (seen.size, false, none)

/-- Whether no open within the bounds is refused, over every state. -/
def holds (rule : Rule) (slots plans cuts : Nat) : Bool :=
  let (_, capped, failed) := explore { rule, slots, plans, cuts, wide := false } 3000000
  !capped && failed.isNone

/-- Whether some open within the bounds is refused. -/
def fails (rule : Rule) (slots plans cuts : Nat) : Bool :=
  (explore { rule, slots, plans, cuts, wide := false } 3000000).2.2.isSome

#guard fails .today 2 4 2
#guard fails .ordered 2 4 2
#guard holds .unique 2 4 2

end Embedded.Slots
