/-!
# RoomWrap: a device of the account hands its link the newest wrap the far end lacks

docs/spec/sync/peers.yaml, Room. A wrap is sealed to an account's recipient, so a room link
carries it only between devices of one account. A device marks its tip of an audience log
`wrapless` when the log names its account a member and it holds no wrap of the log's newest
`Key`; a link to another account's device carries the mark cleared. A far end offers its wrap
of the newest `Key`, sealed to the account's current recipient, beside entries the device lacks or,
when the two tips stand at one place, to a marked tip. The device keeps a brought wrap only once it
opens: of its newest `Key`, to its own current recipient.

What is proved:

* **Disclosure** (`foreign_unmarked`, `foreign_unoffered`, `foreign_untaken`): neither the mark
  nor a wrap crosses a link to another account's device, whichever end strips.
* **Membership** (`removed_unmarked`, `removed_free`): a device whose account its log does not
  name a member never marks, so a far end with nothing else to send reads nothing for it.
* **Comparison** (`mark_same`): the mark is outside the tip comparison, so a marked and an
  unmarked tip at one place send no entries; `hashedSample` is the variant that hashed it in.
* **Delivery** (`delivered`): a device of the account whose log stands where the far end's does,
  and whose far end holds the newest wrap to the current recipient, holds it after one exchange.
* **No ask loop** (`unopened_same`, `unopened_untold`): a wrap that does not open leaves the device
  as it was, so its tips do not change and nothing is told again; the same offer is next asked
  only after the tips change, and an account log landing at the wrap's recipient is such a change
  and opens it (`landed_told`, `landed_opens`).
* **Work** (`exchange_reads`, `exchange_wraps`, `drain_linear`, `unmarked_free`): an exchange reads
  at most one wrap an audience and sends at most one, so a drain of n audiences reads and sends at
  most n; tips at one place with no mark cost nothing, where design B (`alwaysSample`) resends the
  wrap each exchange.

Logs, `Key`s and recipient generations are numbers; a log's tip names its newest `Key`.
-/

namespace Embedded.RoomWrap

/-- A wrap: the generation it opens and the account recipient generation it is sealed to. -/
structure Wrap where
  key : Nat
  recipient : Nat
  deriving DecidableEq, Repr

/-- One device's audience: its log's tip and newest `Key`, whether the log names its account a
member, its account log's current recipient generation, and the wrap of the newest `Key`
it holds. -/
structure Device where
  tip : Nat
  key : Option Nat
  member : Bool
  recipient : Nat
  wrap : Option Wrap
  deriving DecidableEq, Repr

/-- What a device tells a link: its audience log's tip, its account log's tip and the mark. -/
structure Tip where
  log : Nat
  account : Nat
  wrapless : Bool
  deriving DecidableEq, Repr

/-- The work one exchange does at the far end: `wrapped` point reads and wraps sent. -/
structure Work where
  reads : Nat
  wraps : Nat
  deriving DecidableEq, Repr

def unwrapped (d : Device) : Bool := d.key.isSome && d.wrap.isNone

/-- The mark: the log names the account a member, and no wrap of its newest `Key` is held. -/
def marked (d : Device) : Bool := unwrapped d && d.member

def tip (d : Device) : Tip := ⟨d.tip, d.recipient, marked d⟩

/-- The tips a link carries: the mark cleared on a link to another account's device. -/
def sent (own : Bool) (t : Tip) : Tip := if own then t else { t with wrapless := false }

/-- The comparison that decides entries: the log's tip alone, never the mark. -/
def differs (a : Device) (t : Tip) : Bool := a.tip != t.log

/-- Entries the far end sends: its log is past the device's. -/
def entries (far : Device) (t : Tip) : Bool := differs far t && decide (t.log < far.tip)

/-- What the far end offers a link's tip, and the work it does for it. -/
def offer (own : Bool) (far : Device) (t : Tip) : Option Wrap × Work :=
  if own && far.key.isSome && (entries far t || (t.wrapless && !differs far t)) then
    ((far.wrap.filter fun w => w.recipient == far.recipient), ⟨1, 1⟩)
  else (none, ⟨0, 0⟩)

def opens (d : Device) (w : Wrap) : Bool :=
  d.member && d.key == some w.key && w.recipient == d.recipient

/-- The device's audience once it took the far end's entries: their log, and its wrap of their
newest `Key` if it held one. -/
def took (far d : Device) : Device :=
  ⟨far.tip, far.key, far.member, d.recipient, d.wrap.filter fun h => some h.key == far.key⟩

/-- The device takes the far end's entries first, then keeps a brought wrap only once it opens. -/
def receive (own : Bool) (far d : Device) (t : Tip) (w : Option Wrap) : Device :=
  let d := if entries far t then took far d else d
  match w with
  | some w => if own && opens d w then { d with wrap := some w } else d
  | none => d

/-- One exchange: the device's tip crosses the link, the far end answers, the device takes it. -/
def exchange (own : Bool) (far d : Device) : Device × Work :=
  let t := sent own (tip d)
  let (w, work) := offer own far t
  (receive own far d t (if own then w else none), work)

/-- A device tells its tips again only when they changed. -/
def told (before after : Device) : Bool := tip before != tip after

theorem foreign_unmarked (t : Tip) : (sent false t).wrapless = false := by simp [sent]

theorem foreign_unoffered (far : Device) (t : Tip) : (offer false far t).1 = none := by
  simp [offer]

theorem foreign_untaken (far d : Device) :
    (exchange false far d).1 = if entries far (sent false (tip d)) then took far d else d := by
  simp [exchange, receive]

theorem removed_unmarked (d : Device) (h : d.member = false) : marked d = false := by
  simp [marked, h]

theorem removed_free (own : Bool) (far d : Device) (h : d.member = false)
    (e : entries far (sent own (tip d)) = false) : (offer own far (sent own (tip d))).2 = ⟨0, 0⟩ := by
  have : (sent own (tip d)).wrapless = false := by
    cases own <;> simp [sent, tip, removed_unmarked d h]
  simp [offer, e, this]

theorem mark_same (far : Device) (t : Tip) (h : t.log = far.tip) :
    entries far t = false ∧ entries far { t with wrapless := !t.wrapless } = false := by
  simp [entries, differs, h]

theorem delivered (far d : Device) (k : Nat) (hk : far.key = some k) (hd : d.key = some k)
    (ht : far.tip = d.tip) (hm : d.member = true) (hn : d.wrap = none)
    (hw : far.wrap = some ⟨k, d.recipient⟩) (hr : far.recipient = d.recipient) :
    (exchange true far d).1.wrap = some ⟨k, d.recipient⟩ := by
  simp [exchange, sent, tip, offer, entries, differs, ht, marked, unwrapped, hd, hn, hm, hk, hw,
    hr, receive, opens, Option.filter]

theorem unopened_same (far d : Device) (t : Tip) (w : Wrap) (e : entries far t = false)
    (h : opens d w = false) : receive true far d t (some w) = d := by
  simp [receive, e, h]

theorem unopened_untold (far d : Device) (t : Tip) (w : Wrap) (e : entries far t = false)
    (h : opens d w = false) : told d (receive true far d t (some w)) = false := by
  simp [told, unopened_same far d t w e h]

/-- The account log landing at the recipient a held offer is sealed to. -/
def landed (d : Device) (r : Nat) : Device := { d with recipient := r }

theorem landed_told (d : Device) (r : Nat) (h : r ≠ d.recipient) : told d (landed d r) = true := by
  simp [told, tip, landed, Ne.symm h]

theorem landed_opens (d : Device) (k r : Nat) (hm : d.member = true) (hk : d.key = some k) :
    opens (landed d r) ⟨k, r⟩ = true := by
  simp [opens, landed, hm, hk]

theorem exchange_reads (own : Bool) (far d : Device) : (exchange own far d).2.reads ≤ 1 := by
  simp only [exchange, offer]; split <;> simp

theorem exchange_wraps (own : Bool) (far d : Device) : (exchange own far d).2.wraps ≤ 1 := by
  simp only [exchange, offer]; split <;> simp

/-- One exchange over every audience of a link. -/
def drain (own : Bool) : List (Device × Device) → Work
  | [] => ⟨0, 0⟩
  | (far, d) :: rest =>
    let w := (exchange own far d).2
    let r := drain own rest
    ⟨w.reads + r.reads, w.wraps + r.wraps⟩

theorem drain_linear (own : Bool) (xs : List (Device × Device)) :
    (drain own xs).reads ≤ xs.length ∧ (drain own xs).wraps ≤ xs.length := by
  induction xs with
  | nil => simp [drain]
  | cons x xs ih =>
    obtain ⟨far, d⟩ := x
    have a := exchange_reads own far d
    have b := exchange_wraps own far d
    simp only [drain, List.length_cons]
    omega

theorem unmarked_free (own : Bool) (far d : Device) (ht : far.tip = d.tip)
    (h : marked d = false) : (exchange own far d).2 = ⟨0, 0⟩ := by
  cases own <;> simp [exchange, sent, tip, offer, entries, differs, ht, h]

/-- Design B: offer the newest wrap on every own exchange, marked or not. -/
def always (far : Device) : Work := if far.key.isSome then ⟨1, 1⟩ else ⟨0, 0⟩

/-- The variant that hashed the mark into the tip comparison. -/
def hashed (far : Device) (t : Tip) : Bool := tip far != t

def phone : Device := ⟨7, some 3, true, 2, some ⟨3, 2⟩⟩
def laptop : Device := ⟨7, some 3, true, 2, none⟩
def held : Device := { laptop with wrap := some ⟨3, 2⟩ }
def behind : Device := { laptop with recipient := 1 }
def gone : Device := { laptop with member := false }

#guard (exchange true phone laptop).1.wrap == some ⟨3, 2⟩
#guard (exchange true phone laptop).2 == ⟨1, 1⟩
#guard (exchange false phone laptop).1.wrap == none
#guard (exchange false phone laptop).2 == ⟨0, 0⟩
#guard (exchange true phone gone).2 == ⟨0, 0⟩
#guard (exchange true phone behind).1 == behind
#guard !told behind (exchange true phone behind).1
#guard told behind (landed behind 2)
#guard (exchange true phone (landed behind 2)).1.wrap == some ⟨3, 2⟩
#guard (exchange true phone held).2 == ⟨0, 0⟩
-- `alwaysSample`: design B sends the wrap a device already holds, each exchange.
#guard always phone == ⟨1, 1⟩
-- `hashedSample`: hashing the mark in makes a marked tip at the far end's place differ.
#guard hashed phone (tip laptop) && !differs phone (tip laptop)
#guard drain true [(phone, laptop), (phone, held), (phone, gone)] == ⟨1, 1⟩

end Embedded.RoomWrap
