import Lean.Data.Json
import Embedded.Pages
import Oracle.Draw

/-!
# `lake exe oracle pages`: a page's answer as an oracle

`gen <seed> <n>` prints a trace of `n` pages' watch rounds, at most eight live at once: each event
names a page and is drawn for the state the page stands in (its open answered on the deployment,
its answer seen and fetched on the device, the fence reached, its watch subscribed again, its
re-run answered, its write landed, untaken, discarded or refused), and now and then one the state
does not take, which changes nothing. `check <trace>` steps each page's `Embedded.Pages.State` and
prints one line per event: the page, the state it steps to and the effects of the step.

The trace: `domain`, `seed`, `n` and `ops`, each `["read", p]`, `["see", p, seen]` (`off`,
`taken`, `fenced`, `names`), `["take", p, answer, names]` (`answer` one of `refused`, `rows`;
`names` one of `refused`, `refusal`, `held`, `other`), `["desync", p]`, `["reach", p]`,
`["watch", p]`, `["ran", p]`, `["land", p]`, `["untake", p]`, `["discard", p]` or
`["refuse", p]`.
-/

open Lean Embedded.Pages

namespace Oracle.Pages

def answerName : Answer → String
  | .refused => "refused"
  | .rows => "rows"

def answerOf : String → Except String Answer
  | "refused" => .ok .refused
  | "rows" => .ok .rows
  | a => .error s!"no answer {a}"

def seenName : Seen → String
  | .off => "off"
  | .taken => "taken"
  | .fenced => "fenced"
  | .names => "names"

def seenOf : String → Except String Seen
  | "off" => .ok .off
  | "taken" => .ok .taken
  | "fenced" => .ok .fenced
  | "names" => .ok .names
  | s => .error s!"no sight {s}"

def namesName : Names → String
  | .refused => "refused"
  | .refusal => "refusal"
  | .unheld => "unheld"
  | .held => "held"
  | .other => "other"

def namesOf : String → Except String Names
  | "refused" => .ok .refused
  | "refusal" => .ok .refusal
  | "unheld" => .ok .unheld
  | "held" => .ok .held
  | "other" => .ok .other
  | n => .error s!"no names {n}"

def stateJson : State → Json
  | .watched => "watched"
  | .answered => "answered"
  | .fetched => "fetched"
  | .fenced => "fenced"
  | .rewatch => "rewatch"
  | .rerun => "rerun"
  | .desynced => "desynced"
  | .staged => "staged"

def effectJson : Effect → Json
  | .rewatch => "rewatch"
  | .fence => "fence"
  | .unrefuse => "unrefuse"
  | .took => "took"
  | .lapse => "lapse"
  | .rerun => "rerun"
  | .desync => "desync"
  | .held => "held"
  | .stands => "stands"
  | .report => "report"
  | .settle => "settle"
  | .take => "take"
  | .watch => "watch"
  | .stage => "stage"
  | .stood => "stood"
  | .rehold => "rehold"
  | .discard => "discard"
  | .refusal => "refusal"

def opJson (p : Nat) : Event → Json
  | .read => Json.arr #["read", toJson p]
  | .see s => Json.arr #["see", toJson p, Json.str (seenName s)]
  | .take a n => Json.arr #["take", toJson p, Json.str (answerName a), Json.str (namesName n)]
  | .desync => Json.arr #["desync", toJson p]
  | .reach => Json.arr #["reach", toJson p]
  | .watch => Json.arr #["watch", toJson p]
  | .ran => Json.arr #["ran", toJson p]
  | .land => Json.arr #["land", toJson p]
  | .untake => Json.arr #["untake", toJson p]
  | .discard => Json.arr #["discard", toJson p]
  | .refuse => Json.arr #["refuse", toJson p]

def opOf (j : Json) : Except String (Nat × Event) := do
  let a ← j.getArr?
  let at_ (i : Nat) : Json := a.getD i Json.null
  let p ← (at_ 1).getNat?
  let kind ← (at_ 0).getStr?
  let e : Event ← match kind with
    | "read" => pure Event.read
    | "see" => do let s ← seenOf (← (at_ 2).getStr?); pure (Event.see s)
    | "take" => do
      let x ← answerOf (← (at_ 2).getStr?)
      let n ← namesOf (← (at_ 3).getStr?)
      pure (Event.take x n)
    | "desync" => pure Event.desync
    | "reach" => pure Event.reach
    | "watch" => pure Event.watch
    | "ran" => pure Event.ran
    | "land" => pure Event.land
    | "untake" => pure Event.untake
    | "discard" => pure Event.discard
    | "refuse" => pure Event.refuse
    | k => throw s!"no op {k}"
  return (p, e)

def line (i p : Nat) (s : State) (fx : List Effect) : Json :=
  Json.mkObj [("step", toJson i), ("page", toJson p), ("state", stateJson s),
    ("effects", Json.arr (fx.map effectJson).toArray)]

/-! ## The generator -/

def LIVE : Nat := 8

/-- A page's state and the events it has taken. -/
structure Page where
  state : State := .watched
  events : Nat := 0

structure Gen where
  d : Draw
  pages : Array Page := #[]
  live : List Nat := []
  ops : Array Json := #[]

def Gen.below (g : Gen) (k : Nat) : Gen × Nat :=
  let (d, x) := g.d.next k
  ({ g with d }, x)

def Gen.pick {α : Type} (g : Gen) (xs : Array α) (default : α) : Gen × α :=
  let (g, x) := g.below xs.size
  (g, xs.getD x default)

def sights : Array Seen :=
  #[.off, .taken, .fenced, .names, .names, .names, .names, .names]

def answers : Array Answer := #[.refused, .rows, .rows, .rows]

def namings : Array Names := #[.refused, .refusal, .held, .held, .other, .other, .other]

/-- Any event, for a state that may not take it. -/
def Gen.any (g : Gen) : Gen × Event :=
  let (g, k) := g.below 11
  match k with
  | 0 => (g, .read)
  | 1 => let (g, s) := g.pick sights .names; (g, .see s)
  | 2 =>
    let (g, a) := g.pick answers .rows
    let (g, n) := g.pick namings .other
    (g, .take a n)
  | 3 => (g, .desync)
  | 4 => (g, .reach)
  | 5 => (g, .watch)
  | 6 => (g, .ran)
  | 7 => (g, .land)
  | 8 => (g, .untake)
  | 9 => (g, .discard)
  | _ => (g, .refuse)

/-- An event drawn for `p`, now and then one it does not take. -/
def Gen.event (g : Gen) (p : Page) : Gen × Event :=
  let (g, r) := g.below 100
  if r < 6 then g.any else
  match p.state with
  | .watched => (g, .read)
  | .answered => let (g, s) := g.pick sights .names; (g, .see s)
  | .fetched =>
    if r < 10 then (g, .desync) else
    let (g, a) := g.pick answers .rows
    let (g, n) := g.pick namings .other
    (g, .take a n)
  | .fenced => (g, .reach)
  | .rewatch => (g, .watch)
  | .rerun => (g, .ran)
  | .desynced => if r < 50 then (g, .discard) else (g, .refuse)
  | .staged =>
    if r < 70 then (g, .land) else if r < 82 then (g, .untake)
    else if r < 91 then (g, .discard) else (g, .refuse)

def Gen.run (g : Gen) (p : Nat) (e : Event) : Gen :=
  let page := g.pages.getD p {}
  let s := (step page.state e).1
  let page := { state := s, events := page.events + 1 : Page }
  let leaves := s == .watched && page.events ≥ 12 && (g.d.s / 65536) % 2 == 0
  { g with pages := g.pages.set! p page, ops := g.ops.push (opJson p e),
           live := if leaves then g.live.erase p else g.live }

def gen (seed n : Nat) : Json := Id.run do
  let mut g : Gen := { d := ⟨seed⟩ }
  for _ in [0:60 * n + 60] do
    if g.pages.size ≥ n && g.live.isEmpty then break
    if g.live.length < LIVE && g.pages.size < n then
      g := { g with live := g.live ++ [g.pages.size], pages := g.pages.push {} }
    let (g', k) := g.below g.live.length
    g := g'
    let p := g.live.getD k 0
    let (g', e) := g.event (g.pages.getD p {})
    g := g'.run p e
  Json.mkObj [("domain", "pages"), ("seed", toJson seed), ("n", toJson n),
    ("ops", Json.arr g.ops)]

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  let ops ← liftExcept ((← (← j.getObjVal? "ops").getArr?).toList.mapM opOf)
  let mut states : Array State := #[]
  for ((p, e), i) in ops.zipIdx do
    while states.size ≤ p do states := states.push .watched
    let (s, fx) := step (states.getD p .watched) e
    states := states.set! p s
    emit (line i p s fx)

end Oracle.Pages
