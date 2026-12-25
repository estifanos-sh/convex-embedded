/-!
docs/spec/sync/pages.yaml, Abreast, Brought, Restated. A device behind a held text caught up by a
chunk read asked after its page, under that page's capability, which answers only while nothing
folded since: beside a writer it never does (`read_starves`). This model is the rule that replaced
the read. A page's own run brings each text's chunks with its rows, from its one snapshot, and nothing is asked
after a page.

Names. A page's subscription names, as it subscribes, the device's own writer, every other writer
whose unmerged records the device holds, and for each text it holds of the page's rows the control
version its chunks stand at, a re-seed named as one. Beside that version it names the pair of the
row they landed with, the version in the row's entry and the value's digest, only where their
answer counted every writer named.

Run. Where the row's pair is the pair named, the run reads nothing of the text. Otherwise it brings
the chunk list, each chunk changed since the fold named, every chunk where no version is named or
a re-seed is that is not the one the text stands at, and for every writer named the counter of its
last record folded, zero where none. Without room it leaves the text out and answers: no run fails
for a chunk. The run reads nothing of the text's past.

Subscribing again. The device subscribes a page again, naming what it holds, when the names no
longer serve a text, when an answer under them did not land, or when a transition landed that
passed a text over for room; and only where what it would name differs, the order included.

Landing. A transition's answers are of one snapshot, and its rows land with the text each answer
that lands brings into step: every chunk on any device; the chunks changed since a version on a
device at that version, or since a fold on a device at a later fold; a skipped read on a device
whose chunks stand at the row's pair. Chunks read at an older snapshot replace nothing. Landing
drops each record its writer's count reached. Where no answer lands, the transition does not: the
device subscribes again naming what it holds, and the transition waits for that subscription's
first answer.

- Row and text land from one snapshot, whatever folded or was written since the device's, by
  whichever pages' answers land (`in_step`, `take_whole`), and an older answer replaces nothing
  (`older`).
- No record over the chunks is one its writer's count reached (`once`); landing drops only those
  (`kept`); a record the device makes shows at once (`make_once`); one a peer's frame places waits
  unshown until an answer counts its writer (`place_once`), and names no pair, so the next run
  counts it (`uncounted_reads`, `both_answers`). Refused: shown at once, or the pair named whatever
  is counted (`placed_after`); a count of records, which a refused record puts one short
  (`counted_through`); a run that omits a writer nothing folded (`omitted_strands`).
- A plain write moves the row and no version. A reader lays the text again from the row, a re-seed
  no control holds until a push folds, and a second write can put the row back. Refused: an answer
  landed on a device at the version named or any later one, and the version named being the one in
  the pair's entry, which leave the device at the text the write took back (`reverted_write`,
  `entry_named`); and the chunks changed since the counter of a re-seed named, a counter the next
  fold takes (`counter_reused`). A re-seed named stops serving once the device moves past it
  (`seed_passes`). A write that removes the field is such a write, of the empty value
  (`removed_lands`).
- What a device names serves it, so it subscribes again at most once for what it holds
  (`names_serve`); a landing at a later fold leaves the names serving, so a device beside any
  number of writers subscribes its page once (`fold_serves`); an answer that does not land and
  left nothing out subscribes the page again (`held_asks`, `unlanded_asks`), and under the names
  the device then gives every answer lands but one that left the text out (`current_lands`).
- The wait on a new subscription ends with its answer, its error or its page's removal, follows a
  subscription that replaces it, passes to a later transition, which lands or waits in its place,
  and outlasts a closed socket, which discards the held transition and asks the subscription again
  (`hold_ends`). Refused, ended by the answer alone (`one_end_strands`).
- An applied write is released once the page's landed answer was read at or after it, whether or
  not a subscription made again is unanswered, so a page shows its device's write through every
  turn (`release_waits`) and each round trip releases (`release_follows`). Refused: released once
  the transition reached the write, which leaves a page subscribed again without the row
  (`released_ahead`); released only while nothing is unanswered, which a device whose every write
  brings a new text never is (`release_starves`); and the push's answer held until then, which a
  record sent alone never passes (`alone_strands`, `alone_passes`). A device that stops holding a
  text keeps its records (`bare_keeps`).
- A run brings the texts in the order the names list them, the one landed longest ago first,
  passing over one that does not fit (`fare_fill`). A text that fits by itself is left out only
  when one listed before it took room (`left_behind`, `passed_took`). Its transition lands, the row
  withheld and its edits still recorded (`pass_keeps`), and that landing subscribes the page again,
  the text brought now listed behind it (`passed_asks`), so fewer texts stand before it under each
  new names (`passed_advances`), and listed first it is brought or is the limit's (`first_fares`).
  Refused: an order typing can hold (`row_order_starves`); no reason to subscribe again for a text
  passed over, whose names serve and whose run then never comes (`passed_asks`).
- The limit holds a text left out of all the room the run has, under current names, and no other:
  such a text does not fit by itself (`limit_only`), and a text skipped or as large before it
  takes no room (`none_took`, `skipped_limit`, `passed_over`). From that answer the device records
  no more edits of it, and the newest answer lands once each edit already made left the queue and
  a transition at or past its commit arrived, in whatever order (`limit_ends`, `limit_fixed`), the
  row ahead of chunks the device keeps to name (`trail_keeps`). Refused: a transition counted only
  once the queue is empty, which a refusal settling last never follows (`late_refusal`); edits
  still recorded (`recording_extends`).
- A queued edit the deployment answers must be keyed again, or whose writer is retired, on a text
  the limit holds or a row no page returns, is refused and kept once every held query has answered
  since without the chunks that key it (`refused_kept`). Refused, waiting for chunks to key it
  against, which never come and hold the push lane (`keyless_strands`).
- A row at the pair named costs its text no read (`skip_free`); a keystroke costs the chunk state
  and one chunk, and chunks changed since the page subscribed are brought again (`keystrokes`).
- An answer brings again what the text's last brought answer stood past, and new what was written
  since (`sent_split`). The device subscribes the page again on the first answer that brings more
  again than new, so a subscription brings at most three times what it brings new
  (`restated_linear`). Refused: the names standing for a whole session, whose answers grow with
  its square (`session_square`). A text typed in one chunk never subscribes again, its own
  device's included, for each answer's chunk was written since the last (`one_chunk_stays`).

A text is its chunks' positions, in order. A value stands for its digest. A snapshot's time is its
place in the deployment's one history, so of two snapshots the earlier reaches the later by events
(`Head.run`). A record's index is its writer's counter. Convex sends a transition at or past every
commit.

Not modelled: two texts both typed whose changes fit one at a time, where every run passes one
and the page's watch waits for a run that brings both (`passed_advances` is of one text); the
held queries' answers a refusal waits for (`Tick.unkeyed` is the refusal); a snapshot restore,
after which a fold can take a counter a device holds under another nonce
(docs/spec/fields/merge.yaml, Versioned), as a re-seed's is taken here, and which resets no device
that only read (docs/spec/sync/drift.yaml, Diverged); the sizes of several texts' chunks beyond
their order; chunk maps of a re-key; marks; kinds other than text; the push, whose fold is an event
here.
-/

namespace Embedded.Abreast

/-! ## A text's chunks -/

/-- A text as its chunks' positions, in order; a position keeps its character for life. A row's
value is its text, and stands here for the 16-byte digest a pair carries. -/
abbrev Value := List (List Nat)

structure Chunk where
  /-- The counter of the control version that last changed it. -/
  stamp : Nat
  keys : List Nat
deriving DecidableEq, Repr

def keys (chunks : List Chunk) : Value := chunks.map Chunk.keys

/-- The chunks after a fold at `version` leaves `next`: a chunk it left as it was keeps its
stamp. -/
def stamp (version : Nat) : List Chunk → Value → List Chunk
  | c :: cs, n :: ns => (if c.keys = n then c else ⟨version, n⟩) :: stamp version cs ns
  | [], n :: ns => ⟨version, n⟩ :: stamp version [] ns
  | _, [] => []

/-- The chunks a re-seed at `version` lays from a row's value. -/
def laid (version : Nat) (value : Value) : List Chunk := value.map (⟨version, ·⟩)

/-- What a run brings of a text: its chunk list, and the positions of each chunk that changed. -/
def carried (changed : Chunk → Bool) (chunks : List Chunk) : List (Option (List Nat)) :=
  chunks.map fun c => if changed c then some c.keys else none

/-- Changed since the control version numbered `version`. -/
def since (version : Nat) (c : Chunk) : Bool := decide (version < c.stamp)

def every (_ : Chunk) : Bool := true

/-- The device's chunks after it lands what a run brought. -/
def landed : Value → List (Option (List Nat)) → Value
  | held, some n :: rest => n :: landed held.tail rest
  | held, none :: rest => held.headD [] :: landed held.tail rest
  | _, [] => []

/-- Every chunk a run leaves out is one the device holds, at its place. -/
def Kept (changed : Chunk → Bool) : Value → List Chunk → Prop
  | held, c :: cs => (changed c = false → held.head? = some c.keys) ∧ Kept changed held.tail cs
  | _, [] => True

theorem land_carried (changed : Chunk → Bool) : ∀ (chunks : List Chunk) (held : Value),
    Kept changed held chunks → landed held (carried changed chunks) = keys chunks := by
  intro chunks
  induction chunks with
  | nil => intro held _; simp [landed, carried, keys]
  | cons c cs ih =>
    intro held ⟨here, rest⟩
    have next := ih _ rest
    simp only [carried, keys] at next ⊢
    cases moved : changed c with
    | true => simp [moved, landed, next]
    | false =>
      have same := here moved
      cases held with
      | nil => simp at same
      | cons h hs =>
        have got : h = c.keys := by simpa using same
        simp only [List.tail_cons] at next
        simp [moved, landed, got, next]

theorem kept_self (changed : Chunk → Bool) : ∀ chunks : List Chunk,
    Kept changed (keys chunks) chunks
  | [] => trivial
  | _ :: cs => ⟨fun _ => by simp [keys], by simpa [keys] using kept_self changed cs⟩

/-- An answer that brings every chunk lands on any device, whatever it holds. -/
theorem kept_whole (changed : Chunk → Bool) : ∀ (chunks : List Chunk) (held : Value),
    (carried changed chunks).all Option.isSome = true → Kept changed held chunks := by
  intro chunks
  induction chunks with
  | nil => intro _ _; trivial
  | cons c cs ih =>
    intro held all
    simp only [carried, List.map_cons, List.all_cons, Bool.and_eq_true] at all
    refine ⟨fun still => ?_, ih _ all.2⟩
    simp [still] at all

theorem kept_older (s t : Nat) (le : s ≤ t) : ∀ (chunks : List Chunk) (held : Value),
    Kept (since t) held chunks → Kept (since s) held chunks := by
  intro chunks
  induction chunks with
  | nil => intro _ _; trivial
  | cons c cs ih =>
    intro held ⟨here, rest⟩
    refine ⟨fun still => here ?_, ih _ rest⟩
    simp only [since, decide_eq_false_iff_not] at still ⊢
    omega

theorem kept_stamp (s version : Nat) (later : s < version) :
    ∀ (next : Value) (chunks : List Chunk) (held : Value),
    Kept (since s) held chunks → Kept (since s) held (stamp version chunks next) := by
  intro next
  induction next with
  | nil =>
    intro chunks held _
    cases chunks <;> simp [stamp, Kept]
  | cons n ns ih =>
    intro chunks held kept
    cases chunks with
    | nil =>
      refine ⟨fun still => ?_, ih [] _ trivial⟩
      simp only [since, decide_eq_false_iff_not] at still
      omega
    | cons c cs =>
      obtain ⟨here, rest⟩ := kept
      refine ⟨?_, ih cs _ rest⟩
      by_cases same : c.keys = n
      · simpa [same] using here
      · simp only [same, ite_false]
        intro still
        simp only [since, decide_eq_false_iff_not] at still
        omega

theorem kept_laid (s version : Nat) (later : s < version) : ∀ (value held : Value),
    Kept (since s) held (laid version value) := by
  intro value
  induction value with
  | nil => intro _; trivial
  | cons n ns ih =>
    intro held
    refine ⟨fun still => ?_, ih _⟩
    simp only [since, decide_eq_false_iff_not] at still
    omega

theorem keys_laid (version : Nat) (value : Value) : keys (laid version value) = value := by
  induction value <;> simp_all [keys, laid]

/-- Every chunk an answer sends is a chunk of the text it returns. -/
theorem shown_only (changed : Chunk → Bool) (chunks : List Chunk) (sent : List Nat)
    (member : some sent ∈ carried changed chunks) : sent ∈ keys chunks := by
  obtain ⟨c, inside, eq⟩ := List.mem_map.mp member
  split at eq
  · exact List.mem_map.mpr ⟨c, inside, Option.some.inj eq⟩
  · cases eq

/-! ## The deployment's text -/

/-- How a control version came to stand: by a fold, or laid again from a row's value that a plain
write left. A re-seed's nonce is derived from that value, so every reader names it alike. -/
inductive Mark where
  | fold
  | seed (value : Value)
deriving DecidableEq, Repr

structure Ver where
  counter : Nat
  mark : Mark
deriving DecidableEq, Repr

/-- What a row carries of its text: the version in its entry, and its value. -/
abbrev Pair := Ver × Value

structure Head where
  /-- The control's version, which the row's entry holds. -/
  ver : Ver
  /-- The versions it stood at before, which no reader holds: a run knows the version the text
  stands at and nothing of these. -/
  past : List Ver
  chunks : List Chunk
  /-- The row's value where a plain write left it other than the chunks render. No reader writes,
  so the control stands as it was until a push folds. -/
  outside : Option Value
  /-- The counter of each writer's last record the control folded. A record at or below it is
  judged: folded, or refused or retracted before one that folded, which its push answers. -/
  folded : Nat → Nat
  /-- The commit timestamp. -/
  time : Nat

/-- The text as every reader lays it: from the row, where a plain write moved it. A push that folds
writes it so. -/
def Head.adopt (h : Head) : Head :=
  match h.outside with
  | none => h
  | some value =>
    { h with
      ver := ⟨h.ver.counter + 1, .seed value⟩, past := h.ver :: h.past,
      chunks := laid (h.ver.counter + 1) value, outside := none }

inductive Event where
  /-- A push folds a record of `writer`, the next after `passed` it refused or retracted, leaving
  the chunks at `next`. -/
  | fold (writer passed : Nat) (next : Value)
  /-- A write outside any replicated function sets the row's value. -/
  | wrote (value : Value)
deriving DecidableEq, Repr

def Head.step (h : Head) : Event → Head
  | .wrote value =>
    { h with outside := if value = keys h.chunks then none else some value, time := h.time + 1 }
  | .fold writer passed next =>
    let a := h.adopt
    { ver := ⟨a.ver.counter + 1, .fold⟩, past := a.ver :: a.past,
      chunks := stamp (a.ver.counter + 1) a.chunks next, outside := none,
      folded := fun w => if w = writer then h.folded w + 1 + passed else h.folded w,
      time := h.time + 1 }

def Head.run (h : Head) (events : List Event) : Head := events.foldl Head.step h

/-- The version a reader finds the text at, its chunks, the versions it stood at, and the row's
pair. -/
def Head.at (h : Head) : Ver := h.adopt.ver
def Head.laid (h : Head) : List Chunk := h.adopt.chunks
def Head.line (h : Head) : List Ver := h.adopt.ver :: h.adopt.past
def Head.pair (h : Head) : Pair := (h.ver, keys h.laid)

structure Sane (h : Head) : Prop where
  folded : h.ver.mark = .fold
  under : ∀ v ∈ h.ver :: h.past, v.counter ≤ h.ver.counter
  moved : ∀ value, h.outside = some value → value ≠ keys h.chunks

theorem adopt_none (h : Head) (none : h.outside = none) : h.adopt = h := by
  simp [Head.adopt, none]

theorem adopt_some (h : Head) (value : Value) (some : h.outside = some value) :
    h.adopt = { h with
      ver := ⟨h.ver.counter + 1, .seed value⟩, past := h.ver :: h.past,
      chunks := laid (h.ver.counter + 1) value, outside := none } := by
  simp [Head.adopt, some]

theorem adopt_under (h : Head) (sane : Sane h) :
    h.ver.counter ≤ h.adopt.ver.counter ∧ h.adopt.folded = h.folded ∧
      (∀ v ∈ h.ver :: h.past, v ∈ h.adopt.ver :: h.adopt.past) ∧
      ∀ v ∈ h.adopt.ver :: h.adopt.past, v.counter ≤ h.adopt.ver.counter := by
  unfold Head.adopt
  split
  · exact ⟨Nat.le_refl _, rfl, fun _ m => m, sane.under⟩
  · refine ⟨Nat.le_succ _, rfl, fun v m => List.mem_cons_of_mem _ m, fun v member => ?_⟩
    rcases List.mem_cons.mp member with eq | old
    · simp [eq]
    · exact Nat.le_succ_of_le (sane.under v old)

theorem sane_step (h : Head) (sane : Sane h) (e : Event) : Sane (h.step e) := by
  cases e with
  | wrote value =>
    refine ⟨sane.folded, sane.under, fun v eq => ?_⟩
    simp only [Head.step] at eq ⊢
    split at eq
    · cases eq
    · next other => cases eq; exact other
  | fold writer passed next =>
    obtain ⟨_, _, _, under⟩ := adopt_under h sane
    refine ⟨rfl, fun v member => ?_, fun v eq => by simp [Head.step] at eq⟩
    rcases List.mem_cons.mp member with eq | old
    · simp [eq, Head.step]
    · exact Nat.le_succ_of_le (under v old)

theorem sane_run (events : List Event) : ∀ h : Head, Sane h → Sane (h.run events) := by
  induction events with
  | nil => exact fun _ sane => sane
  | cons e rest ih => exact fun h sane => ih _ (sane_step h sane e)

theorem time_run (events : List Event) :
    ∀ h : Head, (h.run events).time = h.time + events.length := by
  induction events with
  | nil => exact fun _ => rfl
  | cons e rest ih =>
    intro h
    have here : (h.step e).time = h.time + 1 := by cases e <;> rfl
    simp only [Head.run, List.foldl_cons, List.length_cons] at ih ⊢
    rw [ih, here]
    omega

theorem counter_step (h : Head) (sane : Sane h) (e : Event) :
    h.ver.counter ≤ (h.step e).ver.counter := by
  cases e with
  | wrote value => exact Nat.le_refl _
  | fold writer passed next => exact Nat.le_succ_of_le (adopt_under h sane).1

theorem counter_run (events : List Event) : ∀ h : Head, Sane h →
    h.ver.counter ≤ (h.run events).ver.counter := by
  induction events with
  | nil => exact fun _ _ => Nat.le_refl _
  | cons e rest ih =>
    exact fun h sane => Nat.le_trans (counter_step h sane e) (ih _ (sane_step h sane e))

theorem folded_run (events : List Event) (w : Nat) : ∀ h : Head,
    h.folded w ≤ (h.run events).folded w := by
  induction events with
  | nil => exact fun _ => Nat.le_refl _
  | cons e rest ih =>
    intro h
    refine Nat.le_trans ?_ (ih (h.step e))
    cases e with
    | wrote value => exact Nat.le_refl _
    | fold writer passed next => simp only [Head.step]; split <;> omega

/-- While the row's entry stands, nothing folded: the chunks and every writer's count stand. -/
theorem unfolded (events : List Event) : ∀ h : Head, Sane h →
    (h.run events).ver.counter = h.ver.counter →
    (h.run events).ver = h.ver ∧ (h.run events).chunks = h.chunks ∧
      (h.run events).folded = h.folded := by
  induction events with
  | nil => exact fun _ _ _ => ⟨rfl, rfl, rfl⟩
  | cons e rest ih =>
    intro h sane same
    have grows := counter_run rest (h.step e) (sane_step h sane e)
    cases e with
    | wrote value => exact ih _ (sane_step h sane _) same
    | fold writer passed next =>
      have up := (adopt_under h sane).1
      have stepped :
          (h.step (.fold writer passed next)).ver.counter = h.adopt.ver.counter + 1 := rfl
      simp only [Head.run, List.foldl_cons] at same grows
      omega

/-! ## A device at a snapshot, and every later one -/

/-- What a device that landed the text at version `u`, as `held`, has of a later head. -/
structure Follows (u : Ver) (held : Value) (h : Head) : Prop where
  sane : Sane h
  under : u.mark = .fold → u.counter ≤ h.ver.counter
  kept : u ∈ h.ver :: h.past → Kept (since u.counter) held h.chunks

/-- A re-seed is laid from the value its version names. -/
def Seeded (u : Ver) (held : Value) : Prop := ∀ value, u.mark = .seed value → held = value

theorem follows_adopt (u : Ver) (held : Value) (seeded : Seeded u held) (h : Head)
    (follows : Follows u held h) : u ∈ h.line → Kept (since u.counter) held h.laid := by
  unfold Head.line Head.laid Head.adopt
  split
  · exact follows.kept
  · next value _ =>
    intro member
    rcases List.mem_cons.mp member with eq | old
    · have same : held = value := seeded value (by simp [eq])
      rw [same]
      simpa [keys_laid] using kept_self (since u.counter) (laid (h.ver.counter + 1) value)
    · exact kept_laid _ _ (Nat.lt_succ_of_le (follows.sane.under u old)) _ _

theorem follows_step (u : Ver) (held : Value) (seeded : Seeded u held) (h : Head)
    (follows : Follows u held h) (e : Event) : Follows u held (h.step e) := by
  refine ⟨sane_step h follows.sane e, fun fold =>
    Nat.le_trans (follows.under fold) (counter_step h follows.sane e), ?_⟩
  cases e with
  | wrote value => exact follows.kept
  | fold writer passed next =>
    obtain ⟨up, _, _, under⟩ := adopt_under h follows.sane
    intro member
    rcases List.mem_cons.mp member with eq | old
    · have low := follows.under (by rw [eq]; rfl)
      have stepped : u.counter = h.adopt.ver.counter + 1 := by rw [eq]; rfl
      omega
    · exact kept_stamp _ _ (Nat.lt_succ_of_le (under u old)) next _ _
        (follows_adopt u held seeded h follows old)

theorem follows_run (u : Ver) (held : Value) (seeded : Seeded u held) (events : List Event) :
    ∀ h : Head, Follows u held h → Follows u held (h.run events) := by
  induction events with
  | nil => exact fun _ follows => follows
  | cons e rest ih => exact fun h follows => ih _ (follows_step u held seeded h follows e)

theorem seeded_at (h : Head) (sane : Sane h) : Seeded h.at (keys h.laid) := by
  intro value mark
  cases out : h.outside with
  | none =>
    rw [Head.at, adopt_none h out, sane.folded] at mark
    cases mark
  | some other =>
    simp only [Head.at, Head.laid, adopt_some h other out, Mark.seed.injEq] at mark ⊢
    simp [keys_laid, mark]

theorem follows_at (h : Head) (sane : Sane h) : Follows h.at (keys h.laid) h := by
  cases out : h.outside with
  | none =>
    simp only [Head.at, Head.laid, adopt_none h out]
    exact ⟨sane, fun _ => Nat.le_refl _, fun _ => kept_self _ _⟩
  | some value =>
    simp only [Head.at, Head.laid, adopt_some h value out]
    refine ⟨sane, fun mark => by simp at mark, fun member => ?_⟩
    exact absurd (sane.under _ member) (Nat.not_succ_le_self _)

/-- A device that landed the text at any snapshot holds, of every later one, each chunk unchanged
since the version it landed, while that version is one the text stood at. -/
theorem tracks (h : Head) (sane : Sane h) (events : List Event) :
    h.at ∈ (h.run events).line → Kept (since h.at.counter) (keys h.laid) (h.run events).laid :=
  follows_adopt _ _ (seeded_at h sane) _
    (follows_run _ _ (seeded_at h sane) events h (follows_at h sane))

theorem line_step (h : Head) (sane : Sane h) (e : Event) (v : Ver) (member : v ∈ h.ver :: h.past) :
    v ∈ (h.step e).ver :: (h.step e).past := by
  cases e with
  | wrote value => exact member
  | fold writer passed next => exact List.mem_cons_of_mem _ ((adopt_under h sane).2.2.1 v member)

/-- A version the control stood at stays one the text stood at. -/
theorem line_run (events : List Event) (v : Ver) : ∀ h : Head, Sane h → v ∈ h.ver :: h.past →
    v ∈ (h.run events).line := by
  induction events with
  | nil => exact fun h sane member => (adopt_under h sane).2.2.1 v member
  | cons e rest ih =>
    exact fun h sane member => ih _ (sane_step h sane e) (line_step h sane e v member)

/-- A row at the pair it stood at is the text as it stood: same version, chunks and counts. -/
theorem same_pair (h : Head) (sane : Sane h) (events : List Event)
    (same : (h.run events).pair = h.pair) :
    (h.run events).at = h.at ∧ keys (h.run events).laid = keys h.laid ∧
      (h.run events).folded = h.folded := by
  have later := sane_run events h sane
  simp only [Head.pair, Prod.mk.injEq] at same
  obtain ⟨ver, chunks, folded⟩ := unfolded events h sane (by rw [same.1])
  refine ⟨?_, same.2, folded⟩
  have value := same.2
  simp only [Head.laid] at value
  cases first : h.outside with
  | none =>
    cases second : (h.run events).outside with
    | none => simp only [Head.at, adopt_none _ first, adopt_none _ second]; exact ver
    | some other =>
      rw [adopt_none _ first, adopt_some _ other second] at value
      simp only [keys_laid] at value
      exact absurd (by rw [value, chunks]) (later.moved other second)
  | some mine =>
    cases second : (h.run events).outside with
    | none =>
      rw [adopt_some _ mine first, adopt_none _ second] at value
      simp only [keys_laid] at value
      exact absurd (by rw [← value, chunks]) (sane.moved mine first)
    | some other =>
      rw [adopt_some _ mine first, adopt_some _ other second] at value
      simp only [keys_laid] at value
      simp [Head.at, adopt_some _ mine first, adopt_some _ other second, ver, value]

/-! ## What a subscription names and its run brings -/

structure Names where
  /-- The device's own writer, and every other whose unmerged records it holds. -/
  writers : List Nat
  /-- The control version its chunks stand at, none where it holds no chunk. -/
  ver : Option Ver
  /-- The pair of the row those chunks landed with, named only where their answer counted every
  writer named. It serves to skip a read. -/
  pair : Option Pair
deriving DecidableEq, Repr

inductive Brought where
  /-- The row's pair is the pair named: nothing read. -/
  | skipped
  /-- Left out for room. -/
  | left
  /-- The version the text stands at, its chunk list with each changed chunk, and for each writer
  named the counter of its last record folded. -/
  | chunks (to : Ver) (sent : List (Option (List Nat))) (counts : List (Nat × Nat))
deriving DecidableEq, Repr

structure Answer where
  time : Nat
  names : Names
  pair : Pair
  brought : Brought
deriving DecidableEq, Repr

/-- The chunks changed since the version named. The run holds none of the text's past: of a version
named it reads whether it is a re-seed, and whether it is the one the text stands at. A fold's
counter is passed once. A re-seed no control wrote shares its counter with whatever stands there
next, so one that is not the text's now is brought every chunk, as no version named is. -/
def Head.changed (h : Head) : Option Ver → Chunk → Bool
  | none => every
  | some ⟨counter, .fold⟩ => since counter
  | some ⟨counter, .seed value⟩ =>
    if (⟨counter, .seed value⟩ : Ver) = h.at then since counter else every

def Head.counts (h : Head) (writers : List Nat) : List (Nat × Nat) :=
  writers.map fun w => (w, h.folded w)

/-- One run of a page that returns the row, in its own snapshot. -/
def Head.answer (h : Head) (names : Names) (room : Bool) : Answer :=
  { time := h.time, names, pair := h.pair,
    brought :=
      if names.pair = some h.pair then .skipped
      else if room then
        .chunks h.at (carried (h.changed names.ver) h.laid) (h.counts names.writers)
      else .left }

/-! ## The device -/

structure Rec where
  writer : Nat
  index : Nat
  /-- Made on this device, and not placed from a peer's frame. -/
  own : Bool
deriving DecidableEq, Repr

structure Held where
  ver : Ver
  keys : Value
  /-- The pair of the row the chunks landed with. -/
  pair : Pair
  /-- The snapshot they were read at. -/
  time : Nat
  /-- The counter of each counted writer's last record they hold. -/
  counts : List (Nat × Nat)
deriving DecidableEq, Repr

/-- How a text's row stands to its chunks. -/
inductive Row where
  /-- Landed with them. -/
  | step
  /-- A later row landed without them, a text brought before this one leaving no room: its watch
  keeps the answer it showed (docs/spec/queries/watches.yaml, Late), and the device records edits
  over that fold (docs/spec/fields/base.yaml, Trailed). -/
  | withheld
  /-- The limit: shown as the query returned it, ahead of chunks that never fit. The device
  records no edit of it. -/
  | ahead
deriving DecidableEq, Repr

structure Device where
  held : Option Held
  /-- Records it holds over the text, unmerged as far as it knows. -/
  pending : List Rec
  /-- Records refused, each kept as a rejected revision. -/
  rejected : List Rec
  row : Row
deriving DecidableEq, Repr

def counted (counts : List (Nat × Nat)) (r : Rec) : Bool := (counts.lookup r.writer).isSome

/-- The chunks do not hold the record, as far as their counts say. -/
def unheld (counts : List (Nat × Nat)) (r : Rec) : Bool :=
  match counts.lookup r.writer with
  | some count => decide (count < r.index)
  | none => true

/-- The device holds chunks of a later snapshot than `time`. -/
def Device.newer (d : Device) (time : Nat) : Bool :=
  d.held.any fun held => decide (time < held.time)

/-- Its chunks stand at `pair`. -/
def Device.at (d : Device) (pair : Pair) : Bool := d.held.any fun held => decide (held.pair = pair)

/-- What a run brought lands on this device: every chunk on any device, and the chunks changed
since a version on a device that holds that version, or since a fold on a device at a later fold.
A device at a re-seed is at no later version of anything, and a re-seed is no earlier version of
anything: a plain write may have put the row back. -/
def Device.fits (d : Device) (named : Option Ver) (sent : List (Option (List Nat))) : Bool :=
  sent.all Option.isSome ||
    match d.held, named with
    | some held, some s =>
      decide (held.ver = s) ||
        (decide (held.ver.mark = .fold) && decide (s.mark = .fold) &&
          decide (s.counter ≤ held.ver.counter))
    | _, _ => false

/-- One answer's text lands, or it does not bring this device into step (`none`). Chunks read at
an older snapshot than the device holds replace nothing. -/
def Device.land (d : Device) (a : Answer) : Option Device :=
  if d.newer a.time then some d else
  match a.brought with
  | .skipped =>
    if d.at a.pair then
      some { d with held := d.held.map ({ · with time := a.time }), row := .step }
    else none
  | .left => none
  | .chunks to sent counts =>
    if d.fits a.names.ver sent && d.pending.all (counted counts) then
      some { d with
        held := some ⟨to, landed ((d.held.map (·.keys)).getD []) sent, a.pair, a.time, counts⟩,
        pending := d.pending.filter (unheld counts), row := .step }
    else none

/-- The device holds the text as the head stood. -/
def Shows (d : Device) (h : Head) : Prop :=
  ∃ held, d.held = some held ∧ held.ver = h.at ∧ held.keys = keys h.laid ∧ held.pair = h.pair ∧
    held.time = h.time ∧ ∀ w count, held.counts.lookup w = some count → count = h.folded w

/-- The records that stand over the chunks: the device's own, and those of each writer the chunks'
answer counted. A record placed from a peer whose writer no answer counted waits for one that
does. -/
def Device.over (d : Device) : List Rec :=
  match d.held with
  | none => []
  | some held => d.pending.filter fun r => r.own || counted held.counts r

/-- What the screen shows over the text: nothing over a row shown ahead of the chunks. -/
def Device.shown (d : Device) : List Rec :=
  match d.row with
  | .ahead => []
  | _ => d.over

/-- No record over the chunks is one its writer's count reached: no edit shows twice. -/
def Once (d : Device) (h : Head) : Prop := ∀ r ∈ d.over, h.folded r.writer < r.index

theorem kept_every : ∀ (chunks : List Chunk) (held : Value), Kept every held chunks
  | [], _ => trivial
  | _ :: cs, _ => ⟨fun still => by simp [every] at still, kept_every cs _⟩

theorem fold_at (h : Head) (fold : h.at.mark = .fold) : h.at = h.ver := by
  cases out : h.outside with
  | none => rw [Head.at, adopt_none h out]
  | some value => rw [Head.at, adopt_some h value out] at fold; cases fold

theorem lookup_counts (f : Nat → Nat) (w count : Nat) : ∀ writers : List Nat,
    (writers.map fun w => (w, f w)).lookup w = some count → count = f w := by
  intro writers
  induction writers with
  | nil => intro found; simp at found
  | cons x xs ih =>
    intro found
    simp only [List.map_cons, List.lookup_cons] at found
    split at found
    · next eq => simp only [beq_iff_eq] at eq; cases found; rw [eq]
    · exact ih found

theorem lookup_named (f : Nat → Nat) (w : Nat) : ∀ writers : List Nat, w ∈ writers →
    ((writers.map fun w => (w, f w)).lookup w).isSome = true := by
  intro writers
  induction writers with
  | nil => intro member; simp at member
  | cons x xs ih =>
    intro member
    simp only [List.map_cons, List.lookup_cons]
    split
    · rfl
    · next other =>
      simp only [beq_eq_false_iff_ne, ne_eq] at other
      exact ih ((List.mem_cons.mp member).resolve_left other)

theorem fits_kept (h : Head) (sane : Sane h) (d : Device) (at_ : d.held = none ∨ Shows d h)
    (events : List Event) (named : Option Ver)
    (fits : d.fits named (carried ((h.run events).changed named) (h.run events).laid) = true) :
    Kept ((h.run events).changed named) ((d.held.map (·.keys)).getD []) (h.run events).laid := by
  unfold Device.fits at fits
  rcases Bool.or_eq_true_iff.mp fits with whole | reached
  · exact kept_whole _ _ _ whole
  · rcases at_ with none | ⟨held, some, ver, keys, _⟩
    · simp [none] at reached
    · cases named with
      | none => simp [some] at reached
      | some s =>
        simp only [some, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq] at reached
        simp only [some, Option.map_some, Option.getD_some, keys]
        have on := line_run events h.ver h sane (List.mem_cons_self ..)
        obtain ⟨counter, mark⟩ := s
        cases mark with
        | fold =>
          simp only [Head.changed]
          rcases reached with same | ⟨⟨fold, _⟩, low⟩
          · rw [ver] at same
            rw [← fold_at h (by rw [same])] at on
            have kept := tracks h sane events on
            rw [same] at kept
            exact kept
          · rw [ver] at fold low
            rw [← fold_at h fold] at on
            exact kept_older _ _ low _ _ (tracks h sane events on)
        | seed value =>
          simp only [Head.changed]
          split
          · next current =>
            rcases reached with same | ⟨⟨_, fold⟩, _⟩
            · rw [ver] at same
              have kept := tracks h sane events (by rw [same, current]; exact List.mem_cons_self ..)
              rw [same] at kept
              exact kept
            · simp at fold
          · exact kept_every _ _

/-- An answer of any later snapshot that lands leaves the device holding the text as it stands
there, with no record over the chunks that its writer's count reached, and having dropped only
records it reached. -/
theorem lands (h : Head) (sane : Sane h) (d : Device) (at_ : d.held = none ∨ Shows d h)
    (events : List Event) (names : Names) (room : Bool) (d' : Device)
    (landed : d.land ((h.run events).answer names room) = some d') :
    Shows d' (h.run events) ∧ (Once d h → Once d' (h.run events)) ∧
      ∀ r ∈ d.pending, r ∉ d'.pending → r.index ≤ (h.run events).folded r.writer := by
  have newer : d.newer ((h.run events).answer names room).time = false := by
    rcases at_ with none | ⟨held, some, _, _, _, time, _⟩
    · simp [Device.newer, none]
    · simp only [Device.newer, some, Option.any_some, Head.answer, time_run, time,
        decide_eq_false_iff_not]
      omega
  unfold Device.land at landed
  rw [newer] at landed
  simp only [Bool.false_eq_true, ite_false] at landed
  by_cases skip : names.pair = some (h.run events).pair
  · simp only [Head.answer, skip, ite_true] at landed
    rcases at_ with none | ⟨held, some, ver, keys, pair, time, counts⟩
    · simp [Device.at, none] at landed
    · simp only [Device.at, some, Option.any_some, decide_eq_true_eq, Option.map_some] at landed
      split at landed
      · next same =>
        cases landed
        obtain ⟨at', keys', folded'⟩ := same_pair h sane events (by rw [← same, pair])
        refine ⟨⟨{ held with time := (h.run events).time }, rfl, by rw [at']; exact ver,
          by rw [keys']; exact keys, same, rfl,
          fun w c found => by rw [folded']; exact counts w c found⟩,
          fun once r member => ?_, fun r member gone => absurd member gone⟩
        rw [folded']
        exact once r (by simpa [Device.over, some] using member)
      · cases landed
  · cases room with
    | false => simp [Head.answer, skip] at landed
    | true =>
      simp only [Head.answer, skip, ite_false, ite_true] at landed
      split at landed
      · next cond =>
        cases landed
        obtain ⟨fits, all⟩ := Bool.and_eq_true_iff.mp cond
        refine ⟨⟨_, rfl, rfl, land_carried _ _ _ (fits_kept h sane d at_ events names.ver fits), rfl,
          rfl, fun w c found => lookup_counts _ w c _ found⟩, fun _ r member => ?_,
          fun r member gone => ?_⟩
        · simp only [Device.over, List.mem_filter] at member
          have named := List.all_eq_true.mp all r member.1.1
          have clear := member.1.2
          unfold counted at named
          unfold unheld at clear
          cases found : ((h.run events).counts names.writers).lookup r.writer with
          | none => simp [found] at named
          | some c =>
            simp only [found, decide_eq_true_eq] at clear
            rw [← lookup_counts _ _ _ _ found]
            exact clear
        · have dropped : unheld ((h.run events).counts names.writers) r = false := by
            cases keep : unheld ((h.run events).counts names.writers) r with
            | false => rfl
            | true => exact absurd (List.mem_filter.mpr ⟨member, keep⟩) gone
          unfold unheld at dropped
          cases found : ((h.run events).counts names.writers).lookup r.writer with
          | none => simp [found] at dropped
          | some c =>
            simp only [found, decide_eq_false_iff_not] at dropped
            rw [← lookup_counts _ _ _ _ found]
            omega
      · cases landed

/-- Row and text land from one snapshot, whatever folded or was written since the device's. -/
theorem in_step (h : Head) (sane : Sane h) (d : Device) (at_ : d.held = none ∨ Shows d h)
    (events : List Event) (names : Names) (room : Bool) (d' : Device)
    (landed : d.land ((h.run events).answer names room) = some d') : Shows d' (h.run events) :=
  (lands h sane d at_ events names room d' landed).1

/-- No edit shows twice. -/
theorem once (h : Head) (sane : Sane h) (d : Device) (at_ : d.held = none ∨ Shows d h)
    (clean : Once d h) (events : List Event) (names : Names) (room : Bool) (d' : Device)
    (landed : d.land ((h.run events).answer names room) = some d') : Once d' (h.run events) :=
  (lands h sane d at_ events names room d' landed).2.1 clean

/-- No record is dropped but one its writer's count reached: folded, or judged before one that
folded. Dropping takes it from over the text; its revision settles by its push's answer. -/
theorem kept (h : Head) (sane : Sane h) (d : Device) (at_ : d.held = none ∨ Shows d h)
    (events : List Event) (names : Names) (room : Bool) (d' : Device)
    (landed : d.land ((h.run events).answer names room) = some d') (r : Rec)
    (member : r ∈ d.pending)
    (unfolded : (h.run events).folded r.writer < r.index) : r ∈ d'.pending := by
  cases Decidable.em (r ∈ d'.pending) with
  | inl inside => exact inside
  | inr gone =>
    have := (lands h sane d at_ events names room d' landed).2.2 r member gone
    omega

/-- Chunks read at an older snapshot than the device holds replace nothing. -/
theorem older (d : Device) (held : Held) (holds : d.held = some held) (a : Answer)
    (old : a.time < held.time) : d.land a = some d := by
  simp [Device.land, Device.newer, holds, old]

/-! ## Records made and placed between answers -/

def Device.make (d : Device) (writer index : Nat) : Device :=
  { d with pending := ⟨writer, index, true⟩ :: d.pending }

/-- A peer's frame places a record: dropped where the chunks' count says they hold it. -/
def Device.place (d : Device) (writer index : Nat) : Device :=
  if d.held.any (fun held => !unheld held.counts ⟨writer, index, false⟩) then d
  else { d with pending := ⟨writer, index, false⟩ :: d.pending }

/-- A record the device makes shows at once: nothing folded it before it was made. -/
theorem make_once (d : Device) (h : Head) (clean : Once d h) (writer index : Nat)
    (fresh : h.folded writer < index) : Once (d.make writer index) h := by
  intro r member
  cases some : d.held with
  | none => simp [Device.over, Device.make, some] at member
  | some held =>
    simp only [Device.over, Device.make, some, List.mem_filter, List.mem_cons] at member
    rcases member.1 with new | old
    · rw [new]; exact fresh
    · exact clean r (by simp only [Device.over, some, List.mem_filter]; exact ⟨old, member.2⟩)

/-- A placed record shows only where the chunks' count says they do not hold it. -/
theorem place_once (d : Device) (h : Head) (at_ : d.held = none ∨ Shows d h) (clean : Once d h)
    (writer index : Nat) : Once (d.place writer index) h := by
  unfold Device.place
  split
  · exact clean
  · next keep =>
    intro r member
    rcases at_ with none | ⟨held, some, _, _, _, _, counts⟩
    · simp [Device.over, none] at member
    · simp only [Device.over, some, List.mem_filter, List.mem_cons] at member
      rcases member.1 with new | old
      · simp only [some, Option.any_some, Bool.not_eq_true', Bool.not_eq_false] at keep
        have named := member.2
        rw [new] at named ⊢
        simp only [Bool.false_or, counted] at named
        unfold unheld at keep
        cases found : held.counts.lookup writer with
        | none => simp [found] at named
        | some c =>
          simp only [found, decide_eq_true_eq] at keep
          rw [← counts writer c found]
          exact keep
      · exact clean r (by simp only [Device.over, some, List.mem_filter]; exact ⟨old, member.2⟩)

/-! ## Subscribing again -/

/-- What the device would name now. -/
def Device.names (d : Device) (mine : Nat) : Names :=
  { writers := mine :: d.pending.map (·.writer),
    ver := d.held.map (·.ver),
    pair := d.held.bind fun held =>
      if (mine :: d.pending.map (·.writer)).all (fun w => (held.counts.lookup w).isSome) then
        some held.pair
      else none }

/-- The names serve the device: they name every writer whose record it holds, a pair only where
every record's writer is counted, and a version its chunks can take an answer from. A re-seed named
serves only the device at it. -/
def Device.served (d : Device) (mine : Nat) (names : Names) : Bool :=
  (d.names mine).writers.all (fun w => decide (w ∈ names.writers)) &&
    (names.pair.isNone ||
      match d.held with
      | some held => d.pending.all (counted held.counts)
      | none => true) &&
    match d.held, names.ver with
    | none, none => true
    | some held, some s =>
      decide (held.ver = s) ||
        (decide (held.ver.mark = .fold) && decide (s.mark = .fold) &&
          decide (s.counter ≤ held.ver.counter))
    | _, _ => false

/-- The device subscribes the page again: the names no longer serve it, or an answer under them did
not land, and only where what it would name differs. -/
def Device.again (d : Device) (mine : Nat) (names : Names) (unlanded : Bool) : Bool :=
  (!d.served mine names || unlanded) && decide (d.names mine ≠ names)

/-- What a device names serves it, so it subscribes again at most once for what it holds: a text
left out under names that are current is asked for by no new subscription. -/
theorem names_serve (d : Device) (mine : Nat) :
    d.served mine (d.names mine) = true ∧
      ∀ unlanded, d.again mine (d.names mine) unlanded = false := by
  refine ⟨?_, fun unlanded => by simp [Device.again]⟩
  have writers :
      (d.names mine).writers.all (fun w => decide (w ∈ (d.names mine).writers)) = true := by
    rw [List.all_eq_true]
    intro w member
    simpa using member
  unfold Device.served
  rw [writers]
  cases some : d.held with
  | none => simp [Device.names, some]
  | some held =>
    by_cases all :
        (mine :: d.pending.map (·.writer)).all (fun w => (held.counts.lookup w).isSome) = true
    · have each : d.pending.all (counted held.counts) = true := by
        rw [List.all_eq_true]
        intro r member
        exact List.all_eq_true.mp all r.writer
          (List.mem_cons_of_mem _ (List.mem_map.mpr ⟨r, member, rfl⟩))
      simp [Device.names, some, each]
    · simp only [Device.names, some, Option.bind_some, all]
      simp

theorem carried_every (chunks : List Chunk) :
    (carried every chunks).all Option.isSome = true := by
  simp [carried, every]

/-- An answer that brought the text under names that serve the device lands: a transition is held
only where the device subscribes again. -/
theorem served_lands (d : Device) (mine : Nat) (names : Names)
    (served : d.served mine names = true) (h : Head) (to : Ver) (sent : List (Option (List Nat)))
    (counts : List (Nat × Nat)) (brought : (h.answer names true).brought = .chunks to sent counts) :
    (d.land (h.answer names true)).isSome = true := by
  unfold Device.land
  split
  · rfl
  · rw [brought]
    simp only [Head.answer] at brought
    split at brought
    · cases brought
    · simp only [ite_true, Brought.chunks.injEq] at brought
      obtain ⟨_, sent', counts'⟩ := brought
      simp only [Device.served, Bool.and_eq_true] at served
      obtain ⟨⟨writers, _⟩, reach⟩ := served
      have fits : d.fits (h.answer names true).names.ver sent = true := by
        unfold Device.fits
        simp only [Head.answer]
        cases some : d.held with
        | none =>
          cases named : names.ver with
          | none => simp [← sent', Head.changed, named, carried_every]
          | some s => simp [some, named] at reach
        | some held =>
          cases named : names.ver with
          | none => simp [some, named] at reach
          | some s => simp only [some, named] at reach; simp [reach]
      have all : d.pending.all (counted counts) = true := by
        rw [List.all_eq_true]
        intro r member
        have inside := List.all_eq_true.mp writers r.writer
          (List.mem_cons_of_mem _ (List.mem_map.mpr ⟨r, member, rfl⟩))
        rw [← counts']
        exact lookup_named _ _ _ (by simpa using inside)
      simp [fits, all]

/-- A record of a writer the device has no count for names no pair, so the next run with room
reads the text and counts it. -/
theorem uncounted_reads (d : Device) (mine : Nat) (held : Held) (some : d.held = some held)
    (r : Rec) (member : r ∈ d.pending) (uncounted : counted held.counts r = false) (h : Head) :
    (d.names mine).pair = none ∧
      (h.answer (d.names mine) true).brought =
        .chunks h.at (carried (h.changed (d.names mine).ver) h.laid)
          (h.counts (d.names mine).writers) ∧
      counted (h.counts (d.names mine).writers) r = true := by
  have bare : (d.names mine).pair = none := by
    simp only [Device.names, some, Option.bind_some, ite_eq_right_iff]
    intro all
    have named := List.all_eq_true.mp all r.writer
      (List.mem_cons_of_mem _ (List.mem_map.mpr ⟨r, member, rfl⟩))
    simp [counted, named] at uncounted
  refine ⟨bare, by simp [Head.answer, bare], ?_⟩
  exact lookup_named _ _ _ (List.mem_cons_of_mem _ (List.mem_map.mpr ⟨r, member, rfl⟩))

/-! ## A transition -/

/-- One more answer of a transition, after those that landed. -/
def Device.next (d : Device) (got : Option Device) (a : Answer) : Option Device :=
  match (got.getD d).land a with
  | some next => some next
  | none => got

/-- A transition's answers are of one snapshot. Its rows land once, with the text each answer that
lands on the device brings, in turn; where none lands, the transition does not. -/
def Device.take (d : Device) (answers : List Answer) : Option Device := answers.foldl d.next none

/-- The transition is the unit: whichever pages' answers land, the row and the text stand at its
one snapshot, and no record over the chunks is one they hold. -/
theorem take_whole (h : Head) (sane : Sane h) (d : Device) (at_ : d.held = none ∨ Shows d h)
    (clean : Once d h) (events : List Event) (answers : List Answer)
    (made : ∀ a ∈ answers, ∃ names room, a = (h.run events).answer names room) (d' : Device)
    (took : d.take answers = some d') : Shows d' (h.run events) ∧ Once d' (h.run events) := by
  have each : ∀ (answers : List Answer) (got : Option Device),
      (∀ a ∈ answers, ∃ names room, a = (h.run events).answer names room) →
      (∀ g, got = some g → Shows g (h.run events) ∧ Once g (h.run events)) →
      answers.foldl d.next got = some d' →
      Shows d' (h.run events) ∧ Once d' (h.run events) := by
    intro answers
    induction answers with
    | nil => exact fun got _ landed took => landed d' took
    | cons a rest ih =>
      intro got made landed took
      obtain ⟨names, room, eq⟩ := made a (List.mem_cons_self ..)
      refine ih _ (fun a member => made a (List.mem_cons_of_mem _ member)) (fun g next => ?_) took
      unfold Device.next at next
      split at next
      · next step lands_ =>
        cases next
        rw [eq] at lands_
        cases got with
        | none =>
          have both := lands h sane d at_ events names room g lands_
          exact ⟨both.1, both.2.1 clean⟩
        | some before =>
          obtain ⟨shows, once⟩ := landed before rfl
          have both := lands (h.run events) (sane_run events h sane) before (Or.inr shows) [] names
            room g lands_
          exact ⟨both.1, both.2.1 once⟩
      · exact landed g next
  exact each answers none made (fun g none => by cases none) took

/-- Under the names a device would give now, every answer lands but one that left the text out for
room: a held transition never waits on a subscription that cannot end the wait. -/
theorem current_lands (d : Device) (mine : Nat) (h : Head) (room : Bool)
    (brought : (h.answer (d.names mine) room).brought ≠ .left) :
    (d.land (h.answer (d.names mine) room)).isSome = true := by
  by_cases skip : (d.names mine).pair = some h.pair
  · unfold Device.land
    split
    · rfl
    · have at_ : d.at h.pair = true := by
        simp only [Device.names] at skip
        cases some : d.held with
        | none => simp [some] at skip
        | some held =>
          simp only [some, Option.bind_some] at skip
          split at skip
          · simpa [Device.at, some] using skip
          · cases skip
      simp [Head.answer, skip, at_]
  · cases room with
    | false => simp [Head.answer, skip] at brought
    | true =>
      exact served_lands d mine _ (names_serve d mine).1 h h.at
        (carried (h.changed (d.names mine).ver) h.laid) (h.counts (d.names mine).writers)
        (by simp [Head.answer, skip])

/-- A transition is held under other names than the device would give: it subscribes again. -/
theorem held_asks (d : Device) (mine : Nat) (names : Names) (h : Head) (room : Bool)
    (brought : (h.answer names room).brought ≠ .left)
    (held : d.land (h.answer names room) = none) : d.names mine ≠ names := by
  intro same
  have lands := current_lands d mine h room (same ▸ brought)
  rw [same, held] at lands
  cases lands

/-- An answer that does not land, and left nothing out, subscribes the page again. -/
theorem unlanded_asks (d : Device) (mine : Nat) (names : Names) (h : Head) (room : Bool)
    (brought : (h.answer names room).brought ≠ .left)
    (held : d.land (h.answer names room) = none) : d.again mine names true = true := by
  simp [Device.again, held_asks d mine names h room brought held]

/-- A re-seed named stops serving once the device moves past it. -/
theorem seed_passes (d : Device) (mine : Nat) (names : Names) (held : Held)
    (holds : d.held = some held) (s : Ver) (named : names.ver = some s) (value : Value)
    (seed : s.mark = .seed value) (moved : held.ver ≠ s) : d.served mine names = false := by
  simp [Device.served, holds, named, moved, seed]

/-- A landing at a fold at or past the fold named leaves the names serving: a device beside any
number of writers, or typing alone, subscribes its page once. A re-seed, a new writer, a dropped
text or a text left out for room subscribes it again. -/
theorem fold_serves (d : Device) (mine : Nat) (names : Names) (served : d.served mine names = true)
    (h : Head) (d' : Device) (landed : d.land (h.answer names true) = some d')
    (fold : h.at.mark = .fold)
    (past : ∀ s, names.ver = some s → s.mark = .fold ∧ s.counter ≤ h.at.counter)
    (named : names.ver.isSome = true) : d'.served mine names = true := by
  obtain ⟨s, ver⟩ := Option.isSome_iff_exists.mp named
  unfold Device.land at landed
  split at landed
  · cases landed; exact served
  · by_cases skip : names.pair = some h.pair
    · simp only [Head.answer, skip, ite_true] at landed
      split at landed
      · cases landed
        cases some : d.held with
        | none => simp [Device.served, Device.names, some, ver] at served
        | some held => simpa [Device.served, Device.names, some, ver] using served
      · cases landed
    · simp only [Head.answer, skip, ite_false, ite_true] at landed
      split at landed
      · next cond =>
        cases landed
        simp only [Device.served, Bool.and_eq_true] at served
        obtain ⟨⟨writers, _⟩, _⟩ := served
        obtain ⟨early, low⟩ := past s ver
        have inside : ∀ r ∈ d.pending.filter (unheld (h.counts names.writers)),
            r.writer ∈ names.writers := fun r member => by
          simpa using List.all_eq_true.mp writers r.writer
            (List.mem_cons_of_mem _ (List.mem_map.mpr ⟨r, (List.mem_filter.mp member).1, rfl⟩))
        have mine' : mine ∈ names.writers := by
          simpa using List.all_eq_true.mp writers mine (List.mem_cons_self ..)
        simp only [Device.served, Device.names, ver, fold, early, low, decide_true, Bool.and_true,
          Bool.or_true, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq, List.mem_cons,
          List.mem_map, Bool.or_eq_true]
        refine ⟨fun w member => ?_, ?_⟩
        · rcases member with eq | ⟨r, member, eq⟩
          · rw [eq]; exact mine'
          · rw [← eq]; exact inside r member
        · exact Or.inr fun r member => lookup_named _ _ _ (inside r member)
      · cases landed

/-! ## The refused rules -/

/-- One text of one chunk, and a device that holds it. -/
def start : Head := ⟨⟨0, .fold⟩, [], [⟨0, [1]⟩], none, fun _ => 0, 0⟩

def reader : Device := ⟨some ⟨⟨0, .fold⟩, [[1]], (⟨0, .fold⟩, [[1]]), 0, [(1, 0)]⟩, [], [], .step⟩

/-- A write outside any replicated function sets another text, and a second puts the first back. -/
def written : Head := start.step (.wrote [[2]])
def reverted : Head := written.step (.wrote [[1]])

/-- A plain write removes the field: its row holds the kind's empty value, a write as any other. -/
def removed : Head := start.step (.wrote [])

/-- The run brings a text its row no longer holds, every chunk of the empty value, and the device
lands holding none of the old. Refused: a run that reads only the fields a row holds, which leaves
the device at chunks its row no longer shows, under names that still serve. -/
theorem removed_lands :
    (removed.answer (reader.names 1) true).brought ≠ .skipped ∧
      (reader.land (removed.answer (reader.names 1) true)).map (·.held.map (·.keys))
        = some (some []) ∧
      reader.served 1 (reader.names 1) = true := by
  decide

/-- The device once it landed the re-seed, under the names it subscribed with. -/
def reseeded : Device :=
  ⟨some ⟨⟨1, .seed [[2]]⟩, [[2]], (⟨0, .fold⟩, [[2]]), 1, [(1, 0)]⟩, [], [], .step⟩

/-- Refused: an answer lands on a device at the version named or any later one. -/
def loose (d : Device) (a : Answer) : Option Value :=
  match a.brought with
  | .chunks _ sent _ => some (landed ((d.held.map (·.keys)).getD []) sent)
  | _ => d.held.map (·.keys)

/-- The row is back at the pair the subscription names, so its run reads nothing, and naming no
pair it brings no chunk, for none changed since the version named: either way the device is left
at the text the plain write took back (`loose`). Here neither answer lands, the device subscribes
again naming the re-seed it holds, the text never stood there, and the run brings every chunk. -/
theorem reverted_write :
    reader.land (written.answer (reader.names 1) true) = some reseeded ∧
      (reverted.answer (reader.names 1) true).brought = .skipped ∧
      loose reseeded (reverted.answer (reader.names 1) true) = some [[2]] ∧
      loose reseeded (reverted.answer { reader.names 1 with pair := none } true) = some [[2]] ∧
      reseeded.land (reverted.answer (reader.names 1) true) = none ∧
      reseeded.land (reverted.answer { reader.names 1 with pair := none } true) = none ∧
      reseeded.again 1 (reader.names 1) false = true ∧
      (reseeded.land (reverted.answer (reseeded.names 1) true)).map (·.held.map (·.keys))
        = some (some [[1]]) := by
  decide

/-- Refused: the version named is the one in the pair's entry. The device at the re-seed names the
entry its row kept, the run brings what changed since it, which is nothing, and every subscription
after names the same. -/
theorem entry_named :
    let names : Names := { reseeded.names 1 with ver := some ⟨0, .fold⟩ }
    (reverted.answer names true).brought = .chunks ⟨0, .fold⟩ [none] [(1, 0)] ∧
      loose reseeded (reverted.answer names true) = some [[2]] ∧
      reseeded.land (reverted.answer names true) = none := by
  decide

/-- Refused: the chunks changed since the counter of whatever version is named. A device lands a
plain write's re-seed and names it. A second write puts the row back, so no control ever holds that
re-seed, and two folds follow, the first at the re-seed's counter. Since that counter the run
brings the second fold's chunk alone, beside a chunk of the text the write took back. Here the
re-seed named is not the text's, and the run brings every chunk. -/
theorem counter_reused :
    let h : Head := ⟨⟨0, .fold⟩, [], [⟨0, [1]⟩, ⟨0, [2]⟩], none, fun _ => 0, 0⟩
    let seen := h.step (.wrote [[9], [2]])
    let d : Device :=
      ⟨some ⟨⟨1, .seed [[9], [2]]⟩, [[9], [2]], seen.pair, 1, [(1, 0)]⟩, [], [], .step⟩
    let later := ((seen.step (.wrote [[1], [2]])).step (.fold 7 0 [[1], [2, 3]])).step
      (.fold 7 0 [[1], [2, 3, 4]])
    (Device.mk none [] [] .step).land (seen.answer ⟨[1], none, none⟩ true) = some d ∧
      later.at = ⟨2, .fold⟩ ∧
      landed [[9], [2]] (carried (since 1) later.laid) = [[9], [2, 3, 4]] ∧
      (d.land (later.answer (d.names 1) true)).map (·.held.map (·.keys))
        = some (some [[1], [2, 3, 4]]) := by
  decide

/-- The device's first record is refused, which its push answers, and its second folds. The count
is the second's counter and the landing drops it. Refused, the number of records folded: it says
one, and the second record stands over chunks that hold it. -/
theorem counted_through :
    let h := start.step (.fold 1 1 [[1, 9]])
    let d : Device := { reader with pending := [⟨1, 2, true⟩] }
    h.folded 1 = 2 ∧ (d.land (h.answer (d.names 1) true)).map (·.pending) = some [] ∧
      unheld [(1, 1)] ⟨1, 2, true⟩ = true := by
  decide

/-- A device holds a peer's record whose writer nothing folded. The run counts that writer at
zero, the answer lands and the record shows. Refused, a run that counts only writers with a record
folded: its answer does not land, the device would name what it names, and nothing ends the
wait. -/
theorem omitted_strands :
    let d : Device := { reader with pending := [⟨7, 1, false⟩] }
    let h := start.step (.fold 1 0 [[1, 5]])
    let whole := h.answer (d.names 1) true
    let short : Answer := { whole with brought := .chunks h.at [some [1, 5]] [(1, 1)] }
    (d.land whole).map (·.over) = some [⟨7, 1, false⟩] ∧ d.land short = none ∧
      d.again 1 (d.names 1) true = false := by
  decide

/-- Another writer's first record, folded. -/
def merged : Head := start.step (.fold 7 0 [[1, 9]])

/-- A device that landed it counting only its own writer, and was then handed that record by a
peer's frame. -/
def handed : Device :=
  ⟨some ⟨⟨1, .fold⟩, [[1, 9]], (⟨1, .fold⟩, [[1, 9]]), 1, [(1, 0)]⟩, [⟨7, 1, false⟩], [], .step⟩

/-- A record placed after the chunks that hold it. It waits unshown, the device subscribes again
naming its writer and no pair, and the run counts it away. Refused: shown at once, it shows
beside its own fold; and the pair named whatever is counted, the run reads nothing while the row
stands and the record is never counted. -/
theorem placed_after :
    (reader.land (merged.answer (reader.names 1) true)).map (·.place 7 1) = some handed ∧
      handed.shown = [] ∧ handed.again 1 (reader.names 1) false = true ∧
      (handed.names 1).pair = none ∧
      (handed.land (merged.answer (handed.names 1) true)).map (·.pending) = some [] ∧
      ¬ (∀ r ∈ handed.pending, merged.folded r.writer < r.index) ∧
      (merged.answer { handed.names 1 with pair := some merged.pair } true).brought = .skipped := by
  decide

/-- A transition that carries the old subscription's answer, which reads nothing, before the new
one's: both land, and the record is counted. -/
theorem both_answers :
    (handed.take [merged.answer ⟨[1], some ⟨1, .fold⟩, some merged.pair⟩ true,
      merged.answer (handed.names 1) true]).map (·.pending) = some [] := by
  decide

/-- Refused, the read asked after a page under its capability: it answers only while nothing
folded since that page. -/
def read (capability : Nat) (h : Head) : Option Value :=
  if h.ver.counter = capability then some (keys h.laid) else none

/-- Beside a writer whose fold lands between each page and its read, no read answers, however many
are asked (`in_step` asks none). -/
theorem read_starves (h : Head) (sane : Sane h) (writer passed : Nat) (next : Value) :
    read h.ver.counter (h.step (.fold writer passed next)) = none := by
  have up := (adopt_under h sane).1
  have stepped : (h.step (.fold writer passed next)).ver.counter = h.adopt.ver.counter + 1 := rfl
  simp only [read, ite_eq_right_iff]
  intro same
  omega

/-! ## The held transition -/

inductive Wait where
  | idle
  /-- The newest unlanded transition waits for the first answer of subscription `sub`. -/
  | holds (sub : Nat)
deriving DecidableEq, Repr

inductive Signal where
  | answered (sub : Nat)
  /-- Its first answer is an error. -/
  | failed (sub : Nat)
  /-- A newer subscription of the page replaces it. -/
  | replaced (sub newer : Nat)
  /-- Its page is removed. -/
  | removed (sub : Nat)
  /-- The socket drops. -/
  | closed
  /-- A later transition arrives without that answer and takes the held one's place, the newest
  answer of each page: its answers bring the text into step, or do not. -/
  | later (lands : Bool)
deriving DecidableEq, Repr

inductive Ended where
  /-- The transition lands with the answer. -/
  | landed
  /-- The transition lands and the device stops holding the text no answer counted. -/
  | bare
  /-- The transition is discarded, as any unlanded answer is. -/
  | discarded
deriving DecidableEq, Repr

def Wait.step : Wait → Signal → Wait × Option Ended
  | .holds sub, .answered other => if other = sub then (.idle, some .landed) else (.holds sub, none)
  | .holds sub, .failed other => if other = sub then (.idle, some .bare) else (.holds sub, none)
  | .holds sub, .removed other => if other = sub then (.idle, some .bare) else (.holds sub, none)
  | .holds sub, .replaced other newer =>
    if other = sub then (.holds newer, none) else (.holds sub, none)
  | .holds sub, .closed => (.holds sub, some .discarded)
  | .holds sub, .later lands => if lands then (.idle, some .landed) else (.holds sub, none)
  | .idle, _ => (.idle, none)

/-- Each way a subscription can end ends the wait on it, a newer one takes it over, a later
transition ends it by landing or waits in the held one's place, and a closed socket discards the
held transition and leaves the wait on the subscription, which the next socket asks again. -/
theorem hold_ends (sub newer : Nat) :
    (Wait.holds sub).step (.answered sub) = (.idle, some .landed) ∧
      (Wait.holds sub).step (.failed sub) = (.idle, some .bare) ∧
      (Wait.holds sub).step (.removed sub) = (.idle, some .bare) ∧
      (Wait.holds sub).step .closed = (.holds sub, some .discarded) ∧
      (Wait.holds sub).step (.replaced sub newer) = (.holds newer, none) ∧
      (Wait.holds sub).step (.later true) = (.idle, some .landed) ∧
      (Wait.holds sub).step (.later false) = (.holds sub, none) := by
  simp [Wait.step]

/-- Refused: ended by the answer alone. A page removed within the round trip is answered by
nothing, and the transition never lands. -/
theorem one_end_strands (sub : Nat) (signals : List Signal)
    (silent : ∀ s ∈ signals, s ≠ .answered sub) :
    signals.foldl (fun wait s => if s = .answered sub then Wait.idle else wait) (.holds sub)
      = .holds sub := by
  induction signals with
  | nil => rfl
  | cons s rest ih =>
    have other : s ≠ .answered sub := silent s (List.mem_cons_self ..)
    simp only [List.foldl_cons, other, ite_false]
    exact ih fun s member => silent s (List.mem_cons_of_mem _ member)

/-! ## An applied write's release behind the held transition -/

/-- A page beside one write of its device: the version its landed answer was read at, the version
the session's transition reached, the wait on a subscription made again, and whether the write,
pending or applied, still stands over the page. -/
structure Cover where
  landed : Nat
  reached : Nat
  wait : Wait
  covered : Bool
deriving DecidableEq, Repr

inductive Turn where
  /-- The page is subscribed again. -/
  | restate (sub : Nat)
  /-- The session's transition reaches a version, the page's answer in it: it lands, or waits. -/
  | transit (version : Nat)
  | signal (s : Signal)
  /-- The applied write is released, and stands over the page no more. -/
  | release
deriving DecidableEq, Repr

/-- When an applied write is released. -/
inductive Releases where
  /-- The rule: once the page's landed answer was read at or after it, whether or not a
  subscription made again is unanswered. -/
  | landed
  /-- Refused: once the transition reached it, as where every answer lands as it arrives. -/
  | reached
  /-- Refused: once the transition reached it and no subscription made again is unanswered. -/
  | idle
deriving DecidableEq, Repr

def Releases.may (written : Nat) (c : Cover) : Releases → Bool
  | .landed => decide (written ≤ c.landed)
  | .reached => decide (written ≤ c.reached)
  | .idle => decide (written ≤ c.reached ∧ c.wait = .idle)

/-- A closed socket discards the held transition, and the next session's starts from what
landed. -/
def Cover.step (rule : Releases) (written : Nat) (c : Cover) : Turn → Cover
  | .restate sub => { c with wait := .holds sub }
  | .transit version =>
    if c.reached ≤ version then
      match c.wait with
      | .idle => { c with landed := version, reached := version }
      | .holds _ => { c with reached := version }
    else c
  | .signal s =>
    match c.wait.step s with
    | (wait, some .discarded) => { c with wait := wait, reached := c.landed }
    | (wait, some _) => { c with wait := wait, landed := c.reached }
    | (wait, none) => { c with wait := wait }
  | .release => if rule.may written c then { c with covered := false } else c

/-- The page shows the write: it stands over the page, or the landed answer was read at or after
it. -/
def Cover.shows (written : Nat) (c : Cover) : Bool := c.covered || decide (written ≤ c.landed)

/-- A held wait stays held, its transition discarded or not, or ends. -/
theorem Wait.step_holds (sub : Nat) (s : Signal) :
    (∃ next, (Wait.holds sub).step s = (.holds next, none)) ∨
      (Wait.holds sub).step s = (.holds sub, some .discarded) ∨
      ∃ ended, (Wait.holds sub).step s = (.idle, some ended) := by
  cases s <;> simp only [Wait.step] <;> (try split) <;> simp

def Cover.Kept (written : Nat) (c : Cover) : Prop :=
  c.landed ≤ c.reached ∧ (c.covered = false → written ≤ c.landed)

theorem Cover.kept_step (written : Nat) (c : Cover) (kept : c.Kept written) (turn : Turn) :
    (c.step .landed written turn).Kept written := by
  obtain ⟨under, released⟩ := kept
  cases turn with
  | restate sub => exact ⟨under, released⟩
  | transit version =>
    simp only [Cover.step]
    split
    · next ahead =>
      cases wait : c.wait with
      | idle =>
        exact ⟨Nat.le_refl _, fun bare => by
          have := released bare
          simp only
          omega⟩
      | holds sub => exact ⟨by simp only; omega, released⟩
    · exact ⟨under, released⟩
  | signal s =>
    cases wait : c.wait with
    | idle =>
      have stays : c.wait.step s = (.idle, none) := by rw [wait]; cases s <;> rfl
      simp only [Cover.step, stays]
      exact ⟨under, released⟩
    | holds sub =>
      rcases Wait.step_holds sub s with ⟨next, stays⟩ | closes | ⟨ended, ends⟩
      · have same : c.step .landed written (.signal s) = { c with wait := .holds next } := by
          simp [Cover.step, wait, stays]
        rw [same]
        exact ⟨under, released⟩
      · have same : c.step .landed written (.signal s) =
            { c with wait := .holds sub, reached := c.landed } := by
          simp [Cover.step, wait, closes]
        rw [same]
        exact ⟨Nat.le_refl _, released⟩
      · cases ended with
        | discarded =>
          have same : c.step .landed written (.signal s) =
              { c with wait := .idle, reached := c.landed } := by
            simp [Cover.step, wait, ends]
          rw [same]
          exact ⟨Nat.le_refl _, released⟩
        | landed =>
          have same : c.step .landed written (.signal s) =
              { c with wait := .idle, landed := c.reached } := by
            simp [Cover.step, wait, ends]
          rw [same]
          exact ⟨Nat.le_refl _, fun bare => Nat.le_trans (released bare) under⟩
        | bare =>
          have same : c.step .landed written (.signal s) =
              { c with wait := .idle, landed := c.reached } := by
            simp [Cover.step, wait, ends]
          rw [same]
          exact ⟨Nat.le_refl _, fun bare => Nat.le_trans (released bare) under⟩
  | release =>
    simp only [Cover.step]
    split
    · next may => exact ⟨under, fun _ => by simpa [Releases.may] using may⟩
    · exact ⟨under, released⟩

/-- Under the rule a page shows its device's write through every turn: the write is released only
once the page's own answer, read at or after it, landed. -/
theorem release_waits (written base : Nat) (turns : List Turn) :
    ((turns.foldl (Cover.step .landed written) ⟨base, base, .idle, true⟩).shows written) = true := by
  have kept : ∀ (turns : List Turn) (c : Cover), c.Kept written →
      (turns.foldl (Cover.step .landed written) c).Kept written := by
    intro turns
    induction turns with
    | nil => exact fun _ kept => kept
    | cons turn rest ih => exact fun c kept => ih _ (c.kept_step written kept turn)
  have ⟨_, released⟩ :=
    kept turns ⟨base, base, .idle, true⟩ ⟨Nat.le_refl _, fun bare => by simp at bare⟩
  cases covered : (turns.foldl (Cover.step .landed written) ⟨base, base, .idle, true⟩).covered with
  | true => simp [Cover.shows, covered]
  | false => simp [Cover.shows, covered, released covered]

/-- Refused, the write released once the transition reached it: a page subscribed again holds
that transition, its landed answer is from before the write, and until its answer lands the page
shows a list without the row its device wrote. -/
theorem released_ahead :
    (([Turn.restate 1, .transit 1, .release].foldl (Cover.step .reached 1)
      ⟨0, 0, .idle, true⟩).shows 1) = false := by
  decide

/-- A round trip of a device whose every write brings its page a new text: the subscription made
before answers, its transition lands, the page is subscribed again, and the release is asked. -/
def round (rule : Releases) (written : Nat) (c : Cover) (sub : Nat) : Cover :=
  [Turn.signal (.answered sub), .restate (sub + 1), .release].foldl (Cover.step rule written) c

/-- Refused, released only while no subscription made again is unanswered: where each answer is
followed by another subscription in its turn, however many round trips land, none releases. -/
theorem release_starves (written : Nat) : ∀ (count sub : Nat) (c : Cover),
    c.wait = .holds sub → c.covered = true →
      ((List.range' sub count).foldl (round .idle written) c).covered = true := by
  intro count
  induction count with
  | zero => exact fun _ _ _ covered => by simpa
  | succ count ih =>
    intro sub c waits covered
    simp only [List.range'_succ, List.foldl_cons]
    refine ih (sub + 1) _ ?_ ?_
    · simp [round, Cover.step, Releases.may, waits, Wait.step]
    · simp [round, Cover.step, Releases.may, waits, Wait.step, covered]

/-- Under the rule the first round trip whose transition reached the write releases it, the page
subscribed again in the same turn. -/
theorem release_follows (written sub : Nat) (c : Cover) (waits : c.wait = .holds sub)
    (reached : written ≤ c.reached) :
    (round .landed written c sub).covered = false ∧
      (round .landed written c sub).shows written = true := by
  simp [round, Cover.step, Cover.shows, Releases.may, waits, Wait.step, reached]

/-- A record sent alone (sync/push.yaml, Resent): whether its answer is taken up, and the wait on
a subscription made again before it left the session. -/
structure Alone where
  applied : Bool
  wait : Wait
deriving DecidableEq, Repr

inductive Lone where
  /-- The record's answer is taken up, which returns the device to the session its subscriptions
  go on. -/
  | apply
  /-- A subscription answers, on that session alone. -/
  | answer (sub : Nat)
deriving DecidableEq, Repr

/-- `held` is the rule refused: the push's answer is taken up only while no subscription made
again is unanswered. -/
def Alone.step (held : Bool) (a : Alone) : Lone → Alone
  | .apply => if held = true ∧ a.wait ≠ .idle then a else { a with applied := true }
  | .answer sub => if a.applied then { a with wait := (a.wait.step (.answered sub)).1 } else a

/-- Refused: held so, the record's answer waits for a subscription that only its own taking up
lets answer, and neither ever passes. -/
theorem alone_strands (sub : Nat) (turns : List Lone) :
    turns.foldl (Alone.step true) ⟨false, .holds sub⟩ = ⟨false, .holds sub⟩ := by
  induction turns with
  | nil => rfl
  | cons turn rest ih => cases turn <;> simpa [Alone.step] using ih

/-- The answer taken up as it arrives, the subscription answers on the session it returns to. -/
theorem alone_passes (sub : Nat) :
    [Lone.apply, .answer sub].foldl (Alone.step false) ⟨false, .holds sub⟩ = ⟨true, .idle⟩ := by
  simp [Alone.step, Wait.step]

/-- The device stops holding a text. -/
def Device.bare (d : Device) : Device := { d with held := none }

/-- It keeps every record, shows none over a text it does not hold, and names no version, so the
next run that returns the row brings every chunk, which lands on any device (`in_step`). -/
theorem bare_keeps (d : Device) (mine : Nat) (h : Head) :
    d.bare.pending = d.pending ∧ d.bare.shown = [] ∧
      (h.answer (d.bare.names mine) true).brought =
        .chunks h.at (carried every h.laid) (h.counts (d.bare.names mine).writers) := by
  refine ⟨rfl, ?_, by simp [Device.bare, Device.names, Head.answer, Head.changed]⟩
  cases row : d.row <;> simp [Device.shown, Device.over, Device.bare, row]

/-! ## Room -/

/-- A run brings the texts in the order their names list them, each that fits the room left,
passing over one that does not: it never throws for a chunk. The device lists first the text it
landed longest ago. `needs` are the sizes of what each would bring, nothing where its row stands
at the pair named. -/
def fill (room : Nat) : List Nat → List Bool
  | [] => []
  | need :: rest =>
    if need ≤ room then true :: fill (room - need) rest else false :: fill room rest

/-- The room a run has left after the texts listed. -/
def spare (room : Nat) : List Nat → Nat
  | [] => room
  | need :: rest => if need ≤ room then spare (room - need) rest else spare room rest

theorem fill_length : ∀ (needs : List Nat) (room : Nat), (fill room needs).length = needs.length
  | [], _ => rfl
  | need :: rest, room => by
    simp only [fill]
    split <;> simp [fill_length rest]

theorem spare_le : ∀ (needs : List Nat) (room : Nat), spare room needs ≤ room
  | [], _ => Nat.le_refl _
  | need :: rest, room => by
    simp only [spare]
    split
    · exact Nat.le_trans (spare_le rest _) (Nat.sub_le _ _)
    · exact spare_le rest _

theorem fill_append (rest : List Nat) : ∀ (before : List Nat) (room : Nat),
    fill room (before ++ rest) = fill room before ++ fill (spare room before) rest
  | [], _ => rfl
  | need :: more, room => by
    simp only [List.cons_append, fill, spare]
    split <;> simp [fill_append rest more]

/-- How a text fares in a run. -/
inductive Fare where
  | brought
  /-- Left out, a text listed before it having taken room. -/
  | passed
  /-- Left out of all the room the run has: the limit's. -/
  | limit
deriving DecidableEq, Repr

/-- A text of size `need`, listed after `before`. -/
def fare (room need : Nat) (before : List Nat) : Fare :=
  if need ≤ spare room before then .brought
  else if spare room before < room then .passed
  else .limit

/-- The run brings a text exactly where it fares so. -/
theorem fare_fill (room need : Nat) (before after : List Nat) :
    (fill room (before ++ need :: after))[before.length]?
      = some (decide (fare room need before = .brought)) := by
  rw [fill_append, List.getElem?_append_right (by simp [fill_length])]
  by_cases fits : need ≤ spare room before
  · simp [fill_length, fill, fare, fits]
  · by_cases took : spare room before < room <;> simp [fill_length, fill, fare, fits, took]

/-- A text that fits by itself is left out only when one listed before it took room: it is never
the limit's. -/
theorem left_behind (room need : Nat) (fits : need ≤ room) (before : List Nat) :
    fare room need before ≠ .limit := by
  have under := spare_le before room
  unfold fare
  split
  · simp
  · split
    · simp
    · omega

/-- The limit holds a text left out of all the room the run has, and no other: such a text does
not fit by itself beside the page's own reads. -/
theorem limit_only (room need : Nat) (before : List Nat)
    (limit : fare room need before = .limit) : room < need := by
  cases Nat.lt_or_ge room need with
  | inl large => exact large
  | inr fits => exact absurd limit (left_behind room need fits before)

/-- A text whose read is skipped and one that does not fit by itself take no room. -/
theorem none_took (room : Nat) : ∀ before : List Nat, (∀ b ∈ before, b = 0 ∨ room < b) →
    spare room before = room
  | [], _ => rfl
  | b :: bs, each => by
    have rest := none_took room bs fun b member => each b (List.mem_cons_of_mem _ member)
    rcases each b (List.mem_cons_self ..) with zero | large
    · simp [spare, zero, rest]
    · simp [spare, Nat.not_le.mpr large, rest]

/-- So a text too large by itself, listed after texts skipped or as large, is the limit's. -/
theorem skipped_limit (room need : Nat) (large : room < need) (before : List Nat)
    (each : ∀ b ∈ before, b = 0 ∨ room < b) : fare room need before = .limit := by
  simp [fare, none_took room before each, Nat.not_le.mpr large]

/-- Listed first, a text is brought or is the limit's. -/
theorem first_fares (room need : Nat) :
    fare room need [] = if need ≤ room then .brought else .limit := by
  simp [fare, spare]

theorem spare_left : ∀ (before : List Nat) (room : Nat),
    (fill room before).all (· = false) = true → spare room before = room
  | [], _, _ => rfl
  | b :: bs, room, off => by
    by_cases small : b ≤ room
    · simp [fill, small] at off
    · simp only [fill, small, ite_false, List.all_cons, Bool.and_eq_true] at off
      simp [spare, small, spare_left bs room off.2]

/-- A text passed over stands behind one the run brought. -/
theorem passed_took (room need : Nat) (before : List Nat)
    (passed : fare room need before = .passed) : (fill room before).any id = true := by
  cases some : (fill room before).any id with
  | true => rfl
  | false =>
    have none : (fill room before).all (· = false) = true := by
      rw [List.all_eq_true]
      intro flag member
      have off := List.any_eq_false.mp some flag member
      simpa using off
    simp only [fare, spare_left before room none, Nat.lt_irrefl, ite_false] at passed
    split at passed <;> cases passed

/-- A text that never fits by itself takes no room from the others. -/
theorem passed_over (room need : Nat) (large : room < need) (rest : List Nat) :
    fill room (need :: rest) = false :: fill room rest := by
  simp [fill, Nat.not_le.mpr large]

/-- Refused, an order typing can hold, as row order or the count of versions behind: two texts that
each fit and not together, the first typed in between runs. Every run brings the first. Listed by
landing, the second is first on the next run. Refused too, the limit on every text left out: it
would hold the second, which fits. -/
theorem row_order_starves (runs : Nat) :
    (List.replicate runs (fill 10 [6, 7])).all (· = [true, false]) = true ∧
      fill 10 [7, 6] = [true, false] := by
  refine ⟨?_, by decide⟩
  simp [fill]

/-! ## A text that never fits -/

/-- The device from the answer that left such a text out. -/
structure Ahead where
  /-- Its edits of the text already made and not yet committed, refused or let go. -/
  queued : Nat
  /-- The latest commit of one of them, 0 before any. -/
  last : Nat
  /-- The snapshot of the latest transition arrived. -/
  seen : Nat
  pushing : Bool
deriving DecidableEq, Repr

inductive Tick where
  /-- One of those edits leaves the queue: committed at a timestamp its push answers, or refused
  or let go. -/
  | settled (commit : Option Nat)
  | transition (time : Nat)
  /-- The deployment answers one of those edits that it must be keyed again, a re-key having
  deleted the maps its keys name (`embeddedRekey`, docs/spec/fields/merge.yaml, Floor), or its
  writer is retired, and every held query has answered since. The chunks that would key it are
  the ones that never fit, so it leaves the queue refused `EMBEDDED_REJECTED`, kept as a rejected
  revision (`refused_kept`), and each later unsent edit of the row with it, a tick of its own
  (docs/spec/fields/log.yaml, Unshown). -/
  | unkeyed
  /-- The session stops pushing. -/
  | stopped
  /-- The user edits the text again. -/
  | typed
deriving DecidableEq, Repr

/-- `records` is refused: with it the device keeps recording edits of the text. Without, a call
that writes it runs on the deployment, and waits for it out of reach
(docs/spec/fields/base.yaml, Trailed). -/
def Ahead.step (records : Bool) (a : Ahead) : Tick → Ahead
  | .settled commit => { a with queued := a.queued - 1, last := max a.last (commit.getD 0) }
  | .transition time => { a with seen := max a.seen time }
  | .unkeyed => { a with queued := a.queued - 1 }
  | .stopped => { a with pushing := false }
  | .typed => if records then { a with queued := a.queued + 1 } else a

/-- The newest answer lands: each edit left the queue and the device has seen the last commit,
whichever came last. -/
def Ahead.lands (a : Ahead) : Bool :=
  (decide (a.queued = 0) && decide (a.last ≤ a.seen)) || !a.pushing

def settles : List Tick → Nat
  | [] => 0
  | .settled _ :: rest => settles rest + 1
  | .unkeyed :: rest => settles rest + 1
  | _ :: rest => settles rest

theorem queued_run (ticks : List Tick) : ∀ a : Ahead,
    (ticks.foldl (Ahead.step false) a).queued = a.queued - settles ticks := by
  induction ticks with
  | nil => intro a; rfl
  | cons tick rest ih =>
    intro a
    rw [List.foldl_cons, ih]
    cases tick <;> simp [Ahead.step, settles]
    all_goals omega

theorem seen_run (ticks : List Tick) : ∀ a : Ahead,
    a.seen ≤ (ticks.foldl (Ahead.step false) a).seen ∧
      ∀ t, Tick.transition t ∈ ticks → t ≤ (ticks.foldl (Ahead.step false) a).seen := by
  induction ticks with
  | nil => intro a; exact ⟨Nat.le_refl _, fun t member => by cases member⟩
  | cons tick rest ih =>
    intro a
    obtain ⟨grows, each⟩ := ih (a.step false tick)
    have here : a.seen ≤ (a.step false tick).seen := by
      cases tick <;> simp [Ahead.step, Nat.le_max_left]
    refine ⟨Nat.le_trans here grows, fun t member => ?_⟩
    rcases List.mem_cons.mp member with eq | later
    · subst eq
      exact Nat.le_trans (Nat.le_max_right _ _) grows
    · exact each t later

theorem last_run (bound : Nat) (ticks : List Tick) : ∀ a : Ahead, a.last ≤ bound →
    (∀ t, Tick.settled (some t) ∈ ticks → t ≤ bound) →
    (ticks.foldl (Ahead.step false) a).last ≤ bound := by
  induction ticks with
  | nil => exact fun _ low _ => low
  | cons tick rest ih =>
    intro a low each
    refine ih _ ?_ fun t member => each t (List.mem_cons_of_mem _ member)
    cases tick with
    | settled commit =>
      cases commit with
      | none => simpa [Ahead.step] using low
      | some t => exact Nat.max_le.mpr ⟨low, each t (List.mem_cons_self ..)⟩
    | transition time => exact low
    | unkeyed => exact low
    | stopped => exact low
    | typed => simpa [Ahead.step] using low

/-- The wait is the edits already made. In whatever order they settle and transitions arrive, once
each left the queue and a transition at or past each commit arrived, which Convex sends for every
commit, the answer has landed, however much the user types meanwhile. -/
theorem limit_ends (a : Ahead) (ticks : List Tick) (caught : a.last ≤ a.seen)
    (settled : a.queued ≤ settles ticks)
    (told : ∀ t, Tick.settled (some t) ∈ ticks → ∃ t', t ≤ t' ∧ Tick.transition t' ∈ ticks) :
    (ticks.foldl (Ahead.step false) a).lands = true := by
  have seen := seen_run ticks a
  have last := last_run _ ticks a (Nat.le_trans caught seen.1) fun t member => by
    obtain ⟨t', le, inside⟩ := told t member
    exact Nat.le_trans le (seen.2 t' inside)
  have empty : (ticks.foldl (Ahead.step false) a).queued = 0 := by
    rw [queued_run]
    omega
  simp [Ahead.lands, empty, last]

/-- An edit made after that answer is no step, and a session that stops pushing waits for
nothing. -/
theorem limit_fixed (a : Ahead) :
    a.step false .typed = a ∧ (a.step false .stopped).lands = true := by
  exact ⟨rfl, by simp [Ahead.step, Ahead.lands]⟩

/-- Two edits queued: the first commits and its transition arrives, then the second is refused, a
settle no transition follows. The answer has landed. Refused, a transition counted only once the
queue is empty: nothing ends that wait. -/
theorem late_refusal :
    let ticks := [Tick.settled (some 5), .transition 5, .settled none]
    (ticks.foldl (Ahead.step false) ⟨2, 0, 0, true⟩).lands = true ∧
      ticks.foldl
        (fun (wait : Nat × Bool) tick =>
          match tick with
          | .settled _ => (wait.1 - 1, wait.2)
          | .transition _ => (wait.1, decide (wait.1 = 0))
          | _ => wait)
        (2, false) = (0, false) := by
  decide

/-- Refused: a queued edit that must be keyed again waits for the chunks to key it against
(docs/spec/sync/remote.yaml, Keyless). No dispatch reads the queue while it waits, and its text's
chunks never come: whatever follows, the queue stands as it stood. -/
def waits (wait : Nat × Bool) : Tick → Nat × Bool
  | .unkeyed => (wait.1, true)
  | .settled _ => if wait.2 then wait else (wait.1 - 1, false)
  | _ => wait

theorem keyless_strands (queued : Nat) (ticks : List Tick) :
    ticks.foldl waits (queued, true) = (queued, true) := by
  induction ticks with
  | nil => rfl
  | cons tick rest ih =>
    have here : waits (queued, true) tick = (queued, true) := by cases tick <;> rfl
    rw [List.foldl_cons, here]
    exact ih

/-- Refused: edits still recorded. A user who types as each edit settles is never answered. -/
theorem recording_extends (rounds : Nat) :
    (((List.replicate rounds [Tick.settled none, .typed]).flatten ++ [Tick.transition 9]).foldl
      (Ahead.step true) ⟨1, 0, 0, true⟩).lands = false := by
  have stays : ∀ rounds : Nat, (List.replicate rounds [Tick.settled none, .typed]).flatten.foldl
      (Ahead.step true) ⟨1, 0, 0, true⟩ = ⟨1, 0, 0, true⟩ := by
    intro rounds
    induction rounds with
    | zero => rfl
    | succ n ih =>
      rw [List.replicate_succ, List.flatten_cons, List.foldl_append]
      exact ih
  rw [List.foldl_append, stays]
  decide

/-- The answer that left the text out lands: the row shows as the query returned it, ahead of
chunks the device keeps. -/
def Device.trail (d : Device) : Device := { d with row := .ahead }

/-- No record shows over a row ahead of its chunks, none is dropped, and the device names what it
named, so a run with room brings what changed since and lands in step (`in_step`). -/
theorem trail_keeps (d : Device) (mine : Nat) :
    d.trail.shown = [] ∧ d.trail.pending = d.pending ∧ d.trail.held = d.held ∧
      d.trail.names mine = d.names mine := by
  exact ⟨by simp [Device.trail, Device.shown], rfl, rfl, rfl⟩

/-- A transition lands that brought another text and left this one out: its row lands without its
chunks. -/
def Device.pass (d : Device) : Device := { d with row := .withheld }

/-- The device keeps the text's chunks and records and shows them as it did, a record made
meanwhile with them, and names the version its chunks stand at, so the run of the subscription
the landing asks brings what changed since and lands in step (`in_step`). -/
theorem pass_keeps (d : Device) (mine writer index : Nat) :
    d.pass.shown = d.over ∧ (d.pass.make writer index).shown = (d.make writer index).over ∧
      d.pass.held = d.held ∧ d.pass.names mine = d.names mine := by
  exact ⟨rfl, rfl, rfl, rfl⟩

/-! ## A page of several texts -/

/-- The texts a device holds of a page's rows, the one landed longest ago first: the order its
subscription's names list them. -/
abbrev Page := List (Nat × Device)

def Page.names (p : Page) (mine : Nat) : List (Nat × Names) :=
  p.map fun held => (held.1, held.2.names mine)

/-- What a transition that lands makes of a text. -/
inductive Fate where
  | landed (d : Device)
  | passed
  | limit
deriving DecidableEq, Repr

def Fate.left : Fate → Bool
  | .landed _ => false
  | _ => true

def stays (held : (Nat × Device) × Fate) : Option (Nat × Device) :=
  match held.2 with
  | .landed _ => none
  | .passed => some (held.1.1, held.1.2.pass)
  | .limit => some (held.1.1, held.1.2.trail)

def moves (held : (Nat × Device) × Fate) : Option (Nat × Device) :=
  match held.2 with
  | .landed d => some (held.1.1, d)
  | _ => none

/-- A transition lands: each text landed is listed behind every text left out. -/
def Page.settle (p : Page) (fates : List Fate) : Page :=
  (p.zip fates).filterMap stays ++ (p.zip fates).filterMap moves

/-- The names serve every text the device holds of the page's rows. -/
def Page.served (p : Page) (mine : Nat) (listed : List (Nat × Names)) : Bool :=
  p.all fun held => (listed.lookup held.1).any (held.2.served mine ·)

/-- The device subscribes the page again: the names no longer serve a text, an answer under them
did not land, or a transition landed that passed a text over; and only where what it would name
differs, the order of the texts included. -/
def Page.again (p : Page) (mine : Nat) (listed : List (Nat × Names))
    (unlanded passed : Bool) : Bool :=
  (!p.served mine listed || unlanded || passed) && decide (p.names mine ≠ listed)

/-- Two texts, the second passed over as the first is brought. The transition lands, the second
is listed first, and the device subscribes again though every name but the order may stand: under
the new names the second is brought or is the limit's (`first_fares`). Refused, no such reason to
subscribe: the names serve both texts, nothing asks for a run that lists the second first, and
every later run brings the first again. -/
theorem passed_asks (a b mine : Nat) (apart : a ≠ b) (first landed second : Device) :
    let page : Page := [(a, first), (b, second)]
    let next := page.settle [.landed landed, .passed]
    next = [(b, second.pass), (a, landed)] ∧ next.again mine (page.names mine) false true = true ∧
      (next.names mine = [(b, second.names mine), (a, landed.names mine)]) := by
  have settled : Page.settle [(a, first), (b, second)] [.landed landed, .passed]
      = [(b, second.pass), (a, landed)] := rfl
  refine ⟨settled, ?_, rfl⟩
  have differs : Page.names [(b, second.pass), (a, landed)] mine
      ≠ Page.names [(a, first), (b, second)] mine := by
    intro same
    simp only [Page.names, List.map_cons, List.cons.injEq, Prod.mk.injEq] at same
    exact apart same.1.1.symm
  simp only [Page.again, settled, Bool.or_true, Bool.true_and, decide_eq_true_eq]
  exact differs

theorem stays_fewer : ∀ (before : Page) (fates : List Fate), fates.length = before.length →
    fates.any (!·.left) = true → ((before.zip fates).filterMap stays).length < before.length
  | [], [], _, landed => by simp at landed
  | [], _ :: _, same, _ => by simp at same
  | _ :: _, [], same, _ => by simp at same
  | held :: rest, fate :: fates, same, landed => by
    have short : ((rest.zip fates).filterMap stays).length ≤ rest.length :=
      Nat.le_trans (List.length_filterMap_le _ _) (by simp [List.length_zip]; omega)
    cases fate with
    | landed d =>
      have gone : stays (held, Fate.landed d) = none := rfl
      rw [List.zip_cons_cons, List.filterMap_cons_none gone, List.length_cons]
      omega
    | passed =>
      have fewer := stays_fewer rest fates (by simpa using same) (by simpa [Fate.left] using landed)
      have kept : stays (held, Fate.passed) = some (held.1, held.2.pass) := rfl
      rw [List.zip_cons_cons, List.filterMap_cons_some kept, List.length_cons, List.length_cons]
      omega
    | limit =>
      have fewer := stays_fewer rest fates (by simpa using same) (by simpa [Fate.left] using landed)
      have kept : stays (held, Fate.limit) = some (held.1, held.2.trail) := rfl
      rw [List.zip_cons_cons, List.filterMap_cons_some kept, List.length_cons, List.length_cons]
      omega

/-- A text passed over stands behind one the run brought (`passed_took`). That one lands and is
listed behind it from then on, so fewer texts stand before it under the next names, until none
does. -/
theorem passed_advances (before after : Page) (text : Nat) (d : Device) (fates later : List Fate)
    (same : fates.length = before.length) (landed : fates.any (!·.left) = true) :
    ∃ pre post, (before ++ (text, d) :: after).settle (fates ++ .passed :: later)
      = pre ++ (text, d.pass) :: post ∧ pre.length < before.length := by
  refine ⟨(before.zip fates).filterMap stays,
    (after.zip later).filterMap stays ++
      ((before ++ (text, d) :: after).zip (fates ++ .passed :: later)).filterMap moves,
    ?_, stays_fewer before fates same landed⟩
  simp [Page.settle, List.zip_append same.symm, List.filterMap_append, stays]

/-! ## A record no page can key again -/

/-- A record on a row no page returns asks nothing: the device keeps it until a page brings chunks
that hold it (`kept`). One that would have to be keyed again, its maps deleted by a re-key or its
writer retired, on such a row or on a text the limit holds, is refused `EMBEDDED_REJECTED` and
kept as a rejected revision (docs/spec/fields/log.yaml, Unshown): no chunks come to key it. -/
def Device.refuse (d : Device) (r : Rec) : Device :=
  { d with pending := d.pending.erase r, rejected := r :: d.rejected }

theorem refused_kept (d : Device) (r : Rec) :
    r ∈ (d.refuse r).rejected ∧
      ∀ other ∈ d.pending, other ≠ r → other ∈ (d.refuse r).pending := by
  refine ⟨List.mem_cons_self .., fun other member differs => ?_⟩
  exact (List.mem_erase_of_ne differs).mpr member

/-! ## What a run reads of a text -/

/-- Documents read beyond the handler's own: none where the pair is the one named, else the chunk
state and each chunk brought. -/
def Brought.reads : Brought → Nat
  | .skipped => 0
  | .left => 1
  | .chunks _ sent _ => 1 + (sent.filter Option.isSome).length

/-- A row that stands at the pair named costs its text no read. -/
theorem skip_free (h : Head) (names : Names) (room : Bool) (same : names.pair = some h.pair) :
    (h.answer names room).brought.reads = 0 := by
  simp [Head.answer, same, Brought.reads]

/-- A text of three chunks and three keystrokes, each in another chunk, under one subscription.
The first costs the chunk state and one chunk; the third brings all three, two of them held: the
names stand where the page subscribed. A device that names nothing is brought every chunk. -/
theorem keystrokes :
    let h : Head := ⟨⟨0, .fold⟩, [], [⟨0, [1]⟩, ⟨0, [2]⟩, ⟨0, [3]⟩], none, fun _ => 0, 0⟩
    let d : Device :=
      ⟨some ⟨⟨0, .fold⟩, [[1], [2], [3]], (⟨0, .fold⟩, [[1], [2], [3]]), 0, [(1, 0)]⟩, [], [],
        .step⟩
    let one := h.step (.fold 1 0 [[1], [2, 4], [3]])
    let three := (one.step (.fold 1 0 [[1, 5], [2, 4], [3]])).step
      (.fold 1 0 [[1, 5], [2, 4], [3, 6]])
    (one.answer (d.names 1) true).brought.reads = 2 ∧
      (three.answer (d.names 1) true).brought.reads = 4 ∧
      (three.answer ⟨[1], none, none⟩ true).brought.reads = 4 := by
  decide

/-! ## What a subscription brings again -/

/-- The chunks a run brings under a fold named are those written at or before the version the
text's last brought answer stood at, which the device holds since, and those written after it. -/
theorem sent_split (named brought : Nat) (le : named ≤ brought) : ∀ chunks : List Chunk,
    (chunks.filter (since named)).length
      = (chunks.filter fun c => since named c && !since brought c).length
        + (chunks.filter (since brought)).length
  | [] => rfl
  | c :: rest => by
    have ih := sent_split named brought le rest
    have past : since brought c = true → since named c = true := by
      simp only [since, decide_eq_true_eq]
      omega
    cases a : since named c <;> cases b : since brought c <;>
      simp_all <;> omega

/-- One answer's documents by weight: `held`, written at or before the version the text's last
brought answer stood at, and `lacked`, written since. -/
structure Weighed where
  held : Nat
  lacked : Nat
deriving DecidableEq, Repr

def Weighed.sent (w : Weighed) : Nat := w.held + w.lacked

/-- The device subscribes the page again, naming the version it holds, on an answer that brings
more held than lacked: every later answer of that subscription would bring the held again. -/
def Weighed.outweighs (w : Weighed) : Bool := decide (w.lacked < w.held)

def sent (answers : List Weighed) : Nat := (answers.map Weighed.sent).sum

def lacked (answers : List Weighed) : Nat := (answers.map (·.lacked)).sum

/-- The answers of one subscription, `new` being what its earlier answers brought as lacked. An
answer brings as held only a document one of them brought as lacked, changed since the names and
not since; and none but the last outweighs, for that one ends the subscription. -/
inductive Lived : Nat → List Weighed → Prop
  | none (new : Nat) : Lived new []
  | last (new : Nat) (w : Weighed) (again : w.held ≤ new) : Lived new [w]
  | more (new : Nat) (w : Weighed) (rest : List Weighed) (again : w.held ≤ new)
      (light : w.outweighs = false) (later : Lived (new + w.lacked) rest) : Lived new (w :: rest)

theorem lived_linear (new : Nat) (answers : List Weighed) (lived : Lived new answers) :
    sent answers ≤ new + 3 * lacked answers := by
  induction lived with
  | none new => simp [sent]
  | last new w again =>
    simp only [sent, lacked, Weighed.sent, List.map_cons, List.map_nil, List.sum_cons,
      List.sum_nil]
    omega
  | more new w rest again light later ih =>
    have under : w.held ≤ w.lacked := by
      simpa [Weighed.outweighs, Nat.not_lt] using light
    simp only [sent, lacked, Weighed.sent, List.map_cons, List.sum_cons] at ih ⊢
    omega

/-- A subscription brings at most three times what it brings new, however long it lives and
wherever its edits fall. -/
theorem restated_linear (answers : List Weighed) (lived : Lived 0 answers) :
    sent answers ≤ 3 * lacked answers := by
  simpa using lived_linear 0 answers lived

/-- Refused: the names standing where the page subscribed for a whole session. One whose every
fold writes a document not written before brings, on its k-th answer, the k − 1 before it again. -/
def unrestated (n : Nat) : List Weighed := (List.range n).map fun k => ⟨k, 1⟩

theorem session_square (n : Nat) : 2 * sent (unrestated n) = n * (n + 1) := by
  induction n with
  | zero => rfl
  | succ n ih =>
    have expand : (n + 1) * (n + 1 + 1) = n * (n + 1) + 2 * (n + 1) := by
      rw [Nat.mul_add (n + 1) (n + 1) 1, Nat.add_mul n 1 (n + 1)]
      omega
    simp only [sent, unrestated, Weighed.sent, List.range_succ, List.map_append, List.map_cons,
      List.map_nil, List.sum_append, List.sum_cons, List.sum_nil] at ih ⊢
    omega

/-- A text typed in one chunk: each answer brings the one chunk, written since the last, so none
outweighs and the page is subscribed once, on the typing device as on a reader's. -/
theorem one_chunk_stays (size : Nat) : ∀ n : Nat,
    Lived 0 (List.replicate n ⟨0, size⟩) ∧ ∀ w ∈ List.replicate n (⟨0, size⟩ : Weighed),
      w.outweighs = false := by
  intro n
  refine ⟨?_, fun w member => by simp [List.eq_of_mem_replicate member, Weighed.outweighs]⟩
  suffices every : ∀ new, Lived new (List.replicate n ⟨0, size⟩) from every 0
  induction n with
  | zero => exact fun new => .none new
  | succ n ih =>
    exact fun new => .more new _ _ (Nat.zero_le _) (by simp [Weighed.outweighs]) (ih _)

end Embedded.Abreast
