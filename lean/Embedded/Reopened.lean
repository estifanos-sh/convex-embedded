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
one that does not, but where the handler returned no page (`outcome`). A page of more than two rows,
which Convex's `paginate` names a `splitCursor` for, asks to be split: the device lands nothing of
it but that, so Convex's own client splits it, and each half is a page of its own. A page of two
rows or fewer is answered without those chunks. A run that returned no page fails, as Convex's past
its read limit does.

- Every answer leaves the device with the text as it stands, whatever folded since the version
  named or since the last answer (`rebuilds`, `loads`, `stays`): nothing depends on the round trip.
- Every chunk sent is a chunk of the text returned (`shown_only`). Refused, a list of the folds' own
  added and removed positions, which names characters no answer showed (`list_leaks`).
- A page is subscribed again at most once for each writer while it stays open (`once_a_writer`),
  and never one whose text the device never held behind, so a lone writer reads nothing more
  (`lone`).
- The hold is the state of that subscription unanswered; its answer, an error included, its
  removal or the socket closing ends it (`hold_ends`). Refused, ended by the answer alone, for a
  removed subscription is answered by nothing (`removed_strands`).
- A paged handler is never failed (`paged_served`), and splitting ends, in pages of at most two
  rows that hold every row (`splits_end`).
- A write made outside a replicated function moves the value and no version: it is behind by the
  pair (`outside_write`).
- The answer says how many of the writer's records it holds, so each shows once (`once`); refused,
  a subscription naming no writer, or a writer since retired (`doubled`).
- The row and its text land in one transition, so no watch is withheld (`lands_runs`).

Not modelled: a page of two rows or fewer whose chunks do not fit, whose text stays behind as today;
chunk maps of a re-key; marks; kinds other than text.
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

/-- `rows` is what `paginate` read, where the handler returned a page. -/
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

/-! ## One page's subscription -/

inductive Page where
  /-- Subscribed as today; its texts' reads are chunk reads under its capabilities. -/
  | plain
  /-- Subscribed again with what the device holds, unanswered: newer transitions are not landed. -/
  | unanswered
  /-- That subscription answered: every run of it brings its texts' chunks. -/
  | carried
deriving DecidableEq, Repr

inductive Signal where
  /-- The page shows a held text at another pair than the device holds or issues. -/
  | behind
  /-- A chunk read of one of its rows answers `renew`. -/
  | renewed
  /-- The subscription answers, whole, short or with an error. -/
  | answered
  /-- The subscription answers that the page is to be split. -/
  | split
  /-- The device takes another writer: a key arrives, or it reclaims. -/
  | renamed
  /-- The page is closed, or replaced by its halves. -/
  | removed
  | closed
deriving DecidableEq, Repr

def Page.step : Page → Signal → Page
  | .plain, .behind | .plain, .renewed => .unanswered
  | .unanswered, .answered => .carried
  | .unanswered, .removed | .unanswered, .closed => .plain
  | .carried, .removed => .plain
  | .carried, .renamed => .unanswered
  | page, _ => page

/-- A split is no answer: the page holds until its halves replace it. -/
theorem hold_ends :
    Page.step .unanswered .answered ≠ .unanswered ∧
      Page.step .unanswered .removed ≠ .unanswered ∧
      Page.step .unanswered .closed ≠ .unanswered ∧
      Page.step .unanswered .split = .unanswered := by
  decide

/-- Once carried, nothing the device sees subscribes the page again while it stands and the writer
is the same, however many rows of it change and however often it fails. -/
theorem once_a_writer (signals : List Signal)
    (same : ∀ s ∈ signals, s ≠ .removed ∧ s ≠ .renamed) :
    signals.foldl Page.step .carried = .carried := by
  induction signals with
  | nil => rfl
  | cons s rest ih =>
    have here := same s (List.mem_cons_self ..)
    have kept : Page.step .carried s = .carried := by
      cases s <;> first | exact absurd rfl here.1 | exact absurd rfl here.2 | rfl
    rw [List.foldl_cons, kept]
    exact ih fun s member => same s (List.mem_cons_of_mem _ member)

/-- A device that is never behind and never answered `renew`, as a writer typing alone, subscribes
its page once. -/
theorem lone (signals : List Signal) (quiet : ∀ s ∈ signals, s ≠ .behind ∧ s ≠ .renewed) :
    signals.foldl Page.step .plain = .plain := by
  induction signals with
  | nil => rfl
  | cons s rest ih =>
    have here := quiet s (List.mem_cons_self ..)
    have kept : Page.step .plain s = .plain := by
      cases s <;> first | exact absurd rfl here.1 | exact absurd rfl here.2 | rfl
    rw [List.foldl_cons, kept]
    exact ih fun s member => quiet s (List.mem_cons_of_mem _ member)

/-- Refused: ended by its answer alone, the hold of a note closed within the round trip never
ends. -/
theorem removed_strands (signals : List Signal) (silent : ∀ s ∈ signals, s ≠ .answered) :
    signals.foldl (fun page s => if s = .answered then .carried else page) Page.unanswered
      = .unanswered := by
  induction signals with
  | nil => rfl
  | cons s rest ih =>
    have other : s ≠ .answered := silent s (List.mem_cons_self ..)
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
