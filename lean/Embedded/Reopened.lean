import Embedded.Handed

/-!
docs/spec/fields/base.yaml, Handed. A device behind a held text catches up today by a chunk read
asked after its page, under that page's capability, which answers `renew` once anything folded
since: far from the deployment, beside a writer, it never does, and the device's watch is withheld
(`Handed.ahead_deletes`). This model is the rule that closes it. Once a page shows a held text at
another pair, version or value, than the device holds or issues, or a chunk read of one of its rows
answers `renew`, the device subscribes that page again, once for each writer it is, naming that
writer and the version of each text it holds. While the new subscription is unanswered the device
reads what arrives and lands none of it, the transition that showed the text behind included. From
then on every run of that page answers, with the rows it returns, each chunk changed since the
version named, and every chunk of a text the device named none of.

A text is its chunks' positions, in order; a position keeps its character for life. A fold replaces
any chunks' positions, splits included, and stamps each chunk it changed with its version. An
answer is made of the chunks as they stand in the run that returns the value, and nothing kept of
their past.

A run takes chunks only while they fit its reads and its answer crosses whole, and never throws for
one that does not where the handler paginated (`outcome`). Past two rows, where Convex's `paginate`
names a `splitCursor`, it answers without those chunks and asks to be split, which Convex's own
client does, each half a page of its own; at two rows or fewer it answers without them. A run that
paginated nothing fails, as Convex's past its read limit does. A row answered without its chunks
keeps the chunk read under its capability, and a page whose answer already crosses in several chunks
is not subscribed again, for that answer may never complete while someone types.

- Every answer leaves the device with the text as it stands, whatever folded since the version
  named or since the last answer (`rebuilds`, `loads`, `stays`): nothing depends on the round trip.
- Every chunk sent is a chunk of the text returned (`shown_only`). Refused, a list of the folds' own
  added and removed positions, which names characters no answer showed (`list_leaks`).
- A page is subscribed again at most once for each writer while it stays open (`once_a_writer`),
  and never one whose text the device never held behind, so a lone writer reads nothing more
  (`lone`).
- Every subscription in place names the writer the device is, unanswered ones too (`names_writer`);
  refused, keeping the one named when the writer changes before the answer (`kept_retired`).
- A row answered without its chunks catches up by its chunk read once no fold follows the run that
  returned it (`read_at_pause`); refused, left to the page's later runs, which omit it again
  (`short_strands`).
- The hold is the state of that subscription unanswered; its answer, a split one or an error
  included, its removal or the socket closing ends it (`hold_ends`), so no hold waits on a client
  splitting, which one paging by hand never does. Refused, ended by the answer alone, for a
  removed subscription is answered by nothing (`removed_strands`).
- A paged handler is never failed (`paged_served`), and splitting ends, in pages of at most two
  rows that hold every row (`splits_end`).
- A write made outside a replicated function moves the value and no version: it is behind by the
  pair (`outside_write`).
- The answer says how many of the writer's records it holds, so each shows once (`once`); refused,
  a subscription naming no writer, or a writer since retired (`doubled`).
- The row and its text land in one transition, so no watch is withheld (`lands_runs`).

Not modelled: chunk maps of a re-key; marks; kinds other than text.
-/

namespace Embedded.Reopened

open Embedded

structure Chunk where
  /-- The version of the fold that last changed it. -/
  stamp : Nat
  /-- The positions of its characters. -/
  keys : List Nat
deriving DecidableEq, Repr

structure Text where
  version : Nat
  chunks : List Chunk
deriving DecidableEq, Repr

def Text.keys (t : Text) : List (List Nat) := t.chunks.map Chunk.keys

/-- The chunks after a fold at `version` leaves `next`: a chunk it left as it was keeps its stamp. -/
def stamp (version : Nat) : List Chunk → List (List Nat) → List Chunk
  | c :: cs, n :: ns => (if c.keys = n then c else ⟨version, n⟩) :: stamp version cs ns
  | [], n :: ns => ⟨version, n⟩ :: stamp version [] ns
  | _, [] => []

def fold (t : Text) (next : List (List Nat)) : Text :=
  ⟨t.version + 1, stamp (t.version + 1) t.chunks next⟩

def folds (t : Text) (nexts : List (List (List Nat))) : Text := nexts.foldl fold t

/-- What a run brings a subscription naming version `since`: each chunk's positions where it
changed after that version, and its place alone where it did not. -/
def answer (t : Text) (since : Nat) : List (Option (List Nat)) :=
  t.chunks.map fun c => if since < c.stamp then some c.keys else none

/-- What a run brings a subscription naming no version of the text: every chunk. -/
def whole (t : Text) : List (Option (List Nat)) := t.chunks.map fun c => some c.keys

/-- The device's chunks after it lands an answer. -/
def land : List (List Nat) → List (Option (List Nat)) → List (List Nat)
  | held, some n :: rest => n :: land held.tail rest
  | held, none :: rest => held.headD [] :: land held.tail rest
  | _, [] => []

/-- Every chunk unchanged since `since` is one the device holds, at its place. -/
def Unchanged (since : Nat) : List (List Nat) → List Chunk → Prop
  | held, c :: cs => (c.stamp ≤ since → held.head? = some c.keys) ∧ Unchanged since held.tail cs
  | _, [] => True

theorem land_answer (since : Nat) : ∀ (chunks : List Chunk) (held : List (List Nat)),
    Unchanged since held chunks →
    land held (chunks.map fun c => if since < c.stamp then some c.keys else none)
      = chunks.map Chunk.keys := by
  intro chunks
  induction chunks with
  | nil => intro held _; simp [land]
  | cons c cs ih =>
    intro held ⟨here, rest⟩
    by_cases changed : since < c.stamp
    · simp [changed, land, ih _ rest]
    · have same := here (Nat.le_of_not_lt changed)
      cases held with
      | nil => simp at same
      | cons h hs =>
        have got : h = c.keys := by simpa using same
        have next := ih hs (by simpa using rest)
        simp [changed, land, got, next]

theorem unchanged_self (since : Nat) : ∀ chunks : List Chunk,
    Unchanged since (chunks.map Chunk.keys) chunks
  | [] => trivial
  | _ :: cs => ⟨fun _ => by simp, by simpa using unchanged_self since cs⟩

theorem unchanged_stamp (since version : Nat) (later : since < version) :
    ∀ (next : List (List Nat)) (chunks : List Chunk) (held : List (List Nat)),
    Unchanged since held chunks → Unchanged since held (stamp version chunks next) := by
  intro next
  induction next with
  | nil =>
    intro chunks held _
    cases chunks <;> simp [stamp, Unchanged]
  | cons n ns ih =>
    intro chunks held kept
    cases chunks with
    | nil => exact ⟨fun old => absurd old (Nat.not_le_of_lt later), ih [] _ trivial⟩
    | cons c cs =>
      obtain ⟨here, rest⟩ := kept
      refine ⟨?_, ih cs _ rest⟩
      by_cases same : c.keys = n
      · simpa [same] using here
      · simp only [same, ite_false]
        exact fun old => absurd old (Nat.not_le_of_lt later)

theorem unchanged_folds (since : Nat) (held : List (List Nat)) :
    ∀ (nexts : List (List (List Nat))) (t : Text), since ≤ t.version →
    Unchanged since held t.chunks → Unchanged since held (folds t nexts).chunks := by
  intro nexts
  induction nexts with
  | nil => exact fun _ _ kept => kept
  | cons n ns ih =>
    intro t reach kept
    have later : since < t.version + 1 := Nat.lt_succ_of_le reach
    exact ih (fold t n) (Nat.le_of_lt later) (unchanged_stamp since _ later n t.chunks held kept)

theorem folds_version (nexts : List (List (List Nat))) : ∀ t : Text,
    t.version ≤ (folds t nexts).version := by
  induction nexts with
  | nil => exact fun _ => Nat.le_refl _
  | cons n ns ih => exact fun t => Nat.le_trans (Nat.le_succ _) (ih (fold t n))

/-- A device that holds the text as it stood at any version from the one it names rebuilds the
deployment's text, whatever folded since: chunks added, split away or rewritten. -/
theorem rebuilds (t : Text) (nexts : List (List (List Nat))) (since : Nat)
    (named : since ≤ t.version) :
    land t.keys (answer (folds t nexts) since) = (folds t nexts).keys :=
  land_answer since _ _
    (unchanged_folds since t.keys nexts t named (unchanged_self since t.chunks))

/-- A device that named no version holds the text after one answer. -/
theorem loads (t : Text) (held : List (List Nat)) : land held (whole t) = t.keys := by
  unfold whole Text.keys
  induction t.chunks generalizing held with
  | nil => rfl
  | cons c cs ih => simp [land, ih]

/-- Each later answer of the one subscription, naming the same version, lands on what the last one
left and leaves the device in step. -/
theorem stays (t : Text) (first second : List (List (List Nat))) (since : Nat)
    (named : since ≤ t.version) :
    land (land t.keys (answer (folds t first) since)) (answer (folds (folds t first) second) since)
      = (folds (folds t first) second).keys := by
  rw [rebuilds t first since named]
  exact rebuilds (folds t first) second since (Nat.le_trans named (folds_version first t))

/-- Every chunk an answer sends is a chunk of the text it returns. -/
theorem shown_only (t : Text) (since : Nat) (sent : List Nat)
    (member : some sent ∈ answer t since) : sent ∈ t.keys := by
  obtain ⟨c, inside, eq⟩ := List.mem_map.mp member
  split at eq
  · exact List.mem_map.mpr ⟨c, inside, Option.some.inj eq⟩
  · cases eq

/-- The positions a fold from `old` to `new` added or removed, as an edit list would name them. -/
def edited (old new : Text) : List Nat :=
  new.keys.flatten.filter (!old.keys.flatten.contains ·) ++
    old.keys.flatten.filter (!new.keys.flatten.contains ·)

/-- Refused: the other writer types a character and takes it back. A list of the folds' positions
names it, though neither the text the device held nor the one returned has it; the chunk answer
names neither. -/
theorem list_leaks :
    let held : Text := ⟨0, [⟨0, [1, 3]⟩]⟩
    let typed := fold held [[1, 2, 3]]
    let shown := fold typed [[1, 3]]
    edited held typed ++ edited typed shown = [2, 2] ∧
      answer shown held.version = [some [1, 3]] := by
  decide

/-- A device in step lands the row and its text in the page's own transition: its watch runs. -/
theorem lands_runs (rule : Handed.Rule) (s : Handed.State) (to : Nat) (held : s.held = true)
    (placed : s.placed = true) (row : s.row ≤ to) (field : s.field ≤ to) :
    (Handed.move s (.landed to)).withheld rule = false := by
  simp [Handed.move, held, placed, row, field, Handed.State.withheld]

/-! ## What a page holds of a text -/

structure Pair where
  version : Nat
  digest : Nat
deriving DecidableEq, Repr

def behind (held shown : Pair) : Bool := decide (held ≠ shown)

/-- Refused: a plain write of the text leaves its version, so a trigger on the version alone never
fires for it, and the row is not one a chunk read follows. -/
theorem outside_write :
    let held : Pair := ⟨3, 7⟩
    let shown : Pair := ⟨3, 8⟩
    decide (held.version ≠ shown.version) = false ∧ behind held shown = true := by
  decide

/-! ## What a run with chunks to bring answers -/

inductive Outcome where
  /-- The rows and every chunk asked. -/
  | whole
  /-- The page asks to be split. -/
  | split
  /-- The rows, without the chunks that did not fit. -/
  | short
  /-- The run throws. -/
  | failed
deriving DecidableEq, Repr

/-- `rows` is what `paginate` read, where the handler paginated, whatever it returned. -/
def outcome (fits : Bool) (rows : Option Nat) : Outcome :=
  if fits then .whole else
  match rows with
  | none => .failed
  | some rows => if 2 < rows then .split else .short

theorem paged_served (fits : Bool) (rows : Nat) : outcome fits (some rows) ≠ .failed := by
  unfold outcome
  cases fits <;> simp
  split <;> decide

/-- The pages a page of `rows` rows becomes where no page of more than two fits: split after the
middle row, as its split cursor stands. -/
def leaves (rows : Nat) : List Nat :=
  if _h : 2 < rows then leaves (rows / 2) ++ leaves (rows - rows / 2) else [rows]
termination_by rows
decreasing_by all_goals omega

theorem splits_end (rows : Nat) : (∀ n ∈ leaves rows, n ≤ 2) ∧ (leaves rows).sum = rows := by
  induction rows using Nat.strongRecOn with
  | ind rows ih =>
    rw [leaves]
    by_cases h : 2 < rows
    · have left := ih (rows / 2) (by omega)
      have right := ih (rows - rows / 2) (by omega)
      simp only [h, dite_true, List.mem_append, List.sum_append_nat, left.2, right.2]
      exact ⟨fun n member => member.elim (left.1 n) (right.1 n), by omega⟩
    · simp only [h, dite_false, List.mem_singleton, List.sum_cons, List.sum_nil, Nat.add_zero,
        and_true]
      intro n same
      omega

/-! ## A row answered without its chunks -/

/-- What brings a text's chunks. -/
inductive Source where
  /-- The page's own runs. -/
  | page
  /-- A chunk read under the row's capability, as for any row of a plain page. -/
  | read
deriving DecidableEq, Repr

/-- A row is its page's to bring only where the page is carried and the run brought its chunks. -/
def source (carried brought : Bool) : Source := if carried && brought then .page else .read

/-- The read under the capability of the run at `t`, asked where nothing folded since, is answered
and not renewed: the text lands. -/
theorem read_at_pause (t : Text) (since : Nat) (named : since ≤ t.version) :
    source true false = .read ∧ land t.keys (answer t since) = t.keys :=
  ⟨rfl, rebuilds t [] since named⟩

/-- Refused: left to the page, whose version named is fixed and whose later runs omit the chunk
again, the text stays behind however many runs follow the last fold. -/
theorem short_strands (runs : Nat) :
    (List.replicate runs [none]).foldl land [[1]] = [[1]] := by
  induction runs with
  | zero => rfl
  | succ n ih => rw [List.replicate_succ, List.foldl_cons]; exact ih

/-! ## One page's subscription -/

inductive Page where
  /-- Subscribed as today; its texts' reads are chunk reads under its capabilities. -/
  | plain
  /-- Subscribed again naming `writer`, unanswered: newer transitions are not landed. -/
  | unanswered (writer : Nat)
  /-- That subscription answered: every run of it brings its texts' chunks. -/
  | carried (writer : Nat)
deriving DecidableEq, Repr

structure Sub where
  /-- The writer the device is. -/
  writer : Nat
  page : Page
deriving DecidableEq, Repr

inductive Signal where
  /-- The page shows a held text at another pair than the device holds or issues. -/
  | behind
  /-- A chunk read of one of its rows answers `renew`. -/
  | renewed
  /-- The subscription naming `writer` answers, whatever the run's outcome. -/
  | answered (writer : Nat)
  /-- The device takes another writer: a key arrives, or it reclaims. -/
  | renamed (writer : Nat)
  /-- The page is closed, or replaced by its halves. -/
  | removed
  | closed
deriving DecidableEq, Repr

def Sub.step (s : Sub) : Signal → Sub
  | .behind | .renewed =>
    match s.page with
    | .plain => { s with page := .unanswered s.writer }
    | _ => s
  | .answered writer =>
    if s.page = .unanswered writer then { s with page := .carried writer } else s
  | .renamed writer =>
    match s.page with
    | .plain => { s with writer }
    | _ => ⟨writer, .unanswered writer⟩
  | .removed => { s with page := .plain }
  | .closed =>
    match s.page with
    | .unanswered _ => { s with page := .plain }
    | _ => s

/-- A subscription in place names the writer the device is. -/
def Named (s : Sub) : Prop := ∀ w, s.page = .unanswered w ∨ s.page = .carried w → w = s.writer

theorem step_named (s : Sub) (named : Named s) (signal : Signal) : Named (s.step signal) := by
  obtain ⟨writer, page⟩ := s
  intro w at_
  cases signal with
  | behind => cases page <;> simp_all [Sub.step, Named]
  | renewed => cases page <;> simp_all [Sub.step, Named]
  | answered other =>
    simp only [Sub.step] at at_ ⊢
    split at at_
    · next was =>
      have : other = writer := named other (Or.inl was)
      simp_all
    · next was => simpa [was] using named w at_
  | renamed other => cases page <;> simp_all [Sub.step]
  | removed => simp [Sub.step] at at_
  | closed => cases page <;> simp_all [Sub.step, Named]

theorem names_writer (writer : Nat) (signals : List Signal) :
    Named (signals.foldl Sub.step ⟨writer, .plain⟩) := by
  have kept : ∀ (signals : List Signal) (s : Sub), Named s → Named (signals.foldl Sub.step s) := by
    intro signals
    induction signals with
    | nil => exact fun _ named => named
    | cons signal rest ih => exact fun s named => ih _ (step_named s named signal)
  exact kept signals _ fun w at_ => by simp at at_

/-- Refused: the unanswered subscription kept as it was named when the writer changes. Its answer
then carries the retired writer for good, and the writer's records show twice (`doubled`). -/
theorem kept_retired :
    let keep : Sub → Signal → Sub := fun s signal =>
      match s.page, signal with
      | .unanswered _, .renamed writer => { s with writer }
      | _, _ => s.step signal
    [Signal.behind, .renamed 2, .answered 1].foldl keep ⟨1, .plain⟩ = ⟨2, .carried 1⟩ ∧
      [Signal.behind, .renamed 2, .answered 1, .answered 2].foldl Sub.step ⟨1, .plain⟩
        = ⟨2, .carried 2⟩ := by
  decide

/-- The hold is the unanswered subscription: its own writer's answer, its removal or the socket
closing ends it. -/
theorem hold_ends (writer : Nat) :
    let s : Sub := ⟨writer, .unanswered writer⟩
    s.step (.answered writer) = ⟨writer, .carried writer⟩ ∧ s.step .removed = ⟨writer, .plain⟩ ∧
      s.step .closed = ⟨writer, .plain⟩ := by
  simp [Sub.step]

/-- Once carried, nothing the device sees subscribes the page again while it stands and the writer
is the same, however many rows of it change and however often it fails. -/
theorem once_a_writer (writer : Nat) (signals : List Signal)
    (same : ∀ s ∈ signals, s ≠ .removed ∧ ∀ w, s ≠ .renamed w) :
    signals.foldl Sub.step ⟨writer, .carried writer⟩ = ⟨writer, .carried writer⟩ := by
  induction signals with
  | nil => rfl
  | cons s rest ih =>
    have here := same s (List.mem_cons_self ..)
    have kept : Sub.step ⟨writer, .carried writer⟩ s = ⟨writer, .carried writer⟩ := by
      cases s with
      | removed => exact absurd rfl here.1
      | renamed w => exact absurd rfl (here.2 w)
      | behind => rfl
      | renewed => rfl
      | answered w => simp [Sub.step]
      | closed => rfl
    rw [List.foldl_cons, kept]
    exact ih fun s member => same s (List.mem_cons_of_mem _ member)

/-- A device that is never behind and never answered `renew`, as a writer typing alone, subscribes
its page once. -/
theorem lone (writer : Nat) (signals : List Signal)
    (quiet : ∀ s ∈ signals, s ≠ .behind ∧ s ≠ .renewed) :
    (signals.foldl Sub.step ⟨writer, .plain⟩).page = .plain := by
  have kept : ∀ (signals : List Signal) (s : Sub), s.page = .plain →
      (∀ e ∈ signals, e ≠ .behind ∧ e ≠ .renewed) → (signals.foldl Sub.step s).page = .plain := by
    intro signals
    induction signals with
    | nil => exact fun _ plain _ => plain
    | cons e rest ih =>
      intro s plain quiet
      have here := quiet e (List.mem_cons_self ..)
      have step : (s.step e).page = .plain := by
        cases e with
        | behind => exact absurd rfl here.1
        | renewed => exact absurd rfl here.2
        | answered w => simp [Sub.step, plain]
        | renamed w => simp [Sub.step, plain]
        | removed => rfl
        | closed => simp [Sub.step, plain]
      exact ih _ step fun e member => quiet e (List.mem_cons_of_mem _ member)
  exact kept signals _ rfl quiet

/-- Refused: ended by its answer alone, the hold of a note closed within the round trip never
ends. -/
theorem removed_strands (signals : List Signal) (silent : ∀ s ∈ signals, s ≠ .answered 1) :
    signals.foldl (fun page s => if s = .answered 1 then Page.carried 1 else page)
      (Page.unanswered 1) = .unanswered 1 := by
  induction signals with
  | nil => rfl
  | cons s rest ih =>
    have other : s ≠ .answered 1 := silent s (List.mem_cons_self ..)
    simp only [List.foldl_cons, other, ite_false]
    exact ih fun s member => silent s (List.mem_cons_of_mem _ member)

/-! ## The writer's own records -/

/-- What the device shows of its records, numbered from 1: the `folded` first the chunks hold, and
of the `sent` it made those past the number the answer says they hold. -/
def records (folded said sent : Nat) : List Nat :=
  List.range' 1 folded ++ List.range' (said + 1) (sent - said)

/-- An answer that says what it holds shows each record once. -/
theorem once (folded sent : Nat) (made : folded ≤ sent) :
    records folded folded sent = List.range' 1 sent := by
  have joined := List.range'_append (s := 1) (m := folded) (n := sent - folded) (step := 1)
  simp only [Nat.one_mul] at joined
  rw [records, Nat.add_comm folded 1, joined]
  congr 1
  omega

/-- Refused: a subscription that names no writer, or one since retired, is told nothing of the
writer's records, and the pushed, unanswered one shows twice. -/
theorem doubled : records 1 0 1 = [1, 1] := by
  decide

end Embedded.Reopened
