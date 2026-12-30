/-!
# Seats: whose a device key is

The executable model of `docs/spec/sync/peers.yaml`, Seated, as the keys' seats landing states it.

An account's log seats any key: no entry carries the seated device's own signature
(`crates/seal/src/log.rs`, `Op::Approved`, the `Kind::Link` add, `Op::Reset`). So an account, Eve,
seats another's device key, Ann's, in her own log, and a room whose members are both then holds
that key in two seats. Every signed thing already names its seat and the logs confirm it: a frame
its author, an audience entry its account's log. Three readers go the other way, from a key to
"its" account (`Members.keys`, `Ring.of`, `Holdings.devices` read through `signer_at`), and each
breaks the tie by an order the attacker picks.

* **As built** (`main_*`): the device reads its own seat as Eve's, the others read its link as
  Eve's, the device takes Eve's links for its own account's and its own for foreign, a hold on Eve
  silences it and a hold on Ann does not, a conviction of its seat leaves its link, the ring files
  it under the seat inserted last and a removal takes the wrong one, and in a keyed room its own
  keys answer that it signs for Eve, so it signs nothing.
* **The draft** (`draft_sides_differ`): with the device alone reading its seat under its own root,
  the two sides of one link name two accounts.
* **The cut that was briefed** (`cut_awaits`): asked under the place of the account's root, an
  account scope, whose members are its devices each under its own key, seats nobody.
* **The rule** (`seat`): a seat is asked for by account root and key, never by key. The device
  asks under its own root; a link's far end states its account's root, once, as the link's first
  record, and an end takes it where its own logs seat the link's key under that root.
  - Every member and the device itself name one account for a link (`sides_agree`,
    `one_record_one_author`).
  - What any other account lists, first, last or in an account made for it, moves no seat
    (`seat_local`, `holds_local`).
  - A far end is seated under an account only by that account's own log (`seated_by_its_log`), so a
    link is the end's own account's only where its own log seats the far key (`own_is_own`).
  - A link is named once. An end holds a room with it exactly while its logs seat the link's key
    under the named root and it does not withhold that account, and says nothing on a link not
    yet named (`held_named`, `named_cases`).
  - An account scope files its devices under the account's root, so the one question serves both
    kinds of scope (`account_seats`, `account_other`).
  - A ring node is an account's root and a key: a removal takes its own account's nodes alone and
    leaves the ring as it was before the account sat (`ring_remove_own`, `ring_remove_insert`).
  - The keys ask whether a key signs for a named account, which no other account's log moves
    (`rule_admits_local`); what the lookup by key admitted, this admits (`main_admits_sound`).

Not modelled: the logs themselves and their lengths (a member list is given), TLS proving the
link's key, the far end's side of a session, the frames a session carries, fingers past the
ring's nodes, a succession.
-/

namespace Embedded.RoomSeat

/-- A member as a room holds it: its account's root, its place in the audience log, and its
devices as (key, place in the account log). -/
structure Member where
  root : Nat
  place : Nat
  devices : List (Nat × Nat)
  deriving DecidableEq, Repr

/-- An author: an account's place and a device's place. -/
abbrev Author := Nat × Nat

/-- Every seat a key holds, in the order of the members. -/
def seatsOf (ms : List Member) (key : Nat) : List Author :=
  ms.flatMap fun m => (m.devices.filter (·.1 == key)).map fun d => (m.place, d.2)

/-- As built: one author a key, the member sat last winning
(`crates/remote/src/link/room/members.rs`, `keys`, `sit`). Members sit in root order. -/
def byKey (ms : List Member) (key : Nat) : Option Author := (seatsOf ms key).getLast?

/-- **The rule**: a seat is asked for by root and key. -/
def seat (ms : List Member) (root key : Nat) : Option Author :=
  (ms.find? (·.root == root)).bind fun m =>
    (m.devices.find? (·.1 == key)).map fun d => (m.place, d.2)

/-- The root seated at a place. -/
def rootAt (ms : List Member) (place : Nat) : Option Nat :=
  (ms.find? (·.place == place)).map (·.root)

/-- A room's places are one an account. -/
def Placed (ms : List Member) : Prop := ms.Pairwise fun a b => a.place ≠ b.place

/-! ## As built -/

/-- Ann, root 1, place 1: a phone, key 7, and a laptop, key 8. -/
def ann : Member := ⟨1, 1, [(7, 1), (8, 2)]⟩
/-- Eve, place 2: her own device, key 9, and Ann's phone, key 7, which she listed. -/
def eve (root : Nat) : Member := ⟨root, 2, [(9, 1), (7, 2)]⟩
/-- Rae, root 5, place 3. -/
def rae : Member := ⟨5, 3, [(6, 1)]⟩

/-- Eve's root sorting after Ann's, and before it. -/
def later : List Member := [ann, eve 2, rae]
def earlier : List Member := [eve 0, ann, rae]

/-- **w14, as run**: Ann's phone reads its own seat as Eve's where Eve's root sorts later, and as
its own where it sorts earlier. The attacker picks the root. -/
theorem main_self_is_eves :
    byKey later 7 = some (2, 2) ∧ byKey earlier 7 = some (1, 1) := by decide

/-- **The draft, as run**: the phone reads its seat under its own root, and every other member
still reads its link by key. The two sides of one link name two accounts. -/
theorem draft_sides_differ :
    seat later 1 7 = some (1, 1) ∧ byKey later 7 = some (2, 2) := by decide

/-- As built, a link is the end's own account's where the two keys read to one place
(`link/room/keyrings.rs`, `own`). -/
def mainOwn (ms : List Member) (me far : Nat) : Bool :=
  match byKey ms me, byKey ms far with
  | some a, some b => a.1 == b.1
  | _, _ => false

/-- **Eve's links are Ann's own**: Ann's phone takes Eve's device for one of its account's, so it
sends it the wrap sealed to Ann's account and its wrapless mark and takes Eve's; and it takes its
own laptop for a stranger's. -/
theorem main_eves_link_is_own :
    mainOwn later 7 9 = true ∧ mainOwn later 7 8 = false := by decide

/-- As built, an end holds a room with a key while it does not withhold the key's place
(`kernel/src/rooms/held.rs`, `holds`). -/
def mainHolds (ms : List Member) (withheld : List Nat) (key : Nat) : Bool :=
  match byKey ms key with
  | some a => !withheld.contains a.1
  | none => false

/-- **A hold on Eve silences Ann's phone, and a hold on Ann does not.** -/
theorem main_hold_misses :
    mainHolds later [2] 7 = false ∧ mainHolds later [1] 7 = true := by decide

/-- As built, a proof ends the link whose far author it convicts (`link/room/session.rs`,
`proving`). -/
def mainEnds (ms : List Member) (convicted : Author) (key : Nat) : Bool :=
  byKey ms key == some convicted

/-- **A conviction of the phone's own seat leaves its link.** -/
theorem main_convicted_stays : mainEnds later (1, 1) 7 = false := by decide

/-! ## The rule -/

theorem find_mem {α : Type} {p : α → Bool} {l : List α} {a : α} (h : l.find? p = some a) :
    a ∈ l ∧ p a = true := ⟨List.mem_of_find?_eq_some h, List.find?_some h⟩

/-- In a room whose places are one an account, the member found at a member's place is it. -/
theorem find_place {ms : List Member} (hp : Placed ms) {m : Member} (hm : m ∈ ms) :
    ms.find? (·.place == m.place) = some m := by
  induction ms with
  | nil => cases hm
  | cons x xs ih =>
    rw [Placed, List.pairwise_cons] at hp
    rcases List.mem_cons.mp hm with rfl | hin
    · simp
    · have hne : x.place ≠ m.place := hp.1 m hin
      simp [hne, ih hp.2 hin]

/-- **A seat is its account's**: the place a seat names is the place of the root asked for. -/
theorem seat_root {ms : List Member} (hp : Placed ms) {root key : Nat} {a : Author}
    (h : seat ms root key = some a) : rootAt ms a.1 = some root := by
  unfold seat at h
  cases hf : ms.find? (·.root == root) with
  | none => simp [hf] at h
  | some m =>
    obtain ⟨hm, hr⟩ := find_mem hf
    simp only [hf, Option.bind_some, Option.map_eq_some_iff] at h
    obtain ⟨d, -, rfl⟩ := h
    have hroot : m.root = root := by simpa using hr
    simp [rootAt, find_place hp hm, hroot]

/-- **Every member and the device itself name one account for a link.** The device reads its seat
under its own root in its own copy of the logs; a member takes the root the device states and
reads the seat in its copy. Whatever each copy holds of any other account, and however far apart
the two are, both seats are places of that one root. -/
theorem sides_agree {device member : List Member} (hd : Placed device) (hm : Placed member)
    {root key : Nat} {me far : Author}
    (hme : seat device root key = some me) (hfar : seat member root key = some far) :
    rootAt device me.1 = some root ∧ rootAt member far.1 = some root :=
  ⟨seat_root hd hme, seat_root hm hfar⟩

/-- Where the two copies hold one record of the account, the author is one too. -/
theorem one_record_one_author {device member : List Member} {root key : Nat}
    (h : device.find? (·.root == root) = member.find? (·.root == root)) :
    seat device root key = seat member root key := by
  simp [seat, h]

/-- **What another account lists moves no seat**: members of other roots, before or after, with
any devices, the asked key among them. First, last, or in an account made for it. -/
theorem seat_local (before ms after : List Member) (root key : Nat)
    (hb : ∀ m ∈ before, m.root ≠ root) (ha : ∀ m ∈ after, m.root ≠ root) :
    seat (before ++ ms ++ after) root key = seat ms root key := by
  have nb : before.find? (·.root == root) = none :=
    List.find?_eq_none.mpr fun m hm => by simpa using hb m hm
  have na : after.find? (·.root == root) = none :=
    List.find?_eq_none.mpr fun m hm => by simpa using ha m hm
  simp [seat, List.find?_append, nb, na]

/-- **Seated by its own log alone**: a key is seated under a root only where that root's member
lists it. -/
theorem seated_by_its_log {ms : List Member} {root key : Nat} {a : Author}
    (h : seat ms root key = some a) :
    ∃ m ∈ ms, m.root = root ∧ ∃ d ∈ m.devices, d.1 = key := by
  unfold seat at h
  cases hf : ms.find? (·.root == root) with
  | none => simp [hf] at h
  | some m =>
    obtain ⟨hm, hr⟩ := find_mem hf
    simp only [hf, Option.bind_some, Option.map_eq_some_iff] at h
    obtain ⟨d, hd, -⟩ := h
    obtain ⟨hdm, hk⟩ := find_mem hd
    exact ⟨m, hm, by simpa using hr, d, hdm, by simpa using hk⟩

/-- A link is the end's own account's where the far seat is at the end's own place. -/
def own (ms : List Member) (me : Author) (stated key : Nat) : Bool :=
  match seat ms stated key with
  | some a => a.1 == me.1
  | none => false

/-- **Own is own**: a link is the end's own account's only where the far end stated the end's own
root and that root's log seats the far key. Eve's link is Ann's own only if Ann's log seats Eve's
key. -/
theorem own_is_own {ms : List Member} (hp : Placed ms) {root mine stated key : Nat} {me : Author}
    (hme : seat ms root mine = some me) (h : own ms me stated key = true) :
    stated = root ∧ ∃ m ∈ ms, m.root = root ∧ ∃ d ∈ m.devices, d.1 = key := by
  unfold own at h
  cases hs : seat ms stated key with
  | none => simp [hs] at h
  | some a =>
    simp only [hs, beq_iff_eq] at h
    have h1 := seat_root hp hs
    have h2 := seat_root hp hme
    rw [h] at h1
    have : stated = root := Option.some.inj (h1.symm.trans h2)
    subst this
    exact ⟨rfl, seated_by_its_log hs⟩

/-- An end holds a room with a link while the account its far end stated seats the link's key and
the end does not withhold it. -/
def holds (ms : List Member) (withheld : List Nat) (stated key : Nat) : Bool :=
  match seat ms stated key with
  | some a => !withheld.contains a.1
  | none => false

/-- **A hold is on the account it names**: no other account's listing makes an end hold a link or
stop holding one. -/
theorem holds_local (before ms after : List Member) (withheld : List Nat) (root key : Nat)
    (hb : ∀ m ∈ before, m.root ≠ root) (ha : ∀ m ∈ after, m.root ≠ root) :
    holds (before ++ ms ++ after) withheld root key = holds ms withheld root key := by
  unfold holds
  rw [seat_local before ms after root key hb ha]

/-- The cases above, by the rule: the phone is Ann's to itself and to every member in either
order of roots; Eve's own key cannot state Ann's root; Eve's link is not Ann's own and the laptop's
is; a hold on Eve leaves the phone and a hold on Ann ends it, though Eve lists it. -/
theorem rule_cases :
    seat later 1 7 = some (1, 1) ∧ seat earlier 1 7 = some (1, 1) ∧
    seat later 1 9 = none ∧
    own later (1, 1) 2 9 = false ∧ own later (1, 1) 1 8 = true ∧
    holds later [2] 1 7 = true ∧ holds later [1] 1 7 = false := by decide

/-! ## A link is named once

Each end's first record on a link states its account's root, once. Until it has, the other end
holds no room with the link and says nothing on it; from then on it holds a room exactly while its
logs seat the link's key under that root and it does not withhold the account. -/

/-- An end's side of one room on one link. -/
inductive Session where
  | idle
  | asked
  | joined
  deriving DecidableEq, Repr

/-- What the end holds of the link: the root its far end stated, which roots this room would
take with the link's key, and its session. -/
structure End where
  named : Option Nat
  admits : Nat → Bool
  session : Session

inductive Ev where
  /-- The far end states its account's root. -/
  | am (root : Nat)
  /-- The end's logs or its withholds move. -/
  | seated (admits : Nat → Bool)
  /-- The far end's `hi` answers the end's own. -/
  | hi
  | unlink

def End.takes (e : End) : Bool :=
  match e.named with
  | some root => e.admits root
  | none => false

/-- A second statement faults the link, as a second `hello` does. A room is held from the event
that makes the end take the named account, and let go at the event that ends it. -/
def step (e : End) : Ev → End
  | .am root =>
    match e.named with
    | none => { e with named := some root, session := if e.admits root then .asked else .idle }
    | some _ => { e with named := none, session := .idle }
  | .seated admits =>
    let next : End := { e with admits }
    { next with session :=
        if next.takes then (if e.session = .idle then .asked else e.session) else .idle }
  | .hi => if e.session = .asked then { e with session := .joined } else e
  | .unlink => { e with named := none, session := .idle }

/-- An end holds a room with a link exactly while it takes the account the link was named. -/
def Sound (e : End) : Prop := (e.session ≠ .idle) ↔ e.takes = true

theorem step_sound (e : End) (h : Sound e) (ev : Ev) : Sound (step e ev) := by
  unfold Sound at h ⊢
  cases ev with
  | am root =>
    cases hn : e.named with
    | none => by_cases ha : e.admits root <;> simp [step, hn, End.takes, ha]
    | some r => simp [step, hn, End.takes]
  | seated admits =>
    simp only [step]
    by_cases ht : End.takes { e with admits } = true
    · by_cases hs : e.session = .idle
      · simp_all [End.takes]
      · simp_all [End.takes]
    · simp_all [End.takes]
  | hi =>
    by_cases hs : e.session = .asked
    · have : e.takes = true := h.mp (by simp [hs])
      simp [step, hs, End.takes] at this ⊢
      exact this
    · simpa [step, hs] using h
  | unlink => simp [step, End.takes]

/-- **Held is named and taken**, after any events in any order: a room is held with a link exactly
while the link's far end has stated an account whose log seats the link's key and which the end
does not withhold. So a hold begins at the event that makes it so and ends at the event that
unmakes it, and nothing is said to a link not yet named. -/
theorem held_named (es : List Ev) (e : End) (h : Sound e) : Sound (es.foldl step e) := by
  induction es generalizing e with
  | nil => exact h
  | cons ev es ih => exact ih _ (step_sound e h ev)

/-- A link that opens: unnamed, holding nothing. -/
def opened (admits : Nat → Bool) : End := ⟨none, admits, .idle⟩

theorem opened_sound (admits : Nat → Bool) : Sound (opened admits) := by
  simp [Sound, opened, End.takes]

/-- **Whoever else lists the key**: a link named an account the end withholds, or one whose log
does not seat its key, holds nothing, whatever account's log also seats that key; and one named an
account the end takes is held from that event. -/
theorem named_cases :
    (step (opened fun root => root == 2) (.am 1)).session = .idle ∧
    (step (opened fun root => root == 1) (.am 1)).session = .asked ∧
    ([Ev.am 1, .seated fun root => root == 1].foldl step (opened fun _ => false)).session = .asked ∧
    ([Ev.am 1, .hi, .seated fun _ => false].foldl step (opened fun root => root == 1)).session
      = .idle ∧
    ([Ev.hi, .seated fun _ => true].foldl step (opened fun _ => true)).session = .idle := by
  decide

/-! ## An account scope -/

/-- An account scope's members as a room holds them: each device of the account's log under its
own key, at its place in that log (`Members::account`). -/
def accountMembers (devices : List (Nat × Nat)) : List Member :=
  devices.map fun d => ⟨d.1, d.2, [(d.1, 1)]⟩

/-- **The cut that was briefed** (`members.seat(&root, device)` in `rooms/account.rs`, with the
draft's `seat`, which looks under the place of the root; run on `main`, and carried by
`rift/keys-4a`): asked under the account's root, which is no device's key, an account scope seats
nobody, and every device's own account answers `Awaited`. -/
theorem cut_awaits (devices : List (Nat × Nat)) (root key : Nat)
    (h : ∀ d ∈ devices, d.1 ≠ root) : seat (accountMembers devices) root key = none := by
  have : (accountMembers devices).find? (·.root == root) = none :=
    List.find?_eq_none.mpr fun m hm => by
      simp only [accountMembers, List.mem_map] at hm
      obtain ⟨d, hd, rfl⟩ := hm
      simpa using h d hd
  simp [seat, this]

/-- **The rule in an account scope**: its devices are filed under the account's root, each at its
own place, so one question, by root and key, serves both kinds of scope. -/
def accountSeat (root : Nat) (devices : List (Nat × Nat)) (stated key : Nat) : Option Author :=
  if stated = root then (devices.find? (·.1 == key)).map fun d => (d.2, 1) else none

/-- **An account scope seats each of its devices under the account's root.** -/
theorem account_seats (root : Nat) (devices : List (Nat × Nat)) (key place : Nat)
    (hk : devices.Pairwise fun a b => a.1 ≠ b.1) (hd : (key, place) ∈ devices) :
    accountSeat root devices root key = some (place, 1) := by
  simp only [accountSeat, ↓reduceIte]
  induction devices with
  | nil => cases hd
  | cons x xs ih =>
    rw [List.pairwise_cons] at hk
    rcases List.mem_cons.mp hd with rfl | hin
    · simp
    · have hne : x.1 ≠ key := hk.1 (key, place) hin
      simpa [hne] using ih hk.2 hin

/-- **And nobody under another root**: a link named another account is not this account's. -/
theorem account_other (root : Nat) (devices : List (Nat × Nat)) (stated key : Nat)
    (h : stated ≠ root) : accountSeat root devices stated key = none := by
  simp [accountSeat, h]

/-! ## The ring -/

/-- As built, the ring holds (place, key) and beside it one place a key, the seat inserted last
winning (`link/fingers.rs`, `Ring.of`). A removal takes, of each of the account's devices, the
entry at the place that map names. -/
structure MainRing where
  ring : List (Nat × Nat)
  of : List (Nat × Nat)
  deriving DecidableEq, Repr

def MainRing.insert (r : MainRing) (place : Nat) (devices : List Nat) : MainRing :=
  devices.foldl (fun r d => ⟨(place, d) :: r.ring, (d, place) :: r.of.filter (·.1 != d)⟩) r

def MainRing.remove (r : MainRing) (devices : List Nat) : MainRing :=
  devices.foldl (fun r d =>
    match r.of.lookup d with
    | some place => ⟨r.ring.erase (place, d), r.of.filter (·.1 != d)⟩
    | none => r) r

/-- **The ring differs by history**: two ends with the same seats, Ann's at place 10 and Eve's
at 20, one having seated Ann last and one Eve, file key 7 under different places. -/
theorem main_ring_by_history :
    ((MainRing.mk [] []).insert 10 [7] |>.insert 20 [9, 7]).of.lookup 7 = some 20 ∧
    ((MainRing.mk [] []).insert 20 [9, 7] |>.insert 10 [7]).of.lookup 7 = some 10 := by decide

/-- **Removing Eve takes Ann's entry** where Ann sat last: Ann's phone is left at the removed
account's place, and under no place of its own. -/
theorem main_ring_takes_anns :
    ((MainRing.mk [] []).insert 20 [9, 7] |>.insert 10 [7] |>.remove [9, 7]) =
      ⟨[(20, 7)], []⟩ := by decide

/-- **The rule**: a ring node is an account's root and a key. -/
abbrev Ring := List (Nat × Nat)

def Ring.insert (r : Ring) (root : Nat) (devices : List Nat) : Ring :=
  r ++ devices.map fun d => (root, d)

def Ring.remove (r : Ring) (root : Nat) : Ring := r.filter (·.1 != root)

/-- **A removal takes its own account's nodes alone.** -/
theorem ring_remove_own (r : Ring) (root : Nat) (n : Nat × Nat) (h : n.1 ≠ root) :
    n ∈ r.remove root ↔ n ∈ r := by
  simp [Ring.remove, List.mem_filter, h]

/-- **And leaves the ring as it was before the account sat**, whatever keys it listed. -/
theorem ring_remove_insert (r : Ring) (root : Nat) (devices : List Nat)
    (h : ∀ n ∈ r, n.1 ≠ root) : (r.insert root devices).remove root = r := by
  have keep : r.filter (·.1 != root) = r :=
    List.filter_eq_self.mpr fun n hn => by simpa using h n hn
  have drop : (devices.map fun d => (root, d)).filter (·.1 != root) = [] :=
    List.filter_eq_nil_iff.mpr fun n hn => by
      simp only [List.mem_map] at hn
      obtain ⟨d, -, rfl⟩ := hn
      simp
  simp [Ring.insert, Ring.remove, List.filter_append, keep, drop]

/-! ## The keys' own reader -/

/-- As built, the account a key signs for in a keyed audience is the last of the accounts listing
it, in root order, that the newest generation wraps to and whose log seats the key there
(`crates/seal/src/log.rs`, `signer_at`), and a device signs an audience entry only where that is
its own account (`kernel/src/sealer/keys/roots.rs`, `admits`). -/
def mainSignsFor (holders : List Nat) (seats : Nat → Bool) : Option Nat :=
  holders.reverse.find? seats

def mainAdmits (holders : List Nat) (seats : Nat → Bool) (own : Nat) : Bool :=
  mainSignsFor holders seats == some own

/-- The rule: a device asks whether its key signs for its own account. -/
def ruleAdmits (seats : Nat → Bool) (own : Nat) : Bool := seats own

/-- **Ann's phone signs nothing** (read at `roots.rs`, not run): Eve, a member of the keyed room
whose root sorts later, lists the phone's key, and from the next generation the phone has signed
no entry of, its own keys answer that it signs for Eve. No `Add`, `Remove`, `Key` or invite of
the phone's is signed there: Ann cannot remove Eve. Sorting earlier, Eve changes nothing. -/
theorem main_ann_silenced :
    mainAdmits [1, 2] (fun _ => true) 1 = false ∧ mainAdmits [0, 1] (fun _ => true) 1 = true ∧
    ruleAdmits (fun _ => true) 1 = true := by decide

/-- **No other account's listing moves the rule's answer**: it reads its own account alone. -/
theorem rule_admits_local (seats seats' : Nat → Bool) (own : Nat) (h : seats own = seats' own) :
    ruleAdmits seats own = ruleAdmits seats' own := h

/-- What the lookup by key admitted, the rule admits. -/
theorem main_admits_sound (holders : List Nat) (seats : Nat → Bool) (own : Nat)
    (h : mainAdmits holders seats own = true) : ruleAdmits seats own = true := by
  simp only [mainAdmits, mainSignsFor, beq_iff_eq] at h
  exact List.find?_some h

end Embedded.RoomSeat
