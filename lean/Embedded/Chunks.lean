import Embedded.Law

/-!
# Chunks: a held text in chunks, with splits and sizes

The layout `lean/Embedded/Law.lean` leaves out: there a field is one chunk and nothing has a
size. Here a text is cut into chunks held to a bound in characters and in encoded bytes
(`packages/embedded/src/component/chunked/container.ts`, `BOUND`), a chunk an edit takes over
the bound is cut in halves, and the folds a head keeps are trimmed by their bytes. It is the
fold's text alone: the row, the admission, the contract and the head are the law's, four
documents read and three written, and this model counts the bodies and maps beside them.

* **One rule cuts.** A chunk over the bound is cut at half its characters, and each half again
  while it is over (`pieces`). Nothing is lost (`pieces_join`), every piece fits or is a single
  character (`pieces_fit`), and a chunk within the bound is left whole (`pieces_whole`). A field
  is laid by the same rule from its row's value (`lay`), in one chunk where the value fits, as
  the law lays it (`lay_law`).
* **A laid chunk is no document.** A chunk no fold has written is the row's own slice, which
  the handler read: a lay writes no body (`lay_unstored`), and a fold reads a body only for a
  chunk a fold wrote before (`content`).
* **Sizes.** A chunk's bytes are its runs, each a stretch of items continuing one author's
  offsets, and its text in UTF-8 (`bytes`, `sized`). A laid chunk is one run (`seed_runs`), so
  a value of one-byte characters is counted from its length alone (`lay_count`): 400,000 of
  them under main's bound are 128 chunks of 3,125 (`large`). Every body a fold writes, and the
  head's own chunk, is within the bound or a single character (`fold_fit`, `head_fit`). The
  folds a head keeps outweigh its own state, its first chunk and its route, only where it keeps
  one, so a head is at most twice that, or that and its newest fold (`head_bound`); a fold that
  splits keeps none.
* **Three costs**, each beside the law's four reads and three writes (`costs`): the first edit
  of a large unstarted field, where it takes no chunk over the bound, reads no body and writes
  the one chunk it touches, none where that is the head's; a split reads the chunk if a fold
  wrote it and writes each half, the old body's delete and a map a cut, and a first edit into a
  full chunk is one (`first_cut`); a steady keystroke reads its chunk and writes it. A boundary
  between chunks is a key, place and tie (`routed`), and no fold joins chunks, so a route only
  grows.

Taken from main and not modelled: `seg`, `over` and `ent` are estimates of a run's, a chunk's and a
route entry's bytes read from the codec (`packages/embedded/src/sequence/chunk/codec.ts`), the usual
case and not the worst, and not measured, so a size here is this layout's and close to main's, not
main's; a split's map is counted and its content is the engine's (`lean/Embedded/Rekeyed.lean`), as
is the re-key of a chunk over its runs, which main does where this layout cuts. Main's first fold
also writes a map for every cut of the seed (`component/chunked/fold.ts`, `#lay`). This layout
writes none, which holds only while a cut leaves keys as they were, as the places here are and
main's numbered runs are not. Not counted: a field laid again, which deletes every body and map it
had, and a dead field's pass, which deletes them too; neither is bounded by this model. That the
chunks spell what the ops land on the whole text is run in `costs` and proved of no fold in general,
and no bound is proved on how many chunks a text of a given length comes to hold.
-/

namespace Embedded.Chunks

open Embedded.Law (Key Item Op seed before)

/-- A chunk's bound, in characters and in encoded bytes. -/
structure Bound where
  chars : Nat
  bytes : Nat
deriving DecidableEq, Repr

abbrev Chunk := List Item

/-- An item continues the one before it where it is the same author's next offset: sixteen
places on for a laid item, one for a typed one. -/
def joins (a b : Item) : Bool :=
  a.1.2 == b.1.2 && b.1.1 == a.1.1 + if a.1.2 = 0 then 16 else 1

/-- A chunk's runs: its stretches of items each continuing the one before. An item deleted
from inside a run leaves two. -/
def runs : Chunk → Nat
  | [] => 0
  | [_] => 1
  | a :: b :: rest => (if joins a b then 0 else 1) + runs (b :: rest)

/-- A chunk's text in UTF-8. -/
def size (c : Chunk) : Nat :=
  (c.map (·.2.utf8Size)).sum

/-- A run's bytes beside its characters: its elements, offset and length, and its author's
tie. -/
def seg : Nat := 16

/-- A chunk's bytes beside its runs: the empty text ahead, the marks and the text's length. -/
def over : Nat := 8

/-- A route entry's bytes: its number, version and characters. -/
def ent : Nat := 15

def bytes (c : Chunk) : Nat :=
  over + seg * runs c + size c

/-- A kept fold's bytes beside its records: its version, digest, counter, entries and flag. -/
def framed : Nat := 50

def fits (B : Bound) (c : Chunk) : Bool :=
  c.length ≤ B.chars && bytes c ≤ B.bytes

/-- A chunk over the bound is cut at half its characters, and each half again while it is over.
One of a single character is left as it is. -/
def pieces (B : Bound) : Nat → Chunk → List Chunk
  | 0, c => [c]
  | fuel + 1, c =>
    if fits B c || c.length < 2 then [c]
    else pieces B fuel (c.take (c.length / 2)) ++ pieces B fuel (c.drop (c.length / 2))

theorem pieces_join (B : Bound) (n : Nat) (c : Chunk) : (pieces B n c).flatten = c := by
  induction n generalizing c with
  | zero => simp [pieces]
  | succ n ih =>
    unfold pieces
    split
    · simp
    · simp [ih]

theorem pieces_fit (B : Bound) (n : Nat) (c : Chunk) (h : c.length ≤ n + 1) :
    ∀ p ∈ pieces B n c, fits B p = true ∨ p.length < 2 := by
  induction n generalizing c with
  | zero =>
    intro p hp
    simp only [pieces, List.mem_singleton] at hp
    subst hp
    exact .inr (by omega)
  | succ n ih =>
    intro p hp
    unfold pieces at hp
    split at hp
    · next e =>
      simp only [List.mem_singleton] at hp
      subst hp
      simpa using e
    · next e =>
      simp only [Bool.or_eq_true, decide_eq_true_eq, not_or, Nat.not_lt] at e
      rcases List.mem_append.mp hp with hp | hp
      · exact ih _ (by simp only [List.length_take]; omega) p hp
      · exact ih _ (by simp only [List.length_drop]; omega) p hp

theorem pieces_whole (B : Bound) (n : Nat) (c : Chunk) (h : fits B c = true) :
    pieces B n c = [c] := by
  cases n with
  | zero => rfl
  | succ n => simp [pieces, h]

/-! ## The head's layout -/

/-- A chunk after the first, as the head routes to it: its number, its first key, place and
tie, its characters, and whether a fold wrote it a document. One no fold wrote is the row's
slice. -/
structure Entry where
  id : Nat
  first : Key
  size : Nat
  stored : Bool
deriving DecidableEq, Repr

/-- A field's layout, the head's: the numbers it minted, its first chunk, held in it, the route
to the others in order, and the folds it keeps. -/
structure Lay where
  next : Nat
  head : Chunk
  route : List Entry
  ring : List (List Op)
deriving DecidableEq, Repr

/-- The key the first of `cs` routes from: its first item's. -/
def lead (cs : List Chunk) : Key :=
  ((cs.head?.bind (·.head?)).map (·.1)).getD (0, 0)

/-- Pieces numbered past `next`: the first keeps the key its chunk routed from. -/
def numbered (next : Nat) (first : Key) (stored : Bool) : List Chunk → List (Entry × Chunk)
  | [] => []
  | c :: cs => (⟨next + 1, first, c.length, stored⟩, c) :: numbered (next + 1) (lead cs) stored cs

/-- A field laid from its row's value: the seed cut by the one rule, the first piece the
head's, the others routed to and none a document. -/
def lay (B : Bound) (text : List Char) : Lay :=
  match pieces B text.length (seed text) with
  | [] => ⟨0, [], [], []⟩
  | c :: cs =>
    ⟨cs.length, c, (numbered 0 (lead cs) false cs).map (·.1), []⟩

theorem numbered_stored (next : Nat) (first : Key) (stored : Bool) (cs : List Chunk) :
    ∀ p ∈ numbered next first stored cs, p.1.stored = stored := by
  induction cs generalizing next first with
  | nil => simp [numbered]
  | cons c cs ih =>
    intro p hp
    simp only [numbered, List.mem_cons] at hp
    rcases hp with rfl | hp
    · rfl
    · exact ih _ _ p hp

/-- A lay writes no body: every chunk it routes to is the row's slice. -/
theorem lay_unstored (B : Bound) (text : List Char) :
    ∀ e ∈ (lay B text).route, e.stored = false := by
  intro e he
  unfold lay at he
  split at he
  · simp at he
  · obtain ⟨p, hp, rfl⟩ := List.mem_map.mp he
    exact numbered_stored _ _ _ _ p hp

/-- A value within the bound is laid in one chunk, as the law lays it. -/
theorem lay_law (B : Bound) (text : List Char) (h : fits B (seed text) = true) :
    lay B text = ⟨0, seed text, [], []⟩ := by
  simp [lay, pieces_whole B _ _ h, numbered]

/-! ## Sizes -/

theorem runs_pos (c : Chunk) (ne : c ≠ []) : 1 ≤ runs c := by
  match c with
  | [] => exact absurd rfl ne
  | [_] => simp [runs]
  | _ :: b :: rest =>
    have := runs_pos (b :: rest) (by simp)
    simp only [runs]
    omega

theorem runs_tail (a : Item) (c : Chunk) : runs c ≤ runs (a :: c) := by
  cases c with
  | nil => simp [runs]
  | cons b rest => simp only [runs]; omega

theorem runs_drop (n : Nat) (c : Chunk) : runs (c.drop n) ≤ runs c := by
  induction n generalizing c with
  | zero => simp
  | succ n ih =>
    cases c with
    | nil => simp
    | cons a rest => exact Nat.le_trans (ih rest) (runs_tail a rest)

theorem runs_take (n : Nat) (c : Chunk) : runs (c.take n) ≤ runs c := by
  induction c generalizing n with
  | nil => simp
  | cons a rest ih =>
    cases n with
    | zero => simp [runs]
    | succ n =>
      cases rest with
      | nil => simp
      | cons b rest =>
        cases n with
        | zero =>
          have := runs_pos (b :: rest) (by simp)
          simp only [List.take_succ_cons, List.take_zero, runs]
          omega
        | succ n =>
          have := ih (n + 1)
          simp only [List.take_succ_cons, runs] at this ⊢
          omega

theorem runs_cons (a b : Item) (rest : Chunk) :
    runs (a :: b :: rest) = (if joins a b then 0 else 1) + runs (b :: rest) :=
  rfl

theorem laid_runs : ∀ (text : List Char) (k : Nat),
    runs ((text.zipIdx k).map fun p => (((p.2 + 1) * 16, 0), p.1)) ≤ 1
  | [], _ => by simp [runs]
  | [_], _ => by simp [runs]
  | a :: b :: rest, k => by
    have ih := laid_runs (b :: rest) (k + 1)
    have j : joins (((k + 1) * 16, 0), a) (((k + 1 + 1) * 16, 0), b) = true := by
      simp only [joins, beq_self_eq_true, ↓reduceIte, Bool.true_and, beq_iff_eq]
      omega
    simp only [List.zipIdx_cons, List.map_cons] at ih ⊢
    rw [runs_cons, j]
    simpa using ih

/-- A laid value is one run: each of its items continues the one before. -/
theorem seed_runs (text : List Char) : runs (seed text) ≤ 1 :=
  laid_runs text 0

/-- The pieces a chunk of `n` one-byte characters in one run is cut into, by its length alone:
it fits within `cap` characters. -/
def cuts (cap : Nat) : Nat → Nat → Nat
  | 0, _ => 1
  | fuel + 1, n => if n ≤ cap ∨ n < 2 then 1 else cuts cap fuel (n / 2) + cuts cap fuel (n - n / 2)

/-- The one-byte characters of one run a chunk holds within the bound. -/
def Bound.cap (B : Bound) : Nat :=
  min B.chars (B.bytes - over - seg)

theorem size_plain (c : Chunk) (h : ∀ i ∈ c, i.2.utf8Size = 1) : size c = c.length := by
  induction c with
  | nil => rfl
  | cons a rest ih =>
    have := ih fun i hi => h i (List.mem_cons_of_mem _ hi)
    simp only [size, List.map_cons, List.sum_cons, List.length_cons] at this ⊢
    rw [h a List.mem_cons_self, this]
    omega

/-- A chunk of one run of one-byte characters: its bytes are its characters and a constant. -/
theorem seeded_bytes (c : Chunk) (hr : runs c ≤ 1) (h : ∀ i ∈ c, i.2.utf8Size = 1)
    (ne : c ≠ []) : bytes c = over + seg + c.length := by
  have := runs_pos c ne
  have e : runs c = 1 := by omega
  simp [bytes, e, size_plain c h]

theorem pieces_count (B : Bound) (hb : over + seg ≤ B.bytes) (n : Nat) (c : Chunk)
    (hr : runs c ≤ 1) (h : ∀ i ∈ c, i.2.utf8Size = 1) :
    (pieces B n c).length = cuts B.cap n c.length := by
  induction n generalizing c with
  | zero => rfl
  | succ n ih =>
    unfold pieces cuts
    by_cases small : c.length < 2
    · simp [small]
    · have ne : c ≠ [] := by
        intro e
        simp [e] at small
      have fit : fits B c = true ↔ c.length ≤ B.cap := by
        simp only [fits, seeded_bytes c hr h ne, Bound.cap, Bool.and_eq_true, decide_eq_true_eq]
        omega
      by_cases hf : fits B c = true
      · simp [hf, fit.mp hf]
      · have hc : ¬ c.length ≤ B.cap := fun x => hf (fit.mpr x)
        simp only [hf, small, Bool.false_eq_true, decide_false, Bool.or_self, ↓reduceIte, hc,
          or_self, List.length_append]
        rw [ih _ (Nat.le_trans (runs_take _ c) hr) fun i hi => h i (List.mem_of_mem_take hi),
          ih _ (Nat.le_trans (runs_drop _ c) hr) fun i hi => h i (List.mem_of_mem_drop hi)]
        simp only [List.length_take, List.length_drop]
        congr 2
        omega

/-- The chunks a value of one-byte characters is laid in, counted from its length. -/
theorem lay_count (B : Bound) (hb : over + seg ≤ B.bytes) (text : List Char)
    (h : ∀ ch ∈ text, ch.utf8Size = 1) :
    (pieces B text.length (seed text)).length = cuts B.cap text.length text.length := by
  have chars : (seed text).map (·.2) = text := by
    simp [seed, List.map_map, Function.comp_def]
  have plain : ∀ i ∈ seed text, i.2.utf8Size = 1 := by
    intro i hi
    exact h i.2 (chars ▸ List.mem_map_of_mem hi)
  have e := pieces_count B hb text.length (seed text) (seed_runs text) plain
  simpa [seed] using e

/-- Main's bound. -/
def main : Bound := ⟨4096, 4096⟩

/-- **A large note.** 400,000 characters are laid in 128 chunks; cut evenly, each is 3,125
characters and 3,149 bytes, and the route to the 127 after the first is 1,905 bytes. -/
theorem large :
    cuts main.cap 400000 400000 = 128 ∧ 400000 / 128 = 3125 ∧ over + seg + 3125 = 3149 ∧
      ent * 127 = 1905 := by
  decide

/-! ## A fold's text -/

/-- The chunk a key routes to: the head's, or the last whose first key, place and then tie, is
at or below it. -/
def index (route : List Entry) (k : Key) : Nat :=
  (route.filter fun e => !before k e.first).length

/-- The row's slice a chunk no fold wrote stands for, under the keys it was laid with. -/
def slice (text : List Char) (off : Nat) (e : Entry) : Chunk :=
  ((text.drop off).take e.size).zipIdx.map fun p => ((e.first.1 + 16 * p.2, 0), p.1)

def offset (l : Lay) (i : Nat) : Nat :=
  l.head.length + ((l.route.take (i - 1)).map (·.size)).sum

/-- A chunk's content and the body read for it: the head's is the head's, a chunk a fold wrote
is its document, and one none wrote is the row's slice, nothing read. -/
def content (l : Lay) (text : List Char) (bodies : Nat → Option Chunk) (i : Nat) :
    Chunk × List Nat :=
  if i = 0 then (l.head, [])
  else
    match l.route[i - 1]? with
    | none => ([], [])
    | some e =>
      if e.stored then ((bodies e.id).getD [], [e.id]) else (slice text (offset l i) e, [])

/-- A record's ops landed, each in the chunk its key routes to: the chunks touched and the
bodies read, each once. -/
def land (l : Lay) (text : List Char) (bodies : Nat → Option Chunk) :
    List (Nat × Chunk) × List Nat → List Op → List (Nat × Chunk) × List Nat
  | w, [] => w
  | w, o :: os =>
    let i := index l.route o.key
    match w.1.lookup i with
    | some c => land l text bodies ((i, o.land c) :: w.1.filter (·.1 != i), w.2) os
    | none =>
      let x := content l text bodies i
      land l text bodies ((i, o.land x.1) :: w.1, w.2 ++ x.2) os

/-- What a fold leaves of the text: the layout, the bodies it read, the bodies it wrote or
deleted, and the maps it wrote, one a cut. -/
structure Done where
  lay : Lay
  reads : List Nat
  writes : List (Nat × Option Chunk)
  maps : Nat
deriving DecidableEq, Repr

/-- The route settled from index `i`: a touched chunk within the bound is written under its
number; one over it is cut, each piece a new number and a new document, its old document
deleted. Returns the route, the writes, the cuts and the numbers minted. -/
def settle (B : Bound) (w : List (Nat × Chunk)) :
    Nat → Nat → List Entry → List Entry × List (Nat × Option Chunk) × Nat × Nat
  | _, next, [] => ([], [], 0, next)
  | i, next, e :: es =>
    match w.lookup i with
    | none =>
      let r := settle B w (i + 1) next es
      (e :: r.1, r.2.1, r.2.2.1, r.2.2.2)
    | some c =>
      let ps := pieces B c.length c
      if ps.length ≤ 1 then
        let r := settle B w (i + 1) next es
        ({ e with size := c.length, stored := true } :: r.1, (e.id, some c) :: r.2.1, r.2.2.1,
          r.2.2.2)
      else
        let new := numbered next e.first true ps
        let r := settle B w (i + 1) (next + ps.length) es
        (new.map (·.1) ++ r.1,
          new.map (fun p => (p.1.id, some p.2)) ++
            (if e.stored then [(e.id, none)] else []) ++ r.2.1,
          ps.length - 1 + r.2.2.1, r.2.2.2)

def Op.bytes : Op → Nat
  | .ins _ c => seg + c.utf8Size
  | .del _ => seg

def weigh (ring : List (List Op)) : Nat :=
  (ring.map fun r => framed + (r.map Op.bytes).sum).sum

/-- The folds a head keeps, the oldest dropped while their bytes outweigh `bound`, never the
newest. -/
def kept (bound : Nat) : List (List Op) → List (List Op)
  | [] => []
  | [r] => [r]
  | r :: q :: rs => if weigh (r :: q :: rs) ≤ bound then r :: q :: rs else kept bound (q :: rs)

theorem kept_bound (bound : Nat) (ring : List (List Op)) :
    weigh (kept bound ring) ≤ bound ∨ (kept bound ring).length ≤ 1 := by
  induction ring with
  | nil => simp [kept]
  | cons r rs ih =>
    cases rs with
    | nil => simp [kept]
    | cons q qs =>
      unfold kept
      split
      · exact Or.inl ‹_›
      · exact ih

/-- The head's own state in bytes: its first chunk and its route. -/
def Lay.own (l : Lay) : Nat :=
  bytes l.head + ent * l.route.length

def Lay.bytes (l : Lay) : Nat :=
  l.own + weigh l.ring

/-- The folds a layout keeps after a fold: none where the fold cut, and otherwise its record
with those before it while they do not outweigh the head's own state. -/
def Lay.keep (l : Lay) (cuts : Nat) (ring : List (List Op)) : Lay :=
  { l with ring := if cuts = 0 then kept l.own ring else [] }

theorem keep_bound (l : Lay) (cuts : Nat) (ring : List (List Op)) :
    (l.keep cuts ring).bytes ≤ 2 * (l.keep cuts ring).own ∨ (l.keep cuts ring).ring.length ≤ 1 := by
  simp only [Lay.keep, Lay.bytes, Lay.own]
  split
  · rcases kept_bound (Chunks.bytes l.head + ent * l.route.length) ring with h | h
    · exact Or.inl (by omega)
    · exact Or.inr h
  · exact Or.inr (Nat.zero_le _)

/-- A fold's text: the ops land, the head's chunk is cut where it is over, its pieces after the
first new documents, and the route is settled. A fold that cut keeps no fold; another keeps its
record while the kept ones do not outweigh the head's own state. -/
def fold (B : Bound) (l : Lay) (text : List Char) (bodies : Nat → Option Chunk) (ops : List Op) :
    Done :=
  let w := land l text bodies ([], []) ops
  let hs := match w.1.lookup 0 with
    | none => [l.head]
    | some c => pieces B c.length c
  let new := numbered l.next (lead hs.tail) true hs.tail
  let r := settle B w.1 1 (l.next + hs.tail.length) l.route
  let cuts := hs.length - 1 + r.2.2.1
  { lay := (⟨r.2.2.2, hs.head?.getD [], new.map (·.1) ++ r.1, []⟩ : Lay).keep cuts
      (l.ring ++ [ops])
    reads := w.2
    writes := new.map (fun p => (p.1.id, some p.2)) ++ r.2.1
    maps := cuts }

/-- A head's kept folds outweigh its own state only where it keeps one: a head is at most twice
its first chunk and its route, or those and its newest fold. -/
theorem head_bound (B : Bound) (l : Lay) (text : List Char) (bodies : Nat → Option Chunk)
    (ops : List Op) :
    (fold B l text bodies ops).lay.bytes ≤ 2 * (fold B l text bodies ops).lay.own ∨
      (fold B l text bodies ops).lay.ring.length ≤ 1 :=
  keep_bound _ _ _

theorem numbered_chunks (next : Nat) (first : Key) (stored : Bool) (cs : List Chunk) :
    ∀ p ∈ numbered next first stored cs, p.2 ∈ cs := by
  induction cs generalizing next first with
  | nil => simp [numbered]
  | cons c cs ih =>
    intro p hp
    simp only [numbered, List.mem_cons] at hp
    rcases hp with rfl | hp
    · exact List.mem_cons_self
    · exact List.mem_cons_of_mem _ (ih _ _ p hp)

theorem settle_fit (B : Bound) (w : List (Nat × Chunk)) (i next : Nat) (es : List Entry) :
    ∀ p ∈ (settle B w i next es).2.1, ∀ c, p.2 = some c → fits B c = true ∨ c.length < 2 := by
  induction es generalizing i next with
  | nil => simp [settle]
  | cons e es ih =>
    intro p hp c hc
    unfold settle at hp
    split at hp
    · exact ih _ _ p hp c hc
    · next x _ =>
      have fit := pieces_fit B x.length x (by omega)
      simp only at hp
      split at hp
      · next one =>
        rcases List.mem_cons.mp hp with rfl | hp
        · simp only [Option.some.injEq] at hc
          subst hc
          have join := pieces_join B x.length x
          match hps : pieces B x.length x with
          | [] =>
            rw [hps] at join
            exact .inr (by rw [← join]; simp)
          | [y] =>
            rw [hps] at join fit
            simp only [List.flatten_cons, List.flatten_nil, List.append_nil] at join
            exact join ▸ fit y List.mem_cons_self
          | _ :: _ :: _ => rw [hps] at one; simp at one
        · exact ih _ _ p hp c hc
      · rcases List.mem_append.mp hp with hp | hp
        · rcases List.mem_append.mp hp with hp | hp
          · obtain ⟨q, hq, rfl⟩ := List.mem_map.mp hp
            simp only [Option.some.injEq] at hc
            subst hc
            exact fit _ (numbered_chunks _ _ _ _ q hq)
          · split at hp
            · simp only [List.mem_singleton] at hp
              subst hp
              simp at hc
            · simp at hp
        · exact ih _ _ p hp c hc

/-- Every body a fold writes is within the bound, or a single character. -/
theorem fold_fit (B : Bound) (l : Lay) (text : List Char) (bodies : Nat → Option Chunk)
    (ops : List Op) :
    ∀ p ∈ (fold B l text bodies ops).writes, ∀ c, p.2 = some c →
      fits B c = true ∨ c.length < 2 := by
  intro p hp c hc
  simp only [fold] at hp
  rcases List.mem_append.mp hp with hp | hp
  · obtain ⟨q, hq, rfl⟩ := List.mem_map.mp hp
    simp only [Option.some.injEq] at hc
    subst hc
    have mem := numbered_chunks _ _ _ _ q hq
    split at mem
    · simp at mem
    · next x _ => exact pieces_fit B x.length x (by omega) _ (List.mem_of_mem_tail mem)
  · exact settle_fit B _ _ _ _ p hp c hc

/-- A fold leaves the head's own chunk within the bound, or a single character. -/
theorem head_fit (B : Bound) (l : Lay) (text : List Char) (bodies : Nat → Option Chunk)
    (ops : List Op) (h : fits B l.head = true ∨ l.head.length < 2) :
    fits B (fold B l text bodies ops).lay.head = true ∨
      (fold B l text bodies ops).lay.head.length < 2 := by
  simp only [fold, Lay.keep]
  split
  · simpa using h
  · next x _ =>
    have fit := pieces_fit B x.length x (by omega)
    cases hps : pieces B x.length x with
    | nil => exact .inr (by simp)
    | cons y ys =>
      rw [hps] at fit
      simpa using fit y List.mem_cons_self

/-! ## Histories -/

/-- A field as the deployment holds it: the row's value, the layout and the bodies. -/
structure Field where
  text : List Char
  lay : Lay
  bodies : Nat → Option Chunk

/-- What the chunks spell: the head's, then each routed chunk's. -/
def Field.spell (f : Field) : Chunk :=
  f.lay.head ++
    ((List.range f.lay.route.length).map fun i => (content f.lay f.text f.bodies (i + 1)).1).flatten

def Field.laid (B : Bound) (text : String) : Field :=
  ⟨text.toList, Embedded.Chunks.lay B text.toList, fun _ => none⟩

/-- A fold on a field: its text's cost, and the field after, the row's value what the ops land
on the whole text. -/
def Field.edit (B : Bound) (f : Field) (ops : List Op) : Done × Field :=
  let d := fold B f.lay f.text f.bodies ops
  (d, ⟨(ops.foldl (fun c o => o.land c) f.spell).map (·.2), d.lay,
    fun id => match d.writes.lookup id with
      | some v => v
      | none => f.bodies id⟩)

/-- Bodies read, bodies written, bodies deleted and maps written. -/
def Done.cost (d : Done) : Nat × Nat × Nat × Nat :=
  (d.reads.length, (d.writes.filter (·.2.isSome)).length, (d.writes.filter (·.2.isNone)).length,
    d.maps)

/-- A bound of five characters, whatever their bytes. -/
def five : Bound := ⟨5, 1000⟩

/-- Twelve characters, laid in four chunks of three. -/
def note : Field := Field.laid five "abcdefghijkl"

/-- Characters typed by writer 1 at places of its own from `place`. -/
def typed (place : Nat) (s : String) : List Op :=
  s.toList.zipIdx.map fun p => .ins (place + p.2, 2) p.1

/-- **The three costs**, in bodies read, bodies written, bodies deleted and maps, beside the
law's four documents read and three written. The note is laid in four chunks, none a document.
Its first edit, in the third chunk, reads no body and writes that chunk; an edit in the head's
chunk writes none. A steady keystroke in a chunk a fold wrote reads it and writes it. The
keystroke that takes that chunk over the bound reads it, writes each half under a new number,
deletes the old body and writes a map, and the head keeps no fold. A chunk no fold wrote is
cut without a read or a delete, and the head's own chunk into itself and one new body. After
each, the chunks spell what the ops land on the whole text. -/
theorem costs :
    let first := note.edit five (typed 120 "x")
    let again := first.2.edit five (typed 121 "y")
    let split := again.2.edit five (typed 122 "z")
    let fresh := note.edit five (typed 70 "xyz")
    let top := note.edit five (typed 20 "xyz")
    (note.lay.route.map (·.stored), note.lay.next) = ([false, false, false], 3) ∧
      [first.1.cost, (note.edit five [.del (32, 0)]).1.cost, again.1.cost, split.1.cost,
        fresh.1.cost, top.1.cost] =
        [(0, 1, 0, 0), (0, 0, 0, 0), (1, 1, 0, 0), (1, 2, 1, 1), (0, 2, 0, 1), (0, 1, 0, 1)] ∧
      [first.2, again.2, split.2, fresh.2, top.2].all (fun f =>
        decide (f.spell.map (·.2) = f.text)) = true ∧
      String.ofList split.2.text = "abcdefgxyzhijkl" ∧
      split.2.lay.route.map (fun e => (e.id, e.size, e.stored)) =
        [(1, 3, false), (4, 3, true), (5, 3, true), (3, 3, false)] ∧
      (again.2.lay.ring.length, split.2.lay.ring.length) = (1, 0) := by
  decide

/-- **A boundary is a key, place and tie** (review, round 1). `abc` takes writer 0's `x` at
place 40, then writer 1's `y` at the same place and `z`: six characters, cut `abx` and `ycz`,
the second routed from `y`'s key. Writer 0's delete of `x`, the same place and a lower tie,
routes to the first chunk, and the chunks spell `abycz`. Routed by place alone it went to the
second chunk and deleted nothing. -/
theorem routed :
    let cut := ((Field.laid five "abc").edit five [.ins (40, 1) 'x']).2.edit five
      [.ins (40, 2) 'y', .ins (56, 2) 'z']
    let gone := cut.2.edit five [.del (40, 1)]
    cut.1.cost = (0, 1, 0, 1) ∧ cut.2.lay.route.map (·.first) = [(40, 2)] ∧
      String.ofList (cut.2.lay.head.map (·.2)) = "abx" ∧
      String.ofList (gone.2.spell.map (·.2)) = "abycz" ∧ String.ofList gone.2.text = "abycz" := by
  decide

/-- **Bytes are UTF-8 and runs are offsets** (review, round 1). Two-byte characters weigh two
each, so 2,048 of them are over main's bound and are cut where 2,048 one-byte characters are
not. A laid run with every other item deleted is a run an item left, each with its own bytes. -/
theorem sized :
    bytes (seed "éé".toList) = over + seg + 4 ∧
      bytes ((seed "abcdef".toList).filter fun i => i.1.1 % 32 = 16) = over + 3 * seg + 3 ∧
      over + seg + 2 * 2048 > main.bytes ∧ over + seg + 2048 ≤ main.bytes := by
  decide

/-- **A first edit can cut** (review, round 1). Ten characters under a bound of five are laid
in two full chunks. The first edit, appended, takes the second over the bound: no body read,
two written and a map. Deleting that character again leaves the route as long as the cut made
it: nothing joins chunks. -/
theorem first_cut :
    let laid := Field.laid five "abcdefghij"
    let first := laid.edit five (typed 161 "x")
    let back := first.2.edit five [.del (161, 2)]
    laid.lay.route.map (·.size) = [5] ∧ first.1.cost = (0, 2, 0, 1) ∧
      first.2.lay.route.map (·.size) = [3, 3] ∧ back.2.lay.route.map (·.size) = [3, 2] ∧
      String.ofList (back.2.spell.map (·.2)) = "abcdefghij" := by
  decide

end Embedded.Chunks
