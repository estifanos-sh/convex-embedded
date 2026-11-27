import Lean.Data.Json
import Std.Data.HashMap
import Embedded.Held
import Oracle.Draw

/-!
# `lake exe oracle held`: a session's held views as an oracle

`gen <seed> <n>` prints a trace of `n` writes by the session's members to its fields: a list, a
tree, a set, a count, a map and a text in the plain mix, and a list and a tree in each mix
`chunk held session` runs (`moves`: items move, a list's change too; `blind`: no member places
member 0's frames; `undo`: a write after an add takes the item back half the time; `capped`: a
member pushes two records a landing; every mix but `plain` moves). Frames are placed from the
others' in a causal order drawn from the seed, a member holding an author's frames out of its
view until it answers the author's status, which it does a third of the times it places one
(`docs/spec/sync/peers.yaml, Released`); every eighth write of a field, its frames are all
placed and the deployment lands one or two rounds, a member left out of a round now and then; at
the end the rest land, the deployment refusing member 1's records no other member's record saw.
`check <trace>` replays one through `Embedded.Held.Field.step` over `hap` and prints one line per
op: the views of the members the op changed (the writer, the placing or answering member, or
every member after a landing, the view the late status window leaves), a list's, set's or tree's
the standing items as `[item, parent]` sorted by item, a count's its sum, a map's its keys'
values, a text's its standing chars sorted.
`bench/merge/src/merge/chunk/heldtrace.rs` prints the same lines over the real held
containers.

The trace: `domain`, `seed`, `n`, `members`, `fields` (each a kind, then its mix unless `plain`)
and `ops`, each
- `["write", field, member, ops]`, an op `["put", item, parent or null, after or null]` (right
  after its sibling `after`, else first among its siblings), `["drop", item]`, `["move", item,
  parent or null, after or null, from]` (`from` the parent its author saw it under, or null), `["mark", item, w]` (a list item's field `w` set: the model's `mark`, writing its entry), `["sum", d]` or
  `["key", k, v]` (key `k<k>` put to `v`), `["ins", x, after or null]` (a text's char `x` right
  after the char `after`, else first) or `["del", x]` (char `x` struck); a list's move names no
  sibling: the port moves the
  item two places or more, to the front or the end, so its diff moves that item and no other;
- `["deliver", field, member, author]`: the member places the author's next frame;
- `["decide", field, member, author]`: the member answers the author's status, so the author's
  frames it held out enter its view;
- `["land", field, order, skip, refuse, cap]`: each member of `order` not in `skip` pushes its own
  records up to the first that waits (`Embedded.Held.waits`), at most `cap` of them unless it is
  null, the deployment folds them in that order but the `[author, frame]` of `refuse`, which it
  refuses, and every member lands the round.
-/

open Lean Embedded Embedded.Held

namespace Oracle.Held

abbrev HField := Embedded.Held.Field HState HOp

def HField.empty : HField := Field.init HState.empty

/-- A write's op as the trace spells it: a tree's, a put or a move right after the sibling
`after` (none: first among its siblings), which the model keeps no order of; a list item's change
to `w`, a count's sum, a map key's put, a text's char inserted right after the char `after`
(none: first), or struck. -/
inductive WOp where
  | tree (o : TOp) (after : Option Nat)
  | mark (x w : Nat)
  | sum (d : Nat)
  | key (k v : Nat)
  | ins (x : Nat) (after : Option Nat)
  | del (x : Nat)

/-- What the op is to the model: a list item's change writes its entry and moves no item. -/
def WOp.model : WOp → HOp
  | .tree o _ => .inl o
  | .mark x _ => .inl (.mark x)
  | .sum d => .inr (.inl (.sum [] d))
  | .key k v => .inr (.inl (.put [k] (.val v)))
  | .ins x _ => .inr (.inr (.ins x))
  | .del x => .inr (.inr (.del x))

/-- A frame as its author sent it: the record, how many of each author's frames the author had
placed, and the placed records its view held. -/
structure Frame where
  held : Rec HOp
  seen : Array Nat
  saw : List (Nat × Nat)

/-- One field's session: its kind and mix, each member's field, stamp and placements, every
author's frames, the deployment's head and the records it admitted or refused. -/
structure Session where
  name : String
  kind : String
  mix : String
  fields : Array HField
  stamps : Array Nat
  placed : Array (Array Nat)
  frames : Array (Array Frame)
  head : HState := HState.empty
  gone : Std.HashSet (Nat × Nat) := {}

def Session.empty (name : String) (members : Nat) : Session :=
  let words := name.splitOn " "
  { name, kind := words.headD "", mix := (words.drop 1).headD "plain",
    fields := Array.replicate members HField.empty, stamps := Array.replicate members 0,
    placed := Array.replicate members (Array.replicate members 0),
    frames := Array.replicate members #[] }

inductive Op where
  | write (field m : Nat) (ops : List WOp)
  | deliver (field m a : Nat)
  | land (field : Nat) (order skip : List Nat) (refuse : List (Nat × Nat)) (cap : Option Nat)
  | decide (field m a : Nat)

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
  let k := t.length + 1
  (t.filter fun (x, _) => climbs k (some x)).mergeSort (fun a b => a.1 ≤ b.1)

def KEYS : Nat := 8

/-- A map key's value in a view, none where no put stands. -/
def keyed (s : HState) (k : Nat) : Option Nat :=
  match (s.2.1 [k]).content with
  | .val v => some v
  | _ => none

/-- A view as the line shows it: a count's sum, a map's keys, a text's standing chars, else the
standing items. -/
def shown (kind : String) (s : HState) : Json :=
  match kind with
  | "text" => Json.arr ((s.2.2.mergeSort (· ≤ ·)).map toJson).toArray
  | "count" => match (s.2.1 []).content with
    | .count c => toJson c
    | .val v => toJson v
    | .none => toJson (0 : Nat)
  | "map" => Json.mkObj ((List.range KEYS).filterMap fun k =>
      (keyed s k).map fun v => (s!"k{k}", toJson v))
  | _ => Json.arr ((standingOf s.1.1).map fun (x, p) =>
      Json.arr #[toJson x, (p.map toJson).getD Json.null]).toArray

def viewsJson (s : Session) (ms : List Nat) : Json :=
  Json.mkObj (ms.map fun m => (toString m, shown s.kind (s.fields.getD m HField.empty).view))

def line (i : Nat) (s : Session) (ms : List Nat) : Json :=
  Json.mkObj [("step", toJson i), ("field", Json.str s.name), ("views", viewsJson s ms)]

def Session.own (s : Session) (m : Nat) : List (Rec HOp) :=
  (s.fields.getD m HField.empty).pending.filter (·.author == m)

/-- The member's own records a push takes: up to the first that waits, at most `cap`. -/
def Session.pushes (s : Session) (cap : Option Nat) (m : Nat) : List (Rec HOp) :=
  let f := s.fields.getD m HField.empty
  let under := f.under hap
  let going := (s.own m).takeWhile fun r =>
    let saw := ((s.frames.getD m #[]).getD (r.counter - 1) ⟨r, #[], []⟩).saw
    !waits hrests under f.view saw r
  match cap with
  | some k => going.take k
  | none => going

def Session.write (s : Session) (m : Nat) (ops : List HOp) : Session :=
  let f := s.fields.getD m HField.empty
  let seq := (s.frames.getD m #[]).size
  let stamp := s.stamps.getD m 0 + 1
  let r : Rec HOp := ⟨stamp, m, seq + 1, ops⟩
  let saw := (f.pending.filter (·.author != m)).map fun p => (p.author, p.counter)
  let frame : Frame := ⟨r, s.placed.getD m #[], saw⟩
  { s with fields := s.fields.set! m (f.step hap (.write r)), stamps := s.stamps.set! m stamp,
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
  let f := s.fields.getD m HField.empty
  let f := if s.gone.contains (fr.held.author, fr.held.counter) then f
    else f.step hap (.place fr.held)
  return { s with fields := s.fields.set! m f,
                  stamps := s.stamps.set! m (max (s.stamps.getD m 0) fr.held.stamp),
                  placed := s.placed.set! m ((s.placed.getD m #[]).modify a (· + 1)) }

/-- Member `m` answers author `a`'s status, once. -/
def Session.decide (s : Session) (m a : Nat) : Except String Session := do
  let f := s.fields.getD m HField.empty
  if a == m || f.decided.contains a then throw s!"member {m} has answered author {a} already"
  return { s with fields := s.fields.set! m (f.step hap (.decide a)) }

def Session.land (s : Session) (order skip : List Nat) (refuse : List (Nat × Nat))
    (cap : Option Nat) : Session :=
  let batch := (order.filter (!skip.contains ·)).flatMap (s.pushes cap)
  let ids := batch.map fun r => (r.author, r.counter)
  let head := (batch.filter fun r => !refuse.contains (r.author, r.counter - 1)).foldl hap s.head
  { s with head, gone := ids.foldl (·.insert ·) s.gone, fields := s.fields.map (·.step hap (.land head ids)) }

/-- Runs one op, and the line it prints. -/
def exec (ss : Array Session) (i : Nat) : Op → Except String (Array Session × Json)
  | .write fi m ops => do
    let s := (ss.getD fi (Session.empty "" 0)).write m (ops.map WOp.model)
    return (ss.set! fi s, line i s [m])
  | .deliver fi m a => do
    let s ← (ss.getD fi (Session.empty "" 0)).deliver m a
    return (ss.set! fi s, line i s [m])
  | .land fi order skip refuse cap => do
    let s := (ss.getD fi (Session.empty "" 0)).land order skip refuse cap
    return (ss.set! fi s, line i s (List.range s.fields.size))
  | .decide fi m a => do
    let s ← (ss.getD fi (Session.empty "" 0)).decide m a
    return (ss.set! fi s, line i s [m])

/-! ## JSON -/

def parentJson (p : Option Nat) : Json := (p.map toJson).getD Json.null

def wopJson : WOp → Json
  | .tree (.put x p) after => Json.arr #["put", toJson x, parentJson p, parentJson after]
  | .tree (.drop x) _ => Json.arr #["drop", toJson x]
  | .tree (.move x p was) after =>
    Json.arr #["move", toJson x, parentJson p, parentJson after, parentJson was]
  | .tree (.mark x) _ => Json.arr #["mark", toJson x, toJson (0 : Nat)]
  | .mark x w => Json.arr #["mark", toJson x, toJson w]
  | .sum d => Json.arr #["sum", toJson d]
  | .key k v => Json.arr #["key", toJson k, toJson v]
  | .ins x after => Json.arr #["ins", toJson x, parentJson after]
  | .del x => Json.arr #["del", toJson x]

def nats (l : List Nat) : Json := Json.arr (l.map toJson).toArray

def opJson (fields : Array String) : Op → Json
  | .write fi m ops => Json.arr #["write", fields.getD fi "", toJson m,
      Json.arr (ops.map wopJson).toArray]
  | .deliver fi m a => Json.arr #["deliver", fields.getD fi "", toJson m, toJson a]
  | .land fi order skip refuse cap => Json.arr #["land", fields.getD fi "", nats order, nats skip,
      Json.arr (refuse.map fun (a, k) => nats [a, k]).toArray, (cap.map toJson).getD Json.null]
  | .decide fi m a => Json.arr #["decide", fields.getD fi "", toJson m, toJson a]

def natsOf (j : Json) : Except String (List Nat) := do
  (← j.getArr?).toList.mapM (·.getNat?)

def wopOf (j : Json) : Except String WOp := do
  let a ← j.getArr?
  let nat (i : Nat) : Except String Nat := (a.getD i Json.null).getNat?
  let parent : Option Nat := (a.getD 2 Json.null).getNat?.toOption
  let after : Option Nat := (a.getD 3 Json.null).getNat?.toOption
  match ← (a.getD 0 Json.null).getStr? with
  | "put" => return .tree (.put (← nat 1) parent) after
  | "drop" => return .tree (.drop (← nat 1)) none
  | "move" => return .tree (.move (← nat 1) parent (a.getD 4 Json.null).getNat?.toOption) after
  | "mark" => return .mark (← nat 1) (← nat 2)
  | "sum" => return .sum (← nat 1)
  | "key" => return .key (← nat 1) (← nat 2)
  | "ins" => return .ins (← nat 1) parent
  | "del" => return .del (← nat 1)
  | k => throw s!"no write op {k}"

def opOf (fields : Array String) (j : Json) : Except String Op := do
  let a ← j.getArr?
  let at_ (i : Nat) : Json := a.getD i Json.null
  let some fi := fields.findIdx? (· == ((at_ 1).getStr?.toOption.getD "")) | throw "no field"
  match ← (at_ 0).getStr? with
  | "write" => return .write fi (← (at_ 2).getNat?) (← (← (at_ 3).getArr?).toList.mapM wopOf)
  | "deliver" => return .deliver fi (← (at_ 2).getNat?) (← (at_ 3).getNat?)
  | "land" =>
    let refuse ← (← (at_ 4).getArr?).toList.mapM fun r => do
      match ← natsOf r with
      | [x, k] => pure (x, k)
      | _ => throw "a refusal is [author, frame]"
    return .land fi (← natsOf (at_ 2)) (← natsOf (at_ 3)) refuse (at_ 5).getNat?.toOption
  | "decide" => return .decide fi (← (at_ 2).getNat?) (← (at_ 3).getNat?)
  | k => throw s!"no op {k}"

/-! ## The generator -/

def MEMBERS : Nat := 4
def FIELDS : Array String := #["list", "tree", "set", "count", "map", "text", "list moves",
  "tree moves",
  "list blind", "tree blind", "list undo", "tree undo", "list capped", "tree capped"]

/-- A sibling to land right after, drawn among `siblings` or none (first among them). -/
def drawAfter (d : Draw) (siblings : List Nat) : Draw × Option Nat :=
  let (d, k) := d.next (siblings.length + 1)
  (d, if k == 0 then none else siblings[k - 1]?)

/-- One write over the member's view, as `chunk held session`'s mixes write: a count's sum of one
to five, a map key's count moved by one; in the `undo` mix, after an add, the added item taken
back half the time; in a mix that moves, a third of the time a list's item moved (where four
stand) or changed, a tree's child lifted to the roots or
a leaf root put under another; else a fifth of the time an item goes (a tree's root with no
child, or a root's child), or a new item goes in after a drawn sibling, in a tree half the time
under a root. -/
def drawWrite (d : Draw) (s : Session) (view : HState) (unique : Nat) (taking : Option Nat) :
    Draw × List WOp := Id.run do
  let standing := standingOf view.1.1
  let roots := (standing.filter (·.2.isNone)).map (·.1)
  let kids : Std.HashMap Nat (Array Nat) := standing.foldl (fun m (x, p) => match p with
    | some r => m.insert r ((m.getD r #[]).push x)
    | none => m) {}
  let under (r : Nat) := (kids.getD r #[]).toList
  let mut d := d
  if s.kind == "count" then
    let (d', k) := d.next 5
    return (d', [.sum (k + 1)])
  if s.kind == "map" then
    let (d', k) := d.next KEYS
    return (d', [.key k ((keyed view k).getD 0 + 1)])
  if s.kind == "text" then
    let chars := view.2.2.mergeSort (· ≤ ·)
    let (d', strike) := d.next 5
    if strike == 0 && !chars.isEmpty then
      let (d', k) := d'.next chars.length
      return (d', [.del (chars.getD k 0)])
    let (d', after) := drawAfter d' chars
    return (d', [.ins unique after])
  if s.mix == "undo" then
    if let some x := taking then
      let (d', u) := d.next 2
      d := d'
      if u == 0 && standing.any (·.1 == x) then return (d, [.tree (.drop x) none])
  if s.mix != "plain" && roots.length > 1 then
    let (d', mv) := d.next 3
    d := d'
    if mv == 0 then
      if s.kind == "list" then
        let (d', k) := d.next roots.length
        let (d', change) := d'.next 2
        let x := roots.getD k 0
        if change == 0 && roots.length ≥ 4 then return (d', [.tree (.move x none none) none])
        return (d', [.mark x unique])
      let leaves := (roots.filter fun r => (under r).isEmpty).toArray
      let lifts := (roots.flatMap fun r => (under r).map fun c => (TOp.move c none (some r), roots)).toArray
      let l := leaves.size
      let total := lifts.size + l * (l - 1)
      if total != 0 then
        let (d', k) := d.next total
        let (o, siblings) := if k < lifts.size then lifts.getD k (.move 0 none none, []) else
          let j := k - lifts.size
          let i := j / (l - 1)
          let r := j % (l - 1)
          let y := if r < i then leaves.getD r 0 else leaves.getD (r + 1) 0
          (TOp.move (leaves.getD i 0) (some y) none, [])
        let (d', after) := drawAfter d' siblings
        return (d', [.tree o after])
  let (d', drop) := d.next 5
  d := d'
  if drop == 0 && !roots.isEmpty then
    let (d', k) := d.next roots.length
    let root := roots.getD k 0
    let kids := under root
    if s.kind == "tree" && !kids.isEmpty then
      let (d', c) := d'.next kids.length
      return (d', [.tree (.drop (kids.getD c 0)) none])
    return (d', [.tree (.drop root) none])
  let (d', nest) := d.next 2
  if s.kind == "tree" && nest == 0 && !roots.isEmpty then
    let (d', k) := d'.next roots.length
    let root := roots.getD k 0
    let (d', after) := drawAfter d' (under root)
    return (d', [.tree (.put unique (some root)) after])
  let (d', after) := drawAfter d' (if s.kind == "set" then [] else roots)
  return (d', [.tree (.put unique none) after])

structure Gen where
  d : Draw
  ss : Array Session
  ops : Array Op := #[]
  step : Nat := 0
  /-- Each field's writes, and each member's item its last write added. -/
  writes : Array Nat := FIELDS.map fun _ => 0
  added : Array (Array (Option Nat)) := FIELDS.map fun _ => Array.replicate MEMBERS none

def apply (ss : Array Session) : Op → Except String (Array Session)
  | .write fi m ops => do
    let s := (ss.getD fi (Session.empty "" 0)).write m (ops.map WOp.model)
    return ss.set! fi s
  | .deliver fi m a => do
    let s ← (ss.getD fi (Session.empty "" 0)).deliver m a
    return ss.set! fi s
  | .land fi order skip refuse cap => do
    let s := (ss.getD fi (Session.empty "" 0)).land order skip refuse cap
    return ss.set! fi s
  | .decide fi m a => do
    let s ← (ss.getD fi (Session.empty "" 0)).decide m a
    return ss.set! fi s

def Gen.run (g : Gen) (op : Op) : Gen :=
  match apply g.ss op with
  | .ok ss => { g with ss, ops := g.ops.push op, step := g.step + 1 }
  | .error _ => g

/-- Whether member `m` places author `a`'s frames of the session: in the `blind` mix no member
places member 0's. -/
def places (s : Session) (m a : Nat) : Bool := a != m && !(s.mix == "blind" && a == 0)

/-- Member `m` places author `a`'s next frame of field `fi` and, a third of the times it has not
answered the author's status yet, answers it. -/
def Gen.place (g : Gen) (fi m a : Nat) : Gen :=
  let g := g.run (.deliver fi m a)
  let (d, k) := g.d.next 3
  let g := { g with d }
  let f := (g.ss.getD fi (Session.empty "" 0)).fields.getD m HField.empty
  if k == 0 && !f.decided.contains a then g.run (.decide fi m a) else g

/-- Places every ready frame of field `fi`, a pass at a time, until none is ready. -/
partial def Gen.drain (g : Gen) (fi : Nat) : Gen :=
  let s := g.ss.getD fi (Session.empty "" 0)
  let ready := (List.range MEMBERS).flatMap fun m =>
    ((List.range MEMBERS).filter fun a => places s m a && (s.ready m a).isSome).map (m, ·)
  if ready.isEmpty then g else
  (ready.foldl (fun g (m, a) => g.place fi m a) g).drain fi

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
    let s := g.ss.getD fi (Session.empty "" 0)
    if go == 0 && places s m a && (s.ready m a).isSome then
      g := g.place fi m a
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
  let cap := if s.mix == "capped" || s.mix == "blind" then Option.some 2 else none
  { g with d }.run (.land fi order skip (if refusing then refusable s else []) cap)

def gen (seed n : Nat) : Json := Id.run do
  let mut g : Gen := { d := ⟨seed⟩, ss := FIELDS.map (Session.empty · MEMBERS) }
  for i in [0:n] do
    let (d, fi) := g.d.next FIELDS.size
    let (d, m) := d.next MEMBERS
    let s := g.ss.getD fi (Session.empty "" 0)
    let taking := (g.added.getD fi #[]).getD m none
    let (d, ops) := drawWrite d s (s.fields.getD m HField.empty).view (i + 1) taking
    let adds := ops.findSome? fun | .tree (.put x _) _ => some x | _ => none
    g := { g with d, added := g.added.modify fi (·.set! m adds) }
    g := g.run (.write fi m ops)
    g := g.some fi
    g := { g with writes := g.writes.modify fi (· + 1) }
    if g.writes.getD fi 0 % 8 == 0 then
      g := g.drain fi
      let (d, rounds) := g.d.next 2
      g := { g with d }
      for _ in [0:rounds + 1] do
        g := g.land fi true false
  for fj in [0:FIELDS.size] do
    g := g.drain fj
    for _ in [0:4 * MEMBERS] do
      let s := g.ss.getD fj (Session.empty "" 0)
      if s.fields.all (·.pending.isEmpty) then break
      g := g.land fj false true
  Json.mkObj [("domain", "held"), ("seed", toJson seed), ("n", toJson n),
    ("members", toJson MEMBERS), ("fields", Json.arr (FIELDS.map Json.str)),
    ("ops", Json.arr (g.ops.map (opJson FIELDS)))]

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  let members ← liftExcept (do (← j.getObjVal? "members").getNat?)
  let fields ← liftExcept (do (← (← j.getObjVal? "fields").getArr?).mapM (·.getStr?))
  let ops ← liftExcept (do (← (← j.getObjVal? "ops").getArr?).toList.mapM (opOf fields))
  let mut ss := fields.map (Session.empty · members)
  for (op, i) in ops.zipIdx do
    let (ss', l) ← liftExcept (exec ss i op)
    ss := ss'
    emit l

end Oracle.Held
