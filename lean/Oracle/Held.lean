import Lean.Data.Json
import Std.Data.HashMap
import Embedded.Held
import Oracle.Draw

/-!
# `lake exe oracle held`: a session's held views as an oracle

`gen <seed> <n>` prints a trace of `n` writes by the session's members to a list and a tree, the
frames each member places from the others' in a causal order drawn from the seed, and the
landings: every eighth write, each field's frames are all placed and the deployment lands one or
two rounds, a member left out of a round now and then; at the end the rest land, the deployment
refusing member 1's records no other member's record saw. `check <trace>` replays one through
`Embedded.Held.Field.step` and prints one line per op: the views of the members the op changed
(the writer, the placing member, or every member after a landing), each the standing items as
`[item, parent]` sorted by item. `crates/bench-merge/src/merge/chunk/heldtrace.rs` prints the same
lines over the real held containers.

The trace: `domain`, `seed`, `n`, `members`, `fields` (each `list` or `tree`) and `ops`, each
- `["write", field, member, ops]`, an op `["put", item, parent or null, at]` (`at` the place
  among its siblings the port writes it at) or `["drop", item]`;
- `["deliver", field, member, author]`: the member places the author's next frame;
- `["land", field, order, skip, refuse]`: each member of `order` not in `skip` pushes its own
  records up to the first that waits (`Embedded.Held.waits`), the deployment folds them in that
  order but the `[author, frame]` of `refuse`, which it refuses, and every member lands the round.
-/

open Lean Embedded Embedded.Held

namespace Oracle.Held

/-- A frame as its author sent it: the record, how many of each author's frames the author had
placed, and the placed records its view held. -/
structure Frame where
  held : Rec
  seen : Array Nat
  saw : List (Nat × Nat)

/-- One field's session: each member's field, stamp and placements, every author's frames, the
deployment's head and the records it admitted or refused. -/
structure Session where
  kind : String
  fields : Array Embedded.Held.Field
  stamps : Array Nat
  placed : Array (Array Nat)
  frames : Array (Array Frame)
  head : Tree := []
  gone : List (Nat × Nat) := []

def Session.empty (kind : String) (members : Nat) : Session :=
  { kind, fields := Array.replicate members {}, stamps := Array.replicate members 0,
    placed := Array.replicate members (Array.replicate members 0),
    frames := Array.replicate members #[] }

inductive Op where
  | write (field m : Nat) (ops : List (TOp × Nat))
  | deliver (field m a : Nat)
  | land (field : Nat) (order skip : List Nat) (refuse : List (Nat × Nat))

/-- The standing items of a tree, each with its parent, sorted by item: Register's `standing`
over an index of the entries, so a view costs its items and not their square. -/
def standingOf (t : Tree) : List (Nat × Option Nat) :=
  let at_ : Std.HashMap Nat (Option Nat) := t.foldl (fun m (x, p) => m.insert x p) {}
  let rec climbs : Nat → Option Nat → Bool
    | _, none => true
    | 0, some _ => false
    | k + 1, some x => match at_.get? x with
      | some p => climbs k p
      | none => false
  (t.filter fun (x, _) => climbs (t.length + 1) (some x)).mergeSort (fun a b => a.1 ≤ b.1)

def shown (t : Tree) : Json :=
  Json.arr ((standingOf t).map fun (x, p) =>
    Json.arr #[toJson x, (p.map toJson).getD Json.null]).toArray

def viewsJson (s : Session) (ms : List Nat) : Json :=
  Json.mkObj (ms.map fun m => (toString m, shown ((s.fields.getD m {}).view)))

def line (i : Nat) (field : String) (s : Session) (ms : List Nat) : Json :=
  Json.mkObj [("step", toJson i), ("field", Json.str field), ("views", viewsJson s ms)]

def Session.own (s : Session) (m : Nat) : List Rec :=
  (s.fields.getD m {}).pending.filter (·.author == m)

/-- The member's own records a push takes: up to the first that waits. -/
def Session.pushes (s : Session) (m : Nat) : List Rec :=
  let f := s.fields.getD m {}
  (s.own m).takeWhile fun r =>
    let saw := ((s.frames.getD m #[]).getD (r.counter - 1) ⟨r, #[], []⟩).saw
    !waits f saw r

def Session.write (s : Session) (m : Nat) (ops : List TOp) : Session :=
  let f := s.fields.getD m {}
  let seq := (s.frames.getD m #[]).size
  let stamp := s.stamps.getD m 0 + 1
  let r : Rec := ⟨stamp, m, seq + 1, ops⟩
  let saw := (f.pending.filter (·.author != m)).map fun p => (p.author, p.counter)
  let frame : Frame := ⟨r, s.placed.getD m #[], saw⟩
  { s with fields := s.fields.set! m (f.step (.write r)), stamps := s.stamps.set! m stamp,
           frames := s.frames.set! m ((s.frames.getD m #[]).push frame),
           placed := s.placed.set! m ((s.placed.getD m #[]).modify m (· + 1)) }

/-- Whether member `m` can place author `a`'s next frame: it placed every frame its author had. -/
def Session.ready (s : Session) (m a : Nat) : Option Frame :=
  let at_ := s.placed.getD m #[]
  match (s.frames.getD a #[])[at_.getD a 0]? with
  | none => none
  | some fr =>
    if (List.range fr.seen.size).all fun o => o == m || fr.seen.getD o 0 ≤ at_.getD o 0 then some fr
    else none

def Session.deliver (s : Session) (m a : Nat) : Except String Session := do
  let some fr := s.ready m a | throw s!"member {m} cannot place author {a}'s next frame"
  let f := s.fields.getD m {}
  let f := if s.gone.contains (fr.held.author, fr.held.counter) then f else f.step (.place fr.held)
  return { s with fields := s.fields.set! m f,
                  stamps := s.stamps.set! m (max (s.stamps.getD m 0) fr.held.stamp),
                  placed := s.placed.set! m ((s.placed.getD m #[]).modify a (· + 1)) }

def Session.land (s : Session) (order skip : List Nat) (refuse : List (Nat × Nat)) : Session :=
  let batch := (order.filter (!skip.contains ·)).flatMap s.pushes
  let ids := batch.map fun r => (r.author, r.counter)
  let head := (batch.filter fun r => !refuse.contains (r.author, r.counter - 1)).foldl apply s.head
  { s with head, gone := s.gone ++ ids, fields := s.fields.map (·.step (.land head ids)) }

/-- Runs one op, and the line it prints. -/
def exec (ss : Array Session) (i : Nat) : Op → Except String (Array Session × Json)
  | .write fi m ops => do
    let s := (ss.getD fi (Session.empty "" 0)).write m (ops.map (·.1))
    return (ss.set! fi s, line i s.kind s [m])
  | .deliver fi m a => do
    let s ← (ss.getD fi (Session.empty "" 0)).deliver m a
    return (ss.set! fi s, line i s.kind s [m])
  | .land fi order skip refuse => do
    let s := (ss.getD fi (Session.empty "" 0)).land order skip refuse
    return (ss.set! fi s, line i s.kind s (List.range s.fields.size))

/-! ## JSON -/

def topJson : TOp × Nat → Json
  | (.put x p, at_) => Json.arr #["put", toJson x, (p.map toJson).getD Json.null, toJson at_]
  | (.drop x, _) => Json.arr #["drop", toJson x]

def nats (l : List Nat) : Json := Json.arr (l.map toJson).toArray

def opJson (fields : Array String) : Op → Json
  | .write fi m ops => Json.arr #["write", fields.getD fi "", toJson m,
      Json.arr (ops.map topJson).toArray]
  | .deliver fi m a => Json.arr #["deliver", fields.getD fi "", toJson m, toJson a]
  | .land fi order skip refuse => Json.arr #["land", fields.getD fi "", nats order, nats skip,
      Json.arr (refuse.map fun (a, k) => nats [a, k]).toArray]

def natsOf (j : Json) : Except String (List Nat) := do
  (← j.getArr?).toList.mapM (·.getNat?)

def topOf (j : Json) : Except String (TOp × Nat) := do
  let a ← j.getArr?
  match ← (a.getD 0 Json.null).getStr? with
  | "put" =>
    let p := (a.getD 2 Json.null).getNat?.toOption
    return (.put (← (a.getD 1 Json.null).getNat?) p, (a.getD 3 Json.null).getNat?.toOption.getD 0)
  | "drop" => return (.drop (← (a.getD 1 Json.null).getNat?), 0)
  | k => throw s!"no tree op {k}"

def opOf (fields : Array String) (j : Json) : Except String Op := do
  let a ← j.getArr?
  let at_ (i : Nat) : Json := a.getD i Json.null
  let some fi := fields.findIdx? (· == ((at_ 1).getStr?.toOption.getD "")) | throw "no field"
  match ← (at_ 0).getStr? with
  | "write" => return .write fi (← (at_ 2).getNat?) (← (← (at_ 3).getArr?).toList.mapM topOf)
  | "deliver" => return .deliver fi (← (at_ 2).getNat?) (← (at_ 3).getNat?)
  | "land" =>
    let refuse ← (← (at_ 4).getArr?).toList.mapM fun r => do
      match ← natsOf r with
      | [x, k] => pure (x, k)
      | _ => throw "a refusal is [author, frame]"
    return .land fi (← natsOf (at_ 2)) (← natsOf (at_ 3)) refuse
  | k => throw s!"no op {k}"

/-! ## The generator -/

def MEMBERS : Nat := 4
def FIELDS : Array String := #["list", "tree"]

/-- One write over the member's view, as `chunk held session`'s plain mix writes: a fifth of the
time an item goes (a tree's root with no child, or a root's child), else a new item goes in at a
random place, in a tree half the time under a root. -/
def drawWrite (d : Draw) (kind : String) (view : Tree) (unique : Nat) : Draw × List (TOp × Nat) :=
  let standing := standingOf view
  let roots := (standing.filter (·.2.isNone)).map (·.1)
  let under (r : Nat) := (standing.filter (·.2 == some r)).map (·.1)
  let (d, drop) := d.next 5
  if drop == 0 && !roots.isEmpty then
    let (d, k) := d.next roots.length
    let root := roots.getD k 0
    let kids := under root
    if kind == "tree" && !kids.isEmpty then
      let (d, c) := d.next kids.length
      (d, [(.drop (kids.getD c 0), 0)])
    else (d, [(.drop root, 0)])
  else
    let (d, at_) := d.next (roots.length + 1)
    let (d, nest) := d.next 2
    if kind == "tree" && nest == 0 && !roots.isEmpty then
      let (d, k) := d.next roots.length
      let root := roots.getD k 0
      let (d, at_) := d.next ((under root).length + 1)
      (d, [(.put unique (some root), at_)])
    else (d, [(.put unique none, at_)])

structure Gen where
  d : Draw
  ss : Array Session
  ops : Array Op := #[]
  step : Nat := 0

def Gen.run (g : Gen) (op : Op) : Gen :=
  match exec g.ss g.step op with
  | .ok (ss, _) => { g with ss, ops := g.ops.push op, step := g.step + 1 }
  | .error _ => g

/-- Places every ready frame of field `fi`, a pass at a time, until none is ready. -/
partial def Gen.drain (g : Gen) (fi : Nat) : Gen :=
  let s := g.ss.getD fi (Session.empty "" 0)
  let ready := (List.range MEMBERS).flatMap fun m =>
    ((List.range MEMBERS).filter fun a => a != m && (s.ready m a).isSome).map (m, ·)
  if ready.isEmpty then g else
  (ready.foldl (fun g (m, a) => g.run (.deliver fi m a)) g).drain fi

/-- Places some ready frames of field `fi`: each pair in a drawn order, half the time. -/
def Gen.some (g : Gen) (fi : Nat) : Gen := Id.run do
  let mut g := g
  let pairs := (List.range MEMBERS).flatMap fun m =>
    ((List.range MEMBERS).filter (· != m)).map (m, ·)
  let (d, order) := g.d.shuffle (List.range pairs.length)
  g := { g with d }
  for k in order do
    let (m, a) := pairs.getD k (0, 0)
    let (d, go) := g.d.next 2
    g := { g with d }
    if go == 0 && ((g.ss.getD fi (Session.empty "" 0)).ready m a).isSome then
      g := g.run (.deliver fi m a)
  return g

/-- Member 1's frames no other member's record saw: the deployment may refuse them. -/
def refusable (s : Session) : List (Nat × Nat) :=
  let seen := (List.range s.frames.size).filter (· != 1) |>.foldl (fun acc a =>
    (s.frames.getD a #[]).foldl (fun acc fr => max acc (fr.seen.getD 1 0)) acc) 0
  ((List.range (s.frames.getD 1 #[]).size).filter (seen ≤ ·)).map (1, ·)

def Gen.land (g : Gen) (fi : Nat) (skipping refusing : Bool) : Gen :=
  let (d, order) := g.d.shuffle (List.range MEMBERS)
  let (d, sk) := d.next 3
  let (d, who) := d.next MEMBERS
  let skip := if skipping && sk == 0 then [who] else []
  let s := g.ss.getD fi (Session.empty "" 0)
  { g with d }.run (.land fi order skip (if refusing then refusable s else []))

def gen (seed n : Nat) : Json := Id.run do
  let mut g : Gen := { d := ⟨seed⟩, ss := FIELDS.map (Session.empty · MEMBERS) }
  for i in [0:n] do
    let (d, fi) := g.d.next FIELDS.size
    let (d, m) := d.next MEMBERS
    let s := g.ss.getD fi (Session.empty "" 0)
    let (d, ops) := drawWrite d s.kind (s.fields.getD m {}).view (i + 1)
    g := { g with d }.run (.write fi m ops)
    g := g.some fi
    if (i + 1) % 8 == 0 then
      for fj in [0:FIELDS.size] do
        g := g.drain fj
        let (d, rounds) := g.d.next 2
        g := { g with d }
        for _ in [0:rounds + 1] do
          g := g.land fj true false
  for fj in [0:FIELDS.size] do
    g := g.drain fj
    for _ in [0:2 * MEMBERS] do
      let s := g.ss.getD fj (Session.empty "" 0)
      if s.fields.all (·.pending.isEmpty) then break
      g := g.land fj false true
  Json.mkObj [("domain", "held"), ("seed", toJson seed), ("n", toJson n),
    ("members", toJson MEMBERS), ("fields", Json.arr (FIELDS.map Json.str)),
    ("ops", Json.arr (g.ops.map (opJson FIELDS)))]

def check (j : Json) : Except String (Array Json) := do
  let members ← (← j.getObjVal? "members").getNat?
  let fields ← (← (← j.getObjVal? "fields").getArr?).mapM (·.getStr?)
  let ops ← (← (← j.getObjVal? "ops").getArr?).toList.mapM (opOf fields)
  let mut ss := fields.map (Session.empty · members)
  let mut out := #[]
  for (op, i) in ops.zipIdx do
    let (ss', l) ← exec ss i op
    ss := ss'
    out := out.push l
  return out

end Oracle.Held
