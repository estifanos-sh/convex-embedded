import Std.Data.HashMap
import Std.Data.HashSet
import Std.Data.TreeMap

/-!
# The token model: one row's field as plain Convex holds it

The whole-system oracles' model (`packages/embedded/bench/oracle/model.ts`, and the device twin
`bench/store/src/twin.rs`): every write applies in commit order to one row's field, and a field
is held as what a user can tell of it, never as an engine's state (docs/spec/principles.yaml,
Convex). Each text character, list item and tree node is a token minted once, so a merge is
judged by which tokens stand and the orders their writers saw, not by any one tie-break
(docs/spec/fields/merge.yaml, Fold; docs/spec/fields/conflicts.yaml, Siblings):

- the tokens standing are exactly those inserted and not since deleted, a tree node only under
  a parent that stands (docs/spec/fields/conflicts.yaml, Retracted: a node leaves with its
  subtree);
- two tokens a writer saw side by side, or wrote side by side, stay in that order;
- a map key, a list item's `v` and a tree node's `v` and `parent` are the last committed write's
  (docs/spec/fields/merge.yaml, Last: by stamp, which is commit order);
- a deferred push whose view preceded outside writes not adopted yet, no row logged since them
  having seen them, is ordered at its view, before them (`Model.ahead`;
  docs/spec/fields/sequencer.yaml, Lag).

An object's nested containers (`partKinds`) are each a flat model of their own kind.

A text written plainly has no identity but its characters: the next adoption
(docs/spec/fields/log.yaml, Adopted) takes the head's render to the row's text by the text diff
(docs/spec/fields/kinds.yaml, Diff: each window deleted and inserted), so every character in a
window stands again as a new token.

A `Slot` journals each change under the write that owns it, so a write refused after it
committed is rebuilt out: the model from its seed, every other change replayed in order.
-/

namespace Embedded.Tokens

inductive Kind where
  | text | list | tree | map | object
deriving BEq, Repr, Inhabited

def Kind.decode : String → Option Kind
  | "text" => some .text
  | "list" => some .list
  | "tree" => some .tree
  | "map" => some .map
  | "object" => some .object
  | _ => none

/-- An object's nested containers, each a model of its own kind. -/
def partKinds : Array (String × Kind) :=
  #[("title", .text), ("items", .list), ("nodes", .tree), ("meta", .map), ("note", .text),
    ("top", .map)]

/-- A write of one container, as its author meant it over the view it wrote on. A tree insert's
`parent` is `none` when it names none, `some none` for a root. -/
inductive Op where
  | insert (tokens : Array String) (after before : Option String) (parent : Option (Option String))
      (v : Option Int)
  | delete (token : String)
  | set (token : String) (v : Int)
  | assign (key : String) (value : Option String)
deriving Inhabited

/-- A write of the field: of its one container, or of an object's part. -/
inductive Intent where
  | flat (op : Op)
  | part (name : String) (op : Op)
deriving Inhabited

/-- What a reader observes of one container, as tokens. -/
structure Seen where
  order : Array String := #[]
  v : Std.HashMap String Int := {}
  parent : Std.HashMap String (Option String) := {}
  keys : Std.HashMap String String := {}
deriving Inhabited

/-- What a reader observes of the field: an object's by its parts. -/
structure Observed where
  flat : Seen := {}
  parts : Array (String × Seen) := #[]
deriving Inhabited

def Observed.part (o : Observed) (name : String) : Seen :=
  (o.parts.find? (·.1 == name)).map (·.2) |>.getD {}

structure Tok where
  present : Bool := true
  /-- Its place in `Flat.minted`. -/
  rank : Nat := 0
  v : Option Int := none
  parent : Option (Option String) := none
deriving Inhabited

/-- One container's model. -/
structure Flat where
  kind : Kind
  tokens : Std.HashMap String Tok := {}
  /-- The tokens present by mint rank, kept with `tokens` by `stand`, so a check walks what stands,
  not every token minted. -/
  present : Std.TreeMap Nat String := {}
  /-- The tokens in the order first minted: the order a check reports them in. -/
  minted : Array String := #[]
  /-- A text's standing tokens by the character each shows, keyed by mint rank. -/
  shows : Std.HashMap String (Std.TreeMap Nat String) := {}
  keys : Std.HashMap String String := {}
  /-- Pairs `(x, y)`: x before y wherever both stand. -/
  before : Array (String × String) := #[]
  /-- A text's tokens as the head last rendered them: what the next adoption diffs from. -/
  rendered : Array String := #[]
  /-- A text's row as plain writes left it since the last adoption, and the characters they
  minted. -/
  plain : Option (String × Std.HashSet String) := none
  /-- A text's adoption since the head last rendered: the row's text it took, the tokens it
  minted, and the head's tokens it took out that no write deleted since. -/
  adopted : Option (String × Array String × Array String) := none
  reminted : Nat := 0
deriving Inhabited

namespace Flat

def first (t : String) : String := (t.toList.headD ' ').toString

/-- `t` held as `held`, a text's standing index kept with it. Each field is taken out of `m`
before it changes, so one `m` no other value shares changes in place. -/
def stand (m : Flat) (t : String) (held : Tok) : Flat :=
  let ⟨kind, tokens, present, minted, shows, keys, before, rendered, plain, adopted, reminted⟩ := m
  let tokens := tokens.insert t held
  let present := if held.present then present.insert held.rank t else present.erase held.rank
  if kind != .text then
    ⟨kind, tokens, present, minted, shows, keys, before, rendered, plain, adopted, reminted⟩
  else
    let c := first t
    let bucket := shows.getD c {}
    let shows := shows.erase c
    let bucket := if held.present then bucket.insert held.rank t else bucket.erase held.rank
    ⟨kind, tokens, present, minted, shows.insert c bucket, keys, before, rendered, plain, adopted,
      reminted⟩

/-- `x` before `y` wherever both stand, `before` taken out of `m` as it grows. -/
def order (m : Flat) (x y : String) : Flat :=
  let ⟨kind, tokens, present, minted, shows, keys, before, rendered, plain, adopted, reminted⟩ := m
  ⟨kind, tokens, present, minted, shows, keys, before.push (x, y), rendered, plain, adopted,
    reminted⟩

/-- Key `k` set to `value`, or erased where none, `keys` taken out of `m` as it changes. -/
def assign (m : Flat) (k : String) (value : Option String) : Flat :=
  let ⟨kind, tokens, present, minted, shows, keys, before, rendered, plain, adopted, reminted⟩ := m
  let keys := match value with
    | some value => keys.insert k value
    | none => keys.erase k
  ⟨kind, tokens, present, minted, shows, keys, before, rendered, plain, adopted, reminted⟩

def put (m : Flat) (t : String) (tok : Tok) : Flat :=
  match m.tokens.get? t with
  | some held => m.stand t { tok with rank := held.rank }
  | none =>
    let ⟨kind, tokens, present, minted, shows, keys, before, rendered, plain, adopted,
    reminted⟩ := m
    let rank := minted.size
    let m : Flat := ⟨kind, tokens, present, minted.push t, shows, keys, before, rendered,
      plain, adopted, reminted⟩
    m.stand t { tok with rank }

/-- What a reader sees of a token: a text token's character, any other token itself. -/
def shown (m : Flat) (t : String) : String := if m.kind == .text then first t else t

/-- The token a text's character `s` names: the last minted of those showing it that stands, else
`s` itself; any other kind's token is itself. -/
def tokenAt (m : Flat) (s : String) : String :=
  if m.kind != .text then s else
    match (m.shows.get? s).bind (·.maxEntry?) with
    | some (_, t) => t
    | none => s

/-- `op` as written over this state: each character it names, the token standing as it. -/
def ids (m : Flat) (op : Op) : Op :=
  if m.kind != .text then op else
    let id : Option String → Option String := fun s => s.map m.tokenAt
    match op with
    | .insert ts a b p v => .insert ts (id a) (id b) p v
    | .delete t => .delete (m.tokenAt t)
    | o => o

def plainWrite (m : Flat) (text : String) (fresh : Array String) : Flat :=
  let ⟨kind, tokens, present, minted, shows, keys, before, rendered, plain, adopted, reminted⟩ := m
  let held := (plain.map (·.2)).getD {}
  ⟨kind, tokens, present, minted, shows, keys, before, rendered,
    some (text, fresh.foldl (·.insert ·) held),
    adopted, reminted⟩

def base (m : Flat) (o : Seen) : Flat :=
  if m.kind != .text then m else
    { m with rendered := o.order.map m.tokenAt, adopted := none }

def siblings (m : Flat) (a b : String) : Bool :=
  if m.kind != .tree then true else
    (m.tokens.get? a).map (·.parent) == (m.tokens.get? b).map (·.parent)

def apply (m : Flat) : Op → Flat
  | .insert ts after before parent v => Id.run do
    let mut m := m
    let mut last := after
    for t in ts do
      m := m.put t { present := true, v := v, parent := parent }
      if let some l := last then m := m.order l t
      last := some t
    if let (some l, some b) := (last, before) then m := m.order l b
    return m
  | .delete t =>
    match m.tokens.get? t with
    | some held =>
      let adopted := m.adopted.map fun (text, minted, out) => (text, minted, out.filter (· != t))
      { m.stand t { held with present := false } with adopted }
    | none => m
  | .set t v =>
    match m.tokens.get? t with
    | some held =>
      m.stand t { held with v := some v }
    | none => m
  | .assign k value => m.assign k value

/-- `t` standing or not. -/
def mark (m : Flat) (present : Bool) (t : String) : Flat :=
  match m.tokens.get? t with
  | some held => m.stand t { held with present }
  | none => m

/-- The adoption of what plain writes left in the row since the last: the head's render taken to
the row's text. A reader in the window adopts in its view alone, and every reader of one row text
derives the same adoption (docs/spec/fields/log.yaml, Adopted), so an adoption of the text the last
one took is that one, and one of another text stands in its place: what the last minted never
stood, and what it took out stands again. -/
def adopt (m : Flat) : Flat := Id.run do
  let some (text, fresh) := m.plain | return m
  let mut m := { m with plain := none }
  if let some (last, minted, out) := m.adopted then
    if last == text then return m
    m := minted.foldl (fun m t => m.mark false t) m
    m := out.foldl (fun m t => m.mark true t) m
  let old := m.rendered
  let next := (text.toList.map Char.toString).toArray
  let mut pre := 0
  while pre < old.size && pre < next.size && m.shown (old.getD pre "") == next.getD pre "" do
    pre := pre + 1
  let mut suf := 0
  while suf < old.size - pre && suf < next.size - pre &&
      m.shown (old.getD (old.size - 1 - suf) "") == next.getD (next.size - 1 - suf) "" do
    suf := suf + 1
  let mut out := #[]
  for t in old.extract pre (old.size - suf) do
    if let some held := m.tokens.get? t then
      if held.present then
        m := m.stand t { held with present := false }
        out := out.push t
  let mut ts := #[]
  for s in next.extract pre (next.size - suf) do
    if fresh.contains s then ts := ts.push s
    else
      m := { m with reminted := m.reminted + 1 }
      ts := ts.push s!"{s}#{m.reminted}"
  let after := if pre == 0 then none else old[pre - 1]?
  return { m.apply (.insert ts after old[old.size - suf]? none none) with adopted := some (text, ts, out) }

/-- The row's first value, its tokens in order. -/
def seed (m : Flat) (o : Seen) : Flat := Id.run do
  let mut m := m
  let mut last : Option String := none
  for t in o.order do
    m := m.put t { present := true, v := o.v.get? t, parent := o.parent.get? t }
    if let some l := last then
      if m.siblings l t then m := m.order l t
    last := some t
  for (k, value) in o.keys.toList do m := m.assign k (some value)
  return { m with rendered := o.order }

def quote (s : String) : String := "\"" ++ s ++ "\""

def showAll (ts : Array String) : String :=
  ", ".intercalate ((ts.extract 0 6).toList.map quote) ++ (if ts.size > 6 then ", ..." else "")

def js : Option Int → String
  | some v => toString v
  | none => "undefined"

def jsParent : Option (Option String) → String
  | some (some p) => p
  | some none => "null"
  | none => "undefined"

def jsKey : Option String → String
  | some v => v
  | none => "undefined"

/-- Whether `t` stands: present and, in a tree, under a parent that stands, a root under none
(docs/spec/fields/conflicts.yaml, Retracted: a node leaves with its subtree). -/
def stands (m : Flat) (t : String) : Bool := go m.tokens.size t
where
  go : Nat → String → Bool
    | 0, _ => false
    | n + 1, t =>
      match m.tokens.get? t with
      | none => false
      | some held =>
        held.present && (m.kind != .tree || match held.parent with
          | some (some p) => go n p
          | _ => true)

/-- How `o` differs from the model, or `none` where it does not. -/
def differs (m : Flat) (o : Seen) : Option String := Id.run do
  let mut pos : Std.HashMap String Nat := {}
  for i in [0:o.order.size] do
    let s := o.order.getD i ""
    let t := m.tokenAt s
    if pos.contains t then return some s!"token {quote s} shown twice"
    pos := pos.insert t i
  -- The token checks walk what is present; a failure walks every token once more to report the
  -- first in the order it was minted.
  let mut standing := #[]
  for (_, t) in m.present do
    if m.stands t then standing := standing.push t
  if standing.any (!pos.contains ·) then
    let mut missing := #[]
    for t in m.minted do
      if m.stands t && !pos.contains t then missing := missing.push (m.shown t)
    return some s!"lost {missing.size} token(s): {showAll missing}"
  let extra := o.order.filter fun s => !m.stands (m.tokenAt s)
  if extra.size > 0 then return some s!"{extra.size} token(s) shown that no write left: {showAll extra}"
  for (x, y) in m.before do
    if let (some ax, some ay) := (pos.get? x, pos.get? y) then
      if ax > ay then
        return some s!"order: {quote (m.shown x)} was written before {quote (m.shown y)}, shown after"
  let wrong (t : String) (held : Tok) : Option String := Id.run do
    if let some v := held.v then
      if o.v.get? t != some v then
        return some s!"{quote t}.v: {js (o.v.get? t)} shown, {v} last written"
    if let some p := held.parent then
      if o.parent.get? t != some p then
        return some s!"{quote t}.parent: {jsParent (o.parent.get? t)} shown, {jsParent (some p)} written"
    return none
  if standing.any (fun t => ((m.tokens.get? t).bind (wrong t)).isSome) then
    for t in m.minted do
      let some held := m.tokens.get? t | continue
      if !m.stands t then continue
      if let some d := wrong t held then return some d
  let keys := (m.keys.toList.map (·.1) ++ o.keys.toList.map (·.1)).toArray.qsort (· < ·)
  let mut prev : Option String := none
  for k in keys do
    if prev == some k then continue
    prev := some k
    if m.keys.get? k != o.keys.get? k then
      return some s!"key {k}: {jsKey (o.keys.get? k)} shown, {jsKey (m.keys.get? k)} last written"
  return none

end Flat

/-- The field's model: one container, or an object's parts. -/
structure Model where
  flat : Flat
  parts : Array (String × Flat) := #[]
deriving Inhabited

namespace Model

def new (kind : Kind) : Model :=
  { flat := { kind },
    parts := if kind == .object then partKinds.map fun (n, k) => (n, { kind := k }) else #[] }

/-- `f` over the field's one container, taken out of `m` as it changes. -/
def onFlat (m : Model) (f : Flat → Flat) : Model :=
  let ⟨flat, parts⟩ := m
  ⟨f flat, parts⟩

/-- `f` over each of an object's parts by name, taken out of `m` as they change. -/
def onParts (m : Model) (f : String → Flat → Flat) : Model :=
  let ⟨flat, parts⟩ := m
  ⟨flat, parts.map fun (n, p) => (n, f n p)⟩

def onPart (m : Model) (name : String) (f : Flat → Flat) : Model :=
  m.onParts fun n p => if n == name then f p else p

def ids (m : Model) : Intent → Intent
  | .flat op => .flat (m.flat.ids op)
  | .part name op =>
    match m.parts.find? (·.1 == name) with
    | some (_, p) => .part name (p.ids op)
    | none => .part name op

def apply (m : Model) : Intent → Model
  | .flat op => m.onFlat (·.apply op)
  | .part name op => m.onPart name (·.apply op)

def plainWrite (m : Model) (part : Option String) (text : String) (fresh : Array String) : Model :=
  match part with
  | some name => m.onPart name (·.plainWrite text fresh)
  | none => m.onFlat (·.plainWrite text fresh)

def base (m : Model) (o : Observed) : Model :=
  (m.onFlat (·.base o.flat)).onParts fun n p => p.base (o.part n)

def adopt (m : Model) : Model :=
  (m.onFlat (·.adopt)).onParts fun _ p => p.adopt

def seed (m : Model) (o : Observed) : Model :=
  (m.onFlat (·.seed o.flat)).onParts fun n p => p.seed (o.part n)

/-- Whether `op` writes a register: a key's value or an item's `v`, the ops whose order decides
what stands. -/
def register : Intent → Bool
  | .flat (.set ..) | .flat (.assign ..) | .part _ (.set ..) | .part _ (.assign ..) => true
  | _ => false

/-- `intents`, a push's whose view preceded the outside writes `outside`, ordered before them:
applied, then every register those writes set applied again. Inserts and deletes fold to one
state in any order, a deleted item rendering nothing whatever is set on it later
(docs/spec/fields/conflicts.yaml, Tombstone). -/
def ahead (m : Model) (intents outside : Array Intent) : Model :=
  (outside.filter register).foldl Model.apply (intents.foldl Model.apply m)

def differs (m : Model) (o : Observed) : Option String := Id.run do
  for (n, p) in m.parts do
    if let some d := p.differs (o.part n) then return some s!"{n}: {d}"
  return m.flat.differs o.flat

end Model

/-- A change to the model, journaled with the write that owns it. -/
inductive Change where
  | apply (intent : Intent)
  | plain (part : Option String) (text : String) (fresh : Array String)
  | base (o : Observed)
  | adopt
  | ahead (intents outside : Array Intent)

def Change.run (m : Model) : Change → Model
  | .apply i => m.apply i
  | .ahead i o => m.ahead i o
  | .plain p t f => m.plainWrite p t f
  | .base o => m.base o
  | .adopt => m.adopt

/-- A model, its seed and its journal: a write refused after it committed is rebuilt out. -/
structure Slot where
  kind : Kind
  model : Model
  seeded : Option Observed := none
  journal : Array (Option String × Change) := #[]
  refused : Std.HashSet String := {}
deriving Inhabited

namespace Slot

def new (kind : Kind) : Slot := { kind, model := Model.new kind }

def seed (s : Slot) (o : Observed) : Slot :=
  let ⟨kind, model, _, journal, refused⟩ := s
  ⟨kind, model.seed o, some o, journal, refused⟩

def change (s : Slot) (owner : Option String) (c : Change) : Slot :=
  let ⟨kind, model, seeded, journal, refused⟩ := s
  ⟨kind, c.run model, seeded, journal.push (owner, c), refused⟩

/-- The model without every change `owner` made: from the seed, the rest replayed in order. -/
def refuse (s : Slot) (owner : String) : Slot :=
  let refused := s.refused.insert owner
  let start := match s.seeded with
    | some o => (Model.new s.kind).seed o
    | none => Model.new s.kind
  let model := s.journal.foldl (init := start) fun m (who, c) =>
    match who with
    | some w => if refused.contains w then m else c.run m
    | none => c.run m
  { s with refused, model }

end Slot

/- A refused write leaves nothing: its insert's tokens never stand. -/
#guard ((Slot.new .list).change (some "w") (.apply (.flat (.insert #["t1"] none none none (some 0))))
  |>.refuse "w").model.differs {} == none

/- Two inserts a writer made side by side, shown reversed, differ. -/
#guard (((Model.new .list).apply (.flat (.insert #["t1", "t2"] none none none (some 0)))).differs
  { flat := { order := #["t2", "t1"], v := ({} : Std.HashMap String Int).insert "t1" 0 |>.insert "t2" 0 } }).isSome

/- A push keyed `c := m1` on a view before a plain `c := m2` that commits first is ordered at its
view: the plain write's value stands, where commit order would show the push's. -/
#guard (((Model.new .map).apply (.flat (.assign "c" (some "m2")))).ahead
  #[.flat (.assign "c" (some "m1"))] #[.flat (.assign "c" (some "m2"))]).differs
  { flat := { keys := ({} : Std.HashMap String String).insert "c" "m2" } } == none

/- A node inserted under one its writer's kept handler retracted stands with it nowhere: plain
Convex holds a `{_id, parent}` row whose parent was never written, which no read of the tree
from its roots reaches. -/
#guard ((Model.new .tree).apply (.flat (.insert #["t2"] none none (some (some "t1")) (some 0)))).differs
  {} == none

/- A set a push ordered ahead of an outside delete of its item leaves nothing standing. -/
#guard (((Model.new .list).seed { flat := { order := #["t1"], v := ({} : Std.HashMap String Int).insert "t1" 0 } }
  |>.apply (.flat (.delete "t1"))).ahead #[.flat (.set "t1" 1)] #[.flat (.delete "t1")]).differs
  { flat := { order := #["t1"], v := ({} : Std.HashMap String Int).insert "t1" 1 } } |>.isSome

/- A text a hosted run or a push adopted in its view, written plainly again before the fold, never
stood: the fold adopts the row's last text from the head's render. -/
#guard (((((Model.new .text).plainWrite none "七" #["七"]).adopt).plainWrite none "" #[]).adopt).differs
  {} == none

end Embedded.Tokens
