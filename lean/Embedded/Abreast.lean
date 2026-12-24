/-!
docs/spec/fields/merge.yaml, Behind. A device behind a held text catches up today by a chunk read
asked after its page, under that page's capability, which answers only while nothing folded since:
beside a writer it never does (`read_starves`). This model is the rule that replaces the read. A
page's own run brings each text's chunks with its rows, from its one snapshot, and nothing is asked
after a page.

Names. A page's subscription names, as it subscribes, the device's own writer, every other writer
whose unmerged records the device holds, and for each text it holds of the page's rows the control
version its chunks stand at. Beside that version it names the pair of the row they landed with, the
version in the row's entry and the value's digest, only where their answer counted every writer
named.

Run. Where the row's pair is the pair named, the run reads nothing of the text. Otherwise it brings
the chunk list, each chunk changed since the version named, every chunk where none is named or the
text never stood at the one named, and how many of each named writer's records the chunks hold.
Without room it leaves the text out and answers: no run fails for a chunk.

Landing. A transition's answers are of one snapshot, and its rows land with the text any one of
them brings into step: every chunk on any device; the chunks changed since a version on a device at
that version, or at a later one a fold made; a skipped read on a device whose chunks stand at the
row's pair. Chunks read at an older snapshot replace nothing. Landing drops each record the counts
say the chunks hold. Where no answer brings the text, the transition does not land: the device
subscribes again naming what it holds, where that differs, and the transition waits for that
subscription's first answer.

- Row and text land from one snapshot, whatever folded or was written since the device's, by
  whichever pages' answers land (`in_step`, `take_whole`), and an older answer replaces
  nothing (`older`).
- No record over the chunks is one they hold (`once`); landing drops only records they hold
  (`kept`); a record the device makes shows at once (`make_once`); one a peer's frame places waits
  unshown until an answer counts its writer (`place_once`), and names no pair, so the next run
  counts it (`uncounted_reads`, `both_answers`). Refused, shown at once or the pair named whatever
  is counted (`placed_after`).
- A plain write moves the row and no version. A reader lays the text again from the row, a re-seed
  no control holds until a push folds, and a second write can put the row back. Refused, an answer
  landed on a device at the version named or any later one, and the version named being the one in
  the pair's entry: both leave the device at the text the write took back (`reverted_write`,
  `entry_named`).
- What a device names serves it, so it subscribes again at most once for what it holds
  (`names_serve`); a landing at a later fold leaves the names serving, so a device beside any
  number of writers subscribes its page once (`fold_serves`); a transition is held only under
  names the device would not give now (`held_asks`), and under those it would, every answer lands
  but one that left the text out (`current_lands`).
- The wait on a new subscription ends with its answer, its error, its page's removal or the socket,
  and follows a subscription that replaces it (`hold_ends`). Refused, ended by the answer alone
  (`one_end_strands`). A device that stops holding a text keeps its records (`bare_keeps`).
- A run brings the texts in the order the names list them, the one landed longest ago first,
  passing over one that does not fit. A text that fits by itself is left out only when one listed
  before it was brought (`left_behind`), and one that never fits takes no room (`passed_over`).
  Refused, an order typing can hold (`row_order_starves`).
- A text that never fits beside its page's reads is left out under current names. From that answer
  the device records no more edits of it, and the answer lands once each edit already made left
  the queue and a transition arrived (`limit_ends`), the row ahead of chunks the device keeps to
  name (`trail_keeps`). Refused, edits still recorded (`recording_extends`).
- A record that would have to be keyed again on a row no page returns is refused and kept
  (`refused_kept`).
- A row at the pair named costs its text no read (`skip_free`); a keystroke costs the chunk state
  and one chunk, and chunks changed since the page subscribed are brought again (`keystrokes`).

A text is its chunks' positions, in order. A value stands for its digest. A snapshot's time is its
place in the deployment's one history, so of two snapshots the earlier reaches the later by events
(`Head.run`). A device records edits only of a text it holds in step.

Not modelled: the chunks of several texts in one answer, where room is their sizes alone; chunk
maps of a re-key; marks; kinds other than text; the push, whose fold is an event here.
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
def bring (changed : Chunk → Bool) (chunks : List Chunk) : List (Option (List Nat)) :=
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

theorem land_bring (changed : Chunk → Bool) : ∀ (chunks : List Chunk) (held : Value),
    Kept changed held chunks → landed held (bring changed chunks) = keys chunks := by
  intro chunks
  induction chunks with
  | nil => intro held _; simp [landed, bring, keys]
  | cons c cs ih =>
    intro held ⟨here, rest⟩
    have next := ih _ rest
    simp only [bring, keys] at next ⊢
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
    (bring changed chunks).all Option.isSome = true → Kept changed held chunks := by
  intro chunks
  induction chunks with
  | nil => intro _ _; trivial
  | cons c cs ih =>
    intro held all
    simp only [bring, List.map_cons, List.all_cons, Bool.and_eq_true] at all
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
    (member : some sent ∈ bring changed chunks) : sent ∈ keys chunks := by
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
  /-- The versions it stood at before. -/
  past : List Ver
  chunks : List Chunk
  /-- The row's value where a plain write left it other than the chunks render. No reader writes,
  so the control stands as it was until a push folds. -/
  outside : Option Value
  /-- How many of each writer's records the control folded. -/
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
  /-- A push folds the next record of `writer`, leaving the chunks at `next`. -/
  | fold (writer : Nat) (next : Value)
  /-- A write outside any replicated function sets the row's value. -/
  | wrote (value : Value)
deriving DecidableEq, Repr

def Head.step (h : Head) : Event → Head
  | .wrote value =>
    { h with outside := if value = keys h.chunks then none else some value, time := h.time + 1 }
  | .fold writer next =>
    let a := h.adopt
    { ver := ⟨a.ver.counter + 1, .fold⟩, past := a.ver :: a.past,
      chunks := stamp (a.ver.counter + 1) a.chunks next, outside := none,
      folded := fun w => if w = writer then h.folded w + 1 else h.folded w, time := h.time + 1 }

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
  | fold writer next =>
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
  | fold writer next => exact Nat.le_succ_of_le (adopt_under h sane).1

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
    | fold writer next => simp only [Head.step]; split <;> omega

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
    | fold writer next =>
      have up := (adopt_under h sane).1
      have stepped : (h.step (.fold writer next)).ver.counter = h.adopt.ver.counter + 1 := rfl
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
  | fold writer next =>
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
  | fold writer next => exact List.mem_cons_of_mem _ ((adopt_under h sane).2.2.1 v member)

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
  /-- The version the text stands at, its chunk list with each changed chunk, and how many of
  each named writer's records they hold. -/
  | chunks (to : Ver) (sent : List (Option (List Nat))) (counts : List (Nat × Nat))
deriving DecidableEq, Repr

structure Answer where
  time : Nat
  names : Names
  pair : Pair
  brought : Brought
deriving DecidableEq, Repr

/-- The chunks changed since the version named: every chunk where none is named, or the text never
stood at the one named. -/
def Head.changed (h : Head) : Option Ver → Chunk → Bool
  | some v => if v ∈ h.line then since v.counter else every
  | none => every

def Head.counts (h : Head) (writers : List Nat) : List (Nat × Nat) :=
  writers.map fun w => (w, h.folded w)

/-- One run of a page that returns the row, in its own snapshot. -/
def Head.answer (h : Head) (names : Names) (room : Bool) : Answer :=
  { time := h.time, names, pair := h.pair,
    brought :=
      if names.pair = some h.pair then .skipped
      else if room then
        .chunks h.at (bring (h.changed names.ver) h.laid) (h.counts names.writers)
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
  /-- How many of each counted writer's records they hold. -/
  counts : List (Nat × Nat)
deriving DecidableEq, Repr

structure Device where
  held : Option Held
  /-- Records it holds over the text, unmerged as far as it knows. -/
  pending : List Rec
  /-- Records refused, each kept as a rejected revision. -/
  rejected : List Rec
  /-- The row shows ahead of the chunks: an answer that left the text out landed. -/
  ahead : Bool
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
since a version on a device that holds that version, or a later one a fold made. A device at a
re-seed is at no later version of anything: a plain write may have put the row back. -/
def Device.fits (d : Device) (named : Option Ver) (sent : List (Option (List Nat))) : Bool :=
  sent.all Option.isSome ||
    match d.held, named with
    | some held, some s =>
      decide (held.ver = s) ||
        (decide (held.ver.mark = .fold) && decide (s.counter ≤ held.ver.counter))
    | _, _ => false

/-- One answer's text lands, or it does not bring this device into step (`none`). Chunks read at
an older snapshot than the device holds replace nothing. -/
def Device.land (d : Device) (a : Answer) : Option Device :=
  if d.newer a.time then some d else
  match a.brought with
  | .skipped =>
    if d.at a.pair then
      some { d with held := d.held.map ({ · with time := a.time }), ahead := false }
    else none
  | .left => none
  | .chunks to sent counts =>
    if d.fits a.names.ver sent && d.pending.all (counted counts) then
      some { d with
        held := some ⟨to, landed ((d.held.map (·.keys)).getD []) sent, a.pair, a.time, counts⟩,
        pending := d.pending.filter (unheld counts), ahead := false }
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

/-- What the screen shows over the text: nothing while the row shows ahead of the chunks. -/
def Device.shown (d : Device) : List Rec := if d.ahead then [] else d.over

/-- No record over the chunks is one they hold: no edit shows twice. -/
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
    (fits : d.fits named (bring ((h.run events).changed named) (h.run events).laid) = true) :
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
        simp only [some, Option.map_some, Option.getD_some, keys, Head.changed]
        split
        · next member =>
          rcases reached with same | ⟨fold, low⟩
          · rw [← same, ver] at member ⊢
            exact tracks h sane events member
          · rw [ver] at fold low
            have on := line_run events h.ver h sane (List.mem_cons_self ..)
            rw [← fold_at h fold] at on
            exact kept_older _ _ low _ _ (tracks h sane events on)
        · exact kept_every _ _

/-- An answer of any later snapshot that lands leaves the device holding the text as it stands
there, showing no record its chunks hold, and having dropped only records they hold. -/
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
        refine ⟨⟨_, rfl, rfl, land_bring _ _ _ (fits_kept h sane d at_ events names.ver fits), rfl,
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

/-- No edit is dropped but one the chunks hold. -/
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
every record's writer is counted, and a version its chunks can take an answer from. -/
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
        (decide (held.ver.mark = .fold) && decide (s.counter ≤ held.ver.counter))
    | _, _ => false

/-- The device subscribes the page again: the names no longer serve it, or an answer left the text
out for room, and only where what it would name differs. -/
def Device.again (d : Device) (mine : Nat) (names : Names) (left : Bool) : Bool :=
  (!d.served mine names || left) && decide (d.names mine ≠ names)

/-- What a device names serves it, so it subscribes again at most once for what it holds: a text
left out under names that are current is asked for by no new subscription. -/
theorem names_serve (d : Device) (mine : Nat) :
    d.served mine (d.names mine) = true ∧ ∀ left, d.again mine (d.names mine) left = false := by
  refine ⟨?_, fun left => by simp [Device.again]⟩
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

theorem bring_every (chunks : List Chunk) : (bring every chunks).all Option.isSome = true := by
  simp [bring, every]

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
          | none => simp [← sent', Head.changed, named, bring_every]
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
        .chunks h.at (bring (h.changed (d.names mine).ver) h.laid)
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
        (bring (h.changed (d.names mine).ver) h.laid) (h.counts (d.names mine).writers)
        (by simp [Head.answer, skip])

/-- A transition is held under other names than the device would give: it subscribes again. -/
theorem held_asks (d : Device) (mine : Nat) (names : Names) (h : Head) (room : Bool)
    (brought : (h.answer names room).brought ≠ .left)
    (held : d.land (h.answer names room) = none) : d.names mine ≠ names := by
  intro same
  have lands := current_lands d mine h room (same ▸ brought)
  rw [same, held] at lands
  cases lands

/-- A landing at a fold at or past the version named leaves the names serving: a device beside any
number of writers, or typing alone, subscribes its page once. A re-seed, a new writer, a dropped
text or a text left out for room subscribes it again. -/
theorem fold_serves (d : Device) (mine : Nat) (names : Names) (served : d.served mine names = true)
    (h : Head) (d' : Device) (landed : d.land (h.answer names true) = some d')
    (fold : h.at.mark = .fold) (past : ∀ s, names.ver = some s → s.counter ≤ h.at.counter)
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
        have low := past s ver
        have inside : ∀ r ∈ d.pending.filter (unheld (h.counts names.writers)),
            r.writer ∈ names.writers := fun r member => by
          simpa using List.all_eq_true.mp writers r.writer
            (List.mem_cons_of_mem _ (List.mem_map.mpr ⟨r, (List.mem_filter.mp member).1, rfl⟩))
        have mine' : mine ∈ names.writers := by
          simpa using List.all_eq_true.mp writers mine (List.mem_cons_self ..)
        simp only [Device.served, Device.names, ver, fold, low, decide_true, Bool.and_true,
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

def reader : Device := ⟨some ⟨⟨0, .fold⟩, [[1]], (⟨0, .fold⟩, [[1]]), 0, [(1, 0)]⟩, [], [], false⟩

/-- A write outside any replicated function sets another text, and a second puts the first back. -/
def written : Head := start.step (.wrote [[2]])
def reverted : Head := written.step (.wrote [[1]])

/-- The device once it landed the re-seed, under the names it subscribed with. -/
def reseeded : Device :=
  ⟨some ⟨⟨1, .seed [[2]]⟩, [[2]], (⟨0, .fold⟩, [[2]]), 1, [(1, 0)]⟩, [], [], false⟩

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

/-- Another writer's first record, folded. -/
def merged : Head := start.step (.fold 7 [[1, 9]])

/-- A device that landed it counting only its own writer, and was then handed that record by a
peer's frame. -/
def handed : Device :=
  ⟨some ⟨⟨1, .fold⟩, [[1, 9]], (⟨1, .fold⟩, [[1, 9]]), 1, [(1, 0)]⟩, [⟨7, 1, false⟩], [], false⟩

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
theorem read_starves (h : Head) (sane : Sane h) (writer : Nat) (next : Value) :
    read h.ver.counter (h.step (.fold writer next)) = none := by
  have up := (adopt_under h sane).1
  have stepped : (h.step (.fold writer next)).ver.counter = h.adopt.ver.counter + 1 := rfl
  simp only [read, ite_eq_right_iff]
  intro same
  omega

/-! ## The held transition -/

inductive Wait where
  | idle
  /-- One unlanded transition waits for the first answer of subscription `sub`. -/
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
  | .holds _, .closed => (.idle, some .discarded)
  | .idle, _ => (.idle, none)

/-- Each way a subscription can end ends the wait on it, and a newer one takes it over. -/
theorem hold_ends (sub newer : Nat) :
    (Wait.holds sub).step (.answered sub) = (.idle, some .landed) ∧
      (Wait.holds sub).step (.failed sub) = (.idle, some .bare) ∧
      (Wait.holds sub).step (.removed sub) = (.idle, some .bare) ∧
      (Wait.holds sub).step .closed = (.idle, some .discarded) ∧
      (Wait.holds sub).step (.replaced sub newer) = (.holds newer, none) := by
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

/-- The device stops holding a text. -/
def Device.bare (d : Device) : Device := { d with held := none }

/-- It keeps every record, shows none over a text it does not hold, and names no version, so the
next run that returns the row brings every chunk, which lands on any device (`in_step`). -/
theorem bare_keeps (d : Device) (mine : Nat) (h : Head) :
    d.bare.pending = d.pending ∧ d.bare.shown = [] ∧
      (h.answer (d.bare.names mine) true).brought =
        .chunks h.at (bring every h.laid) (h.counts (d.bare.names mine).writers) := by
  refine ⟨rfl, ?_, by simp [Device.bare, Device.names, Head.answer, Head.changed]⟩
  by_cases ahead : d.ahead = true <;> simp [Device.shown, Device.over, Device.bare, ahead]

/-! ## Room -/

/-- A run brings the texts in the order their names list them, each that fits the room left,
passing over one that does not: it never throws for a chunk. The device lists first the text it
landed longest ago. `needs` are the sizes of what each would bring. -/
def fill (room : Nat) : List Nat → List Bool
  | [] => []
  | need :: rest =>
    if need ≤ room then true :: fill (room - need) rest else false :: fill room rest

/-- A text that fits by itself is left out only when one listed before it was brought. That one
lands and is listed behind it from then on, so each run without room for all brings a text listed
before it, or it. -/
theorem left_behind (room need : Nat) (fits : need ≤ room) (after : List Nat) :
    ∀ before : List Nat, (fill room before).all (· = false) = true →
      fill room (before ++ need :: after)
        = fill room before ++ true :: fill (room - need) after := by
  intro before
  induction before with
  | nil => intro _; simp [fill, fits]
  | cons b bs ih =>
    intro none
    by_cases small : b ≤ room
    · simp [fill, small] at none
    · simp only [fill, small, ite_false, List.all_cons, Bool.and_eq_true] at none
      simp [fill, small, ih none.2]

/-- A text that never fits by itself takes no room from the others. -/
theorem passed_over (room need : Nat) (large : room < need) (rest : List Nat) :
    fill room (need :: rest) = false :: fill room rest := by
  simp [fill, Nat.not_le.mpr large]

/-- Refused, an order typing can hold, as row order or the count of versions behind: two texts that
each fit and not together, the first typed in between runs. Every run brings the first. Listed by
landing, the second is first on the next run. -/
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
  /-- A transition at or past the last of their commits arrived. -/
  arrived : Bool
  pushing : Bool
deriving DecidableEq, Repr

inductive Tick where
  /-- One of those edits commits, is refused or is let go. -/
  | settled
  | transition
  /-- The session stops pushing. -/
  | stopped
  /-- The user edits the text again. -/
  | typed
deriving DecidableEq, Repr

/-- `records` is refused: with it the device keeps recording edits of the text. Without, a call
that writes it runs on the deployment, and offline is refused `EMBEDDED_UNHELD`. -/
def Ahead.step (records : Bool) (a : Ahead) : Tick → Ahead
  | .settled => { a with queued := a.queued - 1 }
  | .transition => { a with arrived := a.queued = 0 }
  | .stopped => { a with pushing := false }
  | .typed => if records then { a with queued := a.queued + 1, arrived := false } else a

/-- The answer that left the text out lands. -/
def Ahead.lands (a : Ahead) : Bool := (a.queued = 0 && a.arrived) || !a.pushing

/-- The wait is the edits already made: once each left the queue, the next transition lands the
answer, however much the user types meanwhile, and a session that stops pushing waits for
nothing. -/
theorem limit_ends (a : Ahead) :
    ((List.replicate a.queued Tick.settled ++ [Tick.transition]).foldl (Ahead.step false)
      a).lands = true ∧
      (a.step false .typed) = a ∧ (a.step false .stopped).lands = true := by
  refine ⟨?_, rfl, by simp [Ahead.step, Ahead.lands]⟩
  have drained : ∀ (n : Nat) (a : Ahead), a.queued = n →
      ((List.replicate n Tick.settled).foldl (Ahead.step false) a).queued = 0 := by
    intro n
    induction n with
    | zero => exact fun _ empty => empty
    | succ n ih =>
      intro a count
      rw [List.replicate_succ, List.foldl_cons]
      exact ih _ (by simp [Ahead.step, count])
  rw [List.foldl_append]
  simp [Ahead.step, Ahead.lands, drained a.queued a rfl]

/-- Refused: edits still recorded. A user who types as each edit settles is never answered. -/
theorem recording_extends (rounds : Nat) :
    (((List.replicate rounds [Tick.settled, .typed]).flatten ++ [Tick.transition]).foldl
      (Ahead.step true) ⟨1, false, true⟩).lands = false := by
  have stays : ∀ rounds : Nat, (List.replicate rounds [Tick.settled, .typed]).flatten.foldl
      (Ahead.step true) ⟨1, false, true⟩ = ⟨1, false, true⟩ := by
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
def Device.trail (d : Device) : Device := { d with ahead := true }

/-- No record shows over a row ahead of its chunks, none is dropped, and the device names what it
named, so a run with room brings what changed since and lands in step (`in_step`). -/
theorem trail_keeps (d : Device) (mine : Nat) :
    d.trail.shown = [] ∧ d.trail.pending = d.pending ∧ d.trail.held = d.held ∧
      d.trail.names mine = d.names mine := by
  exact ⟨by simp [Device.trail, Device.shown], rfl, rfl, rfl⟩

/-! ## A record no page can key again -/

/-- A record on a row no page returns asks nothing: the device keeps it until a page brings chunks
that hold it (`kept`). One that would have to be keyed again there, its maps deleted by a re-key
or its writer retired, is refused `EMBEDDED_REJECTED` and kept as a rejected revision
(docs/spec/fields/log.yaml, Unshown). -/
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
        false⟩
    let one := h.step (.fold 1 [[1], [2, 4], [3]])
    let three := (one.step (.fold 1 [[1, 5], [2, 4], [3]])).step (.fold 1 [[1, 5], [2, 4], [3, 6]])
    (one.answer (d.names 1) true).brought.reads = 2 ∧
      (three.answer (d.names 1) true).brought.reads = 4 ∧
      (three.answer ⟨[1], none, none⟩ true).brought.reads = 4 := by
  decide

end Embedded.Abreast
