import Std.Data.HashSet
/-! docs/spec/sync/auth/partitions.yaml, Partition; docs/spec/storage/outbox.md, Kept -/

namespace Embedded.Device

structure Val where (owner : Nat) (n : Nat) (names : Option Nat)
  deriving BEq, Hashable, Repr, Inhabited

structure Rule where
  device : Bool
  spared : Bool
  owed : Bool
  both : Bool
  own : Bool
  stood : Bool

structure S where
  stand : Nat
  rows : List (Option Val)
  items : List (Option Val)
  revs : List (Option Val)
  kept : List (Option Val)
  sent : List (Option Val)
  owes : List Bool
  local_ : Option Val
  refused : List (Option Val)
  used : List Nat
  deriving BEq, Hashable, Repr, Inhabited

structure Cap where (writes clears empties resets : Nat)

def start : S :=
  ⟨0, [none, none, none], [none, none, none], [none, none, none], [none, none, none], [none, none],
   [false, false, false], none, [none, none], [0, 0, 0, 0]⟩

def spent (s : S) (i : Nat) : Nat := s.used[i]!
def spend (s : S) (i : Nat) : S := { s with used := s.used.set i (s.used[i]! + 1) }
def home (r : Rule) (s : S) : Nat := if r.device then 2 else s.stand
def filed (r : Rule) (s : S) : Nat := if r.own then s.stand else 2
def serves (r : Rule) (s : S) : Bool :=
  !s.owes[s.stand]! && !(r.both && s.owes[2]!)

def calls (r : Rule) (cap : Cap) (s : S) : List S :=
  let a := s.stand
  let n := spent s 0 + 1
  let draft : Option Nat → S := fun names =>
    let v : Val := ⟨a, n, names⟩
    { (spend s 0) with rows := s.rows.set (home r s) (some v), items := s.items.set (home r s) (some v),
                       local_ := some v }
  let writes := if spent s 0 < cap.writes then
      [draft none] ++ (if s.sent[a]!.isSome then [draft (some a)] else []) ++
      [{ (spend s 0) with rows := s.rows.set (home r s) none, items := s.items.set (home r s) none,
                          local_ := none },
       let v : Val := ⟨a, n, none⟩
       { (spend s 0) with revs := s.revs.set (filed r s) (some v), kept := s.kept.set (filed r s) (some v),
                          refused := s.refused.set a (some v) },
       { (spend s 0) with revs := s.revs.set (filed r s) none, kept := s.kept.set (filed r s) none,
                          refused := s.refused.set a none },
       { (spend s 0) with sent := s.sent.set a (some ⟨a, n, none⟩) }]
    else []
  let clear := if spent s 1 < cap.clears then
      let t := { (spend s 1) with rows := s.rows.set a none, revs := s.revs.set a none,
                                  sent := s.sent.set a none }
      let t := if r.spared then t else { t with items := t.items.set a none, kept := t.kept.set a none }
      [if r.owed then { t with owes := t.owes.set a true } else t]
    else []
  let reset := if spent s 3 < cap.resets then [{ start with stand := a, used := (spend s 3).used }] else []
  writes ++ clear ++ reset

def steps (r : Rule) (cap : Cap) (s : S) : List S :=
  let switch := [{ s with stand := 1 - s.stand }]
  let empty := if spent s 2 < cap.empties then
      [{ (spend s 2) with rows := [none, none, none], revs := [none, none, none], sent := [none, none],
                          owes := [true, true, true] }] else []
  let render := fun (t : S) (p : Nat) =>
    { t with rows := t.rows.set p t.items[p]!, revs := t.revs.set p t.kept[p]!, owes := t.owes.set p false }
  let restore :=
    if r.both && s.owes[2]! then [render s 2]
    else if s.owes[s.stand]! then [render s s.stand]
    else []
  switch ++ empty ++ restore ++ (if serves r s then calls r cap s else [])

def bad (r : Rule) (s : S) : Option String :=
  if !serves r s then none else
  let a := s.stand
  let row := s.rows[home r s]!
  let rev := s.revs[filed r s]!
  if row != s.local_ then some "a local row read is not the one the device holds"
  else if rev != s.refused[a]! then
    some (if (rev.map (·.owner)).any (· != a) then "a revision is read by an account that did not write it"
          else "a revision read is not the one its account holds")
  else match row.bind (·.names) with
    | some o =>
      let met := s.sent[if r.stood then a else o]!
      if (met.map (·.owner)).any (· != a) then some "a followed id read another account's row" else none
    | none => none

partial def explore (r : Rule) (cap : Cap) : String := Id.run do
  let mut seen : Std.HashSet S := {}
  let mut queue := #[start]
  let mut at_ := 0
  seen := seen.insert start
  while at_ < queue.size do
    let s := queue[at_]!
    at_ := at_ + 1
    if let some why := bad r s then return s!"FAILS after {at_} states: {why}"
    for t in steps r cap s do
      if !seen.contains t then
        seen := seen.insert t
        queue := queue.push t
  return s!"holds over all {at_} states"

def main (args : List String) : IO Unit := do
  let n := fun (i : Nat) (d : Nat) => (args[i]?.bind String.toNat?).getD d
  let cap : Cap := ⟨n 0 3, n 1 2, n 2 2, n 3 1⟩
  let all : Rule := ⟨true, true, true, true, true, true⟩
  IO.println s!"two accounts and the device; at most {cap.writes} writes, {cap.clears} clears, {cap.empties} emptyings, {cap.resets} resets; a switch and a restore at every step"
  IO.println s!"as designed:                                       {explore all cap}"
  for (name, r) in [
    ("a local row filed under its writer's account (main):", { all with device := false }),
    ("a clear that deletes its partition's items (main, K):", { all with spared := false }),
    ("a clear that owes no restore:                       ", { all with owed := false }),
    ("a restore of the stood account's partition alone:   ", { all with both := false }),
    ("revisions filed with the device's rows:             ", { all with own := false }),
    ("an id followed in its writer's partition:           ", { all with stood := false })] do
    IO.println s!"{name} {explore r cap}"

end Embedded.Device
