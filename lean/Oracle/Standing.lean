import Lean.Data.Json
import Embedded.RoomStanding
import Oracle.Draw

/-!
# `lake exe oracle standing`: who stands in an audience, as an oracle

A trace is a list of sequences, each `name`, `accounts` (each account's log, oldest first) and
`entries` (the candidates for the audience log, oldest first). The log is the candidates
`RoomStanding.lets` takes, each after those before it, an `anchor` naming no account or one that
is not its signer's; an index names an entry of the log, not a candidate. `check` prints
one line a sequence: the verdict of every candidate, `admitted` or `refused`, and after each
admitted one each account's standing, its place and the generation of its recipient there, then
the count of admitted accounts, the log's `shaken`, its `killed` and the fallen accounts
(`docs/spec/sync/keys.yaml, Anchored, Recipient, Staged`). `bench-core standing oracle` prints the
same lines from the Rust fold.

An account log is `["seat", d]`, `["dismiss", d]`, `["reset", keep]` or `["rotate"]`. Each opens
`seat 0`, `rotate`, `seat 0`: the root, the first generation and the recovery member a `reset` is
signed by, which seats no device. An entry is `{account, device, len, op}`, its op `["root"]`,
`["add", m, seen]`, `["remove", m]`, `["invite"]`, `["invited", i]`, `["key"]` or
`["anchor", []]` or `["anchor", [[m, seen]]]`.
-/

open Lean Embedded Embedded.RoomStanding

namespace Oracle.Standing

def ACCOUNTS : Nat := 4
def DEVICES : Nat := 3
/-- The shortest length of an account log an entry names: that of `base`. -/
def BASE : Nat := 3
/-- Candidates drawn for one entry before the sequence ends. -/
def TRIES : Nat := 400
/-- Refused candidates a sequence keeps before each entry of its log. -/
def REFUSALS : Nat := 3

def base : List AOp := [.seat 0, .rotate, .seat 0]

/-- An account log: `base`, then drawn changes that leave a device seated. -/
def account (d : Draw) : Draw × List AOp := Id.run do
  let mut d := d
  let mut log := base
  let (d', second) := d.next 4
  d := d'
  if second != 0 then log := log ++ [.seat 1]
  let (d', steps) := d.next 5
  d := d'
  for _ in [0:steps + 1] do
    let seatedNow := (List.range DEVICES).filter (seated log log.length)
    let (d', kind) := d.next 7
    d := d'
    let (d', device) := d.next DEVICES
    d := d'
    match kind with
    | 0 | 1 =>
      if !seatedNow.contains device then log := log ++ [.seat device]
    | 2 | 3 | 4 =>
      if seatedNow.contains device && seatedNow.length ≥ 2 then log := log ++ [.dismiss device]
    | 5 =>
      let (d', resets) := d.next 2
      d := d'
      log := log ++ if resets == 0 then [.reset device, .rotate] else [.rotate]
    | _ => pure ()
  return (d, log)

def world (logs : List (List AOp)) : Nat → List AOp := fun a => logs.getD a []

/-- A length in `[lo, hi]`, mostly the least the log allows, so that entries stay signed before a
dismissal until one names the log past it. -/
def between (d : Draw) (lo hi : Nat) : Draw × Nat :=
  let (d, side) := d.next 8
  let (d, k) := d.next (hi - lo + 1)
  (d, match side with | 0 => hi | 1 => min (lo + k) hi | _ => lo)

def lengthAfter (logs : Nat → List AOp) (es : List Entry) (d : Draw) (a : Nat) : Draw × Nat :=
  between d (max BASE (place es a)) (logs a).length

/-- Each account and length that, named after `es`, leaves `signer` on a dead path. -/
def drops (logs : Nat → List AOp) (es : List Entry) (signer : Nat) : List (Nat × Nat) :=
  match (stand es).of signer with
  | none => []
  | some (_, p) =>
    (List.range ACCOUNTS).flatMap fun a =>
      let lo := max BASE (place es a)
      ((List.range ((logs a).length + 1)).filter fun l =>
        lo < l && p.any fun q =>
          dismissedIn (logs q.1) q.2.2 (max (place es q.1) (if q.1 == a then l else 0)) q.2.1).map
        fun l => (a, l)

/-- The devices each account dismissed by its place, with a length at which each was seated. -/
def dismissed (logs : Nat → List AOp) (es : List Entry) : List (Nat × Nat × Nat) :=
  (List.range ACCOUNTS).flatMap fun a =>
    (List.range DEVICES).flatMap fun d =>
      if seated (logs a) (place es a) d then []
      else (((List.range (place es a)).filter fun l => BASE ≤ l && seated (logs a) l d).map
        fun l => (a, d, l))

/-- One candidate entry after `es`, admitted or not. -/
def candidate (logs : Nat → List AOp) (es : List Entry) (d : Draw) : Draw × Entry := Id.run do
  let mut d := d
  let st := stand es
  let members := (List.range ACCOUNTS).filter (st.now logs es · == some .member)
  let (d', kind) := d.next 16
  d := d'
  let invites := (List.range es.length).filter (st.live logs es)
  let (d', pick) := d.next (if kind == 9 || kind == 10 then ACCOUNTS else members.length)
  d := d'
  let signer := if kind == 9 || kind == 10 then pick else members.getD pick 0
  let (d', len) := lengthAfter logs es d signer
  d := d'
  let holding := (List.range DEVICES).filter (seated (logs signer) len)
  let (d', device) := d.next holding.length
  d := d'
  let device := holding.getD device 0
  let entry := fun op => (⟨signer, device, len, op⟩ : Entry)
  let (d', m) := d.next ACCOUNTS
  d := d'
  let (d', seen) := lengthAfter logs es d m
  d := d'
  match kind with
  | 0 | 1 | 2 => return (d, entry (.add m seen))
  | 3 | 4 =>
    let removed := (List.range ACCOUNTS).filter fun a => !st.admits.contains a && (st.of a).isSome
    let (d', side) := d.next 4
    d := d'
    let (d', i) := d.next removed.length
    d := d'
    return (d, entry (.remove (if side == 0 then removed.getD i m else m)))
  | 5 | 6 => return (d, entry .invite)
  | 7 | 8 => return (d, entry .key)
  | 13 | 14 =>
    let found := drops logs es signer
    let (d', i) := d.next found.length
    d := d'
    let (d', side) := d.next 2
    d := d'
    match found[i]? with
    | none => return (d, entry .invite)
    | some (a, l) =>
      if a == signer then
        let holding := (List.range DEVICES).filter (seated (logs signer) l)
        let (d', device) := d.next holding.length
        d := d'
        return (d, ⟨signer, holding.getD device 0, l,
          if side == 0 then .anchor none else .add m seen⟩)
      else return (d, entry (if side == 0 then .anchor (some (a, l)) else .add a l))
  | 15 =>
    let found := dismissed logs es
    let (d', i) := d.next found.length
    d := d'
    match found[i]? with
    | none => return (d, entry .key)
    | some (a, device, l) => return (d, ⟨a, device, l, .key⟩)
  | 11 | 12 =>
    let (d', count) := d.next 3
    d := d'
    if count == 0 then return (d, entry (.anchor none))
    let others := (List.range ACCOUNTS).filter fun a => a != signer && (st.of a).isSome
    let (d', any) := d.next 5
    d := d'
    let fair := any != 0 && !others.isEmpty
    let (d', pick) := d.next (if fair then others.length else ACCOUNTS)
    d := d'
    let a := if fair then others.getD pick 0 else pick
    let lo := max BASE (place es a)
    let (d', short) := d.next 8
    d := d'
    let (d', k) := d.next ((logs a).length - lo + 1)
    d := d'
    return (d, entry (.anchor (some (a,
      if short == 0 then 1 + k % (lo - 1) else min (lo + k) (logs a).length))))
  | _ =>
    let (d', i) := d.next invites.length
    d := d'
    return (d, entry (.invited (invites.getD i 0)))

def formed (e : Entry) : Bool :=
  match e.op with
  | .anchor seen => seen.all (·.1 != e.account)
  | _ => true

def taken (logs : Nat → List AOp) (es : List Entry) (e : Entry) : Bool :=
  formed e && lets logs es e

/-- The next candidates: the first refused ones drawn, then the admitted entry, none in `TRIES`
draws. -/
def next (logs : Nat → List AOp) (es : List Entry) (d : Draw) :
    Draw × Array Entry × Option Entry := Id.run do
  let mut d := d
  let mut drawn := #[]
  for _ in [0:TRIES] do
    let (d', e) := candidate logs es d
    d := d'
    if taken logs es e then return (d, drawn.push e, some e)
    if drawn.size < REFUSALS then drawn := drawn.push e
  return (d, drawn, none)

def aopJson : AOp → Json
  | .seat d => Json.arr #["seat", toJson d]
  | .dismiss d => Json.arr #["dismiss", toJson d]
  | .reset d => Json.arr #["reset", toJson d]
  | .rotate => Json.arr #["rotate"]

def opJson : Op → Json
  | .root => Json.arr #["root"]
  | .add m seen => Json.arr #["add", toJson m, toJson seen]
  | .remove m => Json.arr #["remove", toJson m]
  | .invite => Json.arr #["invite"]
  | .invited i => Json.arr #["invited", toJson i]
  | .key => Json.arr #["key"]
  | .anchor seen =>
    Json.arr #["anchor",
      Json.arr (seen.toList.map fun p => Json.arr #[toJson p.1, toJson p.2]).toArray]

def entryJson (e : Entry) : Json :=
  Json.mkObj [("account", toJson e.account), ("device", toJson e.device), ("len", toJson e.len),
    ("op", opJson e.op)]

def sequence (name : Nat) (d : Draw) : Draw × Json := Id.run do
  let mut d := d
  let mut logs := []
  for _ in [0:ACCOUNTS] do
    let (d', log) := account d
    d := d'
    logs := logs ++ [log]
  let w := world logs
  let root : Entry := ⟨0, 0, BASE, .root⟩
  let mut es := [root]
  let mut entries := #[root]
  let (d', length) := d.next 12
  d := d'
  for _ in [0:length + 4] do
    let (d', drawn, e) := next w es d
    d := d'
    entries := entries ++ drawn
    match e with
    | some e => es := e :: es
    | none => break
  return (d, Json.mkObj [("name", toJson s!"s{name}"),
    ("accounts", Json.arr (logs.map fun log => Json.arr (log.map aopJson).toArray).toArray),
    ("entries", Json.arr (entries.map entryJson))])

def gen (seed n : Nat) : Json := Id.run do
  let mut d : Draw := ⟨seed⟩
  let mut out := #[]
  for i in [0:n] do
    let (d', s) := sequence i d
    d := d'
    out := out.push s
  return Json.arr out

def nat (j : Json) (i : Nat) : Except String Nat := do
  (← j.getArr?).getD i Json.null |>.getNat?

def kind (j : Json) : Except String String := do
  (← j.getArr?).getD 0 Json.null |>.getStr?

def aopOf (j : Json) : Except String AOp := do
  match ← kind j with
  | "seat" => return .seat (← nat j 1)
  | "dismiss" => return .dismiss (← nat j 1)
  | "reset" => return .reset (← nat j 1)
  | "rotate" => return .rotate
  | k => throw s!"unknown account op {k}"

def opOf (j : Json) : Except String Op := do
  match ← kind j with
  | "root" => return .root
  | "add" => return .add (← nat j 1) (← nat j 2)
  | "remove" => return .remove (← nat j 1)
  | "invite" => return .invite
  | "invited" => return .invited (← nat j 1)
  | "key" => return .key
  | "anchor" =>
    let pairs ← (← (← j.getArr?).getD 1 Json.null |>.getArr?).toList.mapM fun p => do
      return (← nat p 0, ← nat p 1)
    match pairs with
    | [] => return .anchor none
    | [p] => return .anchor (some p)
    | _ => throw "an anchor of more than one name"
  | k => throw s!"unknown op {k}"

def entryOf (j : Json) : Except String Entry := do
  return ⟨← (← j.getObjVal? "account").getNat?, ← (← j.getObjVal? "device").getNat?,
    ← (← j.getObjVal? "len").getNat?, ← opOf (← j.getObjVal? "op")⟩

def nowJson : Option Now → Json
  | none => Json.null
  | some .member => "member"
  | some .dropped => "dropped"
  | some .gone => "gone"

def stateJson (logs : Nat → List AOp) (es : List Entry) : Json :=
  let s := stand es
  Json.arr (((List.range ACCOUNTS).map fun a =>
    Json.arr #[nowJson (s.now logs es a), toJson (place es a),
      match recipient logs es a with | some g => toJson g | none => Json.null]) ++
    [toJson (admitted es), toJson (shaken .whole logs es), toJson (killed logs es),
      toJson ((List.range ACCOUNTS).filter (s.fallen logs es))]).toArray

def check (emit : Json → IO Unit) (j : Json) : ExceptT String IO Unit := do
  for s in ← liftExcept j.getArr? do
    let name ← liftExcept (s.getObjVal? "name")
    let logs ← liftExcept do
      (← (← s.getObjVal? "accounts").getArr?).toList.mapM fun log => do
        (← log.getArr?).toList.mapM aopOf
    let entries ← liftExcept do (← (← s.getObjVal? "entries").getArr?).toList.mapM entryOf
    let w := world logs
    let mut es : List Entry := []
    let mut verdicts : Array Json := #[]
    let mut states := #[]
    for e in entries do
      if taken w es e then
        es := e :: es
        verdicts := verdicts.push "admitted"
        states := states.push (stateJson w es)
      else verdicts := verdicts.push "refused"
    emit (Json.mkObj [("name", name), ("states", Json.arr states),
      ("verdicts", Json.arr verdicts)])

end Oracle.Standing
