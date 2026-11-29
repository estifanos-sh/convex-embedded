import Lean.Data.Json
import Embedded.Peer
import Oracle.Draw

/-!
# `lake exe oracle peer`: a peer link's life as an oracle

`gen <seed> <n>` prints a trace of `n` links' lives, at most eight live at once: each link starts
dialed or accepted, and each event names a link and is drawn for the state the link stands in
(its handshake completing or confirmed, the session taking it, the far end's `hello`, a fault of
its stream, its device removed, a link to its member it yields to, the session closing, its end),
and now and then one the state does not take, which changes nothing. `check <trace>` steps each
link's `Embedded.Peer.State` and prints one line per event: the link, the state it steps to and
the effects of the step. `crates/endpoint/src/peer.rs` (through `bench/peer/src/trace.rs`) prints
the same lines over the real step.

The trace: `domain`, `seed`, `n` and `ops`, each `["start", l, side]` (`side` one of `dialed`,
`accepted`), `["connected", l, c]` (`unproven`, `short`, `discarded`, `rewound`, `proven`),
`["confirmed", l]`, `["admit", l, a]` (`spare`, `stranger`, `exiled`, `member`), `["hello", l, h]`
(`forked`, `held`), `["fault", l, f]` (`forged`, `oversize`, `garbled`), `["removed", l]`,
`["supersede", l]`, `["shut", l]` or `["ended", l, e]` (`closed`, `idle`, `lost`, or a refusal:
`contract`, `schema`, `identity`, `limit`).
-/

open Lean Embedded.Peer

namespace Oracle.Peer

def sideName : Side → String
  | .dialed => "dialed"
  | .accepted => "accepted"

def sideOf : String → Except String Side
  | "dialed" => .ok .dialed
  | "accepted" => .ok .accepted
  | s => .error s!"no side {s}"

def refusalName : Refusal → String
  | .contract => "contract"
  | .schema => "schema"
  | .identity => "identity"
  | .limit => "limit"

def endedName : Ended → String
  | .closed => "closed"
  | .idle => "idle"
  | .lost => "lost"
  | .refused r => refusalName r

def endedOf : String → Except String Ended
  | "closed" => .ok .closed
  | "idle" => .ok .idle
  | "lost" => .ok .lost
  | "contract" => .ok (.refused .contract)
  | "schema" => .ok (.refused .schema)
  | "identity" => .ok (.refused .identity)
  | "limit" => .ok (.refused .limit)
  | e => .error s!"no end {e}"

def connectedName : Connected → String
  | .unproven => "unproven"
  | .short => "short"
  | .discarded => "discarded"
  | .rewound => "rewound"
  | .proven => "proven"

def connectedOf : String → Except String Connected
  | "unproven" => .ok .unproven
  | "short" => .ok .short
  | "discarded" => .ok .discarded
  | "rewound" => .ok .rewound
  | "proven" => .ok .proven
  | c => .error s!"no handshake {c}"

def admitName : Admit → String
  | .spare => "spare"
  | .stranger => "stranger"
  | .exiled => "exiled"
  | .member => "member"

def admitOf : String → Except String Admit
  | "spare" => .ok .spare
  | "stranger" => .ok .stranger
  | "exiled" => .ok .exiled
  | "member" => .ok .member
  | a => .error s!"no admission {a}"

def helloName : Hello → String
  | .forked => "forked"
  | .held => "held"

def helloOf : String → Except String Hello
  | "forked" => .ok .forked
  | "held" => .ok .held
  | h => .error s!"no hello {h}"

def faultName : Fault → String
  | .forged => "forged"
  | .oversize => "oversize"
  | .garbled => "garbled"

def faultOf : String → Except String Fault
  | "forged" => .ok .forged
  | "oversize" => .ok .oversize
  | "garbled" => .ok .garbled
  | f => .error s!"no fault {f}"

def stateJson : State → Json
  | .handshake s => Json.arr #["handshake", Json.str (sideName s)]
  | .withheld => "withheld"
  | .opened s => Json.arr #["opened", Json.str (sideName s)]
  | .refusing => "refusing"
  | .linked => "linked"
  | .greeted => "greeted"
  | .leaving => "leaving"
  | .orphan => "orphan"
  | .ended => "ended"
  | .dropped => "dropped"

def effectJson : Effect → Json
  | .refuse r => Json.arr #["refuse", Json.str (refusalName r)]
  | .lose => "lose"
  | .rewind => "rewind"
  | .open => "open"
  | .ended e => Json.arr #["ended", Json.str (endedName e)]
  | .report r => Json.arr #["report", Json.str (refusalName r)]
  | .close => "close"
  | .count => "count"
  | .uncount => "uncount"
  | .hello => "hello"
  | .replay => "replay"
  | .part => "part"
  | .undial => "undial"

/-- An op: a link's start on its side, or an event. -/
inductive Op where
  | start (s : Side)
  | event (e : Event)

def opJson (l : Nat) : Op → Json
  | .start s => Json.arr #["start", toJson l, Json.str (sideName s)]
  | .event (.connected c) => Json.arr #["connected", toJson l, Json.str (connectedName c)]
  | .event .confirmed => Json.arr #["confirmed", toJson l]
  | .event (.admit a) => Json.arr #["admit", toJson l, Json.str (admitName a)]
  | .event (.hello h) => Json.arr #["hello", toJson l, Json.str (helloName h)]
  | .event (.fault f) => Json.arr #["fault", toJson l, Json.str (faultName f)]
  | .event .removed => Json.arr #["removed", toJson l]
  | .event .supersede => Json.arr #["supersede", toJson l]
  | .event .shut => Json.arr #["shut", toJson l]
  | .event (.ended e) => Json.arr #["ended", toJson l, Json.str (endedName e)]

def opOf (j : Json) : Except String (Nat × Op) := do
  let a ← j.getArr?
  let at_ (i : Nat) : Json := a.getD i Json.null
  let l ← (at_ 1).getNat?
  let kind ← (at_ 0).getStr?
  let op : Op ← match kind with
    | "start" => do pure (Op.start (← sideOf (← (at_ 2).getStr?)))
    | "connected" => do pure (Op.event (.connected (← connectedOf (← (at_ 2).getStr?))))
    | "confirmed" => pure (Op.event .confirmed)
    | "admit" => do pure (Op.event (.admit (← admitOf (← (at_ 2).getStr?))))
    | "hello" => do pure (Op.event (.hello (← helloOf (← (at_ 2).getStr?))))
    | "fault" => do pure (Op.event (.fault (← faultOf (← (at_ 2).getStr?))))
    | "removed" => pure (Op.event .removed)
    | "supersede" => pure (Op.event .supersede)
    | "shut" => pure (Op.event .shut)
    | "ended" => do pure (Op.event (.ended (← endedOf (← (at_ 2).getStr?))))
    | k => throw s!"no op {k}"
  return (l, op)

def line (i l : Nat) (s : State) (fx : List Effect) : Json :=
  Json.mkObj [("step", toJson i), ("link", toJson l), ("state", stateJson s),
    ("effects", Json.arr (fx.map effectJson).toArray)]

/-- An op's step: a start puts the link in its handshake, doing nothing. -/
def apply (s : State) : Op → State × List Effect
  | .start side => (.handshake side, [])
  | .event e => step s e

/-! ## The generator -/

def LIVE : Nat := 8

structure Gen where
  d : Draw
  states : Array State := #[]
  live : List Nat := []
  ops : Array Json := #[]

def Gen.below (g : Gen) (k : Nat) : Gen × Nat :=
  let (d, x) := g.d.next k
  ({ g with d }, x)

def Gen.pick {α : Type} (g : Gen) (xs : Array α) (default : α) : Gen × α :=
  let (g, x) := g.below xs.size
  (g, xs.getD x default)

def handshakes : Array Connected :=
  #[.unproven, .short, .discarded, .rewound, .proven, .proven, .proven, .proven, .proven]

def admissions : Array Admit := #[.spare, .stranger, .exiled, .member, .member, .member, .member]

def ends : Array Ended :=
  #[.closed, .closed, .idle, .lost, .refused .contract, .refused .schema, .refused .identity,
    .refused .limit]

def faults : Array Fault := #[.forged, .oversize, .garbled]

/-- Any event, for a state that may not take it. -/
def Gen.any (g : Gen) : Gen × Event :=
  let (g, k) := g.below 9
  match k with
  | 0 => let (g, c) := g.pick handshakes .proven; (g, .connected c)
  | 1 => (g, .confirmed)
  | 2 => let (g, a) := g.pick admissions .member; (g, .admit a)
  | 3 => let (g, x) := g.below 2; (g, .hello (if x == 0 then .forked else .held))
  | 4 => let (g, f) := g.pick faults .garbled; (g, .fault f)
  | 5 => (g, .removed)
  | 6 => (g, .supersede)
  | 7 => (g, .shut)
  | _ => let (g, e) := g.pick ends .closed; (g, .ended e)

/-- What a counted link meets past its `hello`: a fault, a removal, a yield, the session's close
or its end. -/
def Gen.held (g : Gen) (r : Nat) : Gen × Event :=
  if r < 20 then let (g, f) := g.pick faults .garbled; (g, .fault f)
  else if r < 28 then (g, .removed)
  else if r < 40 then (g, .supersede)
  else if r < 48 then (g, .shut)
  else let (g, e) := g.pick ends .closed; (g, .ended e)

/-- An event drawn for a link in `s`, now and then one it does not take. -/
def Gen.event (g : Gen) (s : State) : Gen × Event :=
  let (g, r) := g.below 100
  if r < 6 then g.any else
  match s with
  | .handshake _ =>
    if r < 80 then let (g, c) := g.pick handshakes .proven; (g, .connected c)
    else let (g, e) := g.pick ends .closed; (g, .ended e)
  | .withheld => if r < 60 then (g, .confirmed) else let (g, e) := g.pick ends .closed; (g, .ended e)
  | .opened _ =>
    if r < 92 then let (g, a) := g.pick admissions .member; (g, .admit a)
    else let (g, e) := g.pick ends .closed; (g, .ended e)
  | .linked => if r < 55 then (g, .hello (if r < 14 then .forked else .held)) else g.held (2 * (r - 55))
  | .greeted => if r < 40 then (g, .hello .held) else g.held (r - 40)
  | .leaving | .refusing | .orphan =>
    if r < 12 then (g, .supersede) else if r < 20 then (g, .shut)
    else let (g, e) := g.pick ends .closed; (g, .ended e)
  | .ended | .dropped => g.any

def Gen.run (g : Gen) (l : Nat) (op : Op) : Gen :=
  let s := (apply (g.states.getD l (.handshake .dialed)) op).1
  let done := s == .ended || s == .dropped
  { g with states := g.states.set! l s, ops := g.ops.push (opJson l op),
           live := if done then g.live.erase l else g.live }

def gen (seed n : Nat) : Json := Id.run do
  let mut g : Gen := { d := ⟨seed⟩ }
  for _ in [0:60 * n + 60] do
    if g.states.size ≥ n && g.live.isEmpty then break
    if g.live.length < LIVE && g.states.size < n then
      let l := g.states.size
      let (g', x) := g.below 2
      let side := if x == 0 then Side.dialed else Side.accepted
      g := { g' with live := g'.live ++ [l], states := g'.states.push (.handshake side) }
      g := { g with ops := g.ops.push (opJson l (.start side)) }
    else
      let (g', k) := g.below g.live.length
      g := g'
      let l := g.live.getD k 0
      let (g', e) := g.event (g.states.getD l (.handshake .dialed))
      g := g'.run l (.event e)
  Json.mkObj [("domain", "peer"), ("seed", toJson seed), ("n", toJson n),
    ("ops", Json.arr g.ops)]

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  let ops ← liftExcept ((← (← j.getObjVal? "ops").getArr?).toList.mapM opOf)
  let mut states : Array State := #[]
  for ((l, op), i) in ops.zipIdx do
    while states.size ≤ l do states := states.push (.handshake .dialed)
    let (s, fx) := apply (states.getD l (.handshake .dialed)) op
    states := states.set! l s
    emit (line i l s fx)

end Oracle.Peer
