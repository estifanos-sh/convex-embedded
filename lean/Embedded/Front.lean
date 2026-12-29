import Std.Data.HashSet

/-! docs/spec/sync/push.yaml, Serial, Resent, Lost; docs/spec/sync/remote.yaml, Turn, Keyless;
docs/spec/sync/auth/switch.yaml, Paused; docs/spec/sync/peers.yaml, Waited;
docs/spec/mutations/admission.yaml, Resend; docs/spec/storage/durability.md, Sent, Marker -/

namespace Front

inductive On where
  | upload | sender | placed | barrier | fence | keys | shown | reseal | told
  deriving DecidableEq, Hashable, Repr

inductive Reply where
  | applied | refused | reseal | tell | taken
  deriving DecidableEq, Hashable, Repr

inductive Heard where
  | host
  | moved
  | rebound
  | mapped | appended | shared | barred | fenced | held | paged | resealed
  | answered (declined : Bool)
  | reply (request : Nat) (r : Reply)
  deriving DecidableEq, Hashable, Repr

def ends : On → Heard → Bool
  | _, .rebound => true
  | .upload, .mapped => true
  | .sender, .appended => true
  | .placed, .shared => true
  | .barrier, .barred => true
  | .fence, .fenced => true
  | .keys, .held => true
  | .shown, .paged => true
  | .reseal, .resealed => true
  | .told, .answered _ => true
  | _, _ => false

def ender : On → Heard
  | .upload => .mapped | .sender => .appended | .placed => .shared | .barrier => .barred
  | .fence => .fenced | .keys => .held | .shown => .paged
  | .reseal => .resealed | .told => .answered false

inductive Front where
  | rest
  | waits (seq : Nat) (on : On)
  | sent (seq : Nat) (socket : Nat) (request : Nat)
  | stopped
  deriving DecidableEq, Hashable, Repr

structure Facts where
  front : Option Nat
  cut : Bool
  clear : Bool
  socket : Nat
  request : Nat
  stands : List On
  deriving DecidableEq, Repr

inductive Gate where
  | rest | stop | waits (seq : Nat) (on : On) | send (seq : Nat)
  deriving DecidableEq, Repr

def order : List On := [.fence, .barrier, .upload, .placed, .sender, .shown, .keys]

def gate (f : Facts) : Gate :=
  match f.cut, f.clear, f.front with
  | true, _, _ => .stop
  | _, false, _ => .rest
  | _, _, none => .rest
  | _, true, some seq =>
    match order.find? (f.stands.contains ·) with
    | some on => .waits seq on
    | none => .send seq

inductive Act where
  | rest | send (seq : Nat) | settle (seq : Nat) (ok : Bool) | fence | mend
  deriving DecidableEq, Repr

def needs : Front → Heard → Bool
  | _, .rebound => true
  | .rest, .moved => true
  | .waits _ on, h => ends on h
  | .sent _ _ _, .reply _ _ => true
  | _, _ => false

def enter (socket request : Nat) : Gate → Front × Act
  | .rest => (.rest, .rest)
  | .stop => (.stopped, .rest)
  | .waits seq .fence => (.waits seq .fence, .fence)
  | .waits seq on => (.waits seq on, .rest)
  | .send seq => (.sent seq socket request, .send seq)

def step (f : Front) (h : Heard) : Option Facts → Front × Act
  | none =>
    match f, h with
    | .sent seq s q, .moved => (.sent seq s q, .fence)
    | f, _ => (f, .rest)
  | some facts =>
    match f, h with
    | .sent seq _ _, .reply _ .applied => (.rest, .settle seq true)
    | .sent seq _ _, .reply _ .refused => (.rest, .settle seq false)
    | .sent seq _ _, .reply _ .reseal => (.waits seq .reseal, .rest)
    | .sent seq _ _, .reply _ .tell => (.waits seq .told, .rest)
    | .sent _ _ _, .reply _ .taken => (.rest, .mend)

    | .sent seq s q, .rebound =>
      if facts.socket = s then (.sent seq s q, .rest) else enter facts.socket facts.request (gate facts)
    | _, _ => enter facts.socket facts.request (gate facts)

theorem every_wait_ends : ∀ on, ends on (ender on) = true := by
  intro on; cases on <;> rfl

theorem one_wait_an_input : ∀ a b h, h ≠ .rebound → ends a h = true → ends b h = true → a = b := by
  intro a b h; cases a <;> cases b <;> cases h <;> simp [ends]

theorem unended_reads_nothing : ∀ seq on h, ends on h = false → needs (.waits seq on) h = false := by
  intro seq on h e; cases h <;> simp_all [needs, ends]

theorem unended_moves_nothing :
    ∀ seq on h, ends on h = false → step (.waits seq on) h none = (.waits seq on, .rest) := by
  intro seq on h e; cases h <;> simp_all [step, ends]

theorem no_send_unread : ∀ f h seq, (step f h none).2 ≠ .send seq := by
  intro f h seq; cases f <;> cases h <;> simp [step]

theorem no_settle_unread : ∀ f h seq ok, (step f h none).2 ≠ .settle seq ok := by
  intro f h seq ok; cases f <;> cases h <;> simp [step]

theorem rest_reads : ∀ h, needs .rest h = true → h = .moved ∨ h = .rebound := by
  intro h; cases h <;> simp [needs]

theorem flight_reads :
    ∀ seq s q h, needs (.sent seq s q) h = true → h = .rebound ∨ ∃ q r, h = .reply q r := by
  intro seq s q h; cases h <;> simp [needs]

def writes : Nat := 2
def queued : Nat := 2

structure World where

  next : Nat
  outbox : List Nat
  settled : List (Nat × Bool)
  stands : List On

  ran : List (Nat × Bool)

  socket : Nat
  wire : Option (Nat × Nat)
  calls : Nat
  clear : Bool

  front : Front
  heard : List Heard

  flown : List Nat
  twice : Bool
  deriving DecidableEq, Hashable, Repr

def World.facts (w : World) : Facts :=
  { front := w.outbox.head?, cut := false, clear := w.clear, socket := w.socket, request := w.calls,
    stands := w.stands }

def perform (w : World) : Act → World
  | .rest | .fence => w
  | .send seq =>
    { w with wire := some (seq, w.calls), calls := w.calls + 1, twice := w.twice || w.flown.contains seq,
             flown := if w.flown.contains seq then w.flown else seq :: w.flown }
  | .settle seq ok =>
    { w with outbox := w.outbox.erase seq, settled := (seq, ok) :: w.settled, heard := w.heard ++ [.moved] }
  | .mend => { w with heard := w.heard ++ [.moved] }

def isReply : Heard → Bool
  | .reply _ _ => true
  | _ => false

def routed : Front → Heard → Bool
  | .sent _ _ q, .reply q' _ => q = q'
  | _, .reply _ _ => false
  | _, _ => true

def turn (stepOf : Front → Heard → Option Facts → Front × Act) (needsOf : Front → Heard → Bool)
    (w : World) (fails : Bool) : World :=
  match w.heard with
  | [] => w
  | h :: rest =>
    if !routed w.front h then { w with heard := rest }
    else if needsOf w.front h then
      if fails then w
      else
        let (f, act) := stepOf w.front h (some w.facts)
        perform { w with front := f, heard := rest } act
    else
      let (f, act) := stepOf w.front h none
      perform { w with front := f, heard := rest } act

inductive Move where
  | turn (fails : Bool)
  | commit
  | host
  | finish (on : On)
  | deliver (r : Reply)
  | lose
  | cut
  | pause | accept
  | crash
  deriving DecidableEq, Repr

def hear (w : World) (h : Heard) : Option World :=
  if w.heard.length < queued then some { w with heard := w.heard ++ [h] } else none

def admit (w : World) (seq : Nat) (r : Reply) : World × Reply :=
  match w.ran.find? (·.1 = seq) with
  | some (_, ok) => (w, if ok then .applied else .refused)
  | none =>
    match r with
    | .applied => ({ w with ran := w.ran ++ [(seq, true)] }, r)
    | .refused => ({ w with ran := w.ran ++ [(seq, false)] }, r)
    | _ => (w, r)

def apply (stepOf : Front → Heard → Option Facts → Front × Act) (needsOf : Front → Heard → Bool)
    (w : World) : Move → Option World
  | .turn fails => if w.heard.isEmpty then none else some (turn stepOf needsOf w fails)
  | .commit =>
    if w.next < writes then hear { w with next := w.next + 1, outbox := w.outbox ++ [w.next] } .moved
    else none
  | .host => hear w .host
  | .finish on =>
    match on with
    | .reseal | .told =>
      match w.front with
      | .waits _ o => if o = on then hear w (ender on) else none
      | _ => none
    | _ => if w.stands.contains on then hear { w with stands := w.stands.erase on } (ender on) else none
  | .deliver r =>
    match w.wire with
    | none => none
    | some (seq, q) =>
      let (w, r) := admit { w with wire := none } seq r

      let w := if r matches .reseal | .tell | .taken then { w with flown := w.flown.erase seq } else w
      hear w (.reply q r)
  | .lose =>
    match w.wire with
    | none => none
    | some (seq, _) => some (admit { w with wire := none } seq .applied).1
  | .cut => hear { w with socket := w.socket + 1, wire := none, flown := [] } .rebound
  | .pause => if w.clear then hear { w with clear := false } .rebound else none
  | .accept => if w.clear then none else hear { w with clear := true } .rebound
  | .crash =>
    some { w with socket := w.socket + 1, wire := none, flown := [], clear := true,
                  front := .rest, heard := [.rebound] }

def moves : List Move :=
  [.turn false, .turn true, .commit, .host, .lose, .cut, .pause, .accept, .crash,
   .deliver .applied, .deliver .refused, .deliver .reseal, .deliver .tell, .deliver .taken,
   .finish .upload, .finish .sender, .finish .placed, .finish .barrier, .finish .fence,
   .finish .keys, .finish .shown, .finish .reseal, .finish .told]

def norm (w : World) : World :=
  let flight : Option Nat := match w.front with
    | .sent _ _ q => some q
    | _ => none
  let named (q : Nat) : Nat := if some q = flight then 1 else 0
  let w := { w with calls := 2, wire := w.wire.map fun (seq, q) => (seq, named q),
                    heard := w.heard.map fun
                      | Heard.reply q r => Heard.reply (named q) r
                      | h => h }
  match w.front with
  | .sent seq s _ => if s = w.socket then { w with socket := 1, front := .sent seq 1 1 }
                     else { w with socket := 1, front := .sent seq 0 1 }
  | _ => { w with socket := 1 }

def reach (stepOf : Front → Heard → Option Facts → Front × Act) (needsOf : Front → Heard → Bool) :
    Nat → List World → Std.HashSet World → Option (Std.HashSet World)
  | _, [], seen => some seen
  | 0, _ :: _, _ => none
  | fuel + 1, frontier, seen =>
    let (next, seen) := frontier.foldl (init := (([] : List World), seen)) fun (acc, seen) w =>
      moves.foldl (init := (acc, seen)) fun (acc, seen) m =>
        match apply stepOf needsOf w m with
        | none => (acc, seen)
        | some w' =>
          let w' := norm w'
          if seen.contains w' then (acc, seen) else (w' :: acc, seen.insert w')
    reach stepOf needsOf fuel next seen

def start (stands : List On) : World :=
  { next := 0, outbox := [], settled := [], stands, ran := [], socket := 1, wire := none,
    calls := 0,
    clear := true, front := .rest, heard := [.rebound], flown := [], twice := false }

def sound (w : World) : Bool :=
  (List.range w.next).all (fun seq =>
      (w.outbox.contains seq != (w.settled.map (·.1)).contains seq)
      && (w.outbox.count seq + (w.settled.map (·.1)).count seq == 1))
  && w.settled.all (fun s => w.ran.contains s)
  && (w.ran.map (·.1)) == List.range w.ran.length
  && !w.twice
  && (match w.wire with
      | none => true
      | some (seq, q) => w.front == .sent seq w.socket q)

def drain (stepOf : Front → Heard → Option Facts → Front × Act) (needsOf : Front → Heard → Bool) :
    Nat → World → World
  | 0, w => w
  | fuel + 1, w =>
    let move : Option Move :=
      if !w.heard.isEmpty then some (.turn false)
      else if !w.clear then some .accept
      else match w.stands.head?, w.wire, w.front with
        | some on, _, _ => some (.finish on)
        | none, some _, _ => some (.deliver .applied)
        | none, none, .waits _ on => some (.finish on)
        | none, none, .sent _ _ _ => some .cut
        | none, none, _ => none
    match move.bind (apply stepOf needsOf w) with
    | some w' => drain stepOf needsOf fuel w'
    | none => w

def done (w : World) : Bool :=
  w.outbox.isEmpty && w.settled.length == w.next && w.front == .rest && sound w

def holdsOf (stepOf : Front → Heard → Option Facts → Front × Act) (stands : List On) (p : World → Bool) : Bool :=
  match reach stepOf needs 200 [start stands] (Std.HashSet.emptyWithCapacity.insert (start stands)) with
  | none => false
  | some seen => seen.all p

def holds (stands : List On) (p : World → Bool) : Bool := holdsOf step stands p

def scenarios : List (List On) :=
  [[], [.upload], [.sender], [.placed], [.barrier], [.fence], [.keys], [.shown],
   [.fence, .upload], [.barrier, .keys], [.sender, .shown]]

def never_lost_never_twice : Bool := scenarios.all (fun s => holds s sound)
#guard never_lost_never_twice

def always_settles : Bool := scenarios.all (fun s => holds s (fun w => done (drain step needs 60 w)))
#guard always_settles

def size (stands : List On) : Nat :=
  match reach step needs 200 [start stands] (Std.HashSet.emptyWithCapacity.insert (start stands)) with
  | none => 0
  | some seen => seen.size

def run (stepOf : Front → Heard → Option Facts → Front × Act) (needsOf : Front → Heard → Bool)
    (w : World) : List Move → World
  | [] => w
  | m :: rest => run stepOf needsOf ((apply stepOf needsOf w m).getD w) rest

def turnTaken (w : World) (fails : Bool) : World :=
  match w.heard with
  | [] => w
  | h :: rest =>
    if !routed w.front h then { w with heard := rest }
    else if needs w.front h then
      if fails then
        if isReply h then { w with front := .rest, heard := rest ++ [.moved] } else w
      else
        let (f, act) := step w.front h (some w.facts)
        perform { w with front := f, heard := rest } act
    else
      let (f, act) := step w.front h none
      perform { w with front := f, heard := rest } act

def onceFailed : List Bool := [false, false, true, false, false]

def reply (turnOf : World → Bool → World) : World :=
  let w := (apply step needs (start []) .commit).getD (start [])
  let w := turnOf (turnOf w false) false
  let w := (apply step needs w (.deliver .applied)).getD w
  let w := turnOf w true
  turnOf (turnOf w false) false

theorem today_reply_goes_twice : (reply turnTaken).twice = true := by decide
theorem landed_reply_goes_once :
    (reply (turn step needs)).twice = false ∧ (reply (turn step needs)).settled = [(0, true)] := by decide

def needsRegated : Front → Heard → Bool
  | .waits _ .upload, _ | .waits _ .sender, _ | .waits _ .placed, _
  | .waits _ .barrier, _ | .waits _ .fence, _ => true
  | f, h => needs f h

def stepRegated (f : Front) (h : Heard) : Option Facts → Front × Act
  | some facts => match f, h with
    | .waits _ _, .host => enter facts.socket facts.request (gate facts)
    | f, h => step f h (some facts)
  | none => step f h none

def framesRead (needsOf : Front → Heard → Bool) (n : Nat) : Nat :=
  (List.replicate n Heard.host).countP (needsOf (.waits 0 .upload))

theorem today_reads_a_frame : framesRead needsRegated 20 = 20 := by decide
theorem designed_reads_none : framesRead needs 20 = 0 := by decide

def standsPopped (ahead : Nat) : List Bool → Bool
  | [] => ahead > 0
  | fails :: rest => if ahead = 0 then false else if fails then standsPopped (ahead - 1) rest else true

def standsBorrowed (ahead : Nat) : List Bool → Bool
  | [] => ahead > 0
  | fails :: rest => if ahead = 0 then false else if fails then standsBorrowed ahead rest else true

theorem today_shown_ends_early : standsPopped 1 [true, false] = false := by decide
theorem borrowed_shown_stands : standsBorrowed 1 [true, false] = true := by decide

def silent (w : World) (on : On) : World := { w with stands := w.stands.erase on }

def stranded (on : On) : World :=
  let w := (apply step needs (start [on]) .commit).getD (start [on])
  let w := turn step needs (turn step needs w false) false
  let w := silent w on
  run step needs w [.host, .turn false, .host, .turn false]

theorem silent_change_strands :
    order.all (fun on => (stranded on).front == .waits 0 on && (stranded on).outbox == [0]) = true := by
  decide

def stepUnsocketed (f : Front) (h : Heard) : Option Facts → Front × Act
  | some facts => match f, h with
    | .sent _ _ _, .rebound => enter facts.socket facts.request (gate facts)
    | f, h => step f h (some facts)
  | none => step f h none

def paused : World :=
  run stepUnsocketed needs (start [])
    [.commit, .turn false, .turn false, .pause, .accept, .turn false, .turn false]

theorem unsocketed_goes_twice : paused.twice = true := by decide

def search_finds_unsocketed : Bool := !(holdsOf stepUnsocketed [] sound)
#guard search_finds_unsocketed

def turnUnrouted (w : World) (fails : Bool) : World :=
  match w.heard with
  | [] => w
  | h :: rest =>
    if needs w.front h then
      if fails then w
      else
        let (f, act) := step w.front h (some w.facts)
        perform { w with front := f, heard := rest } act
    else
      let (f, act) := step w.front h none
      perform { w with front := f, heard := rest } act

def stale (turnOf : World → Bool → World) : World :=

  let w := { start [] with next := 1, outbox := [0], socket := 2, heard := [.rebound, .moved, .rebound] }
  let w := turnOf w false
  let w := { w with wire := none, flown := [], heard := w.heard ++ [.reply 0 .taken] }
  let w := turnOf w false
  let w := { w with socket := 3, heard := w.heard ++ [.rebound] }
  turnOf (turnOf w false) false

theorem unrouted_takes_a_stale_reply :
    sound (stale turnUnrouted) = false ∧ (stale turnUnrouted).front = .rest
      ∧ (stale turnUnrouted).wire.isSome = true := by decide

theorem routed_keeps_the_flight : sound (stale (turn step needs)) = true := by decide

inductive Wire where
  | auth | call (n : Nat)
  deriving DecidableEq, Repr

structure Client where
  paused : Option (List Nat)
  outgoing : List Wire
  deriving DecidableEq, Repr

inductive Did where
  | pause | ask (n : Nat) | flush | token
  deriving DecidableEq, Repr

def today (c : Client) : Did → Client
  | .pause => { c with paused := some (c.paused.getD []) }
  | .ask n => match c.paused with
    | some held => { c with paused := some (held ++ [n]) }
    | none => { c with outgoing := c.outgoing ++ [.call n] }
  | .flush => { c with paused := none }
  | .token => { paused := none, outgoing := c.outgoing ++ [.auth] ++ (c.paused.getD []).map .call }

structure Rows where
  clear : Bool
  unsent : List Nat
  outgoing : List Wire
  deriving DecidableEq, Repr

def designed (c : Rows) : Did → Rows
  | .pause => { c with clear := false }
  | .ask n => if c.clear then { c with outgoing := c.outgoing ++ [.call n] }
              else { c with unsent := c.unsent ++ [n] }
  | .flush => c
  | .token => { clear := true, unsent := [], outgoing := c.outgoing ++ [.auth] ++ c.unsent.map .call }

theorem today_pause_forgets :
    ([Did.pause, .ask 1, .flush, .token].foldl today ⟨none, []⟩).outgoing = [.auth] := by decide

theorem today_pause_ends_at_flush :
    ([Did.pause, .flush, .ask 1, .token].foldl today ⟨none, []⟩).outgoing = [.call 1, .auth] := by decide

theorem designed_pause_holds :
    ([Did.pause, .ask 1, .flush, .token].foldl designed ⟨true, [], []⟩).outgoing = [.auth, .call 1]
    ∧ ([Did.pause, .flush, .ask 1, .token].foldl designed ⟨true, [], []⟩).outgoing = [.auth, .call 1] := by
  decide

structure Marker where
  armed : Bool
  marks : Nat
  deriving DecidableEq, Repr

def armFirst (m : Marker) (readFails : Bool) : Marker :=
  let newly := !m.armed
  let m := { m with armed := true }
  if readFails then m else if newly then { m with marks := m.marks + 1 } else m

def readFirst (m : Marker) (readFails : Bool) : Marker :=
  if readFails then m
  else if m.armed then m else { armed := true, marks := m.marks + 1 }

theorem today_mark_lost : ([true, false].foldl armFirst ⟨false, 0⟩) = ⟨true, 0⟩ := by decide
theorem read_first_marks : ([true, false].foldl readFirst ⟨false, 0⟩) = ⟨true, 1⟩ := by decide

end Front
