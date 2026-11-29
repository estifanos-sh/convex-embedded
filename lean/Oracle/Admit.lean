import Lean.Data.Json
import Embedded.Admit
import Oracle.Draw

/-!
# `lake exe oracle admit`: a held record's admission as an oracle

`gen <seed> <n>` prints a trace of `n` records of one to three held fields each, at most eight live
at once: each event names a record and is drawn for the state the record stands in (prepared
fresh, again or past the command bound, each held field as preparing finds it, run or not, each
field judged and corrected, answered, its refusal answered or dropped), and now and then one the
state does not take, which changes nothing. `check <trace>` steps each record's
`Embedded.Admit.State` and prints one line per event: the record, the state its step led to and
the step's effects. `packages/embedded/src/component/chunked/admit.ts` (through
`packages/embedded/bench/walker/admit.ts`) prints the same lines over the real step.

The trace: `domain`, `seed`, `n` and `ops`, each `["prepare", r, prep]` (`again`, `over`,
`fresh`), `["field", r, f]` (`unheld`, `restored`, `unreached`) or `["field", r, "checked", check,
view]` (`check` one of `raw`, `span`, `item`, `untied`, `crowded`, `unnamed`, `held`,
`fold-invariant`, `fold-rejected`, `fold-inadmissible`, `taken`; `view` `current` or `stale`),
`["ready", r]`, `["ran", r]`, `["unrun", r]`, `["wrote", r, w]` (`none`, `kept`, `other`),
`["corrected", r, c]` (`minted`, `unread`), `["answer", r]`, `["reject", r]` or `["drop", r]`.
-/

open Lean Embedded.Admit

namespace Oracle.Admit

def codeName : Code → String
  | .invariant => "invariant"
  | .rejected => "rejected"
  | .inadmissible => "inadmissible"

def codeOf : String → Except String Code
  | "invariant" => .ok .invariant
  | "rejected" => .ok .rejected
  | "inadmissible" => .ok .inadmissible
  | c => .error s!"no code {c}"

def checkName : Check → String
  | .raw => "raw"
  | .span => "span"
  | .item => "item"
  | .untied => "untied"
  | .crowded => "crowded"
  | .unnamed => "unnamed"
  | .held => "held"
  | .fold c => s!"fold-{codeName c}"
  | .taken => "taken"

def checkOf : String → Except String Check
  | "raw" => .ok .raw
  | "span" => .ok .span
  | "item" => .ok .item
  | "untied" => .ok .untied
  | "crowded" => .ok .crowded
  | "unnamed" => .ok .unnamed
  | "held" => .ok .held
  | "fold-invariant" => .ok (.fold .invariant)
  | "fold-rejected" => .ok (.fold .rejected)
  | "fold-inadmissible" => .ok (.fold .inadmissible)
  | "taken" => .ok .taken
  | c => .error s!"no check {c}"

def viewName : View → String
  | .current => "current"
  | .stale => "stale"

def viewOf : String → Except String View
  | "current" => .ok .current
  | "stale" => .ok .stale
  | v => .error s!"no view {v}"

def prepName : Prep → String
  | .again => "again"
  | .over => "over"
  | .fresh => "fresh"

def prepOf : String → Except String Prep
  | "again" => .ok .again
  | "over" => .ok .over
  | "fresh" => .ok .fresh
  | p => .error s!"no prep {p}"

def wroteName : Wrote → String
  | .none => "none"
  | .kept => "kept"
  | .other => "other"

def wroteOf : String → Except String Wrote
  | "none" => .ok .none
  | "kept" => .ok .kept
  | "other" => .ok .other
  | w => .error s!"no write {w}"

def correctedName : Corrected → String
  | .minted => "minted"
  | .unread => "unread"

def correctedOf : String → Except String Corrected
  | "minted" => .ok .minted
  | "unread" => .ok .unread
  | c => .error s!"no correction {c}"

def verdictJson : Verdict → Json
  | .applied => "applied"
  | .replaced => "replaced"

def verdictsJson (vs : List Verdict) : Json := Json.arr (vs.map verdictJson).toArray

def causeJson : Cause → Json
  | .commands => "commands"
  | .unheld => "unheld"
  | .restored => "restored"
  | .admit c v => Json.arr #["admit", Json.str (checkName c), Json.str (viewName v)]

def stateJson : State → Json
  | .arrived => "arrived"
  | .preparing => "preparing"
  | .prepared => "prepared"
  | .ahead => "ahead"
  | .judging vs => Json.arr #["judging", verdictsJson vs]
  | .correcting vs => Json.arr #["correcting", verdictsJson vs]
  | .judged vs => Json.arr #["judged", verdictsJson vs]
  | .refused c k => Json.arr #["refused", Json.str (codeName c), causeJson k]
  | .rejected c k => Json.arr #["rejected", Json.str (codeName c), causeJson k]
  | .unread => "unread"

def effectJson : Effect → Json
  | .behind => "behind"
  | .refuse c k => Json.arr #["refuse", Json.str (codeName c), causeJson k]
  | .unread => "unread"
  | .pend => "pend"
  | .ready => "ready"
  | .reuse => "reuse"
  | .log v => Json.arr #["log", verdictJson v]
  | .correct w => Json.arr #["correct", Json.str (wroteName w)]
  | .answer vs => Json.arr #["answer", verdictsJson vs]
  | .reject c k => Json.arr #["reject", Json.str (codeName c), causeJson k]

def fieldedJson (r : Nat) : Fielded → Json
  | .unheld => Json.arr #["field", toJson r, "unheld"]
  | .restored => Json.arr #["field", toJson r, "restored"]
  | .unreached => Json.arr #["field", toJson r, "unreached"]
  | .checked c v =>
    Json.arr #["field", toJson r, "checked", Json.str (checkName c), Json.str (viewName v)]

def opJson (r : Nat) : Event → Json
  | .prepare p => Json.arr #["prepare", toJson r, Json.str (prepName p)]
  | .field f => fieldedJson r f
  | .ready => Json.arr #["ready", toJson r]
  | .ran => Json.arr #["ran", toJson r]
  | .unrun => Json.arr #["unrun", toJson r]
  | .wrote w => Json.arr #["wrote", toJson r, Json.str (wroteName w)]
  | .corrected c => Json.arr #["corrected", toJson r, Json.str (correctedName c)]
  | .answer => Json.arr #["answer", toJson r]
  | .reject => Json.arr #["reject", toJson r]
  | .drop => Json.arr #["drop", toJson r]

def opOf (j : Json) : Except String (Nat × Event) := do
  let a ← j.getArr?
  let at_ (i : Nat) : Json := a.getD i Json.null
  let r ← (at_ 1).getNat?
  let kind ← (at_ 0).getStr?
  let e : Event ← match kind with
    | "prepare" => do pure (Event.prepare (← prepOf (← (at_ 2).getStr?)))
    | "field" => do
      match ← (at_ 2).getStr? with
      | "unheld" => pure (Event.field .unheld)
      | "restored" => pure (Event.field .restored)
      | "unreached" => pure (Event.field .unreached)
      | "checked" => do
        let c ← checkOf (← (at_ 3).getStr?)
        let v ← viewOf (← (at_ 4).getStr?)
        pure (Event.field (.checked c v))
      | f => throw s!"no field {f}"
    | "ready" => pure Event.ready
    | "ran" => pure Event.ran
    | "unrun" => pure Event.unrun
    | "wrote" => do pure (Event.wrote (← wroteOf (← (at_ 2).getStr?)))
    | "corrected" => do pure (Event.corrected (← correctedOf (← (at_ 2).getStr?)))
    | "answer" => pure Event.answer
    | "reject" => pure Event.reject
    | "drop" => pure Event.drop
    | k => throw s!"no op {k}"
  return (r, e)

def line (i r : Nat) (s : State) (fx : List Effect) : Json :=
  Json.mkObj [("step", toJson i), ("record", toJson r), ("state", stateJson s),
    ("effects", Json.arr (fx.map effectJson).toArray)]

/-! ## The generator -/

def LIVE : Nat := 8

/-- A record's state, its held fields, and how many of them preparing has taken. -/
structure Record where
  state : State := .arrived
  fields : Nat := 1
  taken : Nat := 0
  events : Nat := 0

structure Gen where
  d : Draw
  records : Array Record := #[]
  live : List Nat := []
  ops : Array Json := #[]

def Gen.below (g : Gen) (k : Nat) : Gen × Nat :=
  let (d, x) := g.d.next k
  ({ g with d }, x)

def Gen.pick {α : Type} (g : Gen) (xs : Array α) (default : α) : Gen × α :=
  let (g, x) := g.below xs.size
  (g, xs.getD x default)

def checks : Array Check :=
  #[.raw, .span, .item, .untied, .crowded, .unnamed, .held, .fold .invariant, .fold .rejected,
    .fold .inadmissible]

def views : Array View := #[.current, .stale]

def wrotes : Array Wrote := #[.none, .none, .none, .none, .kept, .other, .other]

/-- One held field as preparing finds it: mostly taken. -/
def Gen.fielded (g : Gen) : Gen × Fielded :=
  let (g, r) := g.below 100
  let (g, v) := g.pick views .current
  if r < 3 then (g, .unheld)
  else if r < 7 then (g, .restored)
  else if r < 10 then (g, .unreached)
  else if r < 22 then let (g, c) := g.pick checks .raw; (g, .checked c v)
  else (g, .checked .taken v)

/-- Any event, for a state that may not take it. -/
def Gen.any (g : Gen) : Gen × Event :=
  let (g, k) := g.below 10
  match k with
  | 0 => let (g, p) := g.pick #[Prep.again, .over, .fresh] .fresh; (g, .prepare p)
  | 1 => let (g, f) := g.fielded; (g, .field f)
  | 2 => (g, .ready)
  | 3 => (g, .ran)
  | 4 => (g, .unrun)
  | 5 => let (g, w) := g.pick wrotes .none; (g, .wrote w)
  | 6 => let (g, c) := g.pick #[Corrected.minted, .unread] .minted; (g, .corrected c)
  | 7 => (g, .answer)
  | 8 => (g, .reject)
  | _ => (g, .drop)

/-- An event drawn for `it`, now and then one it does not take. -/
def Gen.event (g : Gen) (it : Record) : Gen × Event :=
  let (g, r) := g.below 100
  if r < 6 then g.any else
  match it.state with
  | .arrived => if r < 10 then (g, .prepare .over) else (g, .prepare .fresh)
  | .ahead =>
    if r < 60 then (g, .prepare .again) else if r < 64 then (g, .prepare .over)
    else (g, .prepare .fresh)
  | .preparing =>
    if it.taken < it.fields then let (g, f) := g.fielded; (g, .field f) else (g, .ready)
  | .prepared => if r < 78 then (g, .ran) else (g, .unrun)
  | .judging vs =>
    if vs.length < it.fields then let (g, w) := g.pick wrotes .none; (g, .wrote w)
    else (g, .answer)
  | .correcting _ => if r < 92 then (g, .corrected .minted) else (g, .corrected .unread)
  | .refused _ _ => if r < 65 then (g, .reject) else (g, .drop)
  | _ => g.any

def Record.final (it : Record) : Bool :=
  match it.state with
  | .judged _ | .rejected _ _ | .unread => true
  | _ => false

def Gen.run (g : Gen) (i : Nat) (e : Event) : Gen :=
  let it := g.records.getD i {}
  let s := (step it.state e).1
  let taken := match s, e with
    | .preparing, .field _ => it.taken + 1
    | .preparing, _ => if it.state == .preparing then it.taken else 0
    | _, _ => 0
  let it := { it with state := s, taken, events := it.events + 1 }
  let leaves := it.final && (g.d.s / 65536) % 3 != 0
  { g with records := g.records.set! i it, ops := g.ops.push (opJson i e),
           live := if leaves then g.live.erase i else g.live }

def gen (seed n : Nat) : Json := Id.run do
  let mut g : Gen := { d := ⟨seed⟩ }
  for _ in [0:40 * n + 40] do
    if g.records.size ≥ n && g.live.isEmpty then break
    if g.live.length < LIVE && g.records.size < n then
      let (g', k) := g.below 3
      g := { g' with live := g'.live ++ [g'.records.size],
                     records := g'.records.push { fields := k + 1 } }
    let (g', k) := g.below g.live.length
    g := g'
    let i := g.live.getD k 0
    let (g', e) := g.event (g.records.getD i {})
    g := g'.run i e
  Json.mkObj [("domain", "admit"), ("seed", toJson seed), ("n", toJson n),
    ("ops", Json.arr g.ops)]

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  let ops ← liftExcept ((← (← j.getObjVal? "ops").getArr?).toList.mapM opOf)
  let mut states : Array State := #[]
  for ((r, e), i) in ops.zipIdx do
    while states.size ≤ r do states := states.push .arrived
    let (s, fx) := step (states.getD r .arrived) e
    states := states.set! r s
    emit (line i r s fx)

end Oracle.Admit
