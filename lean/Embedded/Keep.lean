import Std.Data.HashSet
/-! docs/spec/storage/outbox.md, Keep -/

namespace Embedded.Keep

abbrev Items := List Nat
def keys : Nat := 2

structure Took where (file : Nat) (place : Nat)
  deriving BEq, Hashable, Repr, Inhabited
structure Content where (items : Items) (took : Option Took)
  deriving BEq, Hashable, Repr, Inhabited
structure Store where
  id : Nat
  segs : Content
  fit : Bool
  fresh : Bool
  holed : Bool
  bad : Option Nat
  deriving BEq, Hashable, Repr, Inhabited
structure File where (id : Nat) (items : Items) (whole : Bool)
  deriving BEq, Hashable, Repr, Inhabited
inductive Proc | down | opens | keeps | serves
  deriving BEq, Hashable, Repr, Inhabited

structure Rule where
  whole : Bool
  fenced : Bool
  retake : Bool
  before : Bool
  kept : Bool

structure S where
  store : Option Store
  log : List Content
  fenced : Nat
  hole : Option Nat
  file : Option File
  proc : Proc
  next : Nat
  truth : Items
  truths : List (Items × Items)
  under : Items × Items
  used : List Nat
  deriving BEq, Hashable, Repr, Inhabited

structure Cap where (commits spoils bads holes cuts resets : Nat)

def zeros : Items := List.replicate keys 0
def start : S :=
  ⟨some ⟨1, ⟨zeros, none⟩, true, true, false, none⟩, [], 0, none, none, .serves, 2, zeros, [], (zeros, zeros),
   [0, 0, 0, 0, 0, 0]⟩

def applied (st : Store) (s : S) : Content := (s.log.getLast?).getD st.segs
def spent (s : S) (i : Nat) : Nat := s.used[i]!
def spend (s : S) (i : Nat) : S := { s with used := s.used.set i (s.used[i]! + 1) }
def append (s : S) (c : Content) (held : Items) : S :=
  { s with log := s.log ++ [c], truths := s.truths ++ [(s.truth, held)],
           store := s.store.map fun st => { st with fresh := false } }
def wiped (s : S) : S := { s with store := none, log := [], truths := [], fenced := 0, hole := none }
def ended (s : S) : S := { s with proc := .down }
def stands (s : S) : Bool := (s.file.filter (·.whole)).isSome

def opens (r : Rule) (s : S) : Option S :=
  match s.store, s.file with
  | none, _ =>
    let fresh : Store := ⟨s.next, ⟨zeros, none⟩, true, true, false, none⟩
    some { s with store := some fresh, next := s.next + 1, under := (s.truth, zeros) }
  | some st, file =>
    let c := applied st s
    let sound := st.fit && !st.holed
    match file.filter (·.whole) with
    | some f =>
      if st.fresh || (c.took.map (·.file) == some f.id && (sound || !r.retake)) then
        let place := (c.took.map (·.place)).getD 0
        if !r.before && sound then some { s with proc := .serves }
        else if place < keys then
          if !sound && !st.fresh then

            some { s with proc := .keeps, file := some ⟨st.id, [], false⟩ }
          else
            let items := c.items.set place f.items[place]!
            some (append s ⟨items, some ⟨f.id, place + 1⟩⟩ items)
        else if r.fenced && s.fenced < s.log.length then some { s with fenced := s.log.length }
        else some { s with file := none }
      else some (wiped s)
    | none =>
      let unfinished := match c.took with | some t => t.place < keys | none => false
      if !sound then
        if st.holed && !r.kept then some (wiped s)
        else some { s with proc := .keeps, file := some ⟨st.id, [], false⟩ }
      else if unfinished && r.before then none
      else some { s with proc := .serves }

def keeps (r : Rule) (s : S) : Option S :=
  match s.store, s.file with
  | some st, some f =>
    let k := f.items.length
    if k < keys then
      let passed := st.bad == some k
      let v := if passed then 0 else (applied st s).items[k]!
      let s := if passed then { s with truth := s.truth.set k 0 } else s
      let s := { s with file := some { f with items := f.items ++ [v] } }
      some (if !r.whole && k == 0 then wiped s else s)
    else if !f.whole then some { s with file := some { f with whole := true }, proc := .opens }
    else none
  | none, some f =>

    if f.items.length < keys then some { s with file := some { f with items := f.items ++ [0] } }
    else some { s with file := some { f with whole := true }, proc := .opens }
  | _, none => none

def serves (r : Rule) (cap : Cap) (s : S) : List S :=
  match s.store with
  | none => []
  | some st =>
    let c := applied st s
    let n := spent s 0
    let writes := if n < cap.commits then
      (List.range keys).flatMap fun k => [n + 1, 0].map fun v =>
        let t := { (spend s 0) with truth := s.truth.set k v }
        append t ⟨c.items.set k v, c.took⟩ t.truth
      else []
    let fence := if s.fenced < s.log.length then [{ s with fenced := s.log.length }] else []
    let fold := match s.log, s.truths with
      | b :: rest, t :: more =>
        if s.fenced ≥ 1 then
          [{ s with store := some { st with segs := b }, log := rest, truths := more, under := t,
                    fenced := s.fenced - 1,
                    hole := match s.hole with | some 0 => none | some h => some (h - 1) | none => none }]
        else []
      | _, _ => []
    let reset := if spent s 5 < cap.resets && !st.fresh then
      [{ (spend s 5) with proc := .keeps, file := some ⟨st.id, [], false⟩ }] else []

    let take := if r.before then [] else match s.file.filter (·.whole) with
      | some f =>
        let place := if c.took.map (·.file) == some f.id then (c.took.map (·.place)).getD 0 else 0
        if place < keys then
          let items := c.items.set place f.items[place]!
          [append s ⟨items, some ⟨f.id, place + 1⟩⟩ items]
        else if s.fenced < s.log.length then [] else [{ s with file := none }]
      | none => []
    writes ++ fence ++ fold ++ reset ++ take

def strikes (cap : Cap) (s : S) : List S :=
  let spoil := match s.store with
    | some st => if spent s 1 < cap.spoils && st.fit && !st.fresh then
        [ended { (spend s 1) with store := some { st with fit := false } }] else []
    | none => []
  let bad := match s.store with
    | some st => if spent s 2 < cap.bads && st.bad.isNone && !st.fresh then
        (List.range keys).map fun k =>
          ended { (spend s 2) with store := some { st with bad := some k, fit := false } }
      else []
    | none => []
  let hole := if spent s 3 < cap.holes && s.hole.isNone then
      (List.range s.log.length).map fun h => { (spend s 3) with hole := some h } else []
  let cut := if spent s 4 < cap.cuts then
      let kept := s.truths.take s.fenced
      let truth := if stands s then s.truth else ((kept.getLast?).getD s.under).1
      let t := spend s 4
      [ended { t with log := s.log.take s.fenced, truths := kept, truth := truth,
                      hole := s.hole.filter (· < s.fenced) }] else []
  spoil ++ bad ++ hole ++ cut

def begins (s : S) : S :=
  match s.hole, s.store with
  | some h, some st =>
    let kept := s.truths.take h

    let (kept, under) := if stands s then (kept, s.under)
      else (kept.map fun t => (t.2, t.2), (s.under.2, s.under.2))
    let truth := if stands s then s.truth else ((kept.getLast?).getD under).2
    { s with proc := .opens, hole := none, log := s.log.take h, truths := kept, under := under,
             fenced := min s.fenced h, truth := truth,
             store := some { st with holed := true } }
  | _, _ => { s with proc := .opens }

def steps (r : Rule) (cap : Cap) (s : S) : List S :=
  let own := match s.proc with
    | .down => [begins s]
    | .opens => (opens r s).toList
    | .keeps => (keeps r s).toList
    | .serves => serves r cap s
  own ++ (if s.proc == .down then [] else [ended s]) ++ strikes cap s

def bad (r : Rule) (s : S) : Bool :=
  match s.proc, s.store with
  | .serves, some st => (applied st s).items != s.truth && r.before
  | .serves, none => true
  | .opens, _ => (opens r s).isNone
  | .keeps, _ => (keeps r s).isNone
  | .down, _ => false

def late (r : Rule) (s : S) : Bool :=
  !r.before && match s.proc, s.store with
    | .serves, some st =>
      let c := applied st s
      (match c.took with | some t => t.place ≥ keys | none => true) && s.file.isNone &&
        c.items != s.truth
    | _, _ => false

def shown (s : S) : String :=
  let st := s.store.map fun st => (st.segs.items, st.fit, st.fresh, st.holed, st.bad)
  s!"{repr s.proc} store {repr st} log {repr (s.log.map fun c => (c.items, c.took.map fun t => (t.file, t.place)))} fenced {s.fenced} hole {repr s.hole} file {repr (s.file.map fun f => (f.id, f.items, f.whole))} truth {s.truth}"

partial def explore (r : Rule) (cap : Cap) (most : Nat) (trace : Bool := false) : String := Id.run do
  let mut seen : Std.HashSet S := {}
  let mut queue := #[start]
  let mut from_ : Array Nat := #[0]
  let mut at_ := 0
  seen := seen.insert start
  while at_ < queue.size do
    if at_ ≥ most then return s!"holds over {at_} states (capped, not exhaustive)"
    let s := queue[at_]!
    at_ := at_ + 1
    if bad r s || late r s then
      let mut out := s!"FAILS after {at_} states: store {repr (s.store.map fun st => (applied st s).items)}, truth {s.truth}, file {repr (s.file.map (·.items))}, {repr s.proc}"
      if trace then
        let mut path : List String := []
        let mut i := at_ - 1
        while i != 0 do
          path := shown queue[i]! :: path
          i := from_[i]!
        out := out ++ "\n" ++ "\n".intercalate path
      return out
    for t in steps r cap s do
      if !seen.contains t then
        seen := seen.insert t
        queue := queue.push t
        from_ := from_.push (at_ - 1)
  return s!"holds over all {at_} states"

def main (args : List String) : IO Unit := do
  let n := fun (i : Nat) (d : Nat) => (args[i]?.bind String.toNat?).getD d
  let cap : Cap := ⟨n 0 2, n 1 2, n 2 1, n 3 1, n 4 1, n 5 1⟩
  let most := n 6 3000000
  let all : Rule := ⟨true, true, true, true, true⟩
  IO.println s!"{keys} keys; at most {cap.commits} commits, {cap.spoils} stores this build cannot serve, {cap.bads} blocks that do not read, {cap.holes} lost batches, {cap.cuts} power cuts, {cap.resets} resets; a process end at every step"
  IO.println s!"as designed:                                    {explore all cap most (n 7 1 == 2)}"
  if n 7 1 == 1 then
    for (name, r) in [
      ("the store deleted before the file is whole:    ", { all with whole := false }),
      ("the file emptied before the take is fenced:    ", { all with fenced := false }),
      ("a store kept in the middle of its take:        ", { all with retake := false }),
      ("a store that serves while it takes:            ", { all with before := false }),
      ("a holed store emptied with no keep (main):     ", { all with kept := false })] do
      IO.println s!"{name} {((explore r cap most).take 150).toString}"

end Embedded.Keep
