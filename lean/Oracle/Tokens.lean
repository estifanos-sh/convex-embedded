import Std.Data.HashMap
import Embedded.Tokens

/-!
# `lake exe oracle tokens serve`: the token model as a running oracle

The whole-system oracles hold every read to `Embedded.Tokens`: a harness starts this once and
streams it one command a line on stdin, answering only `differs`, so a history costs one process
and no round trip but its checks. Words are split by one space; a list is its items joined by
`,`, `.` when empty; `-` is null and `~` absent.

- `new <slot> <kind>`; `copy <from> <to>`;
- `seed <slot> <observed>`; `apply <slot> <owner|-> <intent>`; `refuse <slot> <owner>`;
- `plain <slot> <part|-> <text|.> <fresh>`; `base <slot> <observed>`; `adopt <slot>`;
- `ahead <slot> <owner|-> <intent> [| <intent>]... || <outside> [| <outside>]...`: a push's
  intents ordered before the outside writes its view preceded (`Model.ahead`);
- `differs <slot> <observed>`: one line, `ok` or `differs <how>`.

An observed container is four words, its order (`t1,t2`), each token's `v` (`t1:0`), each
node's parent (`t2:t1`, `t1:-`) and the map's keys (`a:m1`); an object's is its six parts' in
`Embedded.Tokens.partKinds` order. An intent is `ins <tokens> <after> <before> <parent|~> <v|~>`,
`del <token>`, `set <token> <v>`, `asg <key> <value|->`, or `part <name>` and one of those.
-/

open Embedded.Tokens

namespace Oracle.Tokens

def list (w : String) : Array String :=
  if w == "." then #[] else (w.splitOn ",").toArray

def pairs (w : String) : Array (String × String) :=
  (list w).map fun p =>
    match p.splitOn ":" with
    | [a, b] => (a, b)
    | _ => (p, "")

def nullable (w : String) : Option String := if w == "-" then none else some w

def seen (ws : Array String) (pos : Nat) : Except String Seen := do
  let v ← (pairs (ws.getD (pos + 1) ".")).foldlM (init := ({} : Std.HashMap String Int)) fun acc (t, n) =>
    match n.toInt? with
    | some n => pure (acc.insert t n)
    | none => throw s!"a v that is no integer: {n}"
  let parent := (pairs (ws.getD (pos + 2) ".")).foldl (init := ({} : Std.HashMap String (Option String)))
    fun acc (t, p) => acc.insert t (nullable p)
  let keys := (pairs (ws.getD (pos + 3) ".")).foldl (init := ({} : Std.HashMap String String))
    fun acc (k, value) => acc.insert k value
  return { order := list (ws.getD pos "."), v, parent, keys }

/-- The observed field at word `pos` of `ws`, of `kind`. -/
def observed (kind : Kind) (ws : Array String) (pos : Nat) : Except String Observed := do
  if kind == .object then
    let mut out := #[]
    for i in [0:partKinds.size] do
      let (name, _) := partKinds.getD i ("", .map)
      out := out.push (name, ← seen ws (pos + 4 * i + 1))
    return { parts := out }
  return { flat := ← seen ws (pos + 1) }

def op (ws : Array String) (pos : Nat) : Except String Op := do
  let w (i : Nat) := ws.getD (pos + i) ""
  match w 0 with
  | "ins" =>
    let parent := if w 4 == "~" then none else some (nullable (w 4))
    let v ← if w 5 == "~" then pure none else
      match (w 5).toInt? with
      | some n => pure (some n)
      | none => throw s!"a v that is no integer: {w 5}"
    return .insert (list (w 1)) (nullable (w 2)) (nullable (w 3)) parent v
  | "del" => return .delete (w 1)
  | "set" =>
    match (w 2).toInt? with
    | some n => return .set (w 1) n
    | none => throw s!"a v that is no integer: {w 2}"
  | "asg" => return .assign (w 1) (nullable (w 2))
  | other => throw s!"no op {other}"

def intent (ws : Array String) (pos : Nat) : Except String Intent := do
  if ws.getD pos "" == "part" then return .part (ws.getD (pos + 1) "") (← op ws (pos + 2))
  return .flat (← op ws pos)

/-- The intents of `ws` from `pos` to its end, each separated by `|`. -/
def intents (ws : Array String) (pos : Nat) : Except String (Array Intent) :=
  ((ws.extract pos ws.size).toList.splitOnP (· == "|")).toArray.filterMapM fun group =>
    if group.isEmpty then pure none else (some ·) <$> intent group.toArray 0

abbrev Slots := Std.HashMap String Slot

def slot (slots : Slots) (name : String) : Except String Slot :=
  match slots.get? name with
  | some s => pure s
  | none => throw s!"no slot {name}"

/-- The slot `name` and `slots` without it: a slot the map no longer shares changes in place, where
one changed while the map holds it copies its journal and model on every command. -/
def take (slots : Slots) (name : String) : Except String (Slot × Slots) := do
  return (← slot slots name, slots.erase name)

/-- One command over `slots`: the slots after, and the line it answers, if it answers one. -/
def step (slots : Slots) (line : String) : Except String (Slots × Option String) := do
  let ws := (line.splitOn " ").toArray
  let name := ws.getD 1 ""
  match ws.getD 0 "" with
  | "new" =>
    match Kind.decode (ws.getD 2 "") with
    | some k => return (slots.insert name (Slot.new k), none)
    | none => throw s!"no kind {ws.getD 2 ""}"
  | "copy" => return (slots.insert (ws.getD 2 "") (← slot slots name), none)
  | "seed" =>
    let (s, slots) ← take slots name
    return (slots.insert name (s.seed (← observed s.kind ws 1)), none)
  | "apply" =>
    let (s, slots) ← take slots name
    let i ← intent ws 3
    let i := s.model.ids i
    return (slots.insert name (s.change (nullable (ws.getD 2 "-")) (.apply i)), none)
  | "ahead" =>
    let (s, slots) ← take slots name
    let rest := ws.extract 3 ws.size
    let cut := (rest.findIdx? (· == "||")).getD rest.size
    let own := (← intents (rest.extract 0 cut) 0).map s.model.ids
    let outside := (← intents (rest.extract (cut + 1) rest.size) 0).map s.model.ids
    return (slots.insert name (s.change (nullable (ws.getD 2 "-")) (.ahead own outside)), none)
  | "refuse" =>
    let (s, slots) ← take slots name
    return (slots.insert name (s.refuse (ws.getD 2 "")), none)
  | "plain" =>
    let (s, slots) ← take slots name
    let text := ws.getD 3 "."
    let c := Change.plain (nullable (ws.getD 2 "-")) (if text == "." then "" else text) (list (ws.getD 4 "."))
    return (slots.insert name (s.change none c), none)
  | "base" =>
    let (s, slots) ← take slots name
    return (slots.insert name (s.change none (.base (← observed s.kind ws 1))), none)
  | "adopt" =>
    let (s, slots) ← take slots name
    return (slots.insert name (s.change none .adopt), none)
  | "differs" =>
    let s ← slot slots name
    let o ← observed s.kind ws 1
    return (slots, some (match s.model.differs o with
      | some d => s!"differs {d}"
      | none => "ok"))
  | other => throw s!"no command {other}"

partial def loop (input : IO.FS.Stream) (out : IO.FS.Stream) (slots : Slots) : IO UInt32 := do
  let line ← input.getLine
  if line.isEmpty then return 0
  let line := String.ofList (line.toList.reverse.dropWhile Char.isWhitespace).reverse
  if line.isEmpty then return ← loop input out slots
  match step slots line with
  | .error e =>
    out.putStrLn s!"error {e}"
    out.flush
    return 1
  | .ok (slots, reply) =>
    if let some r := reply then
      out.putStrLn r
      out.flush
    loop input out slots

def serve : IO UInt32 := do
  loop (← IO.getStdin) (← IO.getStdout) {}

end Oracle.Tokens
