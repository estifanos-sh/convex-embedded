/-!
# A refused frame's verdict in the room's order

The model of design (ii) for `docs/spec/sync/peers.yaml` (Released, Room) and
`docs/spec/sync/keys.yaml`: a room frame its deployment refused is decided by a `Rejected` entry in
the room's audience log, signed by a device the log seats under the frame author's account at the
entry's own place, which every device reads before it places a frame. Nobody tracks who holds a
frame.

* **One entry per author and turn** (`one_reject`, `repeat_nothing`, `forged_nothing`,
  `signed_at_place`): the log orders at most one `Rejected` for an author's turn; a repeat, after
  a lost reply or signed by a successor, writes nothing; a key the log does not seat under the
  author's account writes nothing; every entry ordered was signed by a key the log seated under
  the author's account at its place, so a later succession or removal voids none
  (`rejected_kept`).
* **The row wins over a `Rejected`** (`row_wins`, `settled_agree`, `wrong_split`, `no_return`):
  a frame the deployment applied shows on every device that landed its row, whatever the log says,
  and two devices that read the whole log and landed the row show a settled frame alike, as the
  deployment decided it; before the landing an offline device may hide an applied frame a wrong
  entry names, until its row lands; a frame a device's log decided never shows there again unless
  its landed row applied it.
* **A relayer's entries cross before its frame** (`relay_prefix`, `relay_progress`, `grow_keeps`,
  `relay_cost`): a relayer queues a frame only after every entry it held when it chose the frame,
  so the far end places the frame only after them; a frame waits for the entries the far end
  lacked when the relayer chose it, at most, however the relayer's log grows meanwhile.
-/

namespace Embedded.Rejected

/-- A room frame as an entry names it: its author's account, its turn and its digest. -/
structure Header where
  author : Nat
  turn : Nat
  digest : Nat
deriving DecidableEq, Repr

/-- An audience log entry: a device key seated or unseated under an account, or a `Rejected` of a
frame signed by `key`. -/
inductive Entry where
  | seat (account key : Nat)
  | unseat (account key : Nat)
  | reject (h : Header) (key : Nat)
deriving DecidableEq, Repr

/-- Whether the log seats `key` under `account` at its end. -/
def seated (log : List Entry) (account key : Nat) : Bool :=
  log.foldl (fun s e => match e with
    | .seat a k => if a = account ∧ k = key then true else s
    | .unseat a k => if a = account ∧ k = key then false else s
    | .reject _ _ => s) false

/-- Whether an entry is a `Rejected` of `author`'s turn `turn`. -/
def Entry.names (e : Entry) (author turn : Nat) : Bool :=
  match e with
  | .reject h _ => h.author = author ∧ h.turn = turn
  | _ => false

/-- The deployment orders an entry: a `Rejected` only by a key the log seats under the frame's
author's account, and only the first for that author's turn; any other writes nothing. -/
def append (log : List Entry) (e : Entry) : List Entry :=
  match e with
  | .reject h k =>
    if seated log h.author k = true ∧ ¬ log.any (·.names h.author h.turn) then log ++ [e] else log
  | _ => log ++ [e]

/-- The logs the deployment can order. -/
inductive Reach : List Entry → Prop where
  | nil : Reach []
  | step (l : List Entry) (e : Entry) : Reach l → Reach (append l e)

/-- Whether the log decides frame `f`. -/
def rejectedIn (log : List Entry) (f : Header) : Bool :=
  log.any fun e => match e with
    | .reject h _ => h = f
    | _ => false

/-! ## One entry per author and turn -/

theorem names_count_append (l : List Entry) (e : Entry) (a t : Nat) :
    ((append l e).filter (·.names a t)).length ≤ (l.filter (·.names a t)).length +
      if e.names a t then 1 else 0 := by
  unfold append
  split
  · split
    · simp [List.filter_append]; split <;> simp_all
    · omega
  · simp [List.filter_append]; split <;> simp_all

theorem append_cases (l : List Entry) (e : Entry) :
    append l e = l ∨ (append l e = l ++ [e] ∧ ∀ h k, e = .reject h k →
      seated l h.author k = true ∧ l.any (·.names h.author h.turn) = false) := by
  cases e with
  | reject h k =>
    by_cases g : seated l h.author k = true ∧ ¬ l.any (·.names h.author h.turn) = true
    · refine Or.inr ⟨by simp [append, g], ?_⟩
      intro h' k' he
      cases he
      exact ⟨g.1, by simpa using g.2⟩
    · exact Or.inl (by simp only [append, ite_eq_right_iff]; exact fun hg => absurd hg g)
  | seat a k => exact Or.inr ⟨rfl, fun _ _ he => by cases he⟩
  | unseat a k => exact Or.inr ⟨rfl, fun _ _ he => by cases he⟩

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

/-- A repeat for a turn the log already decides writes nothing, whatever key signs it: the
author's after a lost reply, or its successor's. -/
theorem repeat_nothing (l : List Entry) (h : Header) (k : Nat)
    (hr : l.any (·.names h.author h.turn) = true) : append l (.reject h k) = l := by
  simp [append, hr]

/-- A key the log does not seat under the frame's author's account writes nothing. -/
theorem forged_nothing (l : List Entry) (h : Header) (k : Nat) (hs : seated l h.author k = false) :
    append l (.reject h k) = l := by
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

/-- Every `Rejected` the log orders was signed by a key the log seated under the frame's author's
account at its own place. -/
theorem signed_at_place (l : List Entry) (r : Reach l) (pre suf : List Entry) (h : Header)
    (k : Nat) (hl : l = pre ++ .reject h k :: suf) : seated pre h.author k = true := by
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
  unfold append
  split
  · split
    · simp only [rejectedIn, List.any_append, Bool.or_eq_true] at hf ⊢; exact Or.inl hf
    · exact hf
  · simp only [rejectedIn, List.any_append, Bool.or_eq_true] at hf ⊢; exact Or.inl hf

/-! ## The row wins over a `Rejected` -/

/-- Whether the deployment's row, applying `applied`, marks frame `f`'s turn: its author has an
applied record at or past it on the row, so the row's mark covers it (sync/peers.yaml, Ranked). -/
def covered (applied : List Header) (f : Header) : Bool :=
  applied.any fun g => g.author = f.author ∧ f.turn ≤ g.turn

/-- A device: the log it read, the applied records the row it landed carries, and the frames it
holds. Its view of a frame is a function of these alone. -/
structure Dev where
  log : List Entry
  landed : List Header
  held : List Header

/-- Whether the device shows frame `f`: the landed row decides a frame its mark covers; otherwise
the device shows a frame it holds that its log does not decide. -/
def Dev.shows (d : Dev) (f : Header) : Bool :=
  if covered d.landed f then f ∈ d.landed else f ∈ d.held ∧ ¬ rejectedIn d.log f

/-- A frame the landed row applied shows, whatever the log says. -/
theorem row_wins (d : Dev) (f : Header) (hf : f ∈ d.landed) : d.shows f = true := by
  have : covered d.landed f = true :=
    List.any_eq_true.mpr ⟨f, hf, by simp⟩
  simp [Dev.shows, this, hf]

/-- A frame is settled at the deployment's state `applied` and log `log` when it was applied, or
refused with the row's mark past it or its author's `Rejected` ordered. -/
def settled (applied : List Header) (log : List Entry) (f : Header) : Prop :=
  f ∈ applied ∨ covered applied f = true ∨ rejectedIn log f = true

/-- A device that read the whole log and landed the row shows a settled frame exactly as the
deployment decided it, so two such devices agree, whatever frames each holds. -/
theorem settled_shows (d : Dev) (applied : List Header) (log : List Entry) (f : Header)
    (hl : d.log = log) (hr : d.landed = applied) (hs : settled applied log f) :
    d.shows f = decide (f ∈ applied) := by
  subst hl hr
  by_cases ha : f ∈ d.landed
  · rw [row_wins d f ha]; simp [ha]
  · rcases hs with hs | hs | hs
    · exact absurd hs ha
    · simp [Dev.shows, hs, ha]
    · by_cases hc : covered d.landed f = true
      · simp [Dev.shows, hc, ha]
      · simp [Dev.shows, hc, ha, hs]

theorem settled_agree (d e : Dev) (applied : List Header) (log : List Entry) (f : Header)
    (hd : d.log = log ∧ d.landed = applied) (he : e.log = log ∧ e.landed = applied)
    (hs : settled applied log f) : d.shows f = e.shows f := by
  rw [settled_shows d applied log f hd.1 hd.2 hs, settled_shows e applied log f he.1 he.2 hs]

/-- A frame a device's log decided never shows again, whatever the device holds or lands next, its
own corrupt end and every relay after it among them, unless the row it lands applied it: a log
only grows. -/
theorem no_return (log log' : List Entry) (landed held : List Header) (f : Header)
    (hr : rejectedIn log f = true) (hp : log <+: log') (ha : f ∉ landed) :
    ({ log := log', landed := landed, held := held } : Dev).shows f = false := by
  obtain ⟨t, rfl⟩ := hp
  have : rejectedIn (log ++ t) f = true := by
    simp only [rejectedIn, List.any_append, Bool.or_eq_true] at hr ⊢; exact Or.inl hr
  simp [Dev.shows, this, ha]

/-- A wrong `Rejected` of an applied frame: an offline device that has not landed the row hides
it, one that landed the row shows it, and once the offline device lands the row the two agree. -/
def f0 : Header := { author := 1, turn := 3, digest := 9 }
def wrong : List Entry := [.seat 1 10, .reject f0 10]

theorem wrong_split :
    let offline : Dev := { log := wrong, landed := [], held := [f0] }
    let online : Dev := { log := wrong, landed := [f0], held := [f0] }
    offline.shows f0 = false ∧ online.shows f0 = true ∧
      ({ offline with landed := [f0] } : Dev).shows f0 = online.shows f0 := by decide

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
