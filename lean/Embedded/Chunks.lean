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
* **Sizes.** A chunk is its runs, each one author's stretch, and its characters (`bytes`). A
  seeded chunk is one run (`seeded_bytes`), so a value's chunks are counted from its length
  alone (`lay_count`): 400,000 characters under main's bound are 128 chunks of 3,125
  (`large`). Every body a fold writes, and the head's own chunk, is within the bound or a
  single character (`fold_fit`, `head_fit`). The folds a head keeps never outweigh its own
  state, its first chunk and its route, so a head is at most twice that (`head_bound`); a fold
  that splits keeps none.
* **Three costs**, each beside the law's four reads and three writes (`costs`): the first edit
  of a large unstarted field reads no body and writes the one chunk it touches, none where
  that is the head's; a split reads the chunk if a fold wrote it and writes each half, the old
  body's delete and a map a cut; a steady keystroke reads its chunk and writes it.

Taken from main and not modelled: a run is one author's adjacent items, where main's also
continues an offset; `seg`, `over` and `ent` are upper estimates read from the codec
(`packages/embedded/src/sequence/chunk/codec.ts`), not measured; a split's map is counted and
its content is the engine's (`lean/Embedded/Rekeyed.lean`), as is the re-key of a chunk over
its runs, which cuts nothing. Main's first fold also writes a map for every cut of the seed
(`component/chunked/fold.ts`, `#lay`), which this layout does not: its keys are places that a
cut leaves as they were. Not counted: a field laid again, which deletes every body and map it
had, and a dead field's pass, which deletes them too; neither is bounded by this model. That
the chunks spell what the ops land on the whole text is run in `costs` and proved of no fold in
general, and no bound is proved on how many chunks a text of a given length comes to hold.
-/

namespace Embedded.Chunks

open Embedded.Law (Key Item Op seed)

/-- A chunk's bound, in characters and in encoded bytes. -/
structure Bound where
  chars : Nat
  bytes : Nat
deriving DecidableEq, Repr

abbrev Chunk := List Item

/-- A chunk's runs: its stretches of one author's items. -/
def runs : Chunk → Nat
  | [] => 0
  | [_] => 1
  | a :: b :: rest => (if a.1.2 = b.1.2 then 0 else 1) + runs (b :: rest)

/-- A run's bytes beside its characters: its elements, offset and length, and its author's
tie. -/
def seg : Nat := 16

/-- A chunk's bytes beside its runs: the empty text ahead, the marks and the text's length. -/
def over : Nat := 8

/-- A route entry's bytes: its number, version and characters. -/
def ent : Nat := 15

def bytes (c : Chunk) : Nat :=
  over + seg * runs c + c.length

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

/-- A chunk after the first, as the head routes to it: its number, its first place, its
characters, and whether a fold wrote it a document. One no fold wrote is the row's slice. -/
structure Entry where
  id : Nat
  first : Nat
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

/-- Pieces numbered past `next`: the first keeps the place its chunk routed from. -/
def numbered (next first : Nat) (stored : Bool) : List Chunk → List (Entry × Chunk)
  | [] => []
  | c :: cs =>
    (⟨next + 1, first, c.length, stored⟩, c) ::
      numbered (next + 1) ((cs.head?.bind (·.head?)).map (·.1.1) |>.getD 0) stored cs

/-- A field laid from its row's value: the seed cut by the one rule, the first piece the
head's, the others routed to and none a document. -/
def lay (B : Bound) (text : List Char) : Lay :=
  match pieces B text.length (seed text) with
  | [] => ⟨0, [], [], []⟩
  | c :: cs =>
    ⟨cs.length, c,
      (numbered 0 ((cs.head?.bind (·.head?)).map (·.1.1) |>.getD 0) false cs).map (·.1), []⟩

theorem numbered_stored (next first : Nat) (stored : Bool) (cs : List Chunk) :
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
theorem lay_unstored (B : Bound) (text : List Char) : ∀ e ∈ (lay B text).route, e.stored = false := by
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

/-- A chunk of one author's items is one run. -/
theorem one_run (c : Chunk) (t : Nat) (h : ∀ i ∈ c, i.1.2 = t) (ne : c ≠ []) : runs c = 1 := by
  induction c with
  | nil => exact absurd rfl ne
  | cons a rest ih =>
    cases rest with
    | nil => rfl
    | cons b rest =>
      have ha := h a List.mem_cons_self
      have hb := h b (List.mem_cons_of_mem _ List.mem_cons_self)
      simp only [runs, ha, hb, ↓reduceIte, Nat.zero_add]
      exact ih (fun i hi => h i (List.mem_cons_of_mem _ hi)) (by simp)

/-- The pieces a chunk of `n` characters of one author is cut into, by its length alone: it
fits within `cap` characters. -/
def cuts (cap : Nat) : Nat → Nat → Nat
  | 0, _ => 1
  | fuel + 1, n => if n ≤ cap ∨ n < 2 then 1 else cuts cap fuel (n / 2) + cuts cap fuel (n - n / 2)

/-- The characters of one author a chunk holds within the bound. -/
def Bound.cap (B : Bound) : Nat :=
  min B.chars (B.bytes - over - seg)

theorem seeded_bytes (c : Chunk) (t : Nat) (h : ∀ i ∈ c, i.1.2 = t) (ne : c ≠ []) :
    bytes c = over + seg + c.length := by
  simp [bytes, one_run c t h ne]

theorem pieces_count (B : Bound) (hb : over + seg ≤ B.bytes) (n : Nat) (c : Chunk) (t : Nat)
    (h : ∀ i ∈ c, i.1.2 = t) : (pieces B n c).length = cuts B.cap n c.length := by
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
        simp only [fits, seeded_bytes c t h ne, Bound.cap, Bool.and_eq_true, decide_eq_true_eq]
        omega
      by_cases hf : fits B c = true
      · simp [hf, fit.mp hf]
      · have hc : ¬ c.length ≤ B.cap := fun x => hf (fit.mpr x)
        simp only [hf, small, Bool.false_eq_true, decide_false, Bool.or_self, ↓reduceIte, hc,
          or_self, List.length_append]
        rw [ih _ fun i hi => h i (List.mem_of_mem_take hi),
          ih _ fun i hi => h i (List.mem_of_mem_drop hi)]
        simp only [List.length_take, List.length_drop]
        congr 2
        omega

theorem seed_tie (text : List Char) : ∀ i ∈ seed text, i.1.2 = 0 := by
  intro i hi
  obtain ⟨p, _, rfl⟩ := List.mem_map.mp hi
  rfl

/-- The chunks a value is laid in, counted from its length. -/
theorem lay_count (B : Bound) (hb : over + seg ≤ B.bytes) (text : List Char) :
    (pieces B text.length (seed text)).length = cuts B.cap text.length text.length := by
  have e := pieces_count B hb text.length (seed text) 0 (seed_tie text)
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

/-- The chunk a key routes to: the head's, or the last whose first place is at or below it. -/
def index (route : List Entry) (k : Key) : Nat :=
  (route.filter fun e => e.first ≤ k.1).length

/-- The row's slice a chunk no fold wrote stands for, under the keys it was laid with. -/
def slice (text : List Char) (off : Nat) (e : Entry) : Chunk :=
  ((text.drop off).take e.size).zipIdx.map fun p => ((e.first + 16 * p.2, 0), p.1)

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
  | .ins _ _ => seg + 1
  | .del _ => seg

def weigh (ring : List (List Op)) : Nat :=
  (ring.map fun r => (r.map Op.bytes).sum).sum

/-- The folds a head keeps, the oldest dropped while their bytes outweigh `bound`. -/
def kept (bound : Nat) : List (List Op) → List (List Op)
  | [] => []
  | r :: rs => if weigh (r :: rs) ≤ bound then r :: rs else kept bound rs

theorem kept_bound (bound : Nat) (ring : List (List Op)) : weigh (kept bound ring) ≤ bound := by
  induction ring with
  | nil => simp [kept, weigh]
  | cons r rs ih =>
    unfold kept
    split
    · assumption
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
    (l.keep cuts ring).bytes ≤ 2 * (l.keep cuts ring).own := by
  simp only [Lay.keep, Lay.bytes, Lay.own]
  split
  · have := kept_bound (Chunks.bytes l.head + ent * l.route.length) ring
    omega
  · simp only [weigh, List.map_nil, List.sum_nil]
    omega

/-- A fold's text: the ops land, the head's chunk is cut where it is over, its pieces after the
first new documents, and the route is settled. A fold that cut keeps no fold; another keeps its
record while the kept ones do not outweigh the head's own state. -/
def fold (B : Bound) (l : Lay) (text : List Char) (bodies : Nat → Option Chunk) (ops : List Op) :
    Done :=
  let w := land l text bodies ([], []) ops
  let hs := match w.1.lookup 0 with
    | none => [l.head]
    | some c => pieces B c.length c
  let new := numbered l.next ((hs.tail.head?.bind (·.head?)).map (·.1.1) |>.getD 0) true hs.tail
  let r := settle B w.1 1 (l.next + hs.tail.length) l.route
  let cuts := hs.length - 1 + r.2.2.1
  { lay := (⟨r.2.2.2, hs.head?.getD [], new.map (·.1) ++ r.1, []⟩ : Lay).keep cuts
      (l.ring ++ [ops])
    reads := w.2
    writes := new.map (fun p => (p.1.id, some p.2)) ++ r.2.1
    maps := cuts }

/-- The folds a head keeps never outweigh its own state: a head is at most twice its first
chunk and its route. -/
theorem head_bound (B : Bound) (l : Lay) (text : List Char) (bodies : Nat → Option Chunk)
    (ops : List Op) :
    (fold B l text bodies ops).lay.bytes ≤ 2 * (fold B l text bodies ops).lay.own :=
  keep_bound _ _ _

theorem numbered_chunks (next first : Nat) (stored : Bool) (cs : List Chunk) :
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
      (again.2.lay.ring.length, split.2.lay.ring.length) = (2, 0) := by
  decide

end Embedded.Chunks
