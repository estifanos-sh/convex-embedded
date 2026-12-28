import Lean.Data.Json
import Embedded.Cells

/-!
# `oracle cells sweep`

Every change of a list of pending ops over three keyed names, the view computed whole compared with
the view that stands only the changed names (`Embedded.Cells.moved_only`). A change is one op
inserted at a position, one removed, or the head's entry at one name replaced. Ranks, values and
floors are from `{0, 1, 2}`. Lists of up to two ops take every op, 55 edits at each name; lists of
up to six take one edit of each of the five forms at each name.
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

def sweep : IO UInt32 := do
  let t := (walked (atNames every) 1).add (walked (atNames forms) 5)
  IO.println (Json.mkObj
    [("changes", t.changes), ("differed", t.differed), ("largestWork", t.largestWork),
      ("lists", t.lists)]).compress
  match t.first with
  | none => return 0
  | some first =>
    IO.eprintln first
    return 1

end Oracle.Cells
