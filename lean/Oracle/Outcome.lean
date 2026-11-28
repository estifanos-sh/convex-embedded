import Lean.Data.Json
import Embedded.Outcome
import Oracle.Draw

/-!
# `lake exe oracle outcome`: a record's outcome as an oracle

`gen <seed> <n>` prints a trace of `n` records' lives, at most eight live at once: each event
names a record and is drawn for the state the record stands in (its send, admission and run, its
answer delivered or lost, a failed or closed call, its store replayed, its replica rotated), and
now and then one the state does not take, which changes nothing. `check <trace>` steps each
record's `Embedded.Outcome.State` and prints one line per event: the record, the state it steps
to and the effects of the step. `crates/remote/src/driver/outcome.rs` (through
`bench/driver/src/trace.rs`) and `packages/embedded/src/component/outcome.ts` (through
`packages/embedded/bench/walker/outcome.ts`) print the same lines over the real steps.

The trace: `domain`, `seed`, `n` and `ops`, each `["send", r, over]`,
`["admit", r, bound, after, position, behind, stale]` (`position` one of `retired`, `other`,
`next`, `past` or a receipt's outcome `merge`, `head`, `none`, `rejected`, `limitExceeded`),
`["ran", r, run]` (`merge`, `head`, `none`, `threw`, `oversized`, `limit`),
`["deliver", r, gap, asked]`, `["lose", r]`, `["fail", r, alone]`, `["close", r, alone]`,
`["replay", r]` or `["rotate", r]`.
-/

open Lean Embedded.Outcome

namespace Oracle.Outcome

def verdictJson : Verdict → Json
  | .merge => "merge"
  | .head => "head"
  | .none => "none"

def codeJson : Code → Json
  | .rejected => "rejected"
  | .inadmissible => "inadmissible"
  | .reclaimed => "reclaimed"

def answerJson : Answer → Json
  | .applied v => Json.arr #["applied", verdictJson v]
  | .refused c => Json.arr #["refused", codeJson c]
  | .acked => "acked"
  | .outOfOrder => "outOfOrder"
  | .clock => "clock"
  | .unbound => "unbound"

def entryJson : Entry → Json
  | .pushed => "pushed"
  | .stub => "stub"
  | .oversize => "oversize"

def stateJson : State → Json
  | .queued => "queued"
  | .stub => "stub"
  | .wire x .sent => Json.arr #["sent", entryJson x]
  | .wire x .running => Json.arr #["running", entryJson x]
  | .wire x (.answered a) => Json.arr #["answered", entryJson x, answerJson a]
  | .applied v => Json.arr #["applied", verdictJson v]
  | .refused c => Json.arr #["refused", codeJson c]
  | .forgotten => "forgotten"
  | .ended => "ended"

def effectJson : Effect → Json
  | .admitted => "admitted"
  | .receipt => "receipt"
  | .apply v => Json.arr #["apply", verdictJson v]
  | .archive c => Json.arr #["archive", codeJson c]
  | .register => "register"
  | .reclaim => "reclaim"
  | .reclock => "reclock"
  | .resend => "resend"
  | .unbind => "unbind"
  | .unask => "unask"
  | .forget => "forget"
  | .stubbed => "stub"
  | .oversize => "oversize"
  | .push => "push"
  | .halve => "halve"
  | .end_ => "end"
  | .replayed => "replay"
  | .renamed => "rename"

def positionName : Position → String
  | .retired => "retired"
  | .other => "other"
  | .next => "next"
  | .past => "past"
  | .receipted (.applied .merge) => "merge"
  | .receipted (.applied .head) => "head"
  | .receipted (.applied .none) => "none"
  | .receipted .rejected => "rejected"
  | .receipted .limitExceeded => "limitExceeded"

def positionOf : String → Except String Position
  | "retired" => .ok .retired
  | "other" => .ok .other
  | "next" => .ok .next
  | "past" => .ok .past
  | "merge" => .ok (.receipted (.applied .merge))
  | "head" => .ok (.receipted (.applied .head))
  | "none" => .ok (.receipted (.applied .none))
  | "rejected" => .ok (.receipted .rejected)
  | "limitExceeded" => .ok (.receipted .limitExceeded)
  | p => .error s!"no position {p}"

def ranName : Ran → String
  | .wrote .merge => "merge"
  | .wrote .head => "head"
  | .wrote .none => "none"
  | .threw true => "threw"
  | .threw false => "oversized"
  | .limit => "limit"

def ranOf : String → Except String Ran
  | "merge" => .ok (.wrote .merge)
  | "head" => .ok (.wrote .head)
  | "none" => .ok (.wrote .none)
  | "threw" => .ok (.threw true)
  | "oversized" => .ok (.threw false)
  | "limit" => .ok .limit
  | r => .error s!"no run {r}"

def opJson (r : Nat) : Event → Json
  | .send over => Json.arr #["send", toJson r, toJson over]
  | .admit a =>
    Json.arr #["admit", toJson r, toJson a.bound, toJson a.after, Json.str (positionName a.position),
      toJson a.behind, toJson a.stale]
  | .ran x => Json.arr #["ran", toJson r, Json.str (ranName x)]
  | .deliver f k => Json.arr #["deliver", toJson r, toJson f, toJson k]
  | .lose => Json.arr #["lose", toJson r]
  | .fail alone => Json.arr #["fail", toJson r, toJson alone]
  | .close alone => Json.arr #["close", toJson r, toJson alone]
  | .replay => Json.arr #["replay", toJson r]
  | .rotate => Json.arr #["rotate", toJson r]

def opOf (j : Json) : Except String (Nat × Event) := do
  let a ← j.getArr?
  let at_ (i : Nat) : Json := a.getD i Json.null
  let r ← (at_ 1).getNat?
  let flag (i : Nat) : Except String Bool := (at_ i).getBool?
  let kind ← (at_ 0).getStr?
  let e : Event ← match kind with
    | "send" => do let o ← flag 2; pure (Event.send o)
    | "admit" => do
      let p ← positionOf (← (at_ 4).getStr?)
      pure (Event.admit ⟨← flag 2, ← flag 3, p, ← flag 5, ← flag 6⟩)
    | "ran" => do let x ← ranOf (← (at_ 2).getStr?); pure (Event.ran x)
    | "deliver" => do let f ← flag 2; let k ← flag 3; pure (Event.deliver f k)
    | "lose" => pure Event.lose
    | "fail" => do let x ← flag 2; pure (Event.fail x)
    | "close" => do let x ← flag 2; pure (Event.close x)
    | "replay" => pure Event.replay
    | "rotate" => pure Event.rotate
    | k => throw s!"no op {k}"
  return (r, e)

def line (i r : Nat) (s : State) (fx : List Effect) : Json :=
  Json.mkObj [("step", toJson i), ("record", toJson r), ("state", stateJson s),
    ("effects", Json.arr (fx.map effectJson).toArray)]

/-! ## The generator -/

def LIVE : Nat := 8

structure Gen where
  d : Draw
  states : Array State := #[]
  live : List Nat := []
  ops : Array Json := #[]

def Gen.bool (g : Gen) (percent : Nat) : Gen × Bool :=
  let (d, x) := g.d.next 100
  ({ g with d }, x < percent)

def Gen.pick {α : Type} (g : Gen) (xs : Array α) (default : α) : Gen × α :=
  let (d, x) := g.d.next xs.size
  ({ g with d }, xs.getD x default)

def positions : Array Position :=
  #[.next, .next, .next, .next, .next, .next, .next, .next, .next, .next, .next, .next, .past,
    .retired, .other, .receipted (.applied .merge), .receipted (.applied .head),
    .receipted (.applied .none), .receipted .rejected, .receipted .limitExceeded]

def runs : Array Ran :=
  #[.wrote .merge, .wrote .merge, .wrote .merge, .wrote .head, .wrote .head, .wrote .none,
    .wrote .none, .threw true, .threw true, .threw false, .limit, .limit]

def Gen.admit (g : Gen) : Gen × Event :=
  let (g, unbound) := g.bool 4
  let (g, after) := g.bool 4
  let (g, position) := g.pick positions .next
  let (g, behind) := g.bool 8
  let (g, stale) := g.bool 4
  (g, .admit ⟨!unbound, after, position, behind, stale⟩)

/-- Any event, for a state that may not take it. -/
def Gen.any (g : Gen) : Gen × Event :=
  let (d, k) := g.d.next 9
  let g := { g with d }
  let (g, b) := g.bool 50
  let (g, c) := g.bool 50
  match k with
  | 0 => (g, .send b)
  | 1 => g.admit
  | 2 => let (g, r) := g.pick runs (.wrote .merge); (g, .ran r)
  | 3 => (g, .deliver b c)
  | 4 => (g, .lose)
  | 5 => (g, .fail b)
  | 6 => (g, .close b)
  | 7 => (g, .replay)
  | _ => (g, .rotate)

/-- An event drawn for `s`, now and then one it does not take. -/
def Gen.event (g : Gen) (s : State) : Gen × Event :=
  let (d, r) := g.d.next 100
  let g := { g with d }
  if r < 6 then g.any else
  match s with
  | .queued =>
    if r < 92 then let (g, over) := g.bool 5; (g, .send over)
    else if r < 96 then (g, .replay) else (g, .rotate)
  | .stub => if r < 94 then (g, .send false) else (g, .replay)
  | .wire _ .sent =>
    if r < 84 then g.admit
    else if r < 90 then let (g, a) := g.bool 50; (g, .fail a)
    else if r < 97 then let (g, a) := g.bool 50; (g, .close a)
    else (g, .replay)
  | .wire _ .running =>
    if r < 88 then let (g, x) := g.pick runs (.wrote .merge); (g, .ran x)
    else if r < 94 then let (g, a) := g.bool 50; (g, .fail a)
    else let (g, a) := g.bool 50; (g, .close a)
  | .wire _ (.answered _) =>
    if r < 84 then
      let (g, gap) := g.bool 10
      let (g, asked) := g.bool 12
      (g, .deliver gap asked)
    else if r < 92 then (g, .lose)
    else if r < 96 then let (g, a) := g.bool 50; (g, .close a)
    else let (g, a) := g.bool 50; (g, .fail a)
  | .forgotten | .ended => (g, .replay)
  | .applied _ | .refused _ => g.any

def Gen.run (g : Gen) (r : Nat) (e : Event) : Gen :=
  let s := (step (g.states.getD r .queued) e).1
  let leaves := s.final || (s == .ended && (g.d.s / 65536) % 2 == 0)
  { g with states := g.states.set! r s, ops := g.ops.push (opJson r e),
           live := if leaves then g.live.erase r else g.live }

def gen (seed n : Nat) : Json := Id.run do
  let mut g : Gen := { d := ⟨seed⟩ }
  for _ in [0:60 * n + 60] do
    if g.states.size ≥ n && g.live.isEmpty then break
    if g.live.length < LIVE && g.states.size < n then
      g := { g with live := g.live ++ [g.states.size], states := g.states.push .queued }
    let (d, k) := g.d.next g.live.length
    g := { g with d }
    let r := g.live.getD k 0
    let (g', e) := g.event (g.states.getD r .queued)
    g := g'.run r e
  Json.mkObj [("domain", "outcome"), ("seed", toJson seed), ("n", toJson n),
    ("ops", Json.arr g.ops)]

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  let ops ← liftExcept ((← (← j.getObjVal? "ops").getArr?).toList.mapM opOf)
  let mut states : Array State := #[]
  for ((r, e), i) in ops.zipIdx do
    while states.size ≤ r do states := states.push .queued
    let (s, fx) := step (states.getD r .queued) e
    states := states.set! r s
    emit (line i r s fx)

end Oracle.Outcome
