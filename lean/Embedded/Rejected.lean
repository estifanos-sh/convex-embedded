/-!
# A refused frame's verdict in the room's order

The model of design (ii) for `docs/spec/sync/peers.yaml` (Released, Room) and
`docs/spec/sync/keys.yaml`: a room frame its deployment refused is decided by a `Rejected` entry in
the room's audience log, signed by a device the log seats under the frame's account at the entry's
own place, which every device reads before it places a frame. Nobody tracks who holds a frame.

A frame names its author, the store-level author whose draw only grows (sync/peers.yaml, Stamp),
and that author's account: two devices of one account are two authors, so their turns may repeat
and neither decides the other's frames.

* **One entry per author and turn** (`one_reject`, `repeat_nothing`, `forged_nothing`,
  `signed_at_place`, `rejected_kept`, `siblings_ordered`): the log orders at most one `Rejected`
  for an author's turn; a repeat, after a lost reply or signed by a successor, writes nothing; a
  key the log does not seat under the frame's account writes nothing; every entry ordered was
  signed by a key the log seated under that account at its place, so a later succession voids
  none; two devices of one account refused at one turn both have theirs ordered.
* **The row wins, whole** (`row_wins`, `whole`, `settled_agree`, `wrong_split`, `no_return`): a
  landed row whose mark covers a frame decides it on every row it writes, applied or not, whatever
  the log says; two devices that read the whole log and landed a row of a settled frame show it
  alike, as the deployment decided it; a frame a device's log decided never shows there again
  unless a landed row applied it.
* **The ordered `Remove` decides** (`removed_decides`): a frame of an account the log removed shows
  only as a landed row decides it.
* **A `Rejected` releases its author's chain** (`rejected_releases`, `chain_released`,
  `chain_waits`): a frame placed after its author's preceding one on a row places once that one is
  rejected, as once it is held or decided.
* **The owed entry ends** (`order_ends`, `removed_ends`, `kept_stays`): the author's debt of a
  `Rejected` ends when the log names that author's turn or orders its account's `Remove`, and the
  refused call stays a `rejected` revision either way.
* **A relayer's entries cross before its frame** (`relay_prefix`, `relay_progress`, `grow_keeps`,
  `relay_cost`): a relayer queues a frame only after every entry it held when it chose the frame,
  so the far end places the frame only after them; a frame waits for the entries the far end
  lacked when the relayer chose it, at most, however the relayer's log grows meanwhile.
-/

namespace Embedded.Rejected

/-- A room frame as an entry names it: its store-level author, that author's account, its turn,
its digest, the rows it writes, and the turn of its author's preceding frame on those rows. -/
structure Header where
  author : Nat
  account : Nat
  turn : Nat
  digest : Nat
  rows : List Nat
  prev : Option Nat
deriving DecidableEq, Repr

/-- An audience log entry: a device key seated or unseated under an account, an account's ordered
`Remove`, or a `Rejected` of a frame signed by `key`. -/
inductive Entry where
  | seat (account key : Nat)
  | unseat (account key : Nat)
  | remove (account : Nat)
  | reject (h : Header) (key : Nat)
deriving DecidableEq, Repr

/-- Whether the log seats `key` under `account` at its end. -/
def seated (log : List Entry) (account key : Nat) : Bool :=
  log.foldl (fun s e => match e with
    | .seat a k => if a = account ∧ k = key then true else s
    | .unseat a k => if a = account ∧ k = key then false else s
    | .remove a => if a = account then false else s
    | .reject _ _ => s) false

/-- Whether an entry is a `Rejected` of `author`'s turn `turn`. -/
def Entry.names (e : Entry) (author turn : Nat) : Bool :=
  match e with
  | .reject h _ => h.author = author ∧ h.turn = turn
  | _ => false

/-- The deployment orders an entry: a `Rejected` only by a key the log seats under the frame's
account, and only the first for that author's turn; any other writes nothing. -/
def append (log : List Entry) (e : Entry) : List Entry :=
  match e with
  | .reject h k =>
    if seated log h.account k = true ∧ ¬ log.any (·.names h.author h.turn) then log ++ [e] else log
  | _ => log ++ [e]

/-- The logs the deployment can order. -/
inductive Reach : List Entry → Prop where
  | nil : Reach []
  | step (l : List Entry) (e : Entry) : Reach l → Reach (append l e)

/-- Whether the log decides frame `f` by a `Rejected`. -/
def rejectedIn (log : List Entry) (f : Header) : Bool :=
  log.any fun e => match e with
    | .reject h _ => h = f
    | _ => false

/-- Whether the log orders `account`'s `Remove`. -/
def removedIn (log : List Entry) (account : Nat) : Bool := log.contains (.remove account)

/-! ## One entry per author and turn -/

theorem append_cases (l : List Entry) (e : Entry) :
    append l e = l ∨ (append l e = l ++ [e] ∧ ∀ h k, e = .reject h k →
      seated l h.account k = true ∧ l.any (·.names h.author h.turn) = false) := by
  cases e with
  | reject h k =>
    by_cases g : seated l h.account k = true ∧ ¬ l.any (·.names h.author h.turn) = true
    · refine Or.inr ⟨by simp [append, g], ?_⟩
      intro h' k' he
      cases he
      exact ⟨g.1, by simpa using g.2⟩
    · exact Or.inl (by simp only [append, ite_eq_right_iff]; exact fun hg => absurd hg g)
  | seat a k => exact Or.inr ⟨rfl, fun _ _ he => by cases he⟩
  | unseat a k => exact Or.inr ⟨rfl, fun _ _ he => by cases he⟩
  | remove a => exact Or.inr ⟨rfl, fun _ _ he => by cases he⟩

theorem one_reject (l : List Entry) (r : Reach l) (a t : Nat) :
    (l.filter (·.names a t)).length ≤ 1 := by
  induction r with
  | nil => simp
  | step l e _ ih =>
    rcases append_cases l e with he | ⟨he, g⟩
    · rw [he]; exact ih
    · rw [he, List.filter_append, List.length_append]
      cases hn : e.names a t
      · simp [hn]; exact ih
      · cases e with
        | reject h k =>
          have hh : h.author = a ∧ h.turn = t := by simpa [Entry.names] using hn
          have g' := (g h k rfl).2
          have h0 : l.filter (·.names a t) = [] := by
            apply List.filter_eq_nil_iff.mpr
            intro x hx hxn
            rw [hh.1, hh.2] at g'
            have := List.any_eq_false.mp g' x hx
            simp_all
          simp [h0, hn]
        | seat _ _ => simp [Entry.names] at hn
        | unseat _ _ => simp [Entry.names] at hn
        | remove _ => simp [Entry.names] at hn

/-- A repeat for a turn the log already decides writes nothing, whatever key signs it: the
author's after a lost reply, or its successor's. -/
theorem repeat_nothing (l : List Entry) (h : Header) (k : Nat)
    (hr : l.any (·.names h.author h.turn) = true) : append l (.reject h k) = l := by
  simp [append, hr]

/-- A key the log does not seat under the frame's account writes nothing. -/
theorem forged_nothing (l : List Entry) (h : Header) (k : Nat)
    (hs : seated l h.account k = false) : append l (.reject h k) = l := by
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

/-- Every `Rejected` the log orders was signed by a key the log seated under the frame's account
at its own place. -/
theorem signed_at_place (l : List Entry) (r : Reach l) (pre suf : List Entry) (h : Header)
    (k : Nat) (hl : l = pre ++ .reject h k :: suf) : seated pre h.account k = true := by
  induction r generalizing pre suf with
  | nil => simp at hl
  | step l e _ ih =>
    rcases append_cases l e with he | ⟨he, g⟩
    · rw [he] at hl; exact ih pre suf hl
    · rw [he] at hl
      rcases snoc_split l pre suf _ _ hl with ⟨h1, h2, _⟩ | ⟨s, _, h2⟩
      · subst h1; exact (g h k h2.symm).1
      · exact ih pre s h2

/-- Nothing the log orders later, an unseat or a succession among it, takes a decision back. -/
theorem rejected_kept (l : List Entry) (e : Entry) (f : Header) (hf : rejectedIn l f = true) :
    rejectedIn (append l e) f = true := by
  rcases append_cases l e with he | ⟨he, _⟩
  · rw [he]; exact hf
  · rw [he]; simp only [rejectedIn, List.any_append, Bool.or_eq_true] at hf ⊢; exact Or.inl hf

/-! ## The device rule -/

/-- Whether a row's landed answer, carrying `applied`, marks frame `f`'s turn: its author has an
applied record at or past it on the row (sync/peers.yaml, Ranked). -/
def covers (applied : List Header) (f : Header) : Bool :=
  applied.any fun g => g.author = f.author ∧ f.turn ≤ g.turn

/-- A device: the log it read, each row it landed with the applied records its answer carries, and
the frames it holds. Its view of a frame is a function of these alone. -/
structure Dev where
  log : List Entry
  landed : List (Nat × List Header)
  held : List Header

/-- Whether a landed row is one of frame `f`'s and its mark covers it. -/
def hit (f : Header) (p : Nat × List Header) : Bool := decide (p.1 ∈ f.rows) && covers p.2 f

/-- What a landed row decides of frame `f`: the answer of the first row of `f` whose mark covers
it, for all of `f`'s rows. -/
def Dev.row (d : Dev) (f : Header) : Option Bool :=
  (d.landed.find? (hit f)).map fun p => decide (f ∈ p.2)

/-- Whether the device decided frame `f`: a landed row, a `Rejected`, or its account's `Remove`. -/
def Dev.decided (d : Dev) (f : Header) : Bool :=
  (d.row f).isSome || rejectedIn d.log f || removedIn d.log f.account

/-- Whether `author`'s frame at `turn` no longer holds a later frame back on its rows: the device
holds it and decided it, or holds it and that frame's own predecessor is released in turn. -/
def Dev.released (d : Dev) : Nat → Nat → Nat → Bool
  | 0, _, _ => false
  | n + 1, a, t => d.held.any fun g => g.author = a ∧ g.turn = t ∧
      (d.decided g || match g.prev with
        | none => true
        | some p => d.released n a p)

/-- Whether frame `f` waits on its author's preceding frame on its rows. -/
def Dev.waits (d : Dev) (f : Header) : Bool :=
  match f.prev with
  | none => false
  | some p => !d.released f.turn f.author p

/-- Whether the device shows frame `f`: a landed row decides it whole; otherwise its account's
`Remove` or a `Rejected` hides it, and a frame it holds shows once its chain is released. -/
def Dev.shows (d : Dev) (f : Header) : Bool :=
  match d.row f with
  | some b => b
  | none => !removedIn d.log f.account && (f ∈ d.held ∧ ¬ rejectedIn d.log f ∧ d.waits f = false)

/-- What the device shows of frame `f` on row `r`. -/
def Dev.rowShows (d : Dev) (r : Nat) (f : Header) : Bool := r ∈ f.rows ∧ d.shows f

/-- A frame shows on all its rows or on none. -/
theorem whole (d : Dev) (f : Header) (r r' : Nat) (hr : r ∈ f.rows) (hr' : r' ∈ f.rows) :
    d.rowShows r f = d.rowShows r' f := by
  simp [Dev.rowShows, hr, hr']

theorem row_some (d : Dev) (f : Header) (A : List Header) (hA : ∀ p ∈ d.landed, p.2 = A)
    (hl : ∃ r ∈ f.rows, (r, A) ∈ d.landed) (hc : covers A f = true) :
    d.row f = some (decide (f ∈ A)) := by
  obtain ⟨r, hr, hm⟩ := hl
  have hs : (d.landed.find? (hit f)).isSome := by
    rw [List.find?_isSome]; exact ⟨(r, A), hm, by simp [hit, hr, hc]⟩
  obtain ⟨p, hp⟩ := Option.isSome_iff_exists.mp hs
  have := hA p (List.mem_of_find?_eq_some hp)
  unfold Dev.row; rw [hp, ← this]; rfl

theorem row_none (d : Dev) (f : Header) (A : List Header) (hA : ∀ p ∈ d.landed, p.2 = A)
    (hc : covers A f = false) : d.row f = none := by
  have : d.landed.find? (hit f) = none := by
    rw [List.find?_eq_none]
    intro p hp
    simp [hit, hA p hp, hc]
  unfold Dev.row; rw [this]; rfl

/-- A frame a landed row applied shows on every row it writes, whatever the log says. -/
theorem row_wins (d : Dev) (f : Header) (A : List Header) (hA : ∀ p ∈ d.landed, p.2 = A)
    (hl : ∃ r ∈ f.rows, (r, A) ∈ d.landed) (hf : f ∈ A) : d.shows f = true := by
  have hc : covers A f = true := List.any_eq_true.mpr ⟨f, hf, by simp⟩
  simp [Dev.shows, row_some d f A hA hl hc, hf]

/-- A frame is settled at the deployment's applied records `A` and log `log` when it was applied,
or refused with its row's mark past it, its `Rejected` ordered or its account removed. -/
def settled (A : List Header) (log : List Entry) (f : Header) : Prop :=
  f ∈ A ∨ covers A f = true ∨ rejectedIn log f = true ∨ removedIn log f.account = true

/-- A device that read the whole log and landed a row of a settled frame shows it exactly as the
deployment decided it, so two such devices agree, whatever frames each holds. -/
theorem settled_shows (d : Dev) (A : List Header) (log : List Entry) (f : Header)
    (hl : d.log = log) (hA : ∀ p ∈ d.landed, p.2 = A) (hr : ∃ r ∈ f.rows, (r, A) ∈ d.landed)
    (hs : settled A log f) : d.shows f = decide (f ∈ A) := by
  subst hl
  by_cases hc : covers A f = true
  · simp [Dev.shows, row_some d f A hA hr hc]
  · have hf : f ∉ A := fun hf => hc (List.any_eq_true.mpr ⟨f, hf, by simp⟩)
    have hn := row_none d f A hA (by simpa using hc)
    rcases hs with hs | hs | hs | hs
    · exact absurd hs hf
    · exact absurd hs hc
    · simp [Dev.shows, hn, hs, hf]
    · simp [Dev.shows, hn, hs, hf]

theorem settled_agree (d e : Dev) (A : List Header) (log : List Entry) (f : Header)
    (hd : d.log = log ∧ (∀ p ∈ d.landed, p.2 = A) ∧ ∃ r ∈ f.rows, (r, A) ∈ d.landed)
    (he : e.log = log ∧ (∀ p ∈ e.landed, p.2 = A) ∧ ∃ r ∈ f.rows, (r, A) ∈ e.landed)
    (hs : settled A log f) : d.shows f = e.shows f := by
  rw [settled_shows d A log f hd.1 hd.2.1 hd.2.2 hs, settled_shows e A log f he.1 he.2.1 he.2.2 hs]

/-- A frame a device's log decided never shows again, whatever it holds or lands next, its own
corrupt end and every relay after among them, unless a landed row applied it: a log only grows. -/
theorem no_return (d : Dev) (log : List Entry) (f : Header) (hr : rejectedIn log f = true)
    (hp : log <+: d.log) (ha : d.row f ≠ some true) : d.shows f = false := by
  obtain ⟨t, ht⟩ := hp
  have hr' : rejectedIn d.log f = true := by
    rw [← ht]; simp only [rejectedIn, List.any_append, Bool.or_eq_true] at hr ⊢; exact Or.inl hr
  unfold Dev.shows
  cases hrow : d.row f with
  | some b => cases b <;> simp_all
  | none => simp [hr']

/-- A frame of an account the log removed shows only as a landed row decides it. -/
theorem removed_decides (d : Dev) (f : Header) (hm : removedIn d.log f.account = true)
    (hn : d.row f = none) : d.shows f = false := by
  simp [Dev.shows, hn, hm]

/-- A held frame its log rejects releases its author's chain at its turn. -/
theorem rejected_releases (d : Dev) (n : Nat) (g : Header) (hg : g ∈ d.held)
    (hr : rejectedIn d.log g = true) : d.released (n + 1) g.author g.turn = true := by
  simp only [Dev.released, List.any_eq_true]
  exact ⟨g, hg, by simp [Dev.decided, hr]⟩

/-- Two devices of one account, refused at one turn: both entries are ordered. -/
def fa : Header := { author := 1, account := 7, turn := 5, digest := 11, rows := [1], prev := none }
def fb : Header := { author := 2, account := 7, turn := 5, digest := 12, rows := [1], prev := none }

theorem siblings_ordered :
    let log := append (append [.seat 7 10, .seat 7 20] (.reject fa 10)) (.reject fb 20)
    rejectedIn log fa = true ∧ rejectedIn log fb = true := by decide

/-- One device's applied record does not cover its sibling's frame at the same turn. -/
theorem sibling_uncovered : covers [fa] fb = false := by decide

/-- A frame writing rows 1 and 2, its author's next after a rejected one: once the earlier frame's
`Rejected` is in the log the later one places; without it the later one waits. -/
def g0 : Header :=
  { author := 1, account := 7, turn := 3, digest := 9, rows := [1, 2], prev := none }
def g1 : Header :=
  { author := 1, account := 7, turn := 4, digest := 10, rows := [1, 2], prev := some 3 }

theorem chain_released :
    ({ log := [.seat 7 10, .reject g0 10], landed := [], held := [g0, g1] } : Dev).shows g1 = true ∧
      ({ log := [.seat 7 10, .reject g0 10], landed := [], held := [g0, g1] } : Dev).shows g0 =
        false := by decide

theorem chain_waits :
    ({ log := [], landed := [], held := [g1] } : Dev).shows g1 = false := by decide

/-- A wrong `Rejected` of an applied frame writing two rows: an offline device that landed neither
hides it on both, one that landed row 1 shows it on both, and once the first lands row 1 the two
agree. -/
def wrong : List Entry := [.seat 7 10, .reject g0 10]

theorem wrong_split :
    let offline : Dev := { log := wrong, landed := [], held := [g0] }
    let online : Dev := { log := wrong, landed := [(1, [g0])], held := [g0] }
    offline.rowShows 2 g0 = false ∧ online.rowShows 1 g0 = true ∧ online.rowShows 2 g0 = true ∧
      ({ offline with landed := [(1, [g0])] } : Dev).shows g0 = online.shows g0 := by decide

/-! ## The owed entry ends -/

/-- The author's side: the log it reads, the `Rejected` entries it owes, the `rejected` revisions
it keeps, and its current key. -/
structure Owe where
  log : List Entry
  owed : List Header
  kept : List Header
  key : Nat

inductive OweEv where
  /-- The deployment refuses the call that framed `f`: its revision is kept and its entry owed. -/
  | refuse (f : Header)
  /-- The author asks the log to order its entry of `f`, with its current key. -/
  | order (f : Header)
  /-- The log orders an account's `Remove`, the author's own among them. -/
  | remove (a : Nat)
  /-- A successor key the log seats under the author's account. -/
  | succeed (a k : Nat)

def Owe.step (w : Owe) : OweEv → Owe
  | .refuse f => { w with owed := w.owed ++ [f], kept := w.kept ++ [f] }
  | .order f =>
    let log := append w.log (.reject f w.key)
    { w with log := log, owed := w.owed.filter fun g => !log.any (·.names g.author g.turn) }
  | .remove a =>
    { w with log := append w.log (.remove a), owed := w.owed.filter (·.account ≠ a) }
  | .succeed a k => { w with log := append w.log (.seat a k), key := k }

/-- An order with a key the log seats ends the debt of that frame, whether this order or an earlier
one, a lost reply's, wrote its entry. -/
theorem order_ends (w : Owe) (f : Header) (hs : seated w.log f.account w.key = true) :
    f ∉ (w.step (.order f)).owed := by
  have hn : (append w.log (.reject f w.key)).any (·.names f.author f.turn) = true := by
    by_cases ha : w.log.any (·.names f.author f.turn) = true
    · rw [repeat_nothing _ _ _ ha]; exact ha
    · have he : append w.log (.reject f w.key) = w.log ++ [.reject f w.key] := by
        simp [append, hs, ha]
      rw [he]; simp [Entry.names]
  simp [Owe.step, hn]

/-- The ordered `Remove` of the author's account ends every debt of that account. -/
theorem removed_ends (w : Owe) (f : Header) : f ∉ (w.step (.remove f.account)).owed := by
  simp [Owe.step]

/-- A refused call's `rejected` revision stays, however its debt ends. -/
theorem kept_stays (w : Owe) (e : OweEv) (f : Header) (hf : f ∈ w.kept) :
    f ∈ (w.step e).kept := by
  cases e <;> simp [Owe.step, hf]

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
  /-- The relayer chooses frame `f` to cross, one its log does not decide. -/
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
    if k.pending = none ∧ rejectedIn k.rlog f = false then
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
  fresh : ∀ q1 f b q2, k.queue = q1 ++ .frame f b :: q2 → rejectedIn (k.rlog.take b) f = false
  chosen : ∀ f b, k.pending = some (f, b) → rejectedIn (k.rlog.take b) f = false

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
      show rejectedIn ((k.rlog ++ [x]).take b) f = false
      rw [take_snoc _ _ _ hb]; exact s.fresh q1 f b q2 hq
    · intro f b hp
      show rejectedIn ((k.rlog ++ [x]).take b) f = false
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
it chose the frame, and that log does not decide the frame: a relayer that held its `Rejected`
never chose it, and one that took the entry after queues it right behind. -/
theorem relay_prefix (k : Link) (s : k.sound) (f : Header) (b : Nat) (q : List Msg)
    (hq : k.queue = .frame f b :: q) :
    b ≤ k.flog.length ∧ k.flog.take b = k.rlog.take b ∧ rejectedIn (k.flog.take b) f = false := by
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
