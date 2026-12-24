/-!
# A refused frame's verdict in the room's order

A room frame its deployment refused is taken back by `Rejected` verdicts (docs/spec/sync/peers.yaml,
Withdrawn, Listed, Union). A device's log here is what it holds: the account and audience logs it
read, and the verdicts it heard, in the order it heard them, which differs between devices. A verdict
lists the units of the frame it takes back, a unit being what one mark judges, a row's plain fields
or one held field; a refusal of the whole record lists them all.

A frame names its author, `(account place, device place)` (sync/peers.yaml, Room): the audience
log's place of the entry that made its account a member, and its account log's place of the device's
`Add`. A verdict counts when the key the logs seat at that author's place signed it, and no other
(sync/peers.yaml, Verdict). A sibling that carried the record decides the frame at its own end
alone, and a restored device is a new author: its predecessor's `Remove` decides the predecessor's
frames (sync/keys.yaml, Slot), for no log entry names whom a device succeeded.

* **Order decides nothing** (`any_order`, `union_shows`, `kept_same`, `kept_shows`, `two_lists`): two
  devices that heard the same verdicts, in any order and any number of times, show the same units,
  the union of what the verdicts list; and a device that keeps only a verdict adding a unit shows
  what one that keeps every verdict shows.
* **A removal and a verdict cross harmlessly** (`gone_landed`, `remove_either`): a device that reads
  the author's `Remove` before its verdict shows the frame as one that reads it after, and once it
  read the `Remove` no other entry matters.
* **The author signs, no other** (`signed_at_place`, `forged_nothing`, `sibling_cannot_squat`,
  `siblings_ordered`, `rejected_kept`): every verdict held was signed by the key seated at its
  author's place when it was heard, so a later removal voids none.
* **A departure decides** (`gone_decides`, `restore_decides`, `account_gone`), in a room and in the
  account's own scope alike: a frame whose device its account's log removed, or whose account place
  the audience's log removed, shows only as a landed row decides it, and every debt of that author
  ends.
* **A hostile member changes nothing of another author's** (`hostile_agree_run`, `hostile_shows`,
  `hostile_debt`): a seated device that signs any `Rejected` it can and any entry of its own account's
  log, at any time, leaves every other author's frames shown, and its debts, as without it.
* **A verdict takes back the units it lists and no other** (`unlisted_kept`, `partly_applied`): a
  frame the deployment applied in part shows at each unit no verdict lists, before that unit lands
  and after.
* **The row wins, a unit at a time** (`row_wins`, `settled_agree`, `wrong_split`, `no_return`): a
  landed unit whose mark covers a frame decides it there, applied or not, whatever the log says,
  and at no other unit; two devices that heard the same verdicts and landed a unit where a frame is
  settled show it there alike, as the deployment decided it; a unit a device's log withdrew never
  shows there again unless its landing applied the frame.
* **The log releases its author's chain** (`log_releases`, `chain_released`, `chain_unheld`,
  `chain_waits`, `fork_waits`): a frame placed after its author's preceding one on a row places
  once every frame of that turn the device holds is decided at every unit or placed; where it
  holds none, once the log names a `Rejected` of that turn, which the deployment then answered;
  and once the author departs.
* **The owed verdict is derived** (`owed_append`, `owed_never_returns`, `order_ends`, `gone_ends`,
  `late_refusal`, `kept_take`, `unowed_decided`): a refused call the author keeps is owed a verdict
  until the verdicts it holds list every unit of its frame, its author departed or the audience's row
  went (`row_gone_ends`); a verdict of some units, or another's key, does not end the debt (`part_owed`,
  `squat_fails`), and no
  arrival starts it again.
* **An applied record's author takes back what the run left out** (`unmade_exact`, `unmade_author`,
  `unmade_peer`, `unmade_told`, `unmade_stops`, `unmade_forgotten`, `unmade_unanswered`,
  `unmade_silent`, `unmade_any`, `unmade_follows`, `unmade_edited`,
  `unmade_mended`): the
  settlement's commit keeps the units of the rows the run did not make and a later one signs them,
  so the author shows none of them from the settlement on, a stop on either side of the signing
  loses no verdict, no unit the run made is ever listed, and a peer shows such a row until it hears
  the verdict and never after; no answer of the deployment's can tell it instead;
  a room whose frame carries no such row hears nothing, and the author's next frame on the rows
  never waits on the partial verdict.
* **A relayer's entries cross before its frame** (`relay_prefix`, `relay_progress`, `grow_keeps`,
  `relay_cost`): a relayer queues a frame only after every entry it held when it chose the frame,
  so the far end places the frame only after them; a frame waits for the entries the far end
  lacked when the relayer chose it, at most, however the relayer's log grows meanwhile.

Of an applied record the model leaves out more than one room at a time, an untruthful answer, and a
fork of the frame's turn: `unmade_follows` assumes the device holds no other frame of that turn
(`fork_waits` has the fork), and `unmade_author`, `unmade_peer` and `unmade_told` a frame that
follows none (`unmade_any` has the rest). The verdict discloses one thing: the room's members learn
that the deployment did not make that row, so that a row they may not read can stand in its way. A
refusal of a record of one insert tells them as much.
-/

namespace Embedded.Rejected

/-- A room's author (sync/peers.yaml, Room): its account place in the audience log and its device
place in that account's log. -/
structure Author where
  place : Nat
  device : Nat
deriving DecidableEq, Repr

/-- What a `Rejected` names of a frame: its author, its turn and its digest. -/
structure Key where
  author : Author
  turn : Nat
  digest : Nat
deriving DecidableEq, Repr

/-- A room frame: its author, its turn, its digest, the rows it writes, and the turn of its
author's preceding frame on those rows. -/
structure Header where
  author : Author
  turn : Nat
  digest : Nat
  units : List Nat
  prev : Option Nat
deriving DecidableEq, Repr

def Header.key (h : Header) : Key := ⟨h.author, h.turn, h.digest⟩

/-- A log entry: a device key seated at an author's place (its account log's `Add`), that device's
`Remove` in its account's log, an account place's ordered `Remove` in the audience's log, or a
`Rejected` naming a frame, signed by `key`. -/
inductive Entry where
  | seat (author : Author) (key : Nat)
  | drop (author : Author)
  | remove (place : Nat)
  | reject (k : Key) (units : List Nat) (key : Nat)
deriving DecidableEq, Repr

def seatStep (a : Author) (key : Nat) (s : Bool) : Entry → Bool
  | .seat b k => if b = a ∧ k = key then true else s
  | .drop b => if b = a then false else s
  | .remove p => if p = a.place then false else s
  | .reject _ _ _ => s

/-- Whether the logs seat `key` at author `a`'s place at their end. -/
def seated (log : List Entry) (a : Author) (key : Nat) : Bool := log.foldl (seatStep a key) false

/-- Whether an entry seats a key at `a`'s place. -/
def Entry.seats (e : Entry) (a : Author) : Bool :=
  match e with
  | .seat b _ => b = a
  | _ => false

/-- Whether the logs ever seated a key at `a`'s place. -/
def placedIn (log : List Entry) (a : Author) : Bool := log.any (·.seats a)

/-- Whether an entry ends author `a`: its device's `Remove` or its account place's. -/
def Entry.ends (e : Entry) (a : Author) : Bool :=
  match e with
  | .drop b => b = a
  | .remove p => p = a.place
  | _ => false

/-- Whether the log ends author `a` (sync/peers.yaml, Room). -/
def goneIn (log : List Entry) (a : Author) : Bool := log.any (·.ends a)

/-- Whether an entry is a `Rejected` of `a`'s turn `turn`, whatever digest it names. -/
def Entry.names (e : Entry) (a : Author) (turn : Nat) : Bool :=
  match e with
  | .reject k _ _ => k.author = a ∧ k.turn = turn
  | _ => false

/-- Whether the log holds a `Rejected` of `a`'s turn `turn`. -/
def named (log : List Entry) (a : Author) (turn : Nat) : Bool := log.any (·.names a turn)

/-- A device takes an entry: a seat only at a place never seated, and a `Rejected` only by the
key the logs seat at its author's place; any other changes nothing. -/
def append (log : List Entry) (e : Entry) : List Entry :=
  match e with
  | .seat a _ => if placedIn log a = false then log ++ [e] else log
  | .reject k _ key => if seated log k.author key = true then log ++ [e] else log
  | _ => log ++ [e]

/-- The logs a device can hold. -/
inductive Reach : List Entry → Prop where
  | nil : Reach []
  | step (l : List Entry) (e : Entry) : Reach l → Reach (append l e)

/-- Whether an entry is the `Rejected` of exactly the frame `k` names. -/
def Entry.decides (e : Entry) (k : Key) : Bool :=
  match e with
  | .reject k' _ _ => k' = k
  | _ => false

def rejectedKey (log : List Entry) (k : Key) : Bool := log.any (·.decides k)

/-- Whether the log decides frame `f` by a `Rejected` naming its author, turn and digest. -/
def rejectedIn (log : List Entry) (f : Header) : Bool := rejectedKey log f.key

/-- Whether an entry is the `Rejected` of the frame `k` names and lists unit `u` as withdrawn. -/
def Entry.takes (e : Entry) (k : Key) (u : Nat) : Bool :=
  match e with
  | .reject k' us _ => k' = k ∧ u ∈ us
  | _ => false

def takenKey (log : List Entry) (k : Key) (u : Nat) : Bool := log.any (·.takes k u)

/-- Whether the log withdraws frame `f`'s unit `u`: its `Rejected` lists it. -/
def withdrawnIn (log : List Entry) (f : Header) (u : Nat) : Bool := takenKey log f.key u

/-- Whether the log withdraws every unit of frame `f`. -/
def whollyIn (log : List Entry) (f : Header) : Bool := f.units.all (withdrawnIn log f)

theorem seated_snoc (l : List Entry) (e : Entry) (a : Author) (key : Nat) :
    seated (l ++ [e]) a key = seatStep a key (seated l a key) e := by
  simp [seated, List.foldl_append]

theorem named_snoc (l : List Entry) (e : Entry) (a : Author) (t : Nat) :
    named (l ++ [e]) a t = (named l a t || e.names a t) := by
  simp [named]

theorem rejectedKey_snoc (l : List Entry) (e : Entry) (k : Key) :
    rejectedKey (l ++ [e]) k = (rejectedKey l k || e.decides k) := by
  simp [rejectedKey]

theorem takenKey_snoc (l : List Entry) (e : Entry) (k : Key) (u : Nat) :
    takenKey (l ++ [e]) k u = (takenKey l k u || e.takes k u) := by
  simp [takenKey]

theorem gone_snoc (l : List Entry) (e : Entry) (a : Author) :
    goneIn (l ++ [e]) a = (goneIn l a || e.ends a) := by
  simp [goneIn]

theorem placed_snoc (l : List Entry) (e : Entry) (a : Author) :
    placedIn (l ++ [e]) a = (placedIn l a || e.seats a) := by
  simp [placedIn]

/-! ## Who signs -/

theorem append_cases (l : List Entry) (e : Entry) :
    append l e = l ∨ (append l e = l ++ [e] ∧ ∀ k us key, e = .reject k us key →
      seated l k.author key = true) := by
  cases e with
  | reject k us key =>
    by_cases g : seated l k.author key = true
    · refine Or.inr ⟨by simp [append, g], ?_⟩
      intro k' us' key' he
      cases he
      exact g
    · exact Or.inl (by simp only [append, ite_eq_right_iff]; exact fun hg => absurd hg g)
  | seat a k =>
    by_cases g : placedIn l a = false
    · exact Or.inr ⟨by simp [append, g], fun _ _ _ he => by cases he⟩
    · exact Or.inl (by simp only [append, ite_eq_right_iff]; exact fun hg => absurd hg g)
  | drop a => exact Or.inr ⟨rfl, fun _ _ _ he => by cases he⟩
  | remove a => exact Or.inr ⟨rfl, fun _ _ _ he => by cases he⟩

/-- A key the logs do not seat at the frame's author's place changes nothing. -/
theorem forged_nothing (l : List Entry) (k : Key) (us : List Nat) (key : Nat)
    (hs : seated l k.author key = false) : append l (.reject k us key) = l := by
  simp [append, hs]

theorem snoc_split {α : Type} (l pre suf : List α) (x e : α) (h : l ++ [e] = pre ++ x :: suf) :
    (pre = l ∧ x = e ∧ suf = []) ∨ ∃ s, suf = s ++ [e] ∧ l = pre ++ x :: s := by
  induction pre generalizing l with
  | nil =>
    cases l with
    | nil =>
      simp at h
      obtain ⟨h1, h2⟩ := h
      subst h1; subst h2
      exact Or.inl ⟨rfl, rfl, rfl⟩
    | cons a l' =>
      simp at h
      obtain ⟨h1, h2⟩ := h
      subst h1; subst h2
      exact Or.inr ⟨l', rfl, rfl⟩
  | cons p pre ih =>
    cases l with
    | nil => simp at h
    | cons a l' =>
      simp only [List.cons_append, List.cons.injEq] at h
      rcases ih l' h.2 with ⟨h1, h2, h3⟩ | ⟨s, h1, h2⟩
      · exact Or.inl ⟨by rw [h1, h.1], h2, h3⟩
      · exact Or.inr ⟨s, h1, by rw [h2, h.1]; rfl⟩

/-- Every `Rejected` a device holds was signed by the key the logs seated at its author's place when
it was heard. -/
theorem signed_at_place (l : List Entry) (r : Reach l) (pre suf : List Entry) (k : Key)
    (us : List Nat) (key : Nat) (hl : l = pre ++ .reject k us key :: suf) :
    seated pre k.author key = true := by
  induction r generalizing pre suf with
  | nil => simp at hl
  | step l e _ ih =>
    rcases append_cases l e with he | ⟨he, g⟩
    · rw [he] at hl; exact ih pre suf hl
    · rw [he] at hl
      rcases snoc_split l pre suf _ _ hl with ⟨h1, h2, _⟩ | ⟨s, _, h2⟩
      · subst h1; exact g k us key h2.symm
      · exact ih pre s h2

/-- Nothing the log orders later, a removal among it, takes a decision back. -/
theorem rejected_kept (l : List Entry) (e : Entry) (f : Header) (hf : rejectedIn l f = true) :
    rejectedIn (append l e) f = true := by
  rcases append_cases l e with he | ⟨he, _⟩
  · rw [he]; exact hf
  · simp only [rejectedIn] at hf ⊢; rw [he, rejectedKey_snoc, hf]; rfl

/-- Nothing the log orders later gives a withdrawn unit back. -/
theorem withdrawn_kept (l : List Entry) (e : Entry) (f : Header) (u : Nat)
    (hf : withdrawnIn l f u = true) : withdrawnIn (append l e) f u = true := by
  rcases append_cases l e with he | ⟨he, _⟩
  · rw [he]; exact hf
  · simp only [withdrawnIn] at hf ⊢; rw [he, takenKey_snoc, hf]; rfl

/-! ## The device rule -/

/-- Whether a unit's landed answer, carrying `applied`, marks frame `f`'s turn: its author has an
applied record at or past it in the unit (sync/peers.yaml, Marked). -/
def covers (applied : List Header) (f : Header) : Bool :=
  applied.any fun g => g.author = f.author ∧ f.turn ≤ g.turn

/-- A device: the log it read, each unit it landed with the applied records its answer took in
there, and the frames it holds. Its view of a frame is a function of these alone. -/
structure Dev where
  log : List Entry
  landed : List (Nat × List Header)
  held : List Header

/-- Whether a landed unit is `u` and its mark covers frame `f`. -/
def hit (f : Header) (u : Nat) (p : Nat × List Header) : Bool := decide (p.1 = u) && covers p.2 f

/-- What unit `u`'s landing decides of frame `f` there, where its mark covers it. -/
def Dev.row (d : Dev) (f : Header) (u : Nat) : Option Bool :=
  (d.landed.find? (hit f u)).map fun p => decide (f ∈ p.2)

/-- Whether the device decided frame `f` at unit `u`: the unit's landing, a `Rejected` that lists
it, or its author's departure. -/
def Dev.decided (d : Dev) (f : Header) (u : Nat) : Bool :=
  (d.row f u).isSome || withdrawnIn d.log f u || goneIn d.log f.author

/-- Whether `a`'s frames at `turn` no longer hold a later frame back: `a` departed; or the device
holds a frame of that turn or the log names a `Rejected` of it, which its author signs only of a
turn the deployment answered, and every frame of that turn it holds is decided at every unit or
has its own predecessor released in turn. -/
def Dev.released (d : Dev) : Nat → Author → Nat → Bool
  | 0, _, _ => false
  | n + 1, a, t => goneIn d.log a ||
      ((d.held.any (fun g => g.author = a ∧ g.turn = t) || named d.log a t) &&
        d.held.all fun g => decide (g.author = a ∧ g.turn = t →
          (g.units.all (d.decided g) || match g.prev with
            | none => true
            | some p => d.released n a p) = true))

/-- Whether frame `f` waits on its author's preceding frame on its units. -/
def Dev.waits (d : Dev) (f : Header) : Bool :=
  match f.prev with
  | none => false
  | some p => !d.released f.turn f.author p

/-- Whether the device shows frame `f` at its unit `u`: the unit's landing decides it there;
otherwise its author's departure or a `Rejected` that lists the unit hides it, and a frame the
device holds shows once its chain is released. -/
def Dev.shows (d : Dev) (f : Header) (u : Nat) : Bool :=
  match d.row f u with
  | some b => b
  | none =>
    !goneIn d.log f.author && (f ∈ d.held ∧ ¬ withdrawnIn d.log f u ∧ d.waits f = false)

theorem row_some (d : Dev) (f : Header) (u : Nat) (A : List Header)
    (hA : ∀ p ∈ d.landed, p.1 = u → p.2 = A) (hl : (u, A) ∈ d.landed) (hc : covers A f = true) :
    d.row f u = some (decide (f ∈ A)) := by
  have hs : (d.landed.find? (hit f u)).isSome := by
    rw [List.find?_isSome]; exact ⟨(u, A), hl, by simp [hit, hc]⟩
  obtain ⟨p, hp⟩ := Option.isSome_iff_exists.mp hs
  have hu : p.1 = u := by
    have := List.find?_some hp
    simp only [hit, Bool.and_eq_true, decide_eq_true_eq] at this
    exact this.1
  have := hA p (List.mem_of_find?_eq_some hp) hu
  unfold Dev.row; rw [hp, ← this]; rfl

theorem row_none (d : Dev) (f : Header) (u : Nat) (A : List Header)
    (hA : ∀ p ∈ d.landed, p.1 = u → p.2 = A) (hc : covers A f = false) : d.row f u = none := by
  have : d.landed.find? (hit f u) = none := by
    rw [List.find?_eq_none]
    intro p hp
    by_cases hu : p.1 = u
    · simp [hit, hA p hp hu, hc]
    · simp [hit, hu]
  unfold Dev.row; rw [this]; rfl

/-- A frame a unit's landing applied shows there, whatever the log says. -/
theorem row_wins (d : Dev) (f : Header) (u : Nat) (A : List Header)
    (hA : ∀ p ∈ d.landed, p.1 = u → p.2 = A) (hl : (u, A) ∈ d.landed) (hf : f ∈ A) :
    d.shows f u = true := by
  have hc : covers A f = true := List.any_eq_true.mpr ⟨f, hf, by simp⟩
  simp [Dev.shows, row_some d f u A hA hl hc, hf]

/-- A frame is settled at a unit, at the records `A` the deployment applied there and log `log`,
when it was applied there, or was not with the unit's mark past it, its `Rejected` that lists the
unit ordered or its author departed. -/
def settled (A : List Header) (log : List Entry) (f : Header) (u : Nat) : Prop :=
  f ∈ A ∨ covers A f = true ∨ withdrawnIn log f u = true ∨ goneIn log f.author = true

/-- A device that landed a unit where a frame is settled by the verdicts it holds shows it there
exactly as the deployment decided it. -/
theorem settled_shows (d : Dev) (A : List Header) (f : Header) (u : Nat)
    (hA : ∀ p ∈ d.landed, p.1 = u → p.2 = A) (hr : (u, A) ∈ d.landed)
    (hs : settled A d.log f u) : d.shows f u = decide (f ∈ A) := by
  by_cases hc : covers A f = true
  · simp [Dev.shows, row_some d f u A hA hr hc]
  · have hf : f ∉ A := fun hf => hc (List.any_eq_true.mpr ⟨f, hf, by simp⟩)
    have hn := row_none d f u A hA (by simpa using hc)
    rcases hs with hs | hs | hs | hs
    · exact absurd hs hf
    · exact absurd hs hc
    · simp [Dev.shows, hn, hs, hf]
    · simp [Dev.shows, hn, hs, hf]

/-- A unit of a frame a device's log withdrew never shows again, whatever it holds or lands next,
its own corrupt end and every relay after among them, unless the unit's landing applied it: a log
only grows. -/
theorem no_return (d : Dev) (log : List Entry) (f : Header) (u : Nat)
    (hr : withdrawnIn log f u = true) (hp : log <+: d.log) (ha : d.row f u ≠ some true) :
    d.shows f u = false := by
  obtain ⟨t, ht⟩ := hp
  have hr' : withdrawnIn d.log f u = true := by
    rw [← ht]; simp only [withdrawnIn, takenKey, List.any_append, Bool.or_eq_true] at hr ⊢
    exact Or.inl hr
  unfold Dev.shows
  cases hrow : d.row f u with
  | some b => cases b <;> simp_all
  | none => simp [hr']

/-- **A verdict takes back the units it lists and no other.** An ordered `Rejected` that does not
list a unit leaves a frame with no predecessor showing there as it did. -/
theorem unlisted_kept (d : Dev) (f : Header) (us : List Nat) (key u : Nat) (hp : f.prev = none)
    (hu : u ∉ us) :
    ({ d with log := append d.log (.reject f.key us key) } : Dev).shows f u = d.shows f u := by
  rcases append_cases d.log (.reject f.key us key) with he | ⟨he, _⟩
  · rw [he]
  · have hw : withdrawnIn (d.log ++ [.reject f.key us key]) f u = withdrawnIn d.log f u := by
      simp only [withdrawnIn]; rw [takenKey_snoc]; simp [Entry.takes, hu]
    have hg : goneIn (d.log ++ [.reject f.key us key]) f.author = goneIn d.log f.author := by
      rw [gone_snoc]; simp [Entry.ends]
    have hrow : ({ d with log := append d.log (.reject f.key us key) } : Dev).row f u =
        d.row f u := rfl
    unfold Dev.shows
    rw [hrow]
    simp only [he, hw, hg, Dev.waits, hp]

/-- A frame whose author departed shows only as a unit's landing decides it. -/
theorem gone_decides (d : Dev) (f : Header) (u : Nat) (hm : goneIn d.log f.author = true)
    (hn : d.row f u = none) : d.shows f u = false := by
  simp [Dev.shows, hn, hm]

/-- Where the device holds no frame of an author's turn, a `Rejected` of that turn in the log
releases the author's chain there: the deployment answered that turn. -/
theorem log_releases (d : Dev) (n : Nat) (a : Author) (t : Nat) (h : named d.log a t = true)
    (hh : ∀ g ∈ d.held, ¬ (g.author = a ∧ g.turn = t)) : d.released (n + 1) a t = true := by
  simp only [Dev.released, h, Bool.or_true, Bool.true_and, Bool.or_eq_true, List.all_eq_true]
  exact Or.inr fun g hg => by simp [hh g hg]

/-- Two devices of one account, `a1` and `a2`, and `a3`, a device that succeeded `a1`. -/
def a1 : Author := ⟨7, 1⟩
def a2 : Author := ⟨7, 2⟩
def a3 : Author := ⟨7, 3⟩
def fa : Header := { author := a1, turn := 5, digest := 11, units := [1], prev := none }
def fb : Header := { author := a2, turn := 5, digest := 12, units := [1], prev := none }

theorem siblings_ordered :
    let log := append (append [.seat a1 10, .seat a2 20] (.reject fa.key [1] 10))
      (.reject fb.key [1] 20)
    rejectedIn log fa = true ∧ rejectedIn log fb = true := by decide

/-- One device's applied record does not cover its sibling's frame at the same turn. -/
theorem sibling_uncovered : covers [fa] fb = false := by decide

/-- A sibling's key, one that carried `fa`'s refused push among them, takes back nothing of `fa`,
whatever digest it names. -/
theorem sibling_cannot_squat :
    let seats : List Entry := [.seat a1 10, .seat a2 20]
    append seats (.reject fa.key [1] 20) = seats ∧
      append seats (.reject { fa.key with digest := 99 } [1] 20) = seats := by decide

/-- A restore (sync/keys.yaml, Slot): `fa`'s device is succeeded by a new device, a new author
`a3`, which neither re-keys `a1`'s place nor signs `fa`'s `Rejected`; it appends `a1`'s device
`Remove`, which hides `fa` wherever no row decides it. Without that `Remove`, `fa` would show. -/
theorem restore_decides :
    let log := append (append [.seat a1 10] (.seat a3 30)) (.drop a1)
    append log (.seat a1 30) = log ∧ append log (.reject fa.key [1] 30) = log ∧
      ({ log := log, landed := [], held := [fa] } : Dev).shows fa 1 = false ∧
      ({ log := [.seat a1 10, .seat a3 30], landed := [], held := [fa] } : Dev).shows fa 1 =
        true := by decide

/-- A frame writing rows 1 and 2, its author's next after a rejected one: once the earlier frame's
`Rejected` is in the log the later one places, whether or not the device holds the earlier one;
without it the later one waits. -/
def g0 : Header := { author := a1, turn := 3, digest := 9, units := [1, 2], prev := none }
def g1 : Header := { author := a1, turn := 4, digest := 10, units := [1, 2], prev := some 3 }

theorem chain_released :
    ({ log := [.seat a1 10, .reject g0.key [1, 2] 10], landed := [], held := [g0, g1] } :
      Dev).shows g1 1 =
        true ∧
      ({ log := [.seat a1 10, .reject g0.key [1, 2] 10], landed := [], held := [g0, g1] } :
        Dev).shows g0 1 = false := by decide

theorem chain_unheld :
    ({ log := [.seat a1 10, .reject g0.key [1, 2] 10], landed := [], held := [g1] } :
      Dev).shows g1 1 =
      true := by decide

theorem chain_waits :
    ({ log := [], landed := [], held := [g1] } :
      Dev).shows g1 1 = false := by decide

/-- A fork: the device holds `g0'`, another digest of `g0`'s turn still waiting on its own
predecessor, and the log rejects `g0`. The `Rejected` of the other digest does not release the
chain past the held, undecided `g0'`, so `g1` waits. -/
def g0' : Header := { g0 with digest := 8, prev := some 2 }

theorem fork_waits :
    ({ log := [.seat a1 10, .reject g0.key [1, 2] 10], landed := [], held := [g0', g1] } :
      Dev).shows g1 1 = false := by decide

/-- A wrong `Rejected` of an applied frame writing two units: an offline device that landed neither
hides it at both, one that landed unit 1 shows it there and hides it at unit 2, and once both land
both units the two agree. -/
def wrong : List Entry := [.seat a1 10, .reject g0.key [1, 2] 10]

theorem wrong_split :
    let offline : Dev := { log := wrong, landed := [], held := [g0] }
    let online : Dev := { log := wrong, landed := [(1, [g0])], held := [g0] }
    let after : Dev := { log := wrong, landed := [(1, [g0]), (2, [g0])], held := [g0] }
    offline.shows g0 1 = false ∧ online.shows g0 1 = true ∧ online.shows g0 2 = false ∧
      after.shows g0 1 = true ∧ after.shows g0 2 = true := by decide

/-- **The reset beside a field with nothing to fold.** The deployment applies `g0` at unit 1, a
count's reset, and nothing of it at unit 2, a held field. The author's verdict lists unit 2: the
reset shows at a device that landed nothing and still shows once unit 1 lands it, and the field's
write goes. A verdict that lists both units hides the reset until unit 1 lands, a value no run
produced (`Law.lean`, `reset_add`). -/
theorem partly_applied :
    let told (us : List Nat) (landed : List (Nat × List Header)) : Dev :=
      { log := [.seat a1 10, .reject g0.key us 10], landed, held := [g0] }
    (told [2] []).shows g0 1 = true ∧ (told [2] []).shows g0 2 = false ∧
      (told [2] [(1, [g0])]).shows g0 1 = true ∧ (told [2] [(1, [g0])]).shows g0 2 = false ∧
      (told [1, 2] []).shows g0 1 = false ∧ (told [1, 2] [(1, [g0])]).shows g0 1 = true := by
  decide

/-! ## A hostile member changes nothing of another author's -/

/-- Whether an entry names author `a`: a seat at or removal of its place or device, or a `Rejected`
of one of its frames. -/
def Entry.about (e : Entry) (a : Author) : Bool :=
  match e with
  | .seat b _ => b = a
  | .drop b => b = a
  | .remove p => p = a.place
  | .reject k _ _ => k.author = a

/-- Two logs agree on author `a` when they seat the same keys at its place, seated it alike, name
the same of its turns, decide the same of its frames and end it alike. -/
structure Agree (l l' : List Entry) (a : Author) : Prop where
  seats : ∀ key, seated l' a key = seated l a key
  placed : placedIn l' a = placedIn l a
  names : ∀ t, named l' a t = named l a t
  decides : ∀ k : Key, k.author = a → rejectedKey l' k = rejectedKey l k
  takes : ∀ (k : Key) (u : Nat), k.author = a → takenKey l' k u = takenKey l k u
  gone : goneIn l' a = goneIn l a

theorem Agree.refl (l : List Entry) (a : Author) : Agree l l a :=
  ⟨fun _ => rfl, rfl, fun _ => rfl, fun _ _ => rfl, fun _ _ _ => rfl, rfl⟩

theorem Agree.symm {l l' : List Entry} {a : Author} (h : Agree l l' a) : Agree l' l a :=
  ⟨fun k => (h.seats k).symm, h.placed.symm, fun t => (h.names t).symm,
    fun k hk => (h.decides k hk).symm, fun k u hk => (h.takes k u hk).symm, h.gone.symm⟩

theorem Agree.trans {l l' l'' : List Entry} {a : Author} (h : Agree l l' a) (h' : Agree l' l'' a) :
    Agree l l'' a :=
  ⟨fun k => (h'.seats k).trans (h.seats k), h'.placed.trans h.placed,
    fun t => (h'.names t).trans (h.names t), fun k hk => (h'.decides k hk).trans (h.decides k hk),
    fun k u hk => (h'.takes k u hk).trans (h.takes k u hk),
    h'.gone.trans h.gone⟩

theorem Agree.snoc {l l' : List Entry} {a : Author} (h : Agree l l' a) (e : Entry) :
    Agree (l ++ [e]) (l' ++ [e]) a := by
  refine ⟨fun key => ?_, ?_, fun t => ?_, fun k hk => ?_, fun k u hk => ?_, ?_⟩
  · rw [seated_snoc, seated_snoc, h.seats]
  · rw [placed_snoc, placed_snoc, h.placed]
  · rw [named_snoc, named_snoc, h.names]
  · rw [rejectedKey_snoc, rejectedKey_snoc, h.decides k hk]
  · rw [takenKey_snoc, takenKey_snoc, h.takes k u hk]
  · rw [gone_snoc, gone_snoc, h.gone]

/-- An entry that names nothing of `a` changes nothing the log holds of `a`'s. -/
theorem aside_agree (l : List Entry) (e : Entry) (a : Author) (he : e.about a = false) :
    Agree l (l ++ [e]) a := by
  refine ⟨fun key => ?_, ?_, fun t => ?_, fun k hk => ?_, fun k u hk => ?_, ?_⟩
  · rw [seated_snoc]
    cases e with
    | seat b k =>
      have : b ≠ a := by simpa [Entry.about] using he
      simp [seatStep, this]
    | drop b =>
      have : b ≠ a := by simpa [Entry.about] using he
      simp [seatStep, this]
    | remove p =>
      have : p ≠ a.place := by simpa [Entry.about] using he
      simp [seatStep, this]
    | reject _ _ _ => rfl
  · rw [placed_snoc]
    cases e with
    | seat b k =>
      have : b ≠ a := by simpa [Entry.about] using he
      simp [Entry.seats, this]
    | _ => simp [Entry.seats]
  · rw [named_snoc]
    cases e with
    | reject k _ _ =>
      have : k.author ≠ a := by simpa [Entry.about] using he
      simp [Entry.names, this]
    | _ => simp [Entry.names]
  · rw [rejectedKey_snoc]
    cases e with
    | reject k' us _ =>
      have : k'.author ≠ a := by simpa [Entry.about] using he
      have hne : k' ≠ k := fun e => this (by rw [e]; exact hk)
      simp [Entry.decides, hne]
    | _ => simp [Entry.decides]
  · rw [takenKey_snoc]
    cases e with
    | reject k' us _ =>
      have : k'.author ≠ a := by simpa [Entry.about] using he
      have hne : k' ≠ k := fun e => this (by rw [e]; exact hk)
      simp [Entry.takes, hne]
    | _ => simp [Entry.takes]
  · rw [gone_snoc]
    cases e with
    | drop b =>
      have : b ≠ a := by simpa [Entry.about] using he
      simp [Entry.ends, this]
    | remove p =>
      have : p ≠ a.place := by simpa [Entry.about] using he
      simp [Entry.ends, this]
    | _ => simp [Entry.ends]

theorem aside_append (l : List Entry) (e : Entry) (a : Author) (he : e.about a = false) :
    Agree l (append l e) a := by
  rcases append_cases l e with h | ⟨h, _⟩
  · rw [h]; exact Agree.refl l a
  · rw [h]; exact aside_agree l e a he

theorem Agree.append_both {l l' : List Entry} {a : Author} (h : Agree l l' a) (e : Entry) :
    Agree (append l e) (append l' e) a := by
  by_cases ha : e.about a = false
  · exact ((aside_append l e a ha).symm.trans h).trans (aside_append l' e a ha)
  · have ha : e.about a = true := by simpa using ha
    have both : (append l e = l ++ [e] ∧ append l' e = l' ++ [e]) ∨
        (append l e = l ∧ append l' e = l') := by
      cases e with
      | seat b key =>
        have hb : b = a := by simpa [Entry.about] using ha
        by_cases c : placedIn l b = false
        · have c' : placedIn l' b = false := by rw [hb, h.placed, ← hb]; exact c
          exact Or.inl ⟨by simp [append, c], by simp [append, c']⟩
        · have c' : ¬ placedIn l' b = false := by rw [hb, h.placed, ← hb]; exact c
          exact Or.inr ⟨by simp only [append, ite_eq_right_iff]; exact fun g => absurd g c,
            by simp only [append, ite_eq_right_iff]; exact fun g => absurd g c'⟩
      | reject k us key =>
        have hka : k.author = a := by simpa [Entry.about] using ha
        have hc : seated l' k.author key = seated l k.author key := by rw [hka]; exact h.seats key
        by_cases c : seated l k.author key = true
        · exact Or.inl ⟨by simp [append, c], by simp [append, hc, c]⟩
        · exact Or.inr ⟨by simp [append, c], by simp [append, hc, c]⟩
      | drop b => exact Or.inl ⟨rfl, rfl⟩
      | remove p => exact Or.inl ⟨rfl, rfl⟩
    rcases both with ⟨e1, e2⟩ | ⟨e1, e2⟩
    · rw [e1, e2]; exact h.snoc e
    · rw [e1, e2]; exact h

/-- A `Rejected` signed by a key the logs do not seat at `a`'s place changes nothing of `a`'s. -/
theorem hostile_agree (l : List Entry) (a : Author) (k : Key) (us : List Nat) (key : Nat)
    (hs : seated l a key = false) : Agree l (append l (.reject k us key)) a := by
  rcases append_cases l (.reject k us key) with he | ⟨he, g⟩
  · rw [he]; exact Agree.refl l a
  · have hka : k.author ≠ a := fun e => by
      have := g k us key rfl
      rw [e, hs] at this
      cases this
    rw [he]; exact aside_agree l _ a (by simp [Entry.about, hka])

theorem unseated_append (l : List Entry) (e : Entry) (a : Author) (key : Nat)
    (hs : seated l a key = false) (he : e ≠ .seat a key) : seated (append l e) a key = false := by
  rcases append_cases l e with h | ⟨h, _⟩
  · rw [h]; exact hs
  · rw [h, seated_snoc, hs]
    cases e with
    | seat b k =>
      show (if b = a ∧ k = key then true else false) = false
      split
      · rename_i g; obtain ⟨rfl, rfl⟩ := g; exact absurd rfl he
      · rfl
    | drop b => show (if b = a then false else false) = false; split <;> rfl
    | remove p => show (if p = a.place then false else false) = false; split <;> rfl
    | reject _ _ _ => rfl

/-- What the log orders: an honest entry, or a hostile member's, any it can sign. -/
inductive Act where
  | honest (e : Entry)
  | hostile (e : Entry)

def Act.order (l : List Entry) : Act → List Entry
  | .honest e => append l e
  | .hostile e => append l e

def Act.honestly (l : List Entry) : Act → List Entry
  | .honest e => append l e
  | .hostile _ => l

/-- What a hostile member can sign against author `a`: a `Rejected` under one of its own keys, none
the logs seat at `a`'s place, or any entry naming nothing of `a`, its own account's log among them.
A seat at or removal of `a`'s device needs `a`'s account's log, and its account place's `Remove`
the audience's, which it does not hold. -/
def Signable (bad : Nat → Prop) (a : Author) (e : Entry) : Prop :=
  (∃ k us key, e = .reject k us key ∧ bad key) ∨ e.about a = false

/-- A hostile member whose keys are none the logs seat at `a`'s place, interleaving any entries it
can sign at any time, leaves the log agreeing on `a` with the log the honest entries alone order. -/
theorem hostile_agree_run (a : Author) (bad : Nat → Prop) (acts : List Act) :
    ∀ l l', Agree l l' a → (∀ key, bad key → seated l a key = false) →
      (∀ key, bad key → Act.honest (.seat a key) ∉ acts) →
      (∀ e, Act.hostile e ∈ acts → Signable bad a e) →
      Agree (acts.foldl Act.honestly l) (acts.foldl Act.order l') a := by
  induction acts with
  | nil => intro l l' h _ _ _; exact h
  | cons x acts ih =>
    intro l l' h hs hon hh
    cases x with
    | honest e =>
      refine ih (append l e) (append l' e) (h.append_both e) ?_ ?_ ?_
      · intro key hb
        refine unseated_append _ _ _ _ (hs key hb) ?_
        intro he; subst he; exact hon key hb (by simp)
      · intro key hb hm; exact hon key hb (by simp [hm])
      · intro e' hm; exact hh e' (by simp [hm])
    | hostile e =>
      have h2 : Agree l' (append l' e) a := by
        rcases hh e (by simp) with ⟨k, us, key, rfl, hb⟩ | ho
        · exact hostile_agree l' a k us key (by rw [h.seats]; exact hs key hb)
        · exact aside_append l' e a ho
      refine ih l (append l' e) (h.trans h2) hs ?_ ?_
      · intro key' hb' hm; exact hon key' hb' (by simp [hm])
      · intro e' hm; exact hh e' (by simp [hm])

theorem all_ext {α : Type} (l : List α) (p q : α → Bool) (h : ∀ x ∈ l, p x = q x) :
    l.all p = l.all q := by
  induction l with
  | nil => rfl
  | cons x l ih => simp [List.all_cons, h x (by simp), ih (fun y hy => h y (by simp [hy]))]

theorem released_agree (d : Dev) (l' : List Entry) (a : Author) (h : Agree d.log l' a) (n : Nat)
    (t : Nat) : ({ d with log := l' } : Dev).released n a t = d.released n a t := by
  induction n generalizing t with
  | zero => rfl
  | succ n ih =>
    have hd : ∀ g : Header, g.author = a →
        g.units.all (({ d with log := l' } : Dev).decided g) = g.units.all (d.decided g) := by
      intro g hg
      refine all_ext _ _ _ fun u _ => ?_
      have hr : takenKey l' g.key u = takenKey d.log g.key u := h.takes g.key u hg
      have hm : goneIn l' g.author = goneIn d.log g.author := by rw [hg]; exact h.gone
      simp only [Dev.decided, withdrawnIn, hr, hm]; rfl
    have hall : ∀ g ∈ d.held, decide (g.author = a ∧ g.turn = t →
        (g.units.all (({ d with log := l' } : Dev).decided g) || match g.prev with
          | none => true
          | some p => ({ d with log := l' } : Dev).released n a p) = true) =
        decide (g.author = a ∧ g.turn = t →
          (g.units.all (d.decided g) || match g.prev with
            | none => true
            | some p => d.released n a p) = true) := by
      intro g _
      by_cases hg : g.author = a
      · rw [hd g hg]
        cases g.prev with
        | none => rfl
        | some p => simp only [ih p]
      · simp [hg]
    simp only [Dev.released]
    rw [h.names t, h.gone, all_ext _ _ _ hall]

/-- A device whose log agrees on a frame's author shows that frame as one whose log is the other. -/
theorem shows_agree (d : Dev) (l' : List Entry) (f : Header) (h : Agree d.log l' f.author) :
    ({ d with log := l' } : Dev).shows f = d.shows f := by
  funext u
  have hw : ({ d with log := l' } : Dev).waits f = d.waits f := by
    unfold Dev.waits
    cases f.prev with
    | none => rfl
    | some p => simp [released_agree d l' f.author h]
  have hr : withdrawnIn l' f u = withdrawnIn d.log f u := h.takes f.key u rfl
  have hrow : ({ d with log := l' } : Dev).row f u = d.row f u := rfl
  unfold Dev.shows
  rw [hrow, hw]
  simp only [hr, h.gone]

/-- Two devices that agree on a frame's author and landed a unit where the frame is settled show it
there alike. -/
theorem settled_agree (d e : Dev) (A : List Header) (f : Header) (u : Nat)
    (hd : (∀ p ∈ d.landed, p.1 = u → p.2 = A) ∧ (u, A) ∈ d.landed)
    (he : (∀ p ∈ e.landed, p.1 = u → p.2 = A) ∧ (u, A) ∈ e.landed)
    (h : Agree d.log e.log f.author) (hs : settled A d.log f u) :
    d.shows f u = e.shows f u := by
  have hs' : settled A e.log f u := by
    have hw : withdrawnIn e.log f u = withdrawnIn d.log f u := h.takes f.key u rfl
    simp only [settled, hw, h.gone]
    exact hs
  rw [settled_shows d A f u hd.1 hd.2 hs, settled_shows e A f u he.1 he.2 hs']

/-! ## The order verdicts are heard in decides nothing -/

/-- A verdict as a link brings it: the frame it names, the units it lists and the key that signed. -/
abbrev Verdict := Key × List Nat × Nat

def Verdict.entry (v : Verdict) : Entry := .reject v.1 v.2.1 v.2.2

/-- A device that hears `vs`, in that order. -/
def heard (log : List Entry) (vs : List Verdict) : List Entry :=
  vs.foldl (fun l v => append l v.entry) log

theorem heard_eq (vs : List Verdict) : ∀ log, heard log vs =
    log ++ (vs.filter fun v => seated log v.1.author v.2.2).map Verdict.entry := by
  induction vs with
  | nil => intro log; simp [heard]
  | cons v vs ih =>
    intro log
    have hsame : ∀ w : Verdict, seated (append log v.entry) w.1.author w.2.2 =
        seated log w.1.author w.2.2 := by
      intro w
      rcases append_cases log v.entry with h | ⟨h, _⟩
      · rw [h]
      · rw [h, seated_snoc]; rfl
    show heard (append log v.entry) vs = _
    rw [ih]
    simp only [hsame]
    by_cases g : seated log v.1.author v.2.2 = true
    · simp [append, Verdict.entry, g]
    · simp [append, Verdict.entry, g]

theorem any_mem {α : Type} (l l' : List α) (q : α → Bool) (h : ∀ x, x ∈ l ↔ x ∈ l') :
    l'.any q = l.any q := by
  rw [Bool.eq_iff_iff]; simp only [List.any_eq_true]
  exact ⟨fun ⟨x, hx, hq⟩ => ⟨x, (h x).mpr hx, hq⟩, fun ⟨x, hx, hq⟩ => ⟨x, (h x).mp hx, hq⟩⟩

theorem heard_seated (vs : List Verdict) : ∀ (log : List Entry) (a : Author) (key : Nat),
    seated (heard log vs) a key = seated log a key := by
  induction vs with
  | nil => intro log a key; rfl
  | cons v vs ih =>
    intro log a key
    show seated (heard (append log v.entry) vs) a key = _
    rw [ih]
    rcases append_cases log v.entry with h | ⟨h, _⟩
    · rw [h]
    · rw [h, seated_snoc]; rfl

/-- **Order decides nothing.** Two devices that heard the same verdicts over the same logs, in any
order and each any number of times, agree on every author. -/
theorem any_order (log : List Entry) (vs vs' : List Verdict) (h : ∀ v, v ∈ vs ↔ v ∈ vs')
    (a : Author) : Agree (heard log vs) (heard log vs') a := by
  have hm : ∀ e, e ∈ heard log vs ↔ e ∈ heard log vs' := by
    intro e
    simp only [heard_eq, List.mem_append, List.mem_map, List.mem_filter, h]
  refine ⟨fun key => by rw [heard_seated, heard_seated], any_mem _ _ _ hm, ?_, ?_, ?_,
    any_mem _ _ _ hm⟩
  · intro t; exact any_mem _ _ _ hm
  · intro k _; exact any_mem _ _ _ hm
  · intro k u _; exact any_mem _ _ _ hm

/-- Two devices alike but for the order they heard the same verdicts in show every frame alike. -/
theorem union_shows (d : Dev) (log : List Entry) (vs vs' : List Verdict)
    (h : ∀ v, v ∈ vs ↔ v ∈ vs') (f : Header) :
    ({ d with log := heard log vs' } : Dev).shows f =
      ({ d with log := heard log vs } : Dev).shows f :=
  shows_agree { d with log := heard log vs } (heard log vs') f (any_order log vs vs' h _)

/-- A verdict every unit of which the log already withdrew changes nothing. -/
theorem spare_agree (l : List Entry) (v : Verdict) (a : Author) (hn : v.2.1 ≠ [])
    (ht : v.1.author = a → ∀ u ∈ v.2.1, takenKey l v.1 u = true) :
    Agree l (append l v.entry) a := by
  obtain ⟨k, us, key⟩ := v
  by_cases hk : k.author = a
  · have ht : ∀ u ∈ us, takenKey l k u = true := ht hk
    obtain ⟨w, hw⟩ := List.exists_mem_of_ne_nil us hn
    have hd : rejectedKey l k = true := by
      have := ht w hw
      simp only [takenKey, rejectedKey, List.any_eq_true] at this ⊢
      obtain ⟨e, he, hq⟩ := this
      refine ⟨e, he, ?_⟩
      cases e <;> simp_all [Entry.takes, Entry.decides]
    have hm : named l k.author k.turn = true := by
      simp only [rejectedKey, named, List.any_eq_true] at hd ⊢
      obtain ⟨e, he, hq⟩ := hd
      refine ⟨e, he, ?_⟩
      cases e <;> simp_all [Entry.names, Entry.decides]
    rcases append_cases l (.reject k us key) with h | ⟨h, _⟩
    · show Agree l (append l (.reject k us key)) a
      rw [h]; exact Agree.refl l a
    · show Agree l (append l (.reject k us key)) a
      rw [h]
      refine ⟨fun key' => by rw [seated_snoc]; rfl, by rw [placed_snoc]; simp [Entry.seats],
        fun t => ?_, fun k' _ => ?_, fun k' u _ => ?_, by rw [gone_snoc]; simp [Entry.ends]⟩
      · rw [named_snoc]
        by_cases g : k.author = a ∧ k.turn = t
        · rw [← g.1, ← g.2, hm]; rfl
        · simp [Entry.names, g]
      · rw [rejectedKey_snoc]
        by_cases g : k = k'
        · rw [← g, hd]; rfl
        · simp [Entry.decides, g]
      · rw [takenKey_snoc]
        by_cases g : k = k' ∧ u ∈ us
        · rw [← g.1, ht u g.2]; rfl
        · simp only [Entry.takes, g, decide_false, Bool.or_false]
  · exact aside_append l _ a (by simp [Verdict.entry, Entry.about, hk])

/-- What a device keeps of a verdict: it takes one only if it adds a unit. -/
def keep (l : List Entry) (v : Verdict) : List Entry :=
  if v.2.1.all (takenKey l v.1) then l else append l v.entry

/-- A device that keeps only the verdicts that add a unit agrees with one that keeps them all. -/
theorem kept_same (vs : List Verdict) (hn : ∀ v ∈ vs, v.2.1 ≠ []) (a : Author) :
    ∀ l l', Agree l l' a → Agree (vs.foldl keep l) (heard l' vs) a := by
  induction vs with
  | nil => intro l l' h; exact h
  | cons v vs ih =>
    intro l l' h
    refine ih (fun w hw => hn w (by simp [hw])) (keep l v) (append l' v.entry) ?_
    unfold keep
    split
    · rename_i ha
      refine h.trans (spare_agree l' v a (hn v (by simp)) fun hp u hu => ?_)
      rw [h.takes v.1 u hp]; exact List.all_eq_true.mp ha u hu
    · exact h.append_both v.entry

/-- Two devices that heard the same verdicts in any order, each keeping only one that adds a unit,
show every frame alike. -/
theorem kept_shows (d : Dev) (log : List Entry) (vs vs' : List Verdict)
    (hn : ∀ v ∈ vs, v.2.1 ≠ []) (h : ∀ v, v ∈ vs ↔ v ∈ vs') (f : Header) :
    ({ d with log := vs'.foldl keep log } : Dev).shows f =
      ({ d with log := vs.foldl keep log } : Dev).shows f := by
  have hn' : ∀ v ∈ vs', v.2.1 ≠ [] := fun v hv => hn v ((h v).mpr hv)
  have one := kept_same vs hn f.author log log (Agree.refl _ _)
  have two := kept_same vs' hn' f.author log log (Agree.refl _ _)
  exact shows_agree { d with log := vs.foldl keep log } _ f
    ((one.trans (any_order log vs vs' h _)).trans two.symm)

/-- Once the log holds a frame's author's departure, the frame shows as the landed rows alone decide
it, whatever verdicts and removals the log holds and in whatever order. -/
theorem gone_landed (d : Dev) (l : List Entry) (f : Header) (hg : goneIn l f.author = true) :
    ({ d with log := l } : Dev).shows f = fun u => (d.row f u).getD false := by
  funext u
  have hr : ({ d with log := l } : Dev).row f u = d.row f u := rfl
  unfold Dev.shows
  rw [hr]
  cases d.row f u <;> simp [hg]

/-- A device's author in its account's own scope (sync/peers.yaml, Scope): its place in the account's
log, where every device is alone at its place. It assumes what the log keeps: an entry seats at most
one device, and a place is never seated twice, a device added again taking a new one. -/
def inAccount (place : Nat) : Author := ⟨place, 1⟩

/-- **One rule in every scope.** Once an account's log removes the device at `p`, its frames in the
account's own scope show as the landed rows alone decide them, as they do in a room, and no other
device's frames move. -/
theorem account_gone (d : Dev) (p : Nat) :
    (∀ f : Header, f.author = inAccount p →
      ({ d with log := append d.log (.drop (inAccount p)) } : Dev).shows f =
        fun u => (d.row f u).getD false) ∧
      ∀ q, q ≠ p → goneIn (append d.log (.drop (inAccount p))) (inAccount q) =
        goneIn d.log (inAccount q) := by
  refine ⟨fun f hf => gone_landed d _ f ?_, fun q hq => ?_⟩
  · rw [hf]; simp only [append, gone_snoc, Entry.ends]; simp
  · simp only [append, gone_snoc, Entry.ends, inAccount]
    simp [Ne.symm hq]

/-- A device that reads the author's `Remove` before a verdict on its frame shows the frame as one
that reads it after, though the first holds no key to check the verdict by. -/
theorem remove_either (d : Dev) (log : List Entry) (f : Header) (us : List Nat) (key : Nat) :
    ({ d with log := append (append log (.drop f.author)) (.reject f.key us key) } : Dev).shows f =
      ({ d with log := append (append log (.reject f.key us key)) (.drop f.author) } :
        Dev).shows f := by
  have dropped : ∀ l, goneIn (append l (.drop f.author)) f.author = true := by
    intro l; simp only [append, gone_snoc, Entry.ends]; simp
  rw [gone_landed _ _ _ (dropped _), gone_landed]
  rcases append_cases (append log (.drop f.author)) (.reject f.key us key) with h | ⟨h, _⟩
  · rw [h]; exact dropped log
  · rw [h, gone_snoc, dropped log]; rfl

/-- Two verdicts of one frame that list different units take back both, in either order. -/
theorem two_lists :
    let one : Verdict := (g0.key, [1], 10)
    let two : Verdict := (g0.key, [2], 10)
    let shows (vs : List Verdict) (u : Nat) :=
      ({ log := vs.foldl keep [.seat a1 10], landed := [], held := [g0] } : Dev).shows g0 u
    shows [one] 2 = true ∧ shows [one, two] 1 = false ∧ shows [one, two] 2 = false ∧
      shows [two, one] 1 = false ∧ shows [two, one] 2 = false := by decide

/-- A hostile member's entries, at any time, change nothing another author's frames show on any
device. -/
theorem hostile_shows (d : Dev) (f : Header) (bad : Nat → Prop) (acts : List Act) (l : List Entry)
    (hs : ∀ key, bad key → seated l f.author key = false)
    (hon : ∀ key, bad key → Act.honest (.seat f.author key) ∉ acts)
    (hh : ∀ e, Act.hostile e ∈ acts → Signable bad f.author e)
    (hd : d.log = acts.foldl Act.honestly l) :
    ({ d with log := acts.foldl Act.order l } : Dev).shows f = d.shows f := by
  have := hostile_agree_run f.author bad acts l l (Agree.refl l f.author) hs hon hh
  rw [← hd] at this
  exact shows_agree d _ f this

/-! ## The owed verdict is derived from the log -/

/-- Whether kept call `f` is owed a verdict: the device keeps `f`'s refused call, the verdicts it
holds do not list every unit of `f`, and `f`'s author has not departed. Derived from the kept calls
and the log, never stored beside them. -/
def owed (kept : List Header) (log : List Entry) (f : Header) : Bool :=
  decide (f ∈ kept) && !whollyIn log f && !goneIn log f.author

theorem gone_mono (l : List Entry) (e : Entry) (a : Author) (h : goneIn l a = true) :
    goneIn (append l e) a = true := by
  rcases append_cases l e with he | ⟨he, _⟩
  · rw [he]; exact h
  · rw [he, gone_snoc, h]; rfl

theorem wholly_mono (l : List Entry) (e : Entry) (f : Header) (h : whollyIn l f = true) :
    whollyIn (append l e) f = true := by
  simp only [whollyIn, List.all_eq_true] at h ⊢
  exact fun u hu => withdrawn_kept l e f u (h u hu)

/-- Every log entry can only move a kept call from owed to not owed, never back. -/
theorem owed_append (kept : List Header) (log : List Entry) (e : Entry) (f : Header)
    (h : owed kept (append log e) f = true) : owed kept log f = true := by
  cases hw : whollyIn log f
  · cases hg : goneIn log f.author
    · simp_all [owed]
    · simp [owed, gone_mono log e f.author hg] at h
  · simp [owed, wholly_mono log e f hw] at h

/-- What reaches the device: a refusal, whose call it keeps, a log entry, its author's own order
of a `Rejected` and every device's or account's `Remove` among them, or the audience row's delete,
which deletes its keyring whole (sync/keys.yaml, Gone), in any order. -/
inductive Arrival where
  | refuse (f : Header)
  | entry (e : Entry)
  | gone

/-- The device's side: the refused calls it keeps, with their Held headers, the log it read, and
whether the audience's row stands. Nothing beside them says what is owed. -/
structure Side where
  kept : List Header
  log : List Entry
  stands : Bool := true

def Side.take (s : Side) : Arrival → Side
  | .refuse f => { s with kept := s.kept ++ [f] }
  | .entry e => { s with log := append s.log e }
  | .gone => { s with stands := false }

/-- Whether the device owes kept call `f` its `Rejected`: the audience's row stands and the log
owes it. Once the row is gone no end can show `f`'s frame, for the room closes with it. -/
def Side.owed (s : Side) (f : Header) : Bool := s.stands && Rejected.owed s.kept s.log f

def Side.run (s : Side) : List Arrival → Side
  | [] => s
  | a :: as => (s.take a).run as

/-- No arrival drops a kept call: its `rejected` revision stays, however its debt ends. -/
theorem kept_take (s : Side) (a : Arrival) (f : Header) (hf : f ∈ s.kept) :
    f ∈ (s.take a).kept := by
  cases a <;> simp [Side.take, hf]

/-- An arrival, a refusal, any log entry or the row's delete, never makes a kept call owed again. -/
theorem owed_take (s : Side) (a : Arrival) (f : Header) (hf : f ∈ s.kept)
    (h : (s.take a).owed f = true) : s.owed f = true := by
  cases a with
  | refuse g => simp_all [Side.take, Side.owed, owed]
  | entry e =>
    simp only [Side.take, Side.owed, Bool.and_eq_true] at h ⊢
    exact ⟨h.1, owed_append s.kept s.log e f h.2⟩
  | gone => simp [Side.take, Side.owed] at h

/-- Once a kept call is owed nothing, no interleaving of refusals, log entries and the row's delete
owes it again. -/
theorem owed_never_returns (f : Header) (as : List Arrival) :
    ∀ s : Side, f ∈ s.kept → s.owed f = false → (s.run as).owed f = false := by
  induction as with
  | nil => intro s _ h; exact h
  | cons a as ih =>
    intro s hf h
    refine ih (s.take a) (kept_take s a f hf) ?_
    cases hx : (s.take a).owed f
    · rfl
    · rw [owed_take s a f hf hx] at h; cases h

/-- The audience row's delete ends every debt of its room. -/
theorem row_gone_ends (s : Side) (f : Header) : (s.take .gone).owed f = false := by
  simp [Side.take, Side.owed]

/-- A log that ends the author, its device's `Remove` or its account place's, owes none of its
calls. -/
theorem gone_ends (kept : List Header) (log : List Entry) (f : Header)
    (hg : goneIn log f.author = true) : owed kept log f = false := by
  simp [owed, hg]

/-- A refusal that lands after its author's departure is kept and owed nothing. -/
theorem late_refusal (s : Side) (f : Header) (hg : goneIn s.log f.author = true) :
    f ∈ (s.take (.refuse f)).kept ∧ owed (s.take (.refuse f)).kept (s.take (.refuse f)).log f =
      false := by
  simp [Side.take, owed, hg]

/-- A verdict that lists every unit of `f`, signed by the key seated at its author's place, ends
the debt of `f`. -/
theorem order_ends (s : Side) (f : Header) (us : List Nat) (key : Nat)
    (hs : seated s.log f.author key = true) (hu : ∀ u ∈ f.units, u ∈ us) :
    (s.take (.entry (.reject f.key us key))).owed f = false := by
  have hw : whollyIn (append s.log (.reject f.key us key)) f = true := by
    have he : append s.log (.reject f.key us key) = s.log ++ [.reject f.key us key] := by
      simp [append, Header.key, hs]
    rw [he]
    simp only [whollyIn, withdrawnIn, List.all_eq_true]
    intro u hm
    rw [takenKey_snoc]; simp [Entry.takes, hu u hm]
  simp [Side.take, Side.owed, owed, hw]

/-- No debt ends without a decision: a kept call owed nothing has its audience row gone, every unit
withdrawn, or its author departed. -/
theorem unowed_decided (s : Side) (f : Header) (hf : f ∈ s.kept) (ho : s.owed f = false) :
    s.stands = false ∨ whollyIn s.log f = true ∨ goneIn s.log f.author = true := by
  cases hs : s.stands <;> cases hr : whollyIn s.log f <;> cases hg : goneIn s.log f.author <;>
    simp_all [Side.owed, owed]

/-- Two logs that agree on a call's author owe it alike. -/
theorem owed_agree (kept : List Header) (l l' : List Entry) (f : Header)
    (h : Agree l l' f.author) : owed kept l' f = owed kept l f := by
  have hw : whollyIn l' f = whollyIn l f := all_ext _ _ _ fun u _ => h.takes f.key u rfl
  simp only [owed, hw, h.gone]

/-- A hostile member's entries, at any time, end no other author's debt: its calls are
owed over the log with them as over the log without. -/
theorem hostile_debt (kept : List Header) (f : Header) (bad : Nat → Prop) (acts : List Act)
    (l : List Entry) (hs : ∀ key, bad key → seated l f.author key = false)
    (hon : ∀ key, bad key → Act.honest (.seat f.author key) ∉ acts)
    (hh : ∀ e, Act.hostile e ∈ acts → Signable bad f.author e) :
    owed kept (acts.foldl Act.order l) f = owed kept (acts.foldl Act.honestly l) f :=
  owed_agree kept _ _ f (hostile_agree_run f.author bad acts l l (Agree.refl l f.author) hs hon hh)

/-- Round 1's history: the author's device is removed before its order is appended. Nothing is
owed. -/
theorem unseated_first : owed [fa] [.seat a1 10, .drop a1] fa = false := by decide

/-- A sibling's key, on `fa` or on another digest of its turn, leaves `fa` owed, and its author's own
verdict then ends the debt. -/
theorem squat_fails :
    let seats : List Entry := [.seat a1 10, .seat a2 20]
    let log := append (append seats (.reject fa.key [1] 20))
      (.reject { fa.key with digest := 99 } [1] 20)
    owed [fa] log fa = true ∧ owed [fa] (append log (.reject fa.key [1] 10)) fa = false := by decide

/-- A verdict of some of a frame's units leaves the rest owed. -/
theorem part_owed :
    let part := append [.seat a1 10] (.reject g0.key [1] 10)
    owed [g0] part g0 = true ∧ owed [g0] (append part (.reject g0.key [1, 2] 10)) g0 = false := by
  decide

/-- Round 3's history: a restore, the new author `a3` removing its predecessor's device. Nothing is
owed. -/
theorem restore_ends :
    owed [fa] (append (append [.seat a1 10] (.seat a3 30)) (.drop a1)) fa = false := by decide

/-- Round 4's history: a forked device removed by its account's other device (sync/keys.yaml,
Leave), whose record's refusal lands after (sync/keys.yaml, Slot). The call is kept and owed
nothing, and no arrival after owes it. -/
theorem refusal_after_drop :
    let s : Side := { kept := [], log := [.seat a1 10, .seat a2 20, .drop a1] }
    (s.take (.refuse fa)).kept = [fa] ∧
      owed (s.take (.refuse fa)).kept (s.take (.refuse fa)).log fa = false := by decide

/-! ## An applied record whose run left a row out

The author's run inserted a row the deployment's run did not. The answer names each insert the run
made (sync/remote.yaml, Settled), so the author alone learns the units of its frame that no landing
will ever mark, and signs a `Rejected` of those units. The settlement keeps what is owed in its own
commit and the signing is a later one, so the device can stop on either side of it. -/

/-- What the author's store keeps of its own frame's answer: none yet, the units it owes a verdict
of, or an answer with nothing owed. -/
inductive Kept where
  | unsettled
  | owes (units : List Nat)
  | heard
deriving DecidableEq, Repr

/-- The units of `f` the deployment's run did not make. -/
def unmade (f : Header) (made : List Nat) : List Nat := f.units.filter fun u => u ∉ made

/-- The author's store and one peer. `log` and `kept` are durable; `queued`, the verdicts signed and
not yet sent, is memory. -/
structure Pair where
  kept : Kept
  log : List Entry
  queued : List Entry
  peer : List Entry

/-- What happens, in any order: the deployment's answer is settled, the owed verdict signed, what is
queued sent, the author stops and opens again, or the two link again and the author sends the
verdicts its store holds of `f` (sync/peers.yaml, Kept). -/
inductive Event where
  | settle
  | sign
  | send
  | crash
  | hello
deriving DecidableEq, Repr

def hear (log : List Entry) (es : List Entry) : List Entry := es.foldl append log

def Pair.step (f : Header) (made : List Nat) (key : Nat) (w : Pair) : Event → Pair
  | .settle => match w.kept with
    | .unsettled => { w with kept := if unmade f made = [] then .heard else .owes (unmade f made) }
    | _ => w
  | .sign => match w.kept with
    | .owes us => { w with
        kept := .heard, log := append w.log (.reject f.key us key),
        queued := w.queued ++ [.reject f.key us key] }
    | _ => w
  | .send => { w with peer := hear w.peer w.queued, queued := [] }
  | .crash => { w with queued := [] }
  | .hello => { w with peer := hear w.peer (w.log.filter (·.decides f.key)) }

def Pair.run (f : Header) (made : List Nat) (key : Nat) (w : Pair) (es : List Event) : Pair :=
  es.foldl (Pair.step f made key) w

/-- What a device that landed nothing shows of `f` over `log`. -/
def view (f : Header) (log : List Entry) (u : Nat) : Bool :=
  ({ log, landed := [], held := [f] } : Dev).shows f u

/-- What the author shows: the units it owes go with the settlement, before it signs. -/
def Pair.author (f : Header) (w : Pair) (u : Nat) : Bool :=
  (match w.kept with
    | .owes us => decide (u ∉ us)
    | _ => true) && view f w.log u

theorem view_eq (f : Header) (log : List Entry) (u : Nat) (hp : f.prev = none)
    (hg : goneIn log f.author = false) : view f log u = !withdrawnIn log f u := by
  simp [view, Dev.shows, Dev.row, Dev.waits, hp, hg]

/-- A log that seats the author's key, holds no departure of it, and decides `f` only by the
verdict of exactly the units the run left out. -/
structure Exact (f : Header) (made : List Nat) (key : Nat) (log : List Entry) : Prop where
  seated : seated log f.author key = true
  stays : goneIn log f.author = false
  only : ∀ e ∈ log, e.decides f.key = true → e = .reject f.key (unmade f made) key

theorem Exact.withdrawn {f : Header} {made : List Nat} {key : Nat} {log : List Entry}
    (h : Exact f made key log) (u : Nat) :
    withdrawnIn log f u = (rejectedIn log f && decide (u ∈ unmade f made)) := by
  rw [Bool.eq_iff_iff]
  simp only [withdrawnIn, takenKey, rejectedIn, rejectedKey, List.any_eq_true, Bool.and_eq_true,
    decide_eq_true_eq]
  constructor
  · rintro ⟨e, he, ht⟩
    have hd : e.decides f.key = true := by
      cases e <;> simp_all [Entry.takes, Entry.decides]
    have := h.only e he hd
    subst this
    exact ⟨⟨_, he, hd⟩, by simpa [Entry.takes] using ht⟩
  · rintro ⟨⟨e, he, hd⟩, hu⟩
    have := h.only e he hd
    subst this
    exact ⟨_, he, by simp [Entry.takes, hu]⟩

theorem Exact.take {f : Header} {made : List Nat} {key : Nat} {log : List Entry}
    (h : Exact f made key log) : Exact f made key (append log (.reject f.key (unmade f made) key)) ∧
      rejectedIn (append log (.reject f.key (unmade f made) key)) f = true := by
  have hs : Rejected.seated log f.key.author key = true := h.seated
  have he : append log (.reject f.key (unmade f made) key) =
      log ++ [.reject f.key (unmade f made) key] := by simp [append, hs]
  rw [he]
  refine ⟨⟨?_, ?_, ?_⟩, ?_⟩
  · rw [seated_snoc]; exact h.seated
  · rw [gone_snoc, h.stays]; rfl
  · intro e hm hd
    rcases List.mem_append.mp hm with hm | hm
    · exact h.only e hm hd
    · simpa using hm
  · simp [rejectedIn, rejectedKey_snoc, Entry.decides]

theorem Exact.hear {f : Header} {made : List Nat} {key : Nat} (es : List Entry)
    (hq : ∀ e ∈ es, e = .reject f.key (unmade f made) key) : ∀ {log : List Entry},
    Exact f made key log → Exact f made key (hear log es) ∧
      rejectedIn (Rejected.hear log es) f = (rejectedIn log f || !es.isEmpty) := by
  induction es with
  | nil => intro log h; exact ⟨h, by simp [Rejected.hear]⟩
  | cons e es ih =>
    intro log h
    have := hq e (by simp)
    subst this
    obtain ⟨h1, h2⟩ := ih (fun e he => hq e (by simp [he])) h.take.1
    exact ⟨h1, by simpa [Rejected.hear, h.take.2] using h2⟩

/-- What holds at every point of every history: neither log decides `f` but by the exact verdict,
nothing is signed before the answer is settled, and an answer with nothing owed is signed wherever
the run left a unit out. -/
structure Sound (f : Header) (made : List Nat) (key : Nat) (w : Pair) : Prop where
  log : Exact f made key w.log
  peer : Exact f made key w.peer
  queued : ∀ e ∈ w.queued, e = .reject f.key (unmade f made) key
  owes : ∀ us, w.kept = .owes us → us = unmade f made
  unsigned : w.kept ≠ .heard → rejectedIn w.log f = false ∧ w.queued = [] ∧
    rejectedIn w.peer f = false
  signed : w.kept = .heard → unmade f made ≠ [] → rejectedIn w.log f = true

theorem Sound.step {f : Header} {made : List Nat} {key : Nat} {w : Pair}
    (h : Sound f made key w) (e : Event) : Sound f made key (w.step f made key e) := by
  obtain ⟨hl, hp, hq, ho, hu, hs⟩ := h
  cases e with
  | settle =>
    cases hk : w.kept with
    | unsettled =>
      by_cases hn : unmade f made = []
      · simp only [Pair.step, hk, hn, ite_true]
        exact ⟨hl, hp, hq, fun _ h => (by cases h), fun h => absurd rfl h, fun _ h => absurd hn h⟩
      · simp only [Pair.step, hk, hn, ite_false]
        exact ⟨hl, hp, hq, fun _ h => (by cases h; rfl), fun _ => hu (by simp [hk]),
          fun h => by cases h⟩
    | owes us => simp only [Pair.step, hk]; exact ⟨hl, hp, hq, ho, hu, hs⟩
    | heard => simp only [Pair.step, hk]; exact ⟨hl, hp, hq, ho, hu, hs⟩
  | sign =>
    cases hk : w.kept with
    | unsettled => simp only [Pair.step, hk]; exact ⟨hl, hp, hq, ho, hu, hs⟩
    | heard => simp only [Pair.step, hk]; exact ⟨hl, hp, hq, ho, hu, hs⟩
    | owes us =>
      have := ho us hk
      subst this
      simp only [Pair.step, hk]
      refine ⟨hl.take.1, hp, ?_, fun _ h => (by cases h), fun h => absurd rfl h,
        fun _ _ => hl.take.2⟩
      intro e he
      rcases List.mem_append.mp he with he | he
      · exact hq e he
      · simpa using he
  | send =>
    obtain ⟨h1, h2⟩ := Exact.hear w.queued hq hp
    refine ⟨hl, h1, by simp [Pair.step], ho, fun hk => ?_, hs⟩
    obtain ⟨a, b, c⟩ := hu hk
    exact ⟨a, rfl, by simp only [Pair.step]; rw [h2, c, b]; rfl⟩
  | crash =>
    refine ⟨hl, hp, by simp [Pair.step], ho, fun hk => ?_, hs⟩
    obtain ⟨a, _, c⟩ := hu hk
    exact ⟨a, rfl, c⟩
  | hello =>
    have hf : ∀ e ∈ w.log.filter (·.decides f.key), e = .reject f.key (unmade f made) key := by
      intro e he
      obtain ⟨hm, hd⟩ := List.mem_filter.mp he
      exact hl.only e hm hd
    obtain ⟨h1, h2⟩ := Exact.hear _ hf hp
    refine ⟨hl, h1, hq, ho, fun hk => ?_, hs⟩
    obtain ⟨a, b, c⟩ := hu hk
    refine ⟨a, b, ?_⟩
    have : w.log.filter (·.decides f.key) = [] := by
      rw [List.filter_eq_nil_iff]
      intro e he hd
      simp only [rejectedIn, rejectedKey, List.any_eq_false] at a
      exact a e he hd
    simp only [Pair.step]; rw [h2, c, this]; rfl

theorem Sound.run {f : Header} {made : List Nat} {key : Nat} (es : List Event) :
    ∀ {w : Pair}, Sound f made key w → Sound f made key (w.run f made key es) := by
  induction es with
  | nil => intro w h; exact h
  | cons e es ih => intro w h; exact ih (h.step e)

/-- The pair before the answer: both hold `f`, neither a verdict of it, over logs that seat its
author. -/
def before (log peer : List Entry) : Pair := { kept := .unsettled, log, queued := [], peer }

/-- A log that seats the author, holds no departure of it and no verdict of `f`. -/
structure Fresh (f : Header) (key : Nat) (log : List Entry) : Prop where
  seated : seated log f.author key = true
  stays : goneIn log f.author = false
  undecided : rejectedIn log f = false

theorem Fresh.exact {f : Header} {key : Nat} {log : List Entry} (h : Fresh f key log)
    (made : List Nat) : Exact f made key log := by
  refine ⟨h.seated, h.stays, fun e he hd => ?_⟩
  have := h.undecided
  simp only [rejectedIn, rejectedKey, List.any_eq_false] at this
  exact absurd hd (this e he)

theorem before_sound {f : Header} {key : Nat} {log peer : List Entry} (made : List Nat)
    (hl : Fresh f key log) (hp : Fresh f key peer) : Sound f made key (before log peer) :=
  ⟨hl.exact made, hp.exact made, by simp [before], fun _ h => (by cases h),
    fun _ => ⟨hl.undecided, rfl, hp.undecided⟩, fun h => by cases h⟩

/-- **The author signs what the run left out, and no more.** At every point of every history, a
verdict of `f` either end holds lists exactly the units the run did not make, and until the answer
is settled there is none: no unit the deployment made is ever taken back. -/
theorem unmade_exact (f : Header) (made : List Nat) (key : Nat) (log peer : List Entry)
    (hl : Fresh f key log) (hp : Fresh f key peer) (es : List Event) (e : Entry)
    (he : e ∈ ((before log peer).run f made key es).log ∨
      e ∈ ((before log peer).run f made key es).peer) (hd : e.decides f.key = true) :
    e = .reject f.key (unmade f made) key ∧ ((before log peer).run f made key es).kept = .heard := by
  have h := (before_sound made hl hp).run es
  refine ⟨he.elim (fun he => h.log.only e he hd) (fun he => h.peer.only e he hd), ?_⟩
  by_cases hk : ((before log peer).run f made key es).kept = .heard
  · exact hk
  · obtain ⟨a, _, c⟩ := h.unsigned hk
    simp only [rejectedIn, rejectedKey, List.any_eq_false] at a c
    exact he.elim (fun he => absurd hd (a e he)) (fun he => absurd hd (c e he))

/-- **The author never shows the row again.** From the settlement's commit on, whatever is signed,
sent or lost and however often the device stops, it shows `f` at exactly the units the run made. -/
theorem unmade_author (f : Header) (made : List Nat) (key : Nat) (log peer : List Entry)
    (hf : f.prev = none) (hl : Fresh f key log) (hp : Fresh f key peer) (es : List Event) (u : Nat)
    (hu : u ∈ f.units) (hk : ((before log peer).run f made key es).kept ≠ .unsettled) :
    ((before log peer).run f made key es).author f u = decide (u ∈ made) := by
  have h := (before_sound made hl hp).run es
  generalize (before log peer).run f made key es = w at h hk
  have hm : (u ∈ unmade f made) ↔ u ∉ made := by simp [unmade, hu]
  unfold Pair.author
  rw [view_eq f w.log u hf h.log.stays, h.log.withdrawn u]
  cases hw : w.kept with
  | unsettled => exact absurd hw hk
  | owes us =>
    rw [h.owes us hw, (h.unsigned (by simp [hw])).1]
    by_cases hx : u ∈ made <;> simp [hm, hx]
  | heard =>
    by_cases hx : u ∈ made
    · simp [hm, hx]
    · have hn : unmade f made ≠ [] := List.ne_nil_of_mem (hm.mpr hx)
      simp [hm, hx, h.signed hw hn]

/-- **What the peer shows is what it heard.** A peer that heard the frame and no verdict shows every
unit, the row the deployment never made among them; one that heard it shows exactly the units the
run made. Nothing else moves it: no history leaves it showing anything between. -/
theorem unmade_peer (f : Header) (made : List Nat) (key : Nat) (log peer : List Entry)
    (hf : f.prev = none) (hl : Fresh f key log) (hp : Fresh f key peer) (es : List Event) (u : Nat)
    (hu : u ∈ f.units) :
    let w := (before log peer).run f made key es
    view f w.peer u = (!rejectedIn w.peer f || decide (u ∈ made)) := by
  have h := (before_sound made hl hp).run es
  have hm : (u ∈ unmade f made) ↔ u ∉ made := by simp [unmade, hu]
  intro w
  rw [view_eq f w.peer u hf h.peer.stays, h.peer.withdrawn u]
  by_cases hx : u ∈ made <;> simp [w, hm, hx]

/-- **A stop on either side of the signing loses nothing.** After any history, stops among them, the
device settles its answer if it had not, signs what its store says is owed if it had not, and the
next link brings the peer the verdict: the peer then shows exactly the units the run made. -/
theorem unmade_told (f : Header) (made : List Nat) (key : Nat) (log peer : List Entry)
    (hf : f.prev = none) (hl : Fresh f key log) (hp : Fresh f key peer) (es : List Event) (u : Nat)
    (hu : u ∈ f.units) :
    view f ((before log peer).run f made key (es ++ [.settle, .sign, .hello])).peer u =
      decide (u ∈ made) := by
  have hr := unmade_peer f made key log peer hf hl hp (es ++ [.settle, .sign, .hello]) u hu
  simp only at hr
  rw [hr]
  by_cases hx : u ∈ made
  · simp [hx]
  have hn : unmade f made ≠ [] :=
    List.ne_nil_of_mem (a := u) (by simp [unmade, hu, hx])
  have h := (before_sound made hl hp).run es
  have hs := (h.step .settle).step .sign
  have hk : ((((before log peer).run f made key es).step f made key .settle).step f made key
      .sign).kept = .heard := by
    cases hw : ((before log peer).run f made key es).kept <;> simp [Pair.step, hw, hn]
  have hg := hs.signed hk hn
  have he : ((before log peer).run f made key (es ++ [.settle, .sign, .hello])) =
      (((((before log peer).run f made key es).step f made key .settle).step f made key
        .sign).step f made key .hello) := by simp [Pair.run, List.foldl_append]
  rw [he]
  generalize (((before log peer).run f made key es).step f made key .settle).step f made key
    .sign = w at hs hg
  have hall : ∀ e ∈ w.log.filter (·.decides f.key), e = .reject f.key (unmade f made) key :=
    fun e he => hs.log.only e (List.mem_filter.mp he).1 (List.mem_filter.mp he).2
  have h2 := (Exact.hear _ hall hs.peer).2
  have hne : (w.log.filter (·.decides f.key)).isEmpty = false := by
    simp only [rejectedIn, rejectedKey, List.any_eq_true] at hg
    obtain ⟨e, hm, hd⟩ := hg
    rw [List.isEmpty_eq_false_iff]
    exact List.ne_nil_of_mem (List.mem_filter.mpr ⟨hm, hd⟩)
  simp only [Pair.step]
  rw [h2, hne]
  simp [hx]

/-- A room whose frame carries no unmade unit hears nothing: neither end ever holds a verdict of
it. One record's frames in two rooms are two headers, so a member of one learns nothing of a row in
the other. -/
theorem unmade_silent (f : Header) (made : List Nat) (key : Nat) (log peer : List Entry)
    (hl : Fresh f key log) (hp : Fresh f key peer) (es : List Event)
    (hn : unmade f made = []) :
    rejectedIn ((before log peer).run f made key es).log f = false ∧
      rejectedIn ((before log peer).run f made key es).peer f = false := by
  suffices H : ∀ (es : List Event) (w : Pair), w.queued = [] → (∀ us, w.kept ≠ .owes us) →
      rejectedIn w.log f = false → rejectedIn w.peer f = false →
      rejectedIn (w.run f made key es).log f = false ∧
        rejectedIn (w.run f made key es).peer f = false from
    H es _ rfl (by intro us h; cases h) hl.undecided hp.undecided
  intro es
  induction es with
  | nil => intro w _ _ a b; exact ⟨a, b⟩
  | cons e es ih =>
    intro w hq hk a b
    have hf : w.log.filter (·.decides f.key) = [] := by
      rw [List.filter_eq_nil_iff]
      intro x hx hd
      simp only [rejectedIn, rejectedKey, List.any_eq_false] at a
      exact a x hx hd
    refine ih (w.step f made key e) ?_ ?_ ?_ ?_ <;>
      cases e <;> cases hw : w.kept <;>
      simp_all only [Pair.step, hear, List.foldl_nil, ite_true, reduceCtorEq, not_false_eq_true,
        implies_true, ne_eq, Kept.owes.injEq, forall_eq']

/-- Where no landing decides a unit and its author stays, a frame shows there exactly when no
verdict lists the unit and the frame does not wait, whatever frame it follows: an unmade unit shows
on no device that heard the verdict. -/
theorem unmade_any (d : Dev) (f : Header) (u : Nat) (hf : f ∈ d.held) (hr : d.row f u = none)
    (hg : goneIn d.log f.author = false) :
    d.shows f u = (!withdrawnIn d.log f u && !d.waits f) := by
  simp [Dev.shows, hf, hr, hg]

/-- **A partial verdict leaves no later frame waiting.** `g` follows `f` on its rows, and the log
holds `f`'s verdict of the units the run did not make. `g` is released at a device that does not
hold `f`; at one that does, once the units the run made landed there, or at once where `f` follows
nothing. -/
theorem unmade_follows (d : Dev) (f g : Header) (made : List Nat) (hp : g.prev = some f.turn)
    (ha : g.author = f.author) (ht : f.turn < g.turn)
    (hd : rejectedIn d.log f = true)
    (hw : ∀ u ∈ unmade f made, withdrawnIn d.log f u = true)
    (ho : ∀ h ∈ d.held, h.author = f.author → h.turn = f.turn → h = f)
    (hm : f ∉ d.held ∨ f.prev = none ∨ ∀ u ∈ f.units, u ∈ made → (d.row f u).isSome = true) :
    d.waits g = false := by
  have hn : named d.log f.author f.turn = true := by
    simp only [rejectedIn, rejectedKey, named, List.any_eq_true] at hd ⊢
    obtain ⟨e, he, hq⟩ := hd
    refine ⟨e, he, ?_⟩
    cases e with
    | reject k us key =>
      simp only [Entry.decides, decide_eq_true_eq] at hq
      subst hq
      simp [Entry.names, Header.key]
    | _ => simp [Entry.decides] at hq
  obtain ⟨n, hn'⟩ : ∃ n, g.turn = n + 1 := ⟨g.turn - 1, by omega⟩
  simp only [Dev.waits, hp, hn', ha, Dev.released, hn, Bool.or_true, Bool.true_and,
    Bool.not_eq_false', Bool.or_eq_true, List.all_eq_true, decide_eq_true_eq]
  refine Or.inr fun h hh ⟨h1, h2⟩ => ?_
  have := ho h hh h1 h2
  subst this
  rcases hm with hm | hm | hm
  · exact absurd hh hm
  · exact Or.inr (by simp [hm])
  · refine Or.inl fun u hu => ?_
    by_cases hx : u ∈ made
    · simp [Dev.decided, hm u hu hx]
    · simp [Dev.decided, hw u (by simp [unmade, hu, hx])]

/-- The author's next record edits the row the run never made, and is refused. The two verdicts,
heard in either order, leave the row shown by neither frame, and row 2, which the run made, by the
first alone. Without the first verdict the refusal alone brings row 1 back. -/
theorem unmade_edited :
    let one : Verdict := (g0.key, [1], 10)
    let two : Verdict := (g1.key, [1, 2], 10)
    let d (vs : List Verdict) : Dev :=
      { log := vs.foldl keep [.seat a1 10], landed := [], held := [g0, g1] }
    (∀ vs ∈ [[one, two], [two, one]],
      (d vs).shows g0 1 = false ∧ (d vs).shows g1 1 = false ∧ (d vs).shows g0 2 = true) ∧
      (d [two]).shows g0 1 = true := by decide

/-- The author's next record edits the row the run never made and is applied: its run found no row 1
and wrote row 2 alone. Its answer says nothing of row 1, so without a verdict of its own the frame
shows it. The settlement of `g0` found row 1 unmade, so the author lists it of `g1` too, and the
two verdicts, heard in either order, leave row 1 shown by neither frame and row 2 by both. -/
theorem unmade_mended :
    let one : Verdict := (g0.key, [1], 10)
    let two : Verdict := (g1.key, [1], 10)
    let d (vs : List Verdict) : Dev :=
      { log := vs.foldl keep [.seat a1 10], landed := [], held := [g0, g1] }
    (d [one]).shows g1 1 = true ∧
      ∀ vs ∈ [[one, two], [two, one]],
        (d vs).shows g0 1 = false ∧ (d vs).shows g1 1 = false ∧
          (d vs).shows g0 2 = true ∧ (d vs).shows g1 2 = true := by decide

/-- `g0` writes rows 1 and 2 and the run made row 2 alone. Stopped after the settlement and before
the signing, the author still owes row 1, shows it nowhere, and tells the peer once it opens again;
stopped after the signing and before the send, its store holds the verdict and the next link brings
it. A peer that never hears it shows row 1 for as long. -/
theorem unmade_stops :
    let seats : List Entry := [.seat a1 10]
    let run := (before seats seats).run g0 [2] 10
    let mid := run [.settle, .crash]
    let late := run [.settle, .sign, .crash, .send]
    mid.kept = .owes [1] ∧ mid.author g0 1 = false ∧ mid.author g0 2 = true ∧
      view g0 mid.peer 1 = true ∧
      view g0 (run [.settle, .crash, .sign, .send]).peer 1 = false ∧
      late.author g0 1 = false ∧ view g0 late.peer 1 = true ∧
      view g0 (run [.settle, .sign, .crash, .send, .hello]).peer 1 = false ∧
      view g0 (run [.settle, .sign, .crash, .send, .hello]).peer 2 = true := by decide

/-- What the store keeps today: an applied answer is heard, whatever it left out. -/
def forgets (w : Pair) : Pair := { w with kept := .heard }

/-- **Without what is owed, no later event helps.** Row 1 shows at the author, opened again, and at
the peer, linked again, though the run never made it. -/
theorem unmade_forgotten :
    let seats : List Entry := [.seat a1 10]
    let w := (forgets (before seats seats)).run g0 [2] 10 [.crash, .settle, .sign, .send, .hello]
    w.author g0 1 = true ∧ view g0 w.peer 1 = true := by decide

/-- **An answer cannot stand in for the verdict.** A list that returns no row 1 lands no unit for
it, so over that answer a peer shows row 1 alike whether the record is still queued or was admitted
and left the row out: only the author's word tells the two apart. -/
theorem unmade_unanswered (landed : List (Nat × List Header)) (h : ∀ p ∈ landed, p.1 ≠ 1) :
    ({ log := [.seat a1 10], landed, held := [g0] } : Dev).shows g0 1 = true := by
  have hr : ({ log := [.seat a1 10], landed, held := [g0] } : Dev).row g0 1 = none := by
    have : landed.find? (hit g0 1) = none := by
      rw [List.find?_eq_none]; intro p hp; simp [hit, h p hp]
    simp [Dev.row, this]
  unfold Dev.shows
  rw [hr]
  simp [Dev.waits, g0, goneIn, Entry.ends, withdrawnIn, takenKey, Entry.takes]

/-! ## A relayer's entries cross before its frame -/

/-- What a link carries, in order: a log entry, or a frame with the length of the relayer's log
when it chose it. -/
inductive Msg where
  | entry (e : Entry)
  | frame (f : Header) (bar : Nat)
deriving DecidableEq, Repr

def Msg.isEntry : Msg → Bool
  | .entry _ => true
  | .frame _ _ => false

/-- One direction of a link: the relayer's log, how much of it it queued, the frame it chose and
the length its log had then, what is in flight, and the far end's log and frames. -/
structure Link where
  rlog : List Entry
  sent : Nat
  pending : Option (Header × Nat)
  queue : List Msg
  flog : List Entry
  fheld : List Header

inductive Ev where
  /-- The relayer's log grows: an entry the deployment or another link brought. -/
  | grow (e : Entry)
  /-- The relayer chooses frame `f` to cross, one its log does not withdraw whole. -/
  | choose (f : Header)
  /-- The relayer queues its next entry. -/
  | entry
  /-- The relayer queues the frame it chose, once every entry it held then is queued. -/
  | frame
  /-- The far end takes what arrives first. -/
  | deliver

def step (k : Link) : Ev → Link
  | .grow e => { k with rlog := k.rlog ++ [e] }
  | .choose f =>
    if k.pending = none ∧ whollyIn k.rlog f = false then
      { k with pending := some (f, k.rlog.length) }
    else k
  | .entry =>
    match k.rlog[k.sent]? with
    | some e => { k with sent := k.sent + 1, queue := k.queue ++ [.entry e] }
    | none => k
  | .frame =>
    match k.pending with
    | some (f, b) =>
      if b ≤ k.sent then { k with pending := none, queue := k.queue ++ [.frame f b] } else k
    | none => k
  | .deliver =>
    match k.queue with
    | .entry e :: q => { k with queue := q, flog := k.flog ++ [e] }
    | .frame f _ :: q => { k with queue := q, fheld := k.fheld ++ [f] }
    | [] => k

/-- The entries in flight, in order. -/
def entries : List Msg → List Entry
  | [] => []
  | .entry e :: q => e :: entries q
  | .frame _ _ :: q => entries q

/-- What the far end holds and what is in flight is the relayer's log as far as it queued it, and
every frame in flight follows at least the entries its relayer held when it chose it. -/
structure Link.sound (k : Link) : Prop where
  prefix_ : k.flog ++ entries k.queue = k.rlog.take k.sent
  sent : k.sent ≤ k.rlog.length
  pending : ∀ f b, k.pending = some (f, b) → b ≤ k.rlog.length
  frames : ∀ q1 f b q2, k.queue = q1 ++ .frame f b :: q2 → b ≤ k.flog.length + (entries q1).length
  fresh : ∀ q1 f b q2, k.queue = q1 ++ .frame f b :: q2 → whollyIn (k.rlog.take b) f = false
  chosen : ∀ f b, k.pending = some (f, b) → whollyIn (k.rlog.take b) f = false

def run (k : Link) : List Ev → Link
  | [] => k
  | e :: es => run (step k e) es

theorem entries_entry (q : List Msg) (e : Entry) :
    entries (q ++ [.entry e]) = entries q ++ [e] := by
  induction q with
  | nil => rfl
  | cons m q ih => cases m <;> simp [entries, ih]

theorem entries_frame (q : List Msg) (f : Header) (b : Nat) :
    entries (q ++ [.frame f b]) = entries q := by
  induction q with
  | nil => rfl
  | cons m q ih => cases m <;> simp [entries, ih]

/-- A frame in a queue that grew at its end was there before. -/
theorem queue_snoc (q q1 q2 : List Msg) (m : Msg) (f : Header) (b : Nat)
    (h : q ++ [m] = q1 ++ .frame f b :: q2) :
    (q1 = q ∧ m = .frame f b) ∨ ∃ s, q2 = s ++ [m] ∧ q = q1 ++ .frame f b :: s := by
  rcases snoc_split q q1 q2 _ _ h with ⟨h1, h2, _⟩ | h
  · exact Or.inl ⟨h1, h2.symm⟩
  · exact Or.inr h

theorem take_snoc (l : List Entry) (e : Entry) (n : Nat) (h : n ≤ l.length) :
    (l ++ [e]).take n = l.take n := List.take_append_of_le_length h

theorem step_sound (k : Link) (e : Ev) (s : k.sound) : (step k e).sound := by
  cases e with
  | grow x =>
    refine ⟨?_, ?_, ?_, s.frames, ?_, ?_⟩
    · show k.flog ++ entries k.queue = (k.rlog ++ [x]).take k.sent
      rw [take_snoc _ _ _ s.sent]; exact s.prefix_
    · show k.sent ≤ (k.rlog ++ [x]).length
      simp; have := s.sent; omega
    · intro f b hp
      show b ≤ (k.rlog ++ [x]).length
      have := s.pending f b hp; simp; omega
    · intro q1 f b q2 hq
      change k.queue = _ at hq
      have hb : b ≤ k.rlog.length := by
        have h1 := s.frames q1 f b q2 hq
        have h2 : (k.flog ++ entries k.queue).length = (k.rlog.take k.sent).length := by
          rw [s.prefix_]
        have h3 : (entries q1).length ≤ (entries k.queue).length := by
          rw [hq]
          clear hq h1 h2
          induction q1 with
          | nil => simp [entries]
          | cons m q ih => cases m <;> simp [entries] <;> omega
        simp at h2; have := s.sent; omega
      show whollyIn ((k.rlog ++ [x]).take b) f = false
      rw [take_snoc _ _ _ hb]; exact s.fresh q1 f b q2 hq
    · intro f b hp
      show whollyIn ((k.rlog ++ [x]).take b) f = false
      rw [take_snoc _ _ _ (s.pending f b hp)]; exact s.chosen f b hp
  | choose f =>
    simp only [step]
    split
    · rename_i g
      refine ⟨s.prefix_, s.sent, ?_, s.frames, s.fresh, ?_⟩
      · intro f' b hp; simp at hp; rw [← hp.2]; exact Nat.le_refl _
      · intro f' b hp; simp at hp; rw [← hp.1, ← hp.2, List.take_length]; exact g.2
    · exact s
  | entry =>
    simp only [step]
    split
    · rename_i x hx
      have hlt : k.sent < k.rlog.length := by
        rcases List.getElem?_eq_some_iff.mp hx with ⟨h, _⟩; exact h
      refine ⟨?_, hlt, s.pending, ?_, ?_, s.chosen⟩
      · show k.flog ++ entries (k.queue ++ [.entry x]) = k.rlog.take (k.sent + 1)
        rw [entries_entry, ← List.append_assoc, s.prefix_, List.take_add_one, hx]; rfl
      · intro q1 f b q2 hq
        rcases queue_snoc _ _ _ _ _ _ hq with ⟨_, h2⟩ | ⟨t, _, h2⟩
        · cases h2
        · exact s.frames q1 f b t h2
      · intro q1 f b q2 hq
        rcases queue_snoc _ _ _ _ _ _ hq with ⟨_, h2⟩ | ⟨t, _, h2⟩
        · cases h2
        · exact s.fresh q1 f b t h2
    · exact s
  | frame =>
    simp only [step]
    split
    · rename_i f b hp
      split
      · rename_i hb
        refine ⟨?_, s.sent, ?_, ?_, ?_, ?_⟩
        · show k.flog ++ entries (k.queue ++ [.frame f b]) = _
          rw [entries_frame]; exact s.prefix_
        · intro _ _ h; cases h
        · intro q1 f' b' q2 hq
          rcases queue_snoc _ _ _ _ _ _ hq with ⟨h1, h2⟩ | ⟨t, _, h2⟩
          · cases h2; subst h1
            have hb' : b ≤ k.sent := by assumption
            have h3 : (k.flog ++ entries k.queue).length = (k.rlog.take k.sent).length := by
              rw [s.prefix_]
            simp at h3
            show b ≤ k.flog.length + (entries k.queue).length
            have := s.sent; omega
          · exact s.frames q1 f' b' t h2
        · intro q1 f' b' q2 hq
          rcases queue_snoc _ _ _ _ _ _ hq with ⟨_, h2⟩ | ⟨t, _, h2⟩
          · cases h2; exact s.chosen f b hp
          · exact s.fresh q1 f' b' t h2
        · intro _ _ h; cases h
      · exact s
    · exact s
  | deliver =>
    simp only [step]
    split
    · rename_i x q hq
      refine ⟨?_, s.sent, s.pending, ?_, ?_, s.chosen⟩
      · show k.flog ++ [x] ++ entries q = _
        rw [← s.prefix_, hq]; simp [entries]
      · intro q1 f b q2 h
        change q = _ at h
        have := s.frames (.entry x :: q1) f b q2 (by rw [hq, h]; rfl)
        simp [entries] at this ⊢; omega
      · intro q1 f b q2 h
        change q = _ at h
        exact s.fresh (.entry x :: q1) f b q2 (by rw [hq, h]; rfl)
    · rename_i f b q hq
      refine ⟨?_, s.sent, s.pending, ?_, ?_, s.chosen⟩
      · show k.flog ++ entries q = _
        rw [← s.prefix_, hq]; rfl
      · intro q1 f' b' q2 h
        change q = _ at h
        have := s.frames (.frame f b :: q1) f' b' q2 (by rw [hq, h]; rfl)
        simpa [entries] using this
      · intro q1 f' b' q2 h
        change q = _ at h
        exact s.fresh (.frame f b :: q1) f' b' q2 (by rw [hq, h]; rfl)
    · exact s

theorem run_sound (k : Link) (es : List Ev) (s : k.sound) : (run k es).sound := by
  induction es generalizing k with
  | nil => exact s
  | cons e es ih => exact ih _ (step_sound k e s)

/-- When the far end takes a frame, it holds the relayer's log as far as the relayer held it when
it chose the frame, and that log does not withdraw it whole: a relayer that held such a `Rejected`
never chose it, and one that took the entry after queues it right behind. -/
theorem relay_prefix (k : Link) (s : k.sound) (f : Header) (b : Nat) (q : List Msg)
    (hq : k.queue = .frame f b :: q) :
    b ≤ k.flog.length ∧ k.flog.take b = k.rlog.take b ∧ whollyIn (k.flog.take b) f = false := by
  have hb := s.frames [] f b q (by simpa using hq)
  simp [entries] at hb
  have hp : k.flog <+: k.rlog := by
    have := List.prefix_append k.flog (entries k.queue)
    rw [s.prefix_] at this
    exact this.trans (List.take_prefix _ _)
  have he : k.flog = k.rlog.take k.flog.length := List.prefix_iff_eq_take.mp hp
  have ht : k.flog.take b = k.rlog.take b := by
    rw [he, List.take_take, Nat.min_eq_left hb]
  refine ⟨hb, ht, ?_⟩
  rw [ht]; exact s.fresh [] f b q (by simpa using hq)

/-- Growth of the relayer's log moves neither what it queued nor the bar of the frame it chose. -/
theorem grow_keeps (k : Link) (x : Entry) :
    (step k (.grow x)).sent = k.sent ∧ (step k (.grow x)).pending = k.pending ∧
      (step k (.grow x)).queue = k.queue := ⟨rfl, rfl, rfl⟩

/-- A chosen frame waits only for its bar: once the relayer queued that many entries, the frame
goes; until then each entry step queues one more, which a sound link always can. -/
theorem relay_progress (k : Link) (s : k.sound) (f : Header) (b : Nat)
    (hp : k.pending = some (f, b)) :
    (b ≤ k.sent → (step k .frame).queue = k.queue ++ [.frame f b]) ∧
      (k.sent < b → (step k .entry).sent = k.sent + 1 ∧ (step k .entry).pending = k.pending) := by
  refine ⟨fun hb => by simp [step, hp, hb], fun hb => ?_⟩
  have hl : k.sent < k.rlog.length := Nat.lt_of_lt_of_le hb (s.pending f b hp)
  have hx : k.rlog[k.sent]? = some k.rlog[k.sent] := List.getElem?_eq_getElem hl
  simp [step, hx]

theorem entries_run (n : Nat) (k : Link) (s : k.sound) (hn : k.sent + n ≤ k.rlog.length) :
    (run k (List.replicate n .entry)).sent = k.sent + n ∧
      (run k (List.replicate n .entry)).pending = k.pending ∧
      (run k (List.replicate n .entry)).rlog = k.rlog ∧
      (run k (List.replicate n .entry)).queue.length = k.queue.length + n := by
  induction n generalizing k with
  | zero => simp [run]
  | succ n ih =>
    have hl : k.sent < k.rlog.length := by omega
    have hx : k.rlog[k.sent]? = some k.rlog[k.sent] := List.getElem?_eq_getElem hl
    have h1 : step k .entry =
        { k with sent := k.sent + 1, queue := k.queue ++ [.entry k.rlog[k.sent]] } := by
      simp [step, hx]
    have := ih (step k .entry) (step_sound k _ s) (by rw [h1]; simp only; omega)
    simp only [List.replicate_succ, run]
    rw [h1] at this ⊢
    simp only at this
    refine ⟨by omega, this.2.1, this.2.2.1, by simp at this; omega⟩

/-- What a link pays before a chosen frame: exactly the entries between what it queued and the
relayer's log when it chose the frame, the far end's lag at its `hello` plus what the relayer
took before choosing, then the frame; entries the relayer takes after choosing go behind it. -/
theorem relay_cost (k : Link) (s : k.sound) (f : Header) (b : Nat) (hp : k.pending = some (f, b))
    (hb : k.sent ≤ b) :
    let v := step (run k (List.replicate (b - k.sent) .entry)) .frame
    v.queue.length = k.queue.length + (b - k.sent) + 1 ∧ v.queue.getLast? = some (.frame f b) ∧
      v.pending = none := by
  have r := entries_run (b - k.sent) k s (by have := s.pending f b hp; omega)
  have hs : b ≤ (run k (List.replicate (b - k.sent) .entry)).sent := by omega
  simp only [step, r.2.1, hp, hs, ite_true]
  simp [r.2.2.2]

end Embedded.Rejected
