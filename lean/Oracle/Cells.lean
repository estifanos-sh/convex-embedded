import Lean.Data.Json
import Std.Data.HashMap
import Embedded.Cells

/-!
# `oracle cells sweep`

Four sweeps, one line of JSON. Each change of a list of pending ops, or of the head, compares the
whole fold with the view that stands only what the change names.

`flat`: three keyed names (`Embedded.Cells.moved_only`). A change is one op inserted at a
position, one removed, or the head's entry at one name replaced. Ranks, values and floors are from
`{0, 1, 2}`. Lists of up to two ops take every op, 55 edits at each name; lists of up to six take
one edit of each of the five forms at each name.

`keyed`: six names under two first keys, a map under a map among them (`Under.restood`). Every
form of `Under.Op` at every name, framed at ranks 1 to 3 and unframed, values and differences from
`{1, 2}`; a change is one op inserted, one removed, or one landed on the head. The empty head and
every head one or two ops give take lists of up to one op; the empty head takes lists of up to two,
and of up to four over one op of each form at each name. The control stands again only the names the change
names, each at the whole fold's own entry: the op's name, the heads above it and, for a strip,
the names under it, or the names whose head entry a landing changed. It must differ.

`marks`: three characters (`Chars.stand`), lists of up to three ops. The control keeps the old
view's mark and stands only the inserts and deletes. It must differ.

`orders`: every set of up to four framed puts, takes and strips with distinct ranks over the six
names, in every order, over the empty head: the sets whose shown names differ between two orders
under `Under.step` and under `Under.mended`. The `Kinded` counts are those among the sets a schema
can write, where no put or take names a name another op of the set is under.
-/

open Lean (Json)
open Embedded.Cells

namespace Oracle.Cells

def small : List Int := [0, 1, 2]

def ranks : List Rank := [0, 1, 2]

def values : List (Option Int) := none :: small.map some

def floors : List (Option Rank) := none :: ranks.map some

def every : List Edit :=
  small.map .put ++ [.unset] ++ small.map .count ++
    ranks.flatMap (fun r => values.map (.framed r)) ++
    ranks.flatMap (fun r => small.flatMap fun d => floors.map (.over r d))

def forms : List Edit := [.put 2, .unset, .count 1, .framed 1 (some 0), .over 2 1 (some 1)]

def names : List Name := [0, 1, 2]

def atNames (edits : List Edit) : List (Name × Edit) :=
  names.flatMap fun n => edits.map (n, ·)

def entries : List Slot := values.flatMap fun v => floors.map (⟨v, ·⟩)

def base : Field
  | 0 => ⟨none, none⟩
  | 1 => ⟨some 0, none⟩
  | _ => ⟨some 1, some 1⟩

structure Tally where
  lists : Nat := 0
  changes : Nat := 0
  differed : Nat := 0
  largestWork : Nat := 0
  first : Option String := none

/-- One change at name `changed`: `old` is the view before it, `head` and `ops` are after it. -/
def Tally.judge (t : Tally) (old head : Field) (ops : List (Name × Edit)) (changed : Name) : Tally :=
  let filed := named changed ops
  let stood := stand (head changed) filed
  let whole := view head ops
  let same := names.all fun n => whole n == if n = changed then stood else old n
  { t with
    changes := t.changes + 1
    differed := if same then t.differed else t.differed + 1
    largestWork := max t.largestWork filed.length
    first :=
      if same then t.first
      else t.first <|> some s!"changed name {changed}, pending after: {reprStr ops}" }

def Tally.list (t : Tally) (alphabet : List (Name × Edit)) (ops : List (Name × Edit)) : Tally :=
  let slots := (names.map (view base ops)).toArray
  let old : Field := fun n => slots.getD n ⟨none, none⟩
  let t := { t with lists := t.lists + 1 }
  let t := (List.range (ops.length + 1)).foldl (init := t) fun t i =>
    alphabet.foldl (init := t) fun t op => t.judge old base (ops.insertIdx i op) op.1
  let t := ops.zipIdx.foldl (init := t) fun t (op, i) => t.judge old base (ops.eraseIdx i) op.1
  names.foldl (init := t) fun t n =>
    (entries.filter (· != base n)).foldl (init := t) fun t s =>
      t.judge old (fun m => if m = n then s else base m) ops n

/-- Every list of up to `more` further ops of the alphabet after `ops`. -/
def walk (alphabet : List (Name × Edit)) : Nat → List (Name × Edit) → Tally → Tally
  | 0, ops, t => t.list alphabet ops
  | more + 1, ops, t =>
    alphabet.foldl (init := t.list alphabet ops) fun t op => walk alphabet more (ops ++ [op]) t

def Tally.add (a b : Tally) : Tally :=
  { lists := a.lists + b.lists
    changes := a.changes + b.changes
    differed := a.differed + b.differed
    largestWork := max a.largestWork b.largestWork
    first := a.first <|> b.first }

/-- `walk` from the empty list, one task for each first op. -/
def walked (alphabet : List (Name × Edit)) (more : Nat) : Tally :=
  let under := alphabet.map fun op => Task.spawn fun _ => walk alphabet more [op] {}
  under.foldl (fun t task => t.add task.get) (({} : Tally).list alphabet [])

/-! ## What the keyed, marks and orders sweeps count -/

structure Count where
  lists : Nat := 0
  changes : Nat := 0
  differed : Nat := 0
  control : Nat := 0
  largestWork : Nat := 0
  first : Option String := none

def Count.add (a b : Count) : Count :=
  { lists := a.lists + b.lists
    changes := a.changes + b.changes
    differed := a.differed + b.differed
    control := a.control + b.control
    largestWork := max a.largestWork b.largestWork
    first := a.first <|> b.first }

@[inline] def Count.judge (t : Count) (same control : Bool) (work : Nat) (show_ : Unit → String) : Count :=
  { t with
    changes := t.changes + 1
    differed := if same then t.differed else t.differed + 1
    control := if control then t.control else t.control + 1
    largestWork := max t.largestWork work
    first := if same then t.first else t.first <|> some (show_ ()) }

def Count.json (t : Count) : Json :=
  Json.mkObj
    [("changes", t.changes), ("control", t.control), ("differed", t.differed),
      ("largestWork", t.largestWork), ("lists", t.lists)]

def joined (tasks : List (Task Count)) : Count := tasks.foldl (fun t task => t.add task.get) {}

/-! ## Keyed tables

A state over the six names is one number, a byte a name, so that the whole sweep is table look-ups.
The bytes hold every entry these ops give: values to 14, ranks of principal 0 to 7. -/

deriving instance Inhabited for Embedded.Cells.Under.Op, Embedded.Cells.Chars.Op,
  Embedded.Cells.Text.State

namespace Keyed

open Embedded.Cells (Under.Op Under.Entry Under.State Under.Rank Under.Path)

def names : List Under.Path := [[0], [0, 0], [0, 1], [0, 0, 0], [1], [1, 0]]

def paths : Array Under.Path := names.toArray

def pack (e : Under.Entry) : Nat :=
  let value := match e.value with
    | none => 0
    | some v => if 0 ≤ v ∧ v ≤ 14 then v.toNat + 1 else panic! "a value past a byte"
  let floor := match e.floor with
    | none => 0
    | some f => if f.principal = 0 ∧ 0 < f.number ∧ f.number ≤ 7 then f.number
      else panic! "a rank past a byte"
  value * 16 + floor * 2 + e.strip.toNat

def unpack (b : Nat) : Under.Entry :=
  ⟨if b / 16 = 0 then none else some (Int.ofNat (b / 16 - 1)),
    if b / 2 % 8 = 0 then none else some ⟨0, b / 2 % 8⟩, b % 2 = 1⟩

def byte (code i : Nat) : Nat := code >>> (8 * i) &&& 255

def table (code : Nat) : Array Under.Entry := paths.mapIdx fun i _ => unpack (byte code i)

def state (a : Array Under.Entry) : Under.State := fun n =>
  match paths.idxOf? n with
  | some i => a.getD i Embedded.Cells.Under.blank
  | none => Embedded.Cells.Under.blank

/-- One step of `step` over a state's table. -/
def apply (step : Under.State → Under.Op → Under.State) (code : Nat) (op : Under.Op) : Nat :=
  let f := step (state (table code)) op
  paths.foldr (fun n code => code * 256 + pack (f n)) 0

def mask (p : Under.Path → Bool) : Nat :=
  paths.foldr (fun n code => code * 256 + if p n then 255 else 0) 0

/-- The names of the cell of first key `c`. -/
def cell (c : Nat) : Nat := mask fun n => n.head? = some c

def key (op : Under.Op) : Nat := op.path.headD 0

/-- The names an op names: its own, the heads above it and, for a strip, those under it. -/
def named (op : Under.Op) : Nat :=
  mask fun n => n.isPrefixOf op.path || match op with
    | .strip p _ => p.isPrefixOf n
    | _ => false

/-- The names whose entries differ between two states. -/
def moved (a b : Nat) : Nat :=
  (List.range paths.size).foldl (init := 0) fun m i =>
    if byte a i = byte b i then m else m + 255 * 256 ^ i

def framed : List (Option Under.Rank) := [none, some 1, some 2, some 3]

def alphabet : List Under.Op :=
  names.flatMap fun p =>
    (framed.flatMap fun r => [.put p r 1, .put p r 2, .take p r, .strip p r, .reach p r]) ++
      [.count p 1, .count p 2] ++
      ([1, 2, 3].flatMap fun r : Nat =>
        [1, 2].flatMap fun d : Int => framed.map (.over p ⟨0, r⟩ d))

def forms : List Under.Op :=
  names.flatMap fun p =>
    [.put p (some 1) 2, .take p (some 3), .strip p (some 2), .reach p none, .count p 1,
      .over p 3 1 (some 2)]

/-- The states of up to `depth` ops over an alphabet, and the step between them as a table: a row
for every state of fewer than `depth` ops. -/
structure Graph where
  ops : Array Under.Op
  codes : Array Nat
  next : Array Nat
  /-- The state of each state's cell alone, two a state. -/
  under : Array Nat
  keys : Array Nat
  cells : Array Nat
  named : Array Nat
  /-- How many states up to two ops give. -/
  heads : Nat

def Graph.step (g : Graph) (s op : Nat) : Nat := g.next[s * g.ops.size + op]!

def Graph.open (alphabet : List Under.Op) (depth : Nat) : Graph := Id.run do
  let ops := alphabet.toArray
  let step := Embedded.Cells.Under.step names
  let mut codes : Array Nat := #[0]
  let mut index : Std.HashMap Nat Nat := {(0, 0)}
  let mut next : Array Nat := #[]
  let mut from_ := 0
  let mut heads := 1
  for level in [0:depth] do
    let until_ := codes.size
    let all := codes
    let rows := (List.range ((until_ - from_ + 4095) / 4096)).map fun chunk =>
      Task.spawn fun _ => Id.run do
        let lo := from_ + chunk * 4096
        let mut out : Array Nat := #[]
        for s in [lo:min until_ (lo + 4096)] do
          for op in ops do
            out := out.push (apply step all[s]! op)
        return out
    -- Every task done before the first push, so none still holds `codes`.
    for row in rows.map Task.get do
      for code in row do
        match index[code]? with
        | some s => next := next.push s
        | none =>
          next := next.push codes.size
          index := index.insert code codes.size
          codes := codes.push code
    from_ := until_
    if level < 2 then heads := codes.size

  let cells := #[cell 0, cell 1]
  let under := codes.flatMap fun code => cells.map fun m =>
    match index[code &&& m]? with
    | some s => s
    | none => panic! "a cell's state no list gives"
  return ⟨ops, codes, next, under, ops.map key, cells, ops.map Keyed.named, heads⟩

/-- A list of ops over a head, with the state before each and after all. -/
structure Node where
  head : Nat
  ops : Array Nat := #[]
  states : Array Nat

def Node.push (g : Graph) (x : Node) (op : Nat) : Node :=
  ⟨x.head, x.ops.push op, x.states.push (g.step x.states.back! op)⟩

/-- Every change of one list over one head. -/
def judge (g : Graph) (x : Node) (t : Count) : Count := Id.run do
  let n := x.ops.size
  let keys := x.ops.map fun op => g.keys[op]!
  let old := g.codes[x.states.back!]!
  let mut t := { t with lists := t.lists + 1 }
  -- the ops after the change: those before `at_`, `put`, then those from `after`
  let one (t : Count) (head at_ after : Nat) (put : Option Nat) (changed : Nat) (names_ : Nat) :
      Count := Id.run do
    let c := g.keys[changed]!
    let mut whole := if head = x.head then x.states[at_]! else head
    if head != x.head then
      for i in [0:at_] do whole := g.step whole x.ops[i]!
    let mut stood := g.under[2 * head + c]!
    let mut work := 0
    for i in [0:at_] do
      if keys[i]! = c then
        stood := g.step stood x.ops[i]!
        work := work + 1
    if let some op := put then
      whole := g.step whole op
      stood := g.step stood op
      work := work + 1
    for i in [after:n] do
      whole := g.step whole x.ops[i]!
      if keys[i]! = c then
        stood := g.step stood x.ops[i]!
        work := work + 1
    let code := g.codes[whole]!
    let m := g.cells[c]!
    let view := (g.codes[stood]! &&& m) ||| (old ^^^ (old &&& m))
    let outside := (code ^^^ old) ^^^ ((code ^^^ old) &&& names_)
    return t.judge (view == code) (outside == 0) work fun _ =>
      s!"head {repr (table g.codes[x.head]!)}, pending {repr (x.ops.map (g.ops[·]!))}, \
        changed {repr g.ops[changed]!} at {at_}"
  for op in [0:g.ops.size] do
    for i in [0:n + 1] do
      t := one t x.head i i (some op) op g.named[op]!
    let head := g.step x.head op
    t := one t head n n none op (moved g.codes[x.head]! g.codes[head]!)
  for i in [0:n] do
    let op := x.ops[i]!
    t := one t x.head i (i + 1) none op g.named[op]!
  return t

/-- Every list of up to `more` further ops after `x`. -/
def walk (g : Graph) : Nat → Node → Count → Count
  | 0, x, t => judge g x t
  | more + 1, x, t =>
    (List.range g.ops.size).foldl (init := judge g x t) fun t op => walk g more (x.push g op) t

def over (head : Nat) : Node := ⟨head, #[], #[head]⟩

/-- `walk` over the empty head, one task for each first op. -/
def walked (g : Graph) (more : Nat) : Count :=
  (judge g (over 0) {}).add (joined ((List.range g.ops.size).map fun op =>
    Task.spawn fun _ => walk g (more - 1) ((over 0).push g op) {}))

/-- `walk` over every head of up to two ops. -/
def headed (g : Graph) (more : Nat) : Count :=
  joined ((List.range g.heads).map fun head =>
    Task.spawn fun _ => walk g more (over head) {})

def sweep (_ : Unit) : Count :=
  let every := Graph.open alphabet 4
  let one := Graph.open forms 5
  ((headed every 1).add (walked every 2)).add (walked one 4)

end Keyed

/-! ## Marks -/

namespace Marks

open Embedded.Cells

def characters : Nat := 3

def helds : Array Chars.Held :=
  #[(.absent, none), (.shown, none), (.shown, some 1), (.struck, none), (.absent, some 1),
    (.struck, some 1)]

def pack (h : Chars.Held) : Nat :=
  match helds.idxOf? h with
  | some b => b
  | none => panic! "a character no table holds"

def byte (code c : Nat) : Nat := code / 256 ^ c % 256

def spans : List (List Nat) := [[0], [1], [2], [0, 1], [0, 2], [1, 2], [0, 1, 2]]

def alphabet : List Chars.Op :=
  (List.range characters).map .insert ++ spans.map .delete ++
    spans.flatMap fun on => [.mark on none, .mark on (some 1)]

def layer (code : Nat) (op : Chars.Op) : Nat :=
  (List.range characters).foldr (init := 0) fun c out =>
    let h := helds[byte code c]!
    out * 256 + pack ((Chars.seen c op).elim h (Chunk.chunk h))

/-- Every state of the three characters and the step between them, and the same step one character
at a time, all from `Chars.seen` and `Chunk.chunk`. -/
structure Graph where
  ops : Array Chars.Op
  codes : Array Nat
  next : Array Nat
  /-- The state of each head: a character absent, shown, shown marked or struck. -/
  heads : Array Nat
  /-- Whether op `o` is filed at character `c`, at `3 * o + c`. -/
  filed : Array Bool
  /-- The character `b` after op `o` filed at `c`, at `6 * (3 * o + c) + b`. -/
  cell : Array Nat
  /-- Whether the op is a mark. -/
  marks : Array Bool
  /-- A character's state and mark, apart, and what it renders, by its byte. -/
  states : Array Nat
  held : Array Nat
  shown : Array Nat

def Graph.open (_ : Unit) : Graph :=
  let ops := alphabet.toArray
  let codes := (List.range (helds.size ^ characters)).toArray.map fun s =>
    s % 6 + 256 * (s / 6 % 6) + 65536 * (s / 36)
  let index (code : Nat) := byte code 0 + 6 * byte code 1 + 36 * byte code 2
  let at_ := ops.flatMap fun op => (List.range characters).toArray.map fun c => (op, c)
  { ops, codes
    next := codes.flatMap fun code => ops.map fun op => index (layer code op)
    heads := (List.range 64).toArray.map fun s => index (s % 4 + 256 * (s / 4 % 4) + 65536 * (s / 16))
    filed := at_.map fun (op, c) => (Chars.seen c op).isSome
    cell := at_.flatMap fun (op, c) =>
      helds.map fun h => pack ((Chars.seen c op).elim h (Chunk.chunk h))
    marks := ops.map fun | .mark .. => true | _ => false
    states := helds.map fun h => pack (h.1, none)
    held := helds.map fun h => pack (.absent, h.2)
    shown := helds.map fun h => match Chunk.render h with
      | none => 0
      | some none => 1
      | some (some _) => 2 }

def Graph.step (g : Graph) (s op : Nat) : Nat := g.next[s * g.ops.size + op]!

structure Node where
  head : Nat
  ops : Array Nat := #[]
  states : Array Nat

def Node.push (g : Graph) (x : Node) (op : Nat) : Node :=
  ⟨x.head, x.ops.push op, x.states.push (g.step x.states.back! op)⟩

/-- What a byte of `Held` renders, the state of `b` under the mark of `m`. -/
def Graph.under (g : Graph) (b m : Nat) : Nat :=
  if g.states[b]! = 1 then (if g.held[m]! = 0 then 1 else 2) else 0

def judge (g : Graph) (x : Node) (t : Count) : Count := Id.run do
  let n := x.ops.size
  let old := g.codes[x.states.back!]!
  let mut t := { t with lists := t.lists + 1 }
  -- the ops after the change: those before `at_`, `put`, then those from `after`
  let one (t : Count) (head at_ after : Nat) (put : Option Nat) (changed : Nat) : Count := Id.run do
    let mut whole := if head = x.head then x.states[at_]! else head
    if head != x.head then
      for i in [0:at_] do whole := g.step whole x.ops[i]!
    if let some op := put then whole := g.step whole op
    for i in [after:n] do whole := g.step whole x.ops[i]!
    let code := g.codes[whole]!
    let mut same := true
    let mut control := true
    let mut work := 0
    for c in [0:characters] do
      let want := byte code c
      let was := byte old c
      if g.filed[3 * changed + c]! then
        let entry := byte g.codes[head]! c
        let mut stood := entry
        let mut kept := entry
        let mut applied := 0
        for i in [0:at_ + (n - after) + put.isSome.toNat] do
          let op := if i < at_ then x.ops[i]!
            else match put with
              | some p => if i = at_ then p else x.ops[after + i - at_ - 1]!
              | none => x.ops[after + i - at_]!
          if g.filed[3 * op + c]! then
            applied := applied + 1
            stood := g.cell[6 * (3 * op + c) + stood]!
            if !g.marks[op]! then kept := g.cell[6 * (3 * op + c) + kept]!
        work := work + applied
        same := same && stood == want
        control := control && g.under kept was == g.shown[want]!
      else
        same := same && was == want
        control := control && g.shown[was]! == g.shown[want]!
    return t.judge same control work fun _ =>
      s!"head {head}, pending {repr (x.ops.map (g.ops[·]!))}, changed {repr g.ops[changed]!} \
        at {at_}"
  for op in [0:g.ops.size] do
    for i in [0:n + 1] do
      t := one t x.head i i (some op) op
    t := one t (g.step x.head op) n n none op
  for i in [0:n] do
    t := one t x.head i (i + 1) none x.ops[i]!
  return t

def walk (g : Graph) : Nat → Node → Count → Count
  | 0, x, t => judge g x t
  | more + 1, x, t =>
    (List.range g.ops.size).foldl (init := judge g x t) fun t op => walk g more (x.push g op) t

/-- Computed at start-up, so the tasks share it without counting references. -/
def graph : Graph := Graph.open ()

-- A function, for a constant is computed at start-up, before the tasks have threads.
def sweep (_ : Unit) : Count :=
  let g := graph
  joined (g.heads.toList.map fun head => Task.spawn fun _ => walk g 3 ⟨head, #[], #[head]⟩ {})

end Marks

/-! ## Commit orders -/

namespace Orders

open Embedded.Cells (Under.Op Under.State)

/-- An op but for its rank. -/
def shapes : List (Nat → Under.Op) :=
  Keyed.names.flatMap fun p =>
    [fun r => .put p (some ⟨0, r⟩) 1, fun r => .take p (some ⟨0, r⟩),
      fun r => .strip p (some ⟨0, r⟩)]

/-- Every list of `n` further shapes, each ranked at its place: every set of `n` ops with distinct
ranks, once, in rank order. -/
def sets : Nat → Nat → List (List Under.Op)
  | 0, _ => [[]]
  | n + 1, rank => shapes.flatMap fun shape => (sets n (rank + 1)).map (shape rank :: ·)

def orders : List Under.Op → List (List Under.Op)
  | [] => [[]]
  | op :: rest =>
    (orders rest).flatMap fun order =>
      (List.range (order.length + 1)).map fun i => order.insertIdx i op

/-- Which names a list of ops leaves shown. -/
def shown (step : Under.State → Under.Op → Under.State) (ops : List Under.Op) : List Bool :=
  let code := ops.foldl (Keyed.apply step) 0
  (List.range Keyed.paths.size).map fun i => (Keyed.unpack (Keyed.byte code i)).value.isSome

def differs (step : Under.State → Under.Op → Under.State) (ops : List Under.Op) : Bool :=
  let ranked := shown step ops
  (orders ops).any fun order => shown step order != ranked

/-- Whether kinds let one field hold the set: a name a put or take writes has none under it. -/
def kinded (ops : List Under.Op) : Bool :=
  ops.all fun a =>
    match a with
    | .put p .. | .take p _ => ops.all fun b => b.path == p || !p.isPrefixOf b.path
    | _ => true

structure Tally where
  sets : Nat := 0
  step : Nat := 0
  stepKinded : Nat := 0
  mended : Nat := 0
  mendedKinded : Nat := 0
  /-- A smallest set the mend leaves apart, and a smallest one kinds allow. -/
  first : Option (List Under.Op) := none
  firstKinded : Option (List Under.Op) := none

def smaller (a b : Option (List Under.Op)) : Option (List Under.Op) :=
  match a, b with
  | some x, some y => if y.length < x.length then b else a
  | none, _ => b
  | _, none => a

def Tally.add (a b : Tally) : Tally :=
  { sets := a.sets + b.sets
    step := a.step + b.step
    stepKinded := a.stepKinded + b.stepKinded
    mended := a.mended + b.mended
    mendedKinded := a.mendedKinded + b.mendedKinded
    first := smaller a.first b.first
    firstKinded := smaller a.firstKinded b.firstKinded }

def Tally.judge (t : Tally) (ops : List Under.Op) : Tally :=
  let today := differs (Embedded.Cells.Under.step Keyed.names) ops
  let apart := differs (Embedded.Cells.Under.mended Keyed.names) ops
  let allowed := apart && kinded ops
  { sets := t.sets + 1
    step := t.step + today.toNat
    stepKinded := t.stepKinded + (today && kinded ops).toNat
    mended := t.mended + apart.toNat
    mendedKinded := t.mendedKinded + allowed.toNat
    first := smaller t.first (if apart then some ops else none)
    firstKinded := smaller t.firstKinded (if allowed then some ops else none) }

def sweep (_ : Unit) : Tally :=
  let tasks := [1, 2, 3, 4].flatMap fun n =>
    shapes.map fun shape => Task.spawn fun _ =>
      (sets (n - 1) 2).foldl (init := ({} : Tally)) fun t rest => t.judge (shape 1 :: rest)
  tasks.foldl (fun t task => t.add task.get) {}

end Orders

def sweep : IO UInt32 := do
  let flat := (walked (atNames every) 1).add (walked (atNames forms) 5)
  let keyed := Keyed.sweep ()
  let marks := Marks.sweep ()
  let orders := Orders.sweep ()
  IO.println (Json.mkObj
    [("flat", Json.mkObj
        [("changes", flat.changes), ("differed", flat.differed),
          ("largestWork", flat.largestWork), ("lists", flat.lists)]),
      ("keyed", keyed.json), ("marks", marks.json),
      ("orders", Json.mkObj
        [("mended", orders.mended), ("mendedKinded", orders.mendedKinded), ("sets", orders.sets),
          ("step", orders.step), ("stepKinded", orders.stepKinded)])]).compress
  if let some ops := orders.first then
    IO.eprintln s!"a smallest set whose orders differ mended: {reprStr ops}"
  if let some ops := orders.firstKinded then
    IO.eprintln s!"a smallest one kinds allow: {reprStr ops}"
  for first in [flat.first, keyed.first, marks.first] do
    if let some first := first then IO.eprintln first
  let zero := flat.differed + keyed.differed + marks.differed == 0
  return if zero && keyed.control > 0 && marks.control > 0 then 0 else 1

end Oracle.Cells
