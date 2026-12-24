/-!
# Law: a push writes what plain Convex's run writes, and its writer's own

The model of the collaborative edit's push, a design for review that no port is held to. One
record's push is the endpoint, the record's nested call, the handler's run and one crossing into
the component after it: no settle, no job, no log row. Its law:

* **L0** a push changes an application row only where its handler's run changes it
  (`rows_plain`);
* **L1** it writes a field's shared documents, its head, a body, a name, only in a transaction
  in which the run changes the field's row (`shared_moves`; the owner's ruling of 12-11,
  `docs/spec/fields/merge.yaml`, Versioned);
* **L2** everything else it writes is its writer's admission, which no other writer's push
  reads, or a collection pass's own marker and job, which no push reads (`writes_own`,
  `admission_own`, `pass_unread`);
* **L3** a push that files nothing writes nothing, so Convex never checks it
  (`unfiled_nothing`).

There is one machine and no table beside it. A transaction is a program that cannot look at the
store (`Prog`): it reads documents one at a time and ends with its answer and its writes. Its
run on a snapshot gives the documents it read, the isolates it entered and its crossings, so a
push's read set, its write set and its cost are computed from the one definition of `push`.
Convex is `Dep.commit`: a write that leaves its document as it was is dropped, a transaction
that wrote nothing is never checked, and one that wrote is lost where a commit since it began
changed a document it read or named (`convex-backend`, `crates/database/src/committer.rs` and
`transaction.rs`). A committed attempt that wrote did what its transaction does alone at the
commit; one that wrote nothing answers as its snapshot stood (`commit_alone`, `late_stale`).

The documents of a keystroke are the row, the writer's admission, the contract, read alone, and
the field's head: four read and three written (`costs`), where plain Convex reads one and writes
one. A record with ops in the field has its argument judged on the head before its handler's
outcome counts, whatever the handler did (`held`, `argument_first`). A watermark has one home:
the head while its writer is the field's last, and that writer's name otherwise (`watermark`,
`watermark_kept`, `watermark_own`). A writer has at most one name in a field for the field's
life: only a fold that takes the field from it writes it, with the head's value, in the
transaction that writes the head; the last writer's own name is never read and no push reads its
own; and a dead field's pass deletes them all by the field's range, a page a step (`last_unread`,
`own_unread`, `name_taken`, `takeover_twice`, `names_collected`).

What is proved of every push on every store: the law; a refusal withdraws every unit and writes
its admission, and the pass's own where its row is gone (`refused_whole`); a counter is filed at
its writer's turn, answered its receipt again and never filed twice (`filed_turn`, `again_same`,
`once`); a push whose run changed no row changes nothing another writer's push reads or writes
(`verdict_harmless`); and every unit of a filed record is withdrawn by its receipt, which the
author's signed verdict tells, or marked in its row by the same transaction (`units_decided`;
`docs/spec/sync/peers.yaml`, Ranked, Released).

Histories, each a theorem the kernel checks, with the designs review refused run on the same
machine: the fold core whose record with nothing to fold wrote the head (`cut`), a retraction
told by its writer's name (`named`), main's fold, which writes the unit's mark for a record that
changed nothing (`marked`), a verdict that takes the whole frame back (`whole`), and round 1's
order, which took a handler's outcome before it judged the argument (`early`). Every pair of a
small family of calls is raced against plain's (`as_plain`).

Not modelled. What the handler does on the deployment and whether the head retired the map of a
record's keys (`lean/Embedded/Rekeyed.lean`) are inputs; a device's run and the deployment's are
taken to write the same plain columns. Main's receipts are kept whole
(`docs/spec/mutations/admission.yaml`, Slot, Retired). The layout is one chunk: a field is laid
whole in its head, no chunk splits, and no encoded size is modelled, so the counts are those of
a text within one chunk and nothing here bounds a document's bytes (`laid_whole`). That a
fold's render is what its chunks spell is run in every history and proved of none in general. A
pass's range read is answered from the writers a history names.
-/

namespace Embedded.Law

abbrev Writer := Nat

abbrev RowId := Nat

/-! ## The documents -/

/-- A key: a dense place of its own, and its author's tie, one past the writer's name, none for
a key the field was laid with. Keys order by place and then tie. -/
abbrev Key := Nat × Nat

def before (a b : Key) : Bool :=
  a.1 < b.1 || (a.1 == b.1 && a.2 < b.2)

abbrev Item := Key × Char

/-- A record's op on a held text, by key: no neighbour is named, so an op lands on any head of
the laying its key was minted on. -/
inductive Op where
  | ins (k : Key) (c : Char)
  | del (k : Key)
deriving DecidableEq, Repr

def Op.key : Op → Key
  | .ins k _ => k
  | .del k => k

/-- A unit, what one mark judges: a row's plain fields, or its held field
(`docs/spec/sync/peers.yaml`, Ranked). -/
inductive Part where
  | plain (r : RowId)
  | field (r : RowId)
deriving DecidableEq, Repr

/-- What a counter's one filing decided of its held field: folded; nothing to fold, the field
left unwritten, written back as read, or ops that are no work on the head; run at head as plain
Convex on its argument (`docs/spec/fields/log.yaml`, Lapsed); or the record refused whole. -/
inductive Verdict where
  | applied
  | retracted
  | head
  | refused
deriving DecidableEq, Repr

/-- A receipt: the verdict, and the units of the record at which the run changed nothing. -/
structure Receipt where
  verdict : Verdict
  withdrawn : List Part
deriving DecidableEq, Repr

/-- The application's row, with our reserved field in it: each unit's mark for each author, one
past the greatest counter of that author the unit's render took in. -/
structure Row where
  text : List Char
  count : Nat
  marks : List ((Bool × Writer) × Nat)
deriving DecidableEq, Repr

/-- A field's head: its generation, which every fold advances; the state its keys were laid on,
the generation and the value (`docs/spec/fields/log.yaml`, Reseeded); the value it renders,
which stands for the digest a push compares the row with; its first chunk; the route to the
bodies after it, each with its first place and its size; the records of its latest folds, the
newest last, which a follower a few versions behind is answered instead of documents
(`docs/spec/fields/log.yaml`, Follow); and its last writer with that writer's watermark, one
past the greatest of its counters the field folded (`docs/spec/sync/peers.yaml`, Placed). -/
structure Head where
  gen : Nat
  laid : Nat × List Char
  text : List Char
  first : List Item
  route : List (Nat × Nat)
  ring : List (List Op)
  last : Option (Writer × Nat)
deriving DecidableEq, Repr

/-- A writer's admission: its receipts, the newest first, main's
(`docs/spec/mutations/admission.yaml`, Slot). Its next counter is one past those it filed. -/
abbrev Adm := List (Nat × Receipt)

inductive Doc where
  | row (r : RowId)
  | contract
  | adm (w : Writer)
  | head (r : RowId)
  | body (r : RowId) (i : Nat)
  /-- A writer's watermark in a field whose last writer is another. -/
  | name (r : RowId) (w : Writer)
  /-- A collection pass's marker, and its scheduled job. -/
  | pass (r : RowId) (w : Writer) (n : Nat) (job : Bool)
deriving DecidableEq, Repr

inductive Val where
  | row (v : Row)
  | adm (v : Adm)
  | head (v : Head)
  | body (items : List Item)
  | name (folded : Nat)
  | mark
deriving DecidableEq, Repr

def Val.row? : Val → Option Row
  | .row v => some v
  | _ => none

def Val.adm? : Val → Option Adm
  | .adm v => some v
  | _ => none

def Val.head? : Val → Option Head
  | .head v => some v
  | _ => none

def Val.body? : Val → Option (List Item)
  | .body v => some v
  | _ => none

def Val.name? : Val → Option Nat
  | .name v => some v
  | _ => none

abbrev Store := Doc → Option Val

def Store.set (s : Store) (d : Doc) (v : Option Val) : Store :=
  fun x => if x = d then v else s x

/-- Where a writer's watermark in a field lives: in the head while it is the field's last
writer, and in its name document otherwise. The head's last writer is the one value that says
which, and this is the one function that reads it. -/
def watermark (s : Store) (r : RowId) (w : Writer) : Option Nat :=
  match ((s (.head r)).bind Val.head?).bind (·.last) with
  | some (p, n) => if p = w then some n else (s (.name r w)).bind Val.name?
  | none => (s (.name r w)).bind Val.name?

/-! ## A transaction is a program that cannot look at the store -/

/-- A transaction's writes: its replaces, patches, inserts and deletes, each a document and
what it is left holding. -/
abbrev Batch := List (Doc × Option Val)

/-- One transaction's run. `get` reads a document and goes on with what it held; `enter` is an
isolate entered, by a crossing into the component or not. A program holds no store: what it
knows it read. A transaction is a program that ends with its answer and its writes. -/
inductive Prog (α : Type) where
  | done (a : α)
  | get (d : Doc) (k : Option Val → Prog α)
  | enter (crossing : Bool) (k : Prog α)

def Prog.bind : Prog α → (α → Prog β) → Prog β
  | .done a, f => f a
  | .get d k, f => .get d fun v => (k v).bind f
  | .enter x k, f => .enter x (k.bind f)

instance : Monad Prog where
  pure := .done
  bind := Prog.bind

/-- What a run did: what it ended with; the documents it read, in order, one a database call;
the isolates it entered and its crossings. -/
structure Ran (α : Type) where
  answer : α
  reads : List Doc
  contexts : Nat
  crossings : Nat
deriving DecidableEq, Repr

/-- A program run on a snapshot. -/
def Prog.run (s : Store) : Prog α → Ran α
  | .done a => ⟨a, [], 0, 0⟩
  | .get d k =>
    let o := (k (s d)).run s
    { o with reads := d :: o.reads }
  | .enter x k =>
    let o := k.run s
    { o with contexts := o.contexts + 1, crossings := o.crossings + x.toNat }

/-- A run is decided by what it read: on any store that holds the same in every document it
read, the program does the same. -/
theorem run_agree (p : Prog α) (s s' : Store) (h : ∀ d ∈ (p.run s).reads, s' d = s d) :
    p.run s' = p.run s := by
  induction p with
  | done a => rfl
  | get d k ih =>
    have e : s' d = s d := h d (by simp [Prog.run])
    simp only [Prog.run, e]
    rw [ih (s d) fun x hx => h x (by simp [Prog.run, hx])]
  | enter x k ih =>
    simp only [Prog.run]
    rw [ih fun x hx => h x (by simpa [Prog.run] using hx)]

/-- A program and what follows it: the reads of both, in order, and the answer of the second on
the first's. -/
theorem run_bind (p : Prog α) (f : α → Prog β) (s : Store) :
    (p >>= f).run s =
      { answer := ((f (p.run s).answer).run s).answer
        reads := (p.run s).reads ++ ((f (p.run s).answer).run s).reads
        contexts := (p.run s).contexts + ((f (p.run s).answer).run s).contexts
        crossings := (p.run s).crossings + ((f (p.run s).answer).run s).crossings } := by
  show (p.bind f).run s = _
  induction p with
  | done a => simp [Prog.bind, Prog.run]
  | get d k ih => simp [Prog.bind, Prog.run, ih]
  | enter x k ih => simp [Prog.bind, Prog.run, ih]; omega

/-- The writes a transaction's commit makes of the ones it named: Convex drops a write that
leaves its document as it was (`convex-backend`, `transaction.rs`, `patch_inner`). -/
def changed (s : Store) (ps : Batch) : Batch :=
  ps.filter fun p => s p.1 != p.2


/-! ## The record -/

/-- A handler's write to a plain column. -/
inductive Tap where
  | reset (n : Nat)
  | add (n : Nat)
deriving DecidableEq, Repr

def Tap.on : Tap → Nat → Nat
  | .reset n, _ => n
  | .add n, m => m + n

/-- What the handler does with the held field on the deployment: writes the value it was handed,
writes the row's own value back, leaves it unwritten, or throws. A handler that writes another
value files a correction after its record's ops (`component/chunked/records.ts`), which changes
the row as an applied record does and is not told apart here. -/
inductive Handler where
  | wrote
  | back
  | unwritten
  | threw
deriving DecidableEq, Repr

/-- The form a record is sent in, its device's: as made; prepared first, once `stale` was heard;
keyed again, once `embeddedRekey` was heard, which goes prepared first too. -/
inductive Form where
  | fresh
  | prepared
  | rekeyed
deriving DecidableEq, Repr

/-- A record as its device sends it. `row` is its held field's row; `on` the state its keys were
minted on; `ops` its authored ops, none for a record with no cell in the field; `argument` the
whole text its device's run left, which plain Convex's run of the call writes and an unprepared
handler is handed; `taps` its handler's writes to plain columns, each row's in order. Two are no
part of the record but what the deployment makes of it, inputs as the handler's act is: `does`,
and `retired`, whether the head retired the map of the record's keys, the engine's
(`docs/spec/fields/merge.yaml`, Floor; `lean/Embedded/Rekeyed.lean`). -/
structure Call where
  writer : Writer
  counter : Nat
  form : Form
  row : RowId
  on : Nat × List Char
  retired : Bool
  ops : List Op
  argument : List Char
  does : Handler
  taps : List (RowId × Tap)
deriving DecidableEq, Repr

/-- The rows the handler reads: the field's and each it taps. -/
def Call.rows (c : Call) : List RowId :=
  (c.row :: c.taps.map (·.1)).eraseDups

/-- The record's units: the plain unit of each row it taps, and its field's where it has ops. -/
def Call.parts (c : Call) : List Part :=
  (c.taps.map (·.1)).eraseDups.map .plain ++ if c.ops = [] then [] else [.field c.row]

def tapped (taps : List (RowId × Tap)) (r : RowId) (n : Nat) : Nat :=
  taps.foldl (fun n p => if p.1 = r then p.2.on n else n) n

def mark (ms : List ((Bool × Writer) × Nat)) (u : Bool × Writer) (n : Nat) :
    List ((Bool × Writer) × Nat) :=
  (u, n) :: ms.filter (·.1 != u)

/-- The row a returned run leaves: its taps, the field's value where the run moved it, and a
unit's mark exactly where that unit's value changed. -/
def Call.leaves (c : Call) (text : Option (List Char)) (r : RowId) (v : Row) : Row :=
  let count := tapped c.taps r v.count
  let text := if r = c.row then text.getD v.text else v.text
  let marks := if count = v.count then v.marks else mark v.marks (false, c.writer) (c.counter + 1)
  { text
    count
    marks := if text = v.text then marks else mark marks (true, c.writer) (c.counter + 1) }

def Call.puts (c : Call) (rows : List (RowId × Row)) (text : Option (List Char)) : Batch :=
  rows.map fun p => (.row p.1, some (.row (c.leaves text p.1 p.2)))

/-- The units at which the run changed nothing: a row gone, a count its taps leave as it was, a
field's value not moved. -/
def Call.withdrawn (c : Call) (rows : List (RowId × Row)) (text : Option (List Char)) :
    List Part :=
  c.parts.filter fun
    | .plain r => (rows.lookup r).all fun v => tapped c.taps r v.count == v.count
    | .field r => (rows.lookup r).all fun v => text.getD v.text == v.text

inductive Answer where
  | filed (rc : Receipt)
  | again (rc : Receipt)
  | ahead (next : Nat)
  | stale
  | rekey
deriving DecidableEq, Repr

/-! ## The text -/

/-- Where a key stands among a chunk's items. -/
def place (items : List Item) (k : Key) : Nat :=
  (items.filter fun i => before i.1 k).length

def holds (items : List Item) (k : Key) : Bool :=
  items.any fun i => i.1 == k

def Op.land (o : Op) (items : List Item) : List Item :=
  match o with
  | .ins k c =>
    if holds items k then items
    else items.take (place items k) ++ (k, c) :: items.drop (place items k)
  | .del k => if holds items k then items.eraseIdx (place items k) else items

/-- The op on the row's text, at the chunk's offset. -/
def Op.render (o : Op) (items : List Item) (off : Nat) (text : List Char) : List Char :=
  match o with
  | .ins k c =>
    if holds items k then text
    else text.take (off + place items k) ++ c :: text.drop (off + place items k)
  | .del k => if holds items k then text.eraseIdx (off + place items k) else text

/-- A claim fits where its insert's key is its writer's and the field holds none of it. -/
def Op.fits (o : Op) (tie : Nat) (items : List Item) : Bool :=
  match o with
  | .ins k _ => k.2 == tie && !holds items k
  | .del _ => true

/-- The chunk a key routes to: the first, or the body whose first place is the last at or
below it. -/
def chunkOf (route : List (Nat × Nat)) (k : Key) : Nat :=
  (route.filter fun b => b.1 ≤ k.1).length

/-- A field as a fold works on it: the chunks it touched, as they stand, the first among them;
the row's text; and whether every claim fitted. -/
structure Field where
  chunks : List (Nat × List Item)
  text : List Char
  fits : Bool
deriving DecidableEq, Repr

def Head.field (h : Head) (text : List Char) : Field :=
  ⟨[(0, h.first)], text, true⟩

/-- A chunk's size: as the fold left it, or as the route holds it. -/
def Field.size (f : Field) (route : List (Nat × Nat)) (j : Nat) : Nat :=
  match f.chunks.lookup j with
  | some items => items.length
  | none => ((route[j - 1]?).map (·.2)).getD 0

/-- The text before chunk `i`. -/
def Field.offset (f : Field) (route : List (Nat × Nat)) (i : Nat) : Nat :=
  ((List.range i).map (f.size route)).sum

/-- The keys a field is laid with from a value, every reader's alike. -/
def seed (text : List Char) : List Item :=
  text.zipIdx.map fun p => (((p.2 + 1) * 16, 0), p.1)

def lay (g : Nat) (text : List Char) (last : Option (Writer × Nat)) : Head :=
  ⟨g, (g, text), text, seed text, [], [], last⟩

/-- The head a push finds for the row's value: none yet, and the field starts from the value;
the stored one; or, where the row was written outside the replicated functions, the state that
value lays at this generation (`docs/spec/fields/log.yaml`, Reseeded). -/
def found (h : Option Head) (text : List Char) : Head :=
  match h with
  | none => lay 0 text none
  | some h => if h.text = text then h else lay h.gen text h.last

/-- The bodies a field laid again leaves behind, each read by its key and deleted. -/
def Head.behind (r : RowId) (h : Head) : List Doc :=
  (List.range h.route.length).map fun i => .body r (i + 1)

/-- The head's own state, by which the records it keeps are weighed: its first chunk and its
route. -/
def Head.weight (h : Head) : Nat :=
  h.first.length + h.route.length

/-- The records a head keeps, the oldest dropped while they outnumber `bound`: in memory, no
document read or deleted (`docs/spec/fields/merge.yaml`, Floor). The count stands in for a size
this model does not hold. -/
def kept (bound : Nat) (ring : List (List Op)) : List (List Op) :=
  match ring with
  | [] => []
  | _ :: rs => if (ring.map List.length).sum ≤ bound then ring else kept bound rs

/-! ## The programs -/

def enter (crossing : Bool) : Prog Unit :=
  .enter crossing (.done ())

def look (d : Doc) : Prog Unit :=
  .get d fun _ => .done ()

def row (r : RowId) : Prog (Option Row) :=
  .get (.row r) fun v => .done (v.bind Val.row?)

def adm (w : Writer) : Prog Adm :=
  .get (.adm w) fun v => .done ((v.bind Val.adm?).getD [])

def Adm.next (a : Adm) : Nat :=
  a.length + 1

def head (r : RowId) : Prog (Option Head) :=
  .get (.head r) fun v => .done (v.bind Val.head?)

def body (r : RowId) (i : Nat) : Prog (List Item) :=
  .get (.body r i) fun v => .done ((v.bind Val.body?).getD [])

def rows : List RowId → Prog (List (RowId × Row))
  | [] => pure []
  | r :: rs => do
    let v ← row r
    let vs ← rows rs
    pure (match v with
      | some v => (r, v) :: vs
      | none => vs)

def looks : List Doc → Prog Unit
  | [] => pure ()
  | d :: ds => do
    look d
    looks ds

/-- A record's ops landed in order, each in the chunk its key routes to: a body is read the
first time an op touches it. -/
def land (r : RowId) (route : List (Nat × Nat)) (tie : Nat) : Field → List Op → Prog Field
  | f, [] => pure f
  | f, o :: os => do
    let i := chunkOf route o.key
    let items ← match f.chunks.lookup i with
      | some items => pure items
      | none => body r i
    land r route tie
      { chunks := (i, o.land items) :: f.chunks
        text := o.render items (f.offset route i) f.text
        fits := f.fits && o.fits tie items } os

/-- The name a fold by this writer writes: a writer that is the head's last writes none; another
moves the last writer's watermark out to that writer's name, which it inserts or replaces. Its
own name, where an earlier takeover left one, it neither reads nor writes: its watermark is the
head's from this fold on (`watermark`). So a writer has at most one name in a field for the
field's life, written only by the folds that take the field from it. -/
def flush (c : Call) (h : Option Head) : Batch :=
  match h.bind (·.last) with
  | some (p, n) => if p = c.writer then [] else [(.name c.row p, some (.name n))]
  | none => []

/-- A fold that takes a field over from another writer reads that writer's name, the document
it writes: one document read at a change of writer, none between, none in a field no writer
folded, and none by a record that does not fold. -/
def named (c : Call) (h : Option Head) : Prog Unit :=
  match h.bind (·.last) with
  | some (p, _) => if p = c.writer then pure () else look (.name c.row p)
  | none => pure ()

/-- Plain Convex's run of the call: the handler reads its rows and writes them, or throws. -/
def plain (c : Call) : Prog (Unit × Batch) := do
  enter false
  let rows ← rows c.rows
  if c.does = .threw then pure ((), [])
  else
    pure ((), rows.map fun p => (.row p.1, some (.row { p.2 with
      count := tapped c.taps p.1 p.2.count
      text := if p.1 = c.row ∧ c.does = .wrote ∧ c.ops ≠ [] then c.argument else p.2.text })))

/-- The designs: the law; the fold core review stopped, whose record with nothing to fold wrote
the head; a retraction told by its writer's name (page revision 23); main's fold, which takes
such a record in and writes the unit's mark into the row; and the law with a verdict that takes
the whole frame back (page revision 24). -/
inductive Design where
  | law
  | cut
  | named
  | marked
  | whole
  | early
deriving DecidableEq, Repr

/-- What a design writes beside the admission for a field with nothing to fold. The law writes
nothing. -/
def Design.quiet (D : Design) (c : Call) (f : Head) (v : Row) : Batch :=
  match D with
  | .law => []
  | .whole => []
  | .early => []
  | .cut => [(.head c.row, some (.head { f with gen := f.gen + 1, ring := kept f.weight (f.ring ++ [[]]) }))]
  | .named => [(.name c.row c.writer, some (.name (c.counter + 1)))]
  | .marked =>
    [(.row c.row, some (.row { c.leaves none c.row v with
      marks := mark (c.leaves none c.row v).marks (true, c.writer) (c.counter + 1) }))]

/-- The verdict filed: the writer's admission, with the receipt, and what the run leaves. -/
def file (c : Call) (a : Adm) (rc : Receipt) (ps : Batch) : Answer × Batch :=
  (.filed rc, (.adm c.writer, some (.adm ((c.counter, rc) :: a))) :: ps)

/-- A prepared-first call crosses once before its handler runs and reads what places its ops. -/
def prepare (c : Call) : Prog Unit := do
  enter true
  let _ ← adm c.writer
  look .contract
  let h ← head c.row
  match h with
  | some h =>
    let _ ← land c.row h.route (c.writer + 1) (h.field []) c.ops
    pure ()
  | none => pure ()

/-- The pass a push starts where it finds its row gone and the field's head standing: a new
marker and its scheduled job, the pass's own, which no push reads. -/
def marker (c : Call) : Batch :=
  [(.pass c.row c.writer c.counter false, some .mark),
    (.pass c.row c.writer c.counter true, some .mark)]

/-- A record whose run moved its field's value to `text`: the row, the head `H`, the names of a
takeover (`flush`), and the bodies in `rest`, one transaction's writes. -/
def moved (c : Call) (a : Adm) (rows : List (RowId × Row)) (h : Option Head) (v : Verdict)
    (text : List Char) (H : Head) (rest : Batch) : Answer × Batch :=
  file c a ⟨v, c.withdrawn rows (some text)⟩
    (c.puts rows (some text) ++ ((.head c.row, some (.head H)) :: flush c h ++ rest))

/-- A record whose run left its field's value as it was: its other rows, and the pass. -/
def still (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Verdict) (extra : Batch) :
    Answer × Batch :=
  file c a ⟨v, c.withdrawn rows none⟩ (c.puts rows none ++ extra)

/-- A record run at head, as plain Convex runs the call on its argument: a throw is refused, a
handler that wrote takes the row to the argument as plain's patch leaves it and the field is
laid from it, and a handler that left the field, or an argument that is the row's value, changes
nothing of it. -/
def headed (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Row) (h : Option Head)
    (f : Head) : Prog (Answer × Batch) :=
  if c.does = .threw then pure (file c a ⟨.refused, c.parts⟩ [])
  else if c.does ≠ .wrote ∨ c.argument = v.text then pure (still c a rows .retracted [])
  else do
    named c h
    let old := (h.map (Head.behind c.row)).getD []
    looks old
    pure (moved c a rows h .head c.argument
      (lay (f.gen + 1) c.argument (some (c.writer, c.counter + 1))) (old.map fun d => (d, none)))

/-- The fold: the row, the head with the record kept in it, the touched bodies, the name of a
writer it takes the field over from, and the admission. -/
def fold (c : Call) (a : Adm) (rows : List (RowId × Row)) (h : Option Head) (f : Head)
    (g : Field) : Prog (Answer × Batch) := do
  named c h
  let old := if h = some f then [] else (h.map (Head.behind c.row)).getD []
  looks old
  let first := (g.chunks.lookup 0).getD f.first
  pure (moved c a rows h .applied g.text
    { f with
      gen := f.gen + 1
      text := g.text
      first
      route := f.route.zipIdx.map fun b => (b.1.1, g.size f.route (b.2 + 1))
      ring := kept (first.length + f.route.length) (f.ring ++ [c.ops])
      last := some (c.writer, c.counter + 1) }
    ((((g.chunks.map (·.1)).eraseDups.filter (· != 0)).map fun i =>
        (.body c.row i, (g.chunks.lookup i).map .body)) ++
      old.map fun d => (d, none)))

/-- The crossing's judgement of a record with ops in its field, with the row `v` and the head
`h` it read, whatever its handler did: the argument the handler was handed is judged before its
outcome is (`docs/spec/fields/log.yaml`, Prepared). The record runs at head where the state its
keys were minted on was replaced, or where it comes keyed again and the head still retired their
map; is answered `embeddedRekey` where the map was retired; is refused, by a throw out of the
nested call and a second crossing, where a claim does not fit; and is answered `stale`, nothing
written, where it was not prepared and its ops render another value on the head than the one its
handler was handed. Only then does the handler's outcome count: a throw is refused; a handler
that left the field, or ops that render the row's value, file the verdict alone; and otherwise
the record folds. -/
def held (D : Design) (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Row)
    (h : Option Head) : Prog (Answer × Batch) :=
  let f := found h v.text
  if c.on ≠ f.laid then headed c a rows v h f
  else if c.retired then
    if c.form = .rekeyed then headed c a rows v h f else pure (.rekey, [])
  else do
    let g ← land c.row f.route (c.writer + 1) (f.field v.text) c.ops
    if ¬g.fits then do
      enter true
      let _ ← adm c.writer
      look .contract
      pure (file c a ⟨.refused, c.parts⟩ [])
    else if c.form = .fresh ∧ g.text ≠ c.argument then pure (.stale, [])
    else if c.does = .threw then pure (file c a ⟨.refused, c.parts⟩ [])
    else if c.does ≠ .wrote ∨ g.text = v.text then
      pure (still c a rows .retracted (D.quiet c f v))
    else fold c a rows h f g

/-- A record at its writer's turn. A handler that threw rolled its nested call back, and the
endpoint's crossing judges it as it judges one that returned. A record with no op in the field
is plain Convex's; one with ops reads the field's head, where its argument is judged first.
Round 1's order, `early`, took the outcome of a handler that left the field or threw before it
looked at the head. -/
def turn (D : Design) (c : Call) (a : Adm) (rows : List (RowId × Row)) : Prog (Answer × Batch) :=
  match rows.lookup c.row with
  | none => do
    let h ← head c.row
    let pass := if h.isSome then marker c else []
    pure (if c.does = .threw then file c a ⟨.refused, c.parts⟩ pass
      else still c a rows .retracted pass)
  | some v =>
    if c.ops = [] then
      pure (if c.does = .threw then file c a ⟨.refused, c.parts⟩ [] else still c a rows .applied [])
    else if D = .early ∧ c.does ≠ .wrote then
      pure (if c.does = .threw then file c a ⟨.refused, c.parts⟩ []
        else still c a rows .retracted [])
    else do
      let h ← head c.row
      held D c a rows v h

/-- The one crossing into the component, after the handler's run: a filed counter is answered
its receipt, as main answers it (`docs/spec/mutations/admission.yaml`, Resend), and one past
the next nothing. -/
def cross (D : Design) (c : Call) (rows : List (RowId × Row)) : Prog (Answer × Batch) := do
  enter true
  let a ← adm c.writer
  look .contract
  if c.counter < a.next then
    pure (match a.lookup c.counter with
      | some rc => .again rc
      | none => .ahead a.next, [])
  else if a.next < c.counter then pure (.ahead a.next, [])
  else turn D c a rows

/-- One push: the endpoint, the record's nested call, the handler's run, which reads its rows,
and the crossing. -/
def push (D : Design) (c : Call) : Prog (Answer × Batch) := do
  enter false
  enter false
  if c.form ≠ .fresh then prepare c else pure ()
  let rows ← rows c.rows
  cross D c rows

/-- The names a pass's step takes at once. -/
def page : Nat := 1

/-- A collection pass's step, the job a push that found the row gone scheduled. `ws` is what its
read of the field's range of names answered, at most a page, and `more` whether names stand past
it. It deletes those names; with more to come it leaves its marker, its job and the head for its
next step, and with none it deletes them and the bodies (`docs/spec/fields/log.yaml`,
Collected). -/
def collect (r : RowId) (w : Writer) (n : Nat) (ws : List Writer) (more : Bool) :
    Prog (Unit × Batch) := do
  enter false
  let m ← (.get (.pass r w n false) fun v => .done v.isSome : Prog Bool)
  let h ← head r
  looks (ws.map (.name r))
  pure ((), if !m then []
    else ws.map (fun p => (.name r p, none)) ++
      if more then []
      else [(.pass r w n false, none), (.pass r w n true, none), (.head r, none)] ++
        ((h.map (Head.behind r)).getD []).map fun d => (d, none))

/-- The read of a field's range of names among the writers `ws`: those whose name stands. -/
def listed (s : Store) (r : RowId) (ws : List Writer) : List Writer :=
  ws.eraseDups.filter fun k => (s (.name r k)).isSome

/-! ## The deployment -/

/-- The store and the commits that wrote it, each the documents it changed. -/
structure Dep where
  store : Store
  commits : List (List Doc)

/-- An attempt: a transaction's run on the snapshot it began at, and the writes that snapshot
leaves of the ones it named. -/
structure Attempt (α : Type) where
  ran : Ran (α × Batch)
  writes : Batch
  began : Nat

def Dep.begin (x : Dep) (p : Prog (α × Batch)) : Attempt α :=
  ⟨p.run x.store, changed x.store (p.run x.store).answer.2, x.commits.length⟩

def Store.apply (s : Store) (ps : Batch) : Store :=
  ps.foldl (fun s p => s.set p.1 p.2) s

/-- A commit: the writes land, and the commit is known by the documents it changed. -/
def Dep.apply (x : Dep) (ps : Batch) : Dep :=
  { store := x.store.apply ps
    commits := x.commits ++ [(changed x.store ps).map (·.1)] }

/-- The documents an attempt depends on: those it read, and those it named in a write, which
Convex reads to write. -/
def Attempt.deps (a : Attempt α) : List Doc :=
  a.ran.reads ++ a.ran.answer.2.map (·.1)

/-- Convex's commit. A transaction that wrote nothing is never checked
(`convex-backend`, `committer.rs`, `is_readonly`). One that wrote is lost where a commit since it
began changed a document it depends on, and Convex runs it again. -/
def Dep.commit (x : Dep) (a : Attempt α) : Option Dep :=
  if a.writes.isEmpty then some x
  else if (x.commits.drop a.began).any fun ds => ds.any a.deps.contains then none
  else some (x.apply a.ran.answer.2)

/-- A transaction begun and committed with none between. -/
def Dep.take (x : Dep) (p : Prog (α × Batch)) : Dep × α :=
  (x.apply (p.run x.store).answer.2, (p.run x.store).answer.1)

/-- A pass's step on the deployment: its range read answers a page of the names standing among
the writers `ws`, which a world gives as every writer that made a record, for only a push
writes a name. -/
def Dep.sweep (x : Dep) (ws : List Writer) (r : RowId) (w : Writer) (n : Nat) : Dep :=
  (x.take (collect r w n ((listed x.store r ws).take page)
    (page < (listed x.store r ws).length))).1

/-- Transactions that overlap: each of `progs` begins, and commits or is lost and begun again. -/
structure Occ (α : Type) where
  dep : Dep
  flying : List (Nat × Attempt α)
  lost : List Nat
  done : List (Nat × Attempt α)

inductive Act where
  | begin (who : Nat)
  | commit (who : Nat)
deriving DecidableEq, Repr

def Occ.step (progs : List (Prog (α × Batch))) (o : Occ α) : Act → Occ α
  | .begin who =>
    match progs[who]?, o.flying.lookup who with
    | some p, none => { o with flying := (who, o.dep.begin p) :: o.flying }
    | _, _ => o
  | .commit who =>
    match progs[who]?, o.flying.lookup who with
    | some p, some a =>
      match o.dep.commit a with
      | some dep =>
        { o with dep, flying := o.flying.filter (·.1 != who), done := o.done ++ [(who, a)] }
      | none =>
        { o with
          flying := (who, o.dep.begin p) :: o.flying.filter (·.1 != who)
          lost := who :: o.lost }
    | _, _ => o

def Occ.run (x : Dep) (progs : List (Prog (α × Batch))) (acts : List Act) : Occ α :=
  acts.foldl (Occ.step progs) ⟨x, [], [], []⟩

/-! ## The devices -/

/-- An end of a room: a device with the rows it landed, each with the marks it landed with; the
frames it holds, its own records among them, in the room's order; and the verdicts it holds,
each the units its frame's author withdrew. -/
structure End where
  landed : List (RowId × Row)
  frames : List Call
  verdicts : List ((Writer × Nat) × List Part)

/-- The deployment, the records devices made, each in the form it goes in next, and the ends,
one a writer. -/
structure World where
  dep : Dep
  made : List Call
  ends : Writer → End

/-- What the author signs of an answer. The law's verdict names the units the receipt withdrew;
a whole refusal is the one that names them all. Revision 24's verdict takes the whole frame back
where any unit was withdrawn. Main's `rejected` is signed for a refusal alone. -/
def Design.signs (D : Design) (c : Call) (rc : Receipt) : List Part :=
  match D with
  | .law | .early => rc.withdrawn
  | .whole => if rc.withdrawn = [] then [] else c.parts
  | _ => if rc.verdict = .refused then c.parts else []

/-- An end judges a frame at a unit by the mark the unit's row landed with, and by the author's
signed verdict (`docs/spec/sync/peers.yaml`, Ranked, Released). -/
def End.decided (e : End) (c : Call) (u : Part) : Bool :=
  let marked (r : RowId) (field : Bool) : Bool :=
    ((e.landed.lookup r).bind fun v => v.marks.lookup (field, c.writer)).any (c.counter < ·)
  (match u with
    | .plain r => marked r false
    | .field r => marked r true) ||
    ((e.verdicts.lookup (c.writer, c.counter)).any (·.contains u))

/-- What an end shows of a row offline: the count it landed with under every undecided tap, in the
room's order; the text it landed with; and the records whose ops stand placed over that text. -/
def End.shows (e : End) (r : RowId) : Option (Nat × List Char × List (Writer × Nat)) :=
  (e.landed.lookup r).map fun v =>
    (e.frames.foldl (fun n c =>
        if c.taps.any (·.1 == r) && !e.decided c (.plain r) then tapped c.taps r n else n) v.count,
      v.text,
      (e.frames.filter fun c => c.row == r && !c.ops.isEmpty && !e.decided c (.field r)).map
        fun c => (c.writer, c.counter))

inductive Step where
  /-- A device makes a record and places its frame at its own end. -/
  | make (c : Call)
  /-- The deployment takes the record's call as its device holds it, the map of its keys retired
  or not; the answer is heard or lost. -/
  | send (w : Writer) (n : Nat) (retired heard : Bool)
  /-- A collection pass's step runs, its range read answered from the store. -/
  | pass (r : RowId) (w : Writer) (n : Nat)
  /-- A plain mutation writes a row's text, or deletes the row. -/
  | outside (r : RowId) (text : Option (List Char))
  /-- End `p` takes a frame from end `q`, and after it the verdict `q` holds of it. -/
  | frame (p q : Writer) (w : Writer) (n : Nat)
  /-- End `p` takes from end `q` the verdict of a frame it holds. -/
  | tell (p q : Writer) (w : Writer) (n : Nat)
  /-- An end lands a row as the deployment holds it. -/
  | land (p : Writer) (r : RowId)
deriving DecidableEq, Repr

def World.record (x : World) (w : Writer) (n : Nat) : Option Call :=
  x.made.find? fun c => c.writer == w && c.counter == n

def End.told (e : End) (k : Writer × Nat) (units : List Part) : End :=
  if units = [] then e else { e with verdicts := (k, units) :: e.verdicts.filter (·.1 != k) }

/-- Under `named`, a landing of a started field carries the name of each writer the end names, a
writer of a frame it holds in the field, and the end takes it as that writer's mark
(`component/chunked/answer.ts`, which answers an unstarted field before it reads a name). -/
def Design.lands (D : Design) (s : Store) (e : End) (r : RowId) (v : Row) : Row :=
  if D = .named ∧ (s (.head r)).isSome then
    (e.frames.filter fun c => c.row == r).foldl (fun v c =>
      match (s (.name r c.writer)).bind Val.name? with
      | some n => { v with marks := mark v.marks (true, c.writer) n }
      | none => v) v
  else v

def World.step (D : Design) (x : World) : Step → World
  | .make c =>
    if (x.record c.writer c.counter).isSome then x
    else
      { x with
        made := x.made ++ [c]
        ends := fun w =>
          if w = c.writer then { x.ends w with frames := (x.ends w).frames ++ [c] } else x.ends w }
  | .pass r w n => { x with dep := x.dep.sweep (x.made.map (·.writer)) r w n }
  | .send w n retired heard =>
    match x.record w n with
    | none => x
    | some c =>
      let t := x.dep.take (push D { c with retired })
      let x := { x with dep := t.1 }
      if !heard then x
      else
        match t.2 with
        | .filed rc | .again rc =>
          { x with ends := fun y =>
              if y = w then (x.ends w).told (w, n) (D.signs c rc) else x.ends y }
        | .stale =>
          { x with made := x.made.map fun m =>
              if m.writer = w ∧ m.row = c.row ∧ n ≤ m.counter ∧ m.form = .fresh then
                { m with form := .prepared }
              else m }
        | .rekey =>
          { x with made := x.made.map fun m => if m = c then { c with form := .rekeyed } else m }
        | .ahead _ => x
  | .outside r text =>
    { x with dep := (x.dep.take (do
        let v ← row r
        pure ((), match v, text with
          | some v, some text => [(.row r, some (.row { v with text }))]
          | some _, none => [(.row r, none)]
          | none, _ => []))).1 }
  | .frame p q w n =>
    match (x.ends q).frames.find? fun c => c.writer == w && c.counter == n with
    | none => x
    | some c =>
      { x with ends := fun y =>
          if y = p then
            let e := x.ends p
            let e := if e.frames.contains c then e else { e with frames := e.frames ++ [c] }
            e.told (w, n) (((x.ends q).verdicts.lookup (w, n)).getD [])
          else x.ends y }
  | .tell p q w n =>
    if (x.ends p).frames.any fun c => c.writer == w && c.counter == n then
      { x with ends := fun y =>
          if y = p then (x.ends p).told (w, n) (((x.ends q).verdicts.lookup (w, n)).getD [])
          else x.ends y }
    else x
  | .land p r =>
    { x with ends := fun y =>
        if y = p then
          let e := x.ends p
          match x.dep.store (.row r) with
          | some (.row v) =>
            { e with landed := (r, D.lands x.dep.store e r v) :: e.landed.filter (·.1 != r) }
          | _ => { e with landed := e.landed.filter (·.1 != r) }
        else x.ends y }

def World.after (D : Design) (s : Store) (steps : List Step) : World :=
  steps.foldl (World.step D) ⟨⟨s, []⟩, [], fun _ => ⟨[], [], []⟩⟩

/-! ## What a program ends with -/

/-- What a program ends with on a store. -/
def Prog.ans (p : Prog α) (s : Store) : α :=
  (p.run s).answer

theorem ans_bind (p : Prog α) (f : α → Prog β) (s : Store) :
    (p >>= f).ans s = (f (p.ans s)).ans s := by
  simp [Prog.ans, run_bind]

theorem ans_pure (a : α) (s : Store) : (pure a : Prog α).ans s = a :=
  rfl

/-- Every end of a program, whatever it reads. -/
def Prog.all (P : α → Prop) : Prog α → Prop
  | .done a => P a
  | .get _ k => ∀ v, (k v).all P
  | .enter _ k => k.all P

theorem all_ans (p : Prog α) (P : α → Prop) (s : Store) (h : p.all P) : P (p.ans s) := by
  induction p with
  | done a => exact h
  | get d k ih => exact ih (s d) (h (s d))
  | enter x k ih => exact ih h

theorem all_bind (p : Prog α) (f : α → Prog β) (P : β → Prop) (h : ∀ a, (f a).all P) :
    (p >>= f).all P := by
  show (p.bind f).all P
  induction p with
  | done a => exact h a
  | get d k ih => exact fun v => ih v
  | enter x k ih => exact ih

/-- The rows a handler read are the store's. -/
theorem rows_mem (rs : List RowId) (s : Store) (r : RowId) (v : Row)
    (h : (r, v) ∈ (rows rs).ans s) : s (.row r) = some (.row v) := by
  induction rs with
  | nil => simp [rows, ans_pure] at h
  | cons x xs ih =>
    simp only [rows, ans_bind, ans_pure] at h
    have e : (row x).ans s = (s (.row x)).bind Val.row? := rfl
    rw [e] at h
    cases hx : s (.row x) with
    | none => rw [hx] at h; exact ih h
    | some val =>
      rw [hx] at h
      cases val with
      | row w =>
        simp only [Option.bind_some, Val.row?, List.mem_cons, Prod.mk.injEq] at h
        rcases h with ⟨rfl, rfl⟩ | h
        · exact hx
        · exact ih h
      | _ => exact ih h

/-! ## The law -/

/-- A document of a field another writer's push reads: its head, a body, a name. -/
def Shared (r : RowId) : Doc → Prop
  | .head x => x = r
  | .body x _ => x = r
  | .name x _ => x = r
  | _ => False

/-- What a push of the law ends with, for the admission `a`, the rows `rows` and the head `h` it
read. It files nothing and writes nothing. Or it files a refusal: its writer's admission, and
the pass where its row is gone and the head stands. Or its run left its field's value as it was:
the admission, the other rows as the run leaves them, and that pass. Or its run moved the value:
those, the head, whose last writer it now is, the name of the writer it took the field over
from, and bodies. -/
inductive Shape (c : Call) (a : Adm) (rows : List (RowId × Row)) (h : Option Head) :
    Answer × Batch → Prop where
  | quiet (x : Answer) (q : ∀ rc, x ≠ .filed rc) : Shape c a rows h (x, [])
  | refused (pass : Batch) (hp : pass = [] ∨ rows.lookup c.row = none ∧ pass = marker c) :
    Shape c a rows h (file c a ⟨.refused, c.parts⟩ pass)
  | still (v : Verdict) (hv : v ≠ .refused) (pass : Batch)
    (hp : pass = [] ∨ rows.lookup c.row = none ∧ pass = marker c) :
    Shape c a rows h (still c a rows v pass)
  | moved (v : Verdict) (hv : v ≠ .refused) (text : List Char) (w : Row) (H : Head)
    (rest : Batch) (hw : rows.lookup c.row = some w) (ne : text ≠ w.text)
    (last : H.last = some (c.writer, c.counter + 1))
    (bodies : ∀ p ∈ rest, ∃ i, p.1 = .body c.row i) :
    Shape c a rows h (moved c a rows h v text H rest)

theorem behind_bodies (r : RowId) (h : Option Head) :
    ∀ p ∈ ((h.map (Head.behind r)).getD []).map (fun d => ((d, none) : Doc × Option Val)),
      ∃ i, p.1 = .body r i := by
  intro p hp
  cases h with
  | none => simp at hp
  | some h =>
    simp only [Option.map_some, Option.getD_some, Head.behind, List.map_map, List.mem_map,
      List.mem_range, Function.comp] at hp
    obtain ⟨i, _, rfl⟩ := hp
    exact ⟨i + 1, rfl⟩

theorem headed_shape (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Row)
    (h : Option Head) (f : Head) (hw : rows.lookup c.row = some v) :
    (headed c a rows v h f).all (Shape c a rows h) := by
  unfold headed
  split
  · exact .refused [] (.inl rfl)
  split
  · exact .still _ (by simp) [] (.inl rfl)
  · next ne =>
    apply all_bind
    intro _
    apply all_bind
    intro _
    exact .moved _ (by simp) _ v _ _ hw (fun e => ne (.inr e)) rfl (behind_bodies c.row h)

theorem fold_shape (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Row) (h : Option Head)
    (f : Head) (g : Field) (hw : rows.lookup c.row = some v) (ne : g.text ≠ v.text) :
    (fold c a rows h f g).all (Shape c a rows h) := by
  unfold fold
  apply all_bind
  intro _
  apply all_bind
  intro _
  refine .moved _ (by simp) _ v _ _ hw ne rfl ?_
  intro p hp
  rcases List.mem_append.mp hp with hp | hp
  · obtain ⟨i, _, rfl⟩ := List.mem_map.mp hp
    exact ⟨i, rfl⟩
  · split at hp
    · simp at hp
    · exact behind_bodies c.row h p hp

theorem held_shape (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Row) (h : Option Head)
    (hw : rows.lookup c.row = some v) : (held .law c a rows v h).all (Shape c a rows h) := by
  unfold held
  simp only
  split
  · exact headed_shape c a rows v h _ hw
  split
  · split
    · exact headed_shape c a rows v h _ hw
    · exact .quiet _ (by simp)
  apply all_bind
  intro g
  split
  · apply all_bind
    intro _
    apply all_bind
    intro _
    apply all_bind
    intro _
    exact .refused [] (.inl rfl)
  split
  · exact .quiet _ (by simp)
  split
  · exact .refused [] (.inl rfl)
  split
  · exact .still _ (by simp) [] (.inl rfl)
  · next ne => exact fold_shape c a rows v h _ g hw (fun e => ne (.inr e))

def Store.adm (s : Store) (w : Writer) : Adm :=
  ((s (.adm w)).bind Val.adm?).getD []

def Store.head (s : Store) (r : RowId) : Option Head :=
  (s (.head r)).bind Val.head?

theorem turn_shape (c : Call) (a : Adm) (rows : List (RowId × Row)) (s : Store) :
    Shape c a rows (s.head c.row) ((turn .law c a rows).ans s) := by
  unfold turn
  split
  · next hw =>
    simp only [ans_bind, ans_pure]
    have e : (head c.row).ans s = s.head c.row := rfl
    rw [e]
    have hp : (if (s.head c.row).isSome then marker c else []) = [] ∨
        rows.lookup c.row = none ∧ (if (s.head c.row).isSome then marker c else []) = marker c := by
      split
      · exact .inr ⟨hw, rfl⟩
      · exact .inl rfl
    split
    · exact .refused _ hp
    · exact .still _ (by simp) _ hp
  · next v hw =>
    split
    · split
      · exact .refused [] (.inl rfl)
      · exact .still _ (by simp) [] (.inl rfl)
    split
    · next e => exact absurd e.1 (by decide)
    · simp only [ans_bind]
      exact all_ans _ _ s (held_shape c a rows v _ hw)

theorem push_ans (D : Design) (c : Call) (s : Store) :
    (push D c).ans s = (cross D c ((rows c.rows).ans s)).ans s := by
  unfold push
  simp only [ans_bind]
  split <;> simp only [ans_bind]

/-- A push, by its writer's admission: a filed counter is answered again, one past the next
nothing, and the next is judged. -/
theorem push_turn (D : Design) (c : Call) (s : Store) :
    (c.counter < (s.adm c.writer).next ∧ (push D c).ans s =
        (match (s.adm c.writer).lookup c.counter with
          | some rc => .again rc
          | none => .ahead (s.adm c.writer).next, [])) ∨
      ((s.adm c.writer).next < c.counter ∧
        (push D c).ans s = (.ahead (s.adm c.writer).next, [])) ∨
      (c.counter = (s.adm c.writer).next ∧
        (push D c).ans s = (turn D c (s.adm c.writer) ((rows c.rows).ans s)).ans s) := by
  have e : (adm c.writer).ans s = s.adm c.writer := rfl
  rw [push_ans]
  unfold cross
  simp only [ans_bind, e]
  by_cases h1 : c.counter < (s.adm c.writer).next
  · exact .inl ⟨h1, by simp only [h1, ↓reduceIte]; rfl⟩
  · by_cases h2 : (s.adm c.writer).next < c.counter
    · exact .inr (.inl ⟨h2, by simp only [h1, h2, ↓reduceIte]; rfl⟩)
    · exact .inr (.inr ⟨by omega, by simp only [h1, h2, ↓reduceIte]⟩)

/-- Every push of the law has the law's shape, for the documents the store holds. -/
theorem shape (c : Call) (s : Store) :
    Shape c (s.adm c.writer) ((rows c.rows).ans s) (s.head c.row) ((push .law c).ans s) := by
  rcases push_turn .law c s with ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, e⟩
  · rw [e]
    exact .quiet _ (by split <;> simp)
  · rw [e]
    exact .quiet _ (by simp)
  · rw [e]
    exact turn_shape c _ _ s

theorem lookup_mem (rows : List (RowId × Row)) (r : RowId) (v : Row)
    (h : rows.lookup r = some v) : (r, v) ∈ rows := by
  induction rows with
  | nil => simp at h
  | cons p ps ih =>
    obtain ⟨x, w⟩ := p
    simp only [List.lookup_cons] at h
    split at h
    · next e =>
      simp only [beq_iff_eq] at e
      simp only [Option.some.injEq] at h
      subst e h
      exact List.mem_cons_self
    · exact List.mem_cons_of_mem _ (ih h)

/-- The documents a push of `c` writes beside its admission: rows its handler read, the pass's
own marker and job, and its field's shared documents. -/
def Beside (c : Call) (rows : List (RowId × Row)) : Doc → Prop
  | .row r => ∃ v, (r, v) ∈ rows
  | .pass r w n _ => r = c.row ∧ w = c.writer ∧ n = c.counter
  | .head r => r = c.row
  | .body r _ => r = c.row
  | .name r _ => r = c.row
  | _ => False

theorem puts_rows (c : Call) (rows : List (RowId × Row)) (t : Option (List Char))
    (p : Doc × Option Val) (hp : p ∈ c.puts rows t) :
    ∃ r v, (r, v) ∈ rows ∧ p = (.row r, some (.row (c.leaves t r v))) := by
  obtain ⟨q, hq, rfl⟩ := List.mem_map.mp hp
  exact ⟨q.1, q.2, hq, rfl⟩

theorem flush_names (c : Call) (h : Option Head) (p : Doc × Option Val) (hp : p ∈ flush c h) :
    ∃ w, p.1 = .name c.row w := by
  unfold flush at hp
  split at hp
  · next q n _ =>
    split at hp
    · simp at hp
    · simp only [List.mem_cons, List.not_mem_nil, or_false] at hp
      exact ⟨q, hp ▸ rfl⟩
  · simp at hp

/-- What a push writes, read off its shape: nothing; or its writer's admission, with the receipt
it answers, and documents beside it. -/
theorem shape_writes (c : Call) (a : Adm) (rows : List (RowId × Row)) (h : Option Head)
    (x : Answer × Batch) (sh : Shape c a rows h x) :
    ((∀ rc, x.1 ≠ .filed rc) ∧ x.2 = []) ∨
      ∃ rc rest, x = (.filed rc, (.adm c.writer, some (.adm ((c.counter, rc) :: a))) :: rest) ∧
        ∀ p ∈ rest, Beside c rows p.1 := by
  have pass : ∀ pass : Batch, (pass = [] ∨ rows.lookup c.row = none ∧ pass = marker c) →
      ∀ p ∈ pass, Beside c rows p.1 := by
    rintro pass (rfl | ⟨_, rfl⟩) p hp
    · simp at hp
    · simp only [marker, List.mem_cons, List.not_mem_nil, or_false] at hp
      rcases hp with rfl | rfl <;> exact ⟨rfl, rfl, rfl⟩
  have puts : ∀ t, ∀ p ∈ c.puts rows t, Beside c rows p.1 := by
    intro t p hp
    obtain ⟨r, v, hv, rfl⟩ := puts_rows c rows t p hp
    exact ⟨v, hv⟩
  cases sh with
  | quiet x q => exact .inl ⟨q, rfl⟩
  | refused ps hp => exact .inr ⟨_, _, rfl, pass ps hp⟩
  | still v hv ps hp =>
    refine .inr ⟨_, _, rfl, ?_⟩
    intro p hp'
    rcases List.mem_append.mp hp' with hp' | hp'
    · exact puts none p hp'
    · exact pass ps hp p hp'
  | moved v hv text w H rest hw ne last bodies =>
    refine .inr ⟨_, _, rfl, ?_⟩
    intro p hp
    rcases List.mem_append.mp hp with hp | hp
    · exact puts _ p hp
    · rcases List.mem_cons.mp hp with rfl | hp
      · exact rfl
      · rcases List.mem_append.mp hp with hp | hp
        · obtain ⟨q, e⟩ := flush_names c h p hp
          rw [e]
          exact rfl
        · obtain ⟨i, e⟩ := bodies p hp
          rw [e]
          exact rfl

/-- **L3.** A push that files nothing writes nothing, so Convex never checks it. -/
theorem unfiled_nothing (c : Call) (s : Store) (h : ∀ rc, ((push .law c).ans s).1 ≠ .filed rc) :
    ((push .law c).ans s).2 = [] := by
  rcases shape_writes c _ _ _ _ (shape c s) with ⟨_, e⟩ | ⟨rc, rest, e, _⟩
  · exact e
  · exact absurd (by rw [e]) (h rc)

/-- **L2.** Everything a push writes is its writer's admission, a row its handler read, the
pass's own, or its field's shared documents. -/
theorem writes_own (c : Call) (s : Store) (p : Doc × Option Val)
    (hp : p ∈ ((push .law c).ans s).2) :
    p.1 = .adm c.writer ∨ Beside c ((rows c.rows).ans s) p.1 := by
  rcases shape_writes c _ _ _ _ (shape c s) with ⟨_, e⟩ | ⟨rc, rest, e, own⟩
  · rw [e] at hp
    simp at hp
  · rw [e] at hp
    rcases List.mem_cons.mp hp with rfl | hp
    · exact .inl rfl
    · exact .inr (own p hp)

/-- **L1.** A push writes a head, a body or a name only in a transaction that changes its
field's row: the row's value moves, and the same transaction writes the row. -/
theorem shared_moves (c : Call) (s : Store) (p : Doc × Option Val)
    (hp : p ∈ ((push .law c).ans s).2) (r : RowId) (hs : Shared r p.1) :
    ∃ w text, s (.row c.row) = some (.row w) ∧ text ≠ w.text ∧
      (c.leaves (some text) c.row w).text = text ∧
      (.row c.row, some (.row (c.leaves (some text) c.row w))) ∈
        changed s ((push .law c).ans s).2 := by
  have notShared : ∀ t, ∀ q ∈ c.puts ((rows c.rows).ans s) t, ¬ Shared r q.1 := by
    intro t q hq
    obtain ⟨_, _, _, rfl⟩ := puts_rows c _ t q hq
    exact id
  have notPass : ∀ pass : Batch,
      (pass = [] ∨ ((rows c.rows).ans s).lookup c.row = none ∧ pass = marker c) →
        ∀ q ∈ pass, ¬ Shared r q.1 := by
    rintro pass (rfl | ⟨_, rfl⟩) q hq
    · simp at hq
    · simp only [marker, List.mem_cons, List.not_mem_nil, or_false] at hq
      rcases hq with rfl | rfl <;> exact id
  generalize hx : (push .law c).ans s = x at hp
  have sh := shape c s
  rw [hx] at sh
  cases sh with
  | quiet x q => simp at hp
  | refused ps hps =>
    rcases List.mem_cons.mp hp with rfl | hp
    · exact absurd hs id
    · exact absurd hs (notPass ps hps p hp)
  | still v hv ps hps =>
    rcases List.mem_cons.mp hp with rfl | hp
    · exact absurd hs id
    · rcases List.mem_append.mp hp with hp | hp
      · exact absurd hs (notShared none p hp)
      · exact absurd hs (notPass ps hps p hp)
  | moved v hv text w H rest hw ne last bodies =>
    have hm := lookup_mem _ _ _ hw
    have hrow := rows_mem c.rows s c.row w hm
    have ht : (c.leaves (some text) c.row w).text = text := by simp [Call.leaves]
    refine ⟨w, text, hrow, ne, ht, ?_⟩
    simp only [changed, List.mem_filter]
    refine ⟨?_, ?_⟩
    · simp only [moved, file]
      apply List.mem_cons_of_mem
      apply List.mem_append_left
      exact List.mem_map.mpr ⟨(c.row, w), hm, rfl⟩
    · rw [hrow]
      simp only [bne_iff_ne, ne_eq, Option.some.injEq, Val.row.injEq]
      intro e
      exact ne (by rw [← ht, ← e])

/-- A returned run's row: its taps on the count, the field's value where the run moved it, and
the marks as they were unless a unit's value changed. -/
theorem leaves_same (c : Call) (t : Option (List Char)) (r : RowId) (v : Row)
    (hc : (c.leaves t r v).count = v.count) (ht : (c.leaves t r v).text = v.text) :
    c.leaves t r v = v := by
  simp only [Call.leaves] at hc ht ⊢
  simp [hc, ht]

/-- **L0.** A push changes an application row only where its handler's run changes it: every
row it writes is a row the handler read, left as the run leaves it, and a row whose count and
text the run leaves is not changed, no mark of ours written into it. -/
theorem rows_plain (c : Call) (s : Store) (r : RowId) (val : Option Val)
    (hp : (.row r, val) ∈ changed s ((push .law c).ans s).2) :
    ∃ v t, s (.row r) = some (.row v) ∧ val = some (.row (c.leaves t r v)) ∧
      ((c.leaves t r v).count ≠ v.count ∨ (c.leaves t r v).text ≠ v.text) := by
  simp only [changed, List.mem_filter, bne_iff_ne, ne_eq] at hp
  obtain ⟨hp, hne⟩ := hp
  have key : ∀ t, (Doc.row r, val) ∈ c.puts ((rows c.rows).ans s) t →
      ∃ v t, s (.row r) = some (.row v) ∧ val = some (.row (c.leaves t r v)) ∧
        ((c.leaves t r v).count ≠ v.count ∨ (c.leaves t r v).text ≠ v.text) := by
    intro t hq
    obtain ⟨r', v, hv, e⟩ := puts_rows c _ t _ hq
    simp only [Prod.mk.injEq, Doc.row.injEq] at e
    obtain ⟨rfl, rfl⟩ := e
    have hrow := rows_mem c.rows s r v hv
    refine ⟨v, t, hrow, rfl, ?_⟩
    by_cases hc : (c.leaves t r v).count = v.count
    · by_cases ht : (c.leaves t r v).text = v.text
      · exact absurd (by rw [hrow, leaves_same c t r v hc ht]) hne
      · exact .inr ht
    · exact .inl hc
  have noPass : ∀ pass : Batch,
      (pass = [] ∨ ((rows c.rows).ans s).lookup c.row = none ∧ pass = marker c) →
        (Doc.row r, val) ∉ pass := by
    rintro pass (rfl | ⟨_, rfl⟩) <;> simp [marker]
  generalize hx : (push .law c).ans s = x at hp
  have sh := shape c s
  rw [hx] at sh
  cases sh with
  | quiet x q => simp at hp
  | refused ps hps =>
    rcases List.mem_cons.mp hp with e | hp
    · simp at e
    · exact absurd hp (noPass ps hps)
  | still v hv ps hps =>
    rcases List.mem_cons.mp hp with e | hp
    · simp at e
    · rcases List.mem_append.mp hp with hp | hp
      · exact key none hp
      · exact absurd hp (noPass ps hps)
  | moved v hv text w H rest hw ne last bodies =>
    rcases List.mem_cons.mp hp with e | hp
    · simp at e
    · rcases List.mem_append.mp hp with hp | hp
      · exact key _ hp
      · rcases List.mem_cons.mp hp with e | hp
        · simp at e
        · rcases List.mem_append.mp hp with hp | hp
          · obtain ⟨_, e⟩ := flush_names c _ _ hp
            simp at e
          · obtain ⟨_, e⟩ := bodies _ hp
            simp at e

/-- A refusal is atomic: it withdraws every unit of the record, and writes its writer's admission
and nothing else of the application's or the field's. Where its row is gone and the head stands
it starts the pass as any push there does, the marker and the job (`gone_row`). -/
theorem refused_whole (c : Call) (s : Store) (rc : Receipt)
    (h : ((push .law c).ans s).1 = .filed rc) (hr : rc.verdict = .refused) :
    rc.withdrawn = c.parts ∧ ∀ p ∈ ((push .law c).ans s).2,
      p.1 = .adm c.writer ∨ ∃ j, p.1 = .pass c.row c.writer c.counter j := by
  generalize hx : (push .law c).ans s = x at h
  have sh := shape c s
  rw [hx] at sh
  cases sh with
  | quiet x q => exact absurd h (q rc)
  | refused ps hps =>
    simp only [file, Answer.filed.injEq] at h
    subst h
    refine ⟨rfl, ?_⟩
    intro p hp
    rcases List.mem_cons.mp hp with rfl | hp
    · exact .inl rfl
    · rcases hps with rfl | ⟨_, rfl⟩
      · simp at hp
      · simp only [marker, List.mem_cons, List.not_mem_nil, or_false] at hp
        rcases hp with rfl | rfl
        · exact .inr ⟨false, rfl⟩
        · exact .inr ⟨true, rfl⟩
  | still v hv ps hps =>
    simp only [still, file, Answer.filed.injEq] at h
    subst h
    exact absurd hr hv
  | moved v hv text w H rest hw ne last bodies =>
    simp only [moved, file, Answer.filed.injEq] at h
    subst h
    exact absurd hr hv

/-! ## Once -/

theorem apply_skip (s : Store) (ps : Batch) (d : Doc) (h : ∀ p ∈ ps, p.1 ≠ d) :
    s.apply ps d = s d := by
  induction ps generalizing s with
  | nil => rfl
  | cons p ps ih =>
    show (s.set p.1 p.2).apply ps d = s d
    rw [ih _ fun q hq => h q (List.mem_cons_of_mem _ hq)]
    simp only [Store.set]
    rw [ite_eq_right fun e => h p List.mem_cons_self e.symm]

theorem apply_append (s : Store) (ps qs : Batch) : s.apply (ps ++ qs) = (s.apply ps).apply qs := by
  simp [Store.apply, List.foldl_append]

theorem apply_cons (s : Store) (p : Doc × Option Val) (ps : Batch) :
    s.apply (p :: ps) = (s.set p.1 p.2).apply ps :=
  rfl

theorem beside_adm (c : Call) (rows : List (RowId × Row)) (w : Writer) : ¬ Beside c rows (.adm w) :=
  id

/-- A counter is filed only at its writer's turn, and its filing lays its receipt in the
writer's admission, whose next counter is then one past it. -/
theorem filed_turn (c : Call) (s : Store) (rc : Receipt)
    (h : ((push .law c).ans s).1 = .filed rc) :
    c.counter = (s.adm c.writer).next ∧
      (s.apply ((push .law c).ans s).2).adm c.writer = (c.counter, rc) :: s.adm c.writer := by
  refine ⟨?_, ?_⟩
  · rcases push_turn .law c s with ⟨_, e⟩ | ⟨_, e⟩ | ⟨e, _⟩
    · rw [e] at h
      split at h <;> simp at h
    · rw [e] at h
      simp at h
    · exact e
  · rcases shape_writes c _ _ _ _ (shape c s) with ⟨q, _⟩ | ⟨rc', rest, e, own⟩
    · exact absurd h (q rc)
    · rw [e] at h ⊢
      simp only [Answer.filed.injEq] at h
      subst h
      simp only [Store.adm, apply_cons]
      rw [apply_skip _ rest _ fun p hp e => beside_adm c _ c.writer (e ▸ own p hp)]
      simp [Store.set, Val.adm?]

/-- A filed counter sent again, in any form, by any design's entry, is answered its receipt and
writes nothing. -/
theorem again_same (D : Design) (c c' : Call) (s : Store) (rc : Receipt)
    (h : ((push .law c).ans s).1 = .filed rc) (hw : c'.writer = c.writer)
    (hn : c'.counter = c.counter) :
    (push D c').ans (s.apply ((push .law c).ans s).2) = (.again rc, []) := by
  obtain ⟨ht, ha⟩ := filed_turn c s rc h
  rcases push_turn D c' (s.apply ((push .law c).ans s).2) with ⟨_, e⟩ | ⟨lt, _⟩ | ⟨eq, _⟩
  · rw [e, hw, ha, hn]
    simp
  · rw [hw, ha, hn] at lt
    simp only [Adm.next, List.length_cons] at lt ht
    omega
  · rw [hw, ha, hn] at eq
    simp only [Adm.next, List.length_cons] at eq ht
    omega

/-- No push writes another writer's admission, and none shortens its own. -/
theorem next_grows (c : Call) (s : Store) (w : Writer) :
    (s.adm w).next ≤ ((s.apply ((push .law c).ans s).2).adm w).next := by
  by_cases hw : w = c.writer
  · subst hw
    rcases shape_writes c _ _ _ _ (shape c s) with ⟨_, e⟩ | ⟨rc, rest, e, _⟩
    · rw [e]
      exact Nat.le_refl _
    · have h : ((push .law c).ans s).1 = .filed rc := by rw [e]
      rw [(filed_turn c s rc h).2]
      simp [Adm.next]
  · have e : (s.apply ((push .law c).ans s).2) (.adm w) = s (.adm w) := by
      apply apply_skip
      intro p hp e
      rcases writes_own c s p hp with h | h
      · rw [h] at e
        exact hw (by injection e with e; exact e.symm)
      · rw [e] at h
        exact h
    simp [Store.adm, e]

/-- The store after pushes taken one after another. -/
def after (s : Store) (cs : List Call) : Store :=
  cs.foldl (fun s c => s.apply ((push .law c).ans s).2) s

theorem next_after (s : Store) (cs : List Call) (w : Writer) :
    (s.adm w).next ≤ ((after s cs).adm w).next := by
  induction cs generalizing s with
  | nil => exact Nat.le_refl _
  | cons c cs ih => exact Nat.le_trans (next_grows c s w) (ih _)

/-- **No write applies twice.** A counter filed is never filed again, whatever pushes come
between and in whatever form it is sent. -/
theorem once (c c' : Call) (s : Store) (rc rc' : Receipt) (cs : List Call)
    (h : ((push .law c).ans s).1 = .filed rc) (hw : c'.writer = c.writer)
    (hn : c'.counter = c.counter) :
    ((push .law c').ans (after (s.apply ((push .law c).ans s).2) cs)).1 ≠ .filed rc' := by
  intro h'
  have t := (filed_turn c' _ rc' h').1
  have g := next_after (s.apply ((push .law c).ans s).2) cs c.writer
  obtain ⟨ht, ha⟩ := filed_turn c s rc h
  rw [ha] at g
  rw [hw, hn] at t
  simp only [Adm.next, List.length_cons] at g ht
  simp only [Adm.next] at t
  omega

/-! ## A watermark's one home -/

theorem watermark_congr (s s' : Store) (r : RowId) (w : Writer)
    (hh : s' (.head r) = s (.head r)) (hn : s' (.name r w) = s (.name r w)) :
    watermark s' r w = watermark s r w := by
  simp [watermark, hh, hn]

/-- A push's writes, by whether its run moved its field: none to a head, a body or a name; or
the head, with its writer the last, the name it moves out, and bodies. -/
theorem shape_cases (c : Call) (a : Adm) (rows : List (RowId × Row)) (h : Option Head)
    (x : Answer × Batch) (sh : Shape c a rows h x) :
    (∀ p ∈ x.2, ∀ r, ¬ Shared r p.1) ∨
      ∃ v text H rest, x = moved c a rows h v text H rest ∧
        H.last = some (c.writer, c.counter + 1) ∧ ∀ p ∈ rest, ∃ i, p.1 = .body c.row i := by
  have puts : ∀ t, ∀ q ∈ c.puts rows t, ∀ r, ¬ Shared r q.1 := by
    intro t q hq r
    obtain ⟨_, _, _, rfl⟩ := puts_rows c _ t q hq
    exact id
  have pass : ∀ pass : Batch, (pass = [] ∨ rows.lookup c.row = none ∧ pass = marker c) →
      ∀ q ∈ pass, ∀ r, ¬ Shared r q.1 := by
    rintro pass (rfl | ⟨_, rfl⟩) q hq r
    · simp at hq
    · simp only [marker, List.mem_cons, List.not_mem_nil, or_false] at hq
      rcases hq with rfl | rfl <;> exact id
  cases sh with
  | quiet x q => exact .inl (by simp)
  | refused ps hps =>
    refine .inl fun p hp r => ?_
    rcases List.mem_cons.mp hp with rfl | hp
    · exact id
    · exact pass ps hps p hp r
  | still v hv ps hps =>
    refine .inl fun p hp r => ?_
    rcases List.mem_cons.mp hp with rfl | hp
    · exact id
    · rcases List.mem_append.mp hp with hp | hp
      · exact puts none p hp r
      · exact pass ps hps p hp r
  | moved v hv text w H rest hw ne last bodies => exact .inr ⟨v, text, H, rest, rfl, last, bodies⟩

/-- **Exactly one home is current.** A push leaves every other writer's watermark, read by the
one function, as it was, in its field and in every other: a writer that takes a field over moves
the last writer's watermark from the head to that writer's name in the transaction that makes
itself the last. -/
theorem watermark_kept (c : Call) (s : Store) (r : RowId) (w : Writer)
    (h : r ≠ c.row ∨ w ≠ c.writer) :
    watermark (s.apply ((push .law c).ans s).2) r w = watermark s r w := by
  rcases shape_cases c _ _ _ _ (shape c s) with un | ⟨v, text, H, rest, e, last, bodies⟩
  · apply watermark_congr
    · exact apply_skip _ _ _ fun p hp e => un p hp r (by rw [e]; exact rfl)
    · exact apply_skip _ _ _ fun p hp e => un p hp r (by rw [e]; exact rfl)
  · rw [e]
    simp only [moved, file, apply_cons, apply_append]
    generalize hs1 : ((s.set (.adm c.writer) _).apply (c.puts ((rows c.rows).ans s) (some text))) = s1
    have row1 : ∀ d, (∀ x, d ≠ .row x) → d ≠ .adm c.writer → s1 d = s d := by
      intro d hd ha
      rw [← hs1, apply_skip]
      · simp [Store.set, ha]
      · intro p hp e
        obtain ⟨x, _, _, rfl⟩ := puts_rows c _ _ p hp
        exact hd x e.symm
    have restSkip : ∀ (t : Store) (d : Doc), (∀ i, d ≠ .body c.row i) → t.apply rest d = t d :=
      fun t d hd => apply_skip _ _ _ fun p hp e => by
        obtain ⟨i, e'⟩ := bodies p hp
        exact hd i (e ▸ e')
    by_cases hr : r = c.row
    · subst hr
      have hw : w ≠ c.writer := by
        rcases h with h | h
        · exact absurd rfl h
        · exact h
      have newHead : ((s1.set (.head c.row) (some (.head H))).apply (flush c (s.head c.row))).apply
          rest (.head c.row) = some (.head H) := by
        rw [restSkip _ _ (by simp), apply_skip]
        · simp [Store.set]
        · intro p hp e
          obtain ⟨_, e'⟩ := flush_names c _ p hp
          rw [e] at e'
          simp at e'
      have oldHead : s.head c.row = (s (.head c.row)).bind Val.head? := rfl
      unfold watermark
      rw [newHead]
      simp only [Option.bind_some, Val.head?, last, ite_eq_right (Ne.symm hw)]
      rw [restSkip _ _ (by simp)]
      rw [← oldHead]
      unfold flush
      cases hl : (s.head c.row).bind (·.last) with
      | none =>
        simp only [Store.apply, List.foldl_nil, Store.set]
        simp [row1]
      | some q =>
        obtain ⟨p, n⟩ := q
        simp only
        by_cases hp : p = c.writer
        · subst hp
          simp only [↓reduceIte, Store.apply, List.foldl_nil, Store.set]
          simp [row1, ite_eq_right (Ne.symm hw)]
        · simp only [ite_eq_right hp, Store.apply, List.foldl_cons, List.foldl_nil, Store.set]
          by_cases hpw : p = w
          · subst hpw
            simp [Val.name?]
          · have : (Doc.name c.row w = Doc.name c.row p) = False := by simp [Ne.symm hpw]
            simp [this, row1, hpw]
    · apply watermark_congr
      · rw [restSkip _ _ (by simp), apply_skip]
        · simp [Store.set, hr, row1]
        · intro p hp e
          obtain ⟨_, e'⟩ := flush_names c _ p hp
          rw [e] at e'
          simp at e'
      · rw [restSkip _ _ (by simp), apply_skip]
        · simp [Store.set, row1]
        · intro p hp e
          obtain ⟨_, e'⟩ := flush_names c _ p hp
          rw [e] at e'
          simp only [Doc.name.injEq] at e'
          exact hr e'.1

/-- A push moves its own writer's watermark only by a fold or a run at head, to one past its
counter, held in the head. -/
theorem watermark_own (c : Call) (s : Store) :
    watermark (s.apply ((push .law c).ans s).2) c.row c.writer = watermark s c.row c.writer ∨
      watermark (s.apply ((push .law c).ans s).2) c.row c.writer = some (c.counter + 1) := by
  rcases shape_cases c _ _ _ _ (shape c s) with un | ⟨v, text, H, rest, e, last, bodies⟩
  · left
    apply watermark_congr
    · exact apply_skip _ _ _ fun p hp e => un p hp c.row (by rw [e]; exact rfl)
    · exact apply_skip _ _ _ fun p hp e => un p hp c.row (by rw [e]; exact rfl)
  · right
    rw [e]
    simp only [moved, file, apply_cons, apply_append]
    have newHead : ∀ t : Store, ((t.set (.head c.row) (some (.head H))).apply
        (flush c (s.head c.row))).apply rest (.head c.row) = some (.head H) := by
      intro t
      rw [apply_skip _ rest, apply_skip]
      · simp [Store.set]
      · intro p hp e
        obtain ⟨_, e'⟩ := flush_names c _ p hp
        rw [e] at e'
        simp at e'
      · intro p hp e
        obtain ⟨i, e'⟩ := bodies p hp
        rw [e] at e'
        simp at e'
    unfold watermark
    rw [newHead]
    simp [Val.head?, last]

/-- **The last writer's own name is no home.** While a writer is the field's last, its watermark
is the head's whatever its name document holds: a name an earlier takeover left is never read
for it, and the fold that next takes the field from it writes the head's value over that
document. -/
theorem last_unread (s : Store) (r : RowId) (p : Writer) (n : Nat) (v : Option Val)
    (h : (s.head r).bind (·.last) = some (p, n)) :
    watermark (s.set (.name r p) v) r p = some n := by
  have hd : (s.set (.name r p) v) (.head r) = s (.head r) := by simp [Store.set]
  unfold watermark
  rw [hd]
  unfold Store.head at h
  rw [h]
  simp

/-- **A name is written only where the head is.** A push writes a name only as a fold that takes
its field from that name's writer: the document is given the head's watermark of that writer,
the push is another writer's, and the same transaction writes the field's head. So a push that
reads a name reads no document whose write it would not have lost to by the head alone. -/
theorem name_taken (c : Call) (s : Store) (r : RowId) (w : Writer) (v : Option Val)
    (h : (.name r w, v) ∈ ((push .law c).ans s).2) :
    r = c.row ∧ w ≠ c.writer ∧
      (∃ n, (s.head c.row).bind (·.last) = some (w, n) ∧ v = some (.name n)) ∧
      ∃ H, (.head c.row, some (.head H)) ∈ ((push .law c).ans s).2 := by
  rcases shape_cases c _ _ _ _ (shape c s) with un | ⟨u, text, H, rest, e, _, bodies⟩
  · exact absurd rfl (un _ h r)
  · have inFlush : (Doc.name r w, v) ∈ flush c (s.head c.row) := by
      rw [e] at h
      simp only [moved, file] at h
      rcases List.mem_cons.mp h with h | h
      · cases h
      rcases List.mem_append.mp h with h | h
      · obtain ⟨_, _, _, e'⟩ := puts_rows c _ _ _ h
        cases e'
      rcases List.mem_cons.mp h with h | h
      · cases h
      rcases List.mem_append.mp h with h | h
      · exact h
      · obtain ⟨_, e'⟩ := bodies _ h
        cases e'
    have hd : (Doc.head c.row, some (Val.head H)) ∈ ((push .law c).ans s).2 := by
      rw [e]
      simp [moved, file]
    refine ⟨?_, ?_, ?_, H, hd⟩
    all_goals
      unfold flush at inFlush
      split at inFlush
      · next p n hl =>
        split at inFlush
        · simp at inFlush
        · next hp =>
          simp only [List.mem_cons, List.not_mem_nil, or_false, Prod.mk.injEq,
            Doc.name.injEq] at inFlush
          obtain ⟨⟨rfl, rfl⟩, rfl⟩ := inFlush
          first
            | rfl
            | exact hp
            | exact ⟨n, hl, rfl⟩
      · simp at inFlush

/-! ## What a push reads, and whom it can make lose -/

/-- Every document a program reads, whatever it finds there. -/
def Prog.within (S : Doc → Prop) : Prog α → Prop
  | .done _ => True
  | .get d k => S d ∧ ∀ v, (k v).within S
  | .enter _ k => k.within S

theorem within_reads (p : Prog α) (S : Doc → Prop) (s : Store) (h : p.within S) :
    ∀ d ∈ (p.run s).reads, S d := by
  induction p with
  | done a => simp [Prog.run]
  | get d k ih =>
    intro x hx
    simp only [Prog.run, List.mem_cons] at hx
    rcases hx with rfl | hx
    · exact h.1
    · exact ih (s d) (h.2 (s d)) x hx
  | enter x k ih => exact ih h

theorem within_bind (p : Prog α) (f : α → Prog β) (S : Doc → Prop) (hp : p.within S)
    (hf : ∀ a, (f a).within S) : (p >>= f).within S := by
  show (p.bind f).within S
  induction p with
  | done a => exact hf a
  | get d k ih => exact ⟨hp.1, fun v => ih v (hp.2 v)⟩
  | enter x k ih => exact ih hp

/-- The documents a push of `c` reads: its handler's rows, its writer's admission, the contract,
and of its field the head, bodies and other writers' names. Never another writer's admission,
never its own name, and never a pass's marker. -/
def Reads (c : Call) : Doc → Prop
  | .row r => r ∈ c.rows
  | .adm w => w = c.writer
  | .contract => True
  | .head r => r = c.row
  | .body r _ => r = c.row
  | .name r w => r = c.row ∧ w ≠ c.writer
  | .pass _ _ _ _ => False

theorem rows_within (S : Doc → Prop) (rs : List RowId) (h : ∀ r ∈ rs, S (.row r)) :
    (rows rs).within S := by
  induction rs with
  | nil => exact trivial
  | cons r rs ih =>
    refine ⟨h r List.mem_cons_self, fun v => ?_⟩
    apply within_bind _ _ _ (ih fun x hx => h x (List.mem_cons_of_mem _ hx))
    intro _
    exact trivial

theorem looks_within (S : Doc → Prop) (ds : List Doc) (h : ∀ d ∈ ds, S d) :
    (looks ds).within S := by
  induction ds with
  | nil => exact trivial
  | cons d ds ih => exact ⟨h d List.mem_cons_self, fun _ => ih fun x hx => h x (List.mem_cons_of_mem _ hx)⟩

theorem land_within (S : Doc → Prop) (r : RowId) (route : List (Nat × Nat)) (tie : Nat)
    (f : Field) (os : List Op) (h : ∀ i, S (.body r i)) : (land r route tie f os).within S := by
  induction os generalizing f with
  | nil => exact trivial
  | cons o os ih =>
    unfold land
    simp only
    split
    · exact within_bind _ _ _ trivial fun _ => ih _
    · exact within_bind _ _ _ ⟨h _, fun _ => trivial⟩ fun _ => ih _

theorem behind_reads (c : Call) (h : Option Head) :
    ∀ d ∈ (h.map (Head.behind c.row)).getD [], Reads c d := by
  intro d hd
  cases h with
  | none => simp at hd
  | some h =>
    simp only [Option.map_some, Option.getD_some, Head.behind, List.mem_map, List.mem_range] at hd
    obtain ⟨i, _, rfl⟩ := hd
    exact rfl

theorem named_within (c : Call) (h : Option Head) : (named c h).within (Reads c) := by
  unfold named
  split
  · split
    · exact trivial
    · next hp => exact ⟨⟨rfl, hp⟩, fun _ => trivial⟩
  · exact trivial

theorem headed_within (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Row)
    (h : Option Head) (f : Head) : (headed c a rows v h f).within (Reads c) := by
  unfold headed
  split
  · exact trivial
  split
  · exact trivial
  · exact within_bind _ _ _ (named_within c h) fun _ =>
      within_bind _ _ _ (looks_within _ _ (behind_reads c h)) fun _ => trivial

theorem fold_within (c : Call) (a : Adm) (rows : List (RowId × Row)) (h : Option Head)
    (f : Head) (g : Field) : (fold c a rows h f g).within (Reads c) := by
  unfold fold
  apply within_bind _ _ _ (named_within c h)
  intro _
  apply within_bind
  · apply looks_within
    split
    · simp
    · exact behind_reads c h
  · intro _
    exact trivial

theorem held_within (D : Design) (c : Call) (a : Adm) (rows : List (RowId × Row)) (v : Row)
    (h : Option Head) : (held D c a rows v h).within (Reads c) := by
  unfold held
  simp only
  split
  · exact headed_within ..
  split
  · split
    · exact headed_within ..
    · exact trivial
  apply within_bind _ _ _ (land_within _ _ _ _ _ _ fun _ => rfl)
  intro g
  split
  · exact ⟨rfl, fun _ => ⟨trivial, fun _ => trivial⟩⟩
  split
  · exact trivial
  split
  · exact trivial
  split
  · exact trivial
  · exact fold_within ..

theorem turn_within (D : Design) (c : Call) (a : Adm) (rows : List (RowId × Row)) :
    (turn D c a rows).within (Reads c) := by
  unfold turn
  split
  · exact ⟨rfl, fun _ => trivial⟩
  · split
    · exact trivial
    split
    · exact trivial
    · have hd : (head c.row).within (Reads c) := ⟨rfl, fun _ => trivial⟩
      exact within_bind _ _ _ hd fun h => held_within ..

theorem push_within (D : Design) (c : Call) : (push D c).within (Reads c) := by
  have crossed : ∀ rows, (cross D c rows).within (Reads c) := by
    intro rows
    refine ⟨rfl, fun v => ⟨trivial, fun _ => ?_⟩⟩
    simp only
    split
    · exact trivial
    split
    · exact trivial
    · exact turn_within ..
  have rest : ((rows c.rows) >>= fun rows => cross D c rows).within (Reads c) :=
    within_bind _ _ _ (rows_within _ _ fun r hr => hr) crossed
  have prep : (prepare c).within (Reads c) := by
    refine ⟨rfl, fun _ => ⟨trivial, fun _ => ⟨rfl, fun h => ?_⟩⟩⟩
    simp only [Prog.bind]
    split
    · exact within_bind _ _ _ (land_within _ _ _ _ _ _ fun _ => rfl) fun _ => trivial
    · exact trivial
  have ent : (enter false).within (Reads c) := trivial
  unfold push
  apply within_bind _ _ _ ent
  intro _
  apply within_bind _ _ _ ent
  intro _
  split
  · exact within_bind _ _ _ prep fun _ => rest
  · exact rest

/-- No push reads a pass's marker or its job, so the pass's own writes meet no push. -/
theorem pass_unread (D : Design) (c : Call) (s : Store) (r : RowId) (w : Writer) (n : Nat)
    (j : Bool) : .pass r w n j ∉ ((push D c).run s).reads :=
  fun h => within_reads _ _ s (push_within D c) _ h

/-- No push reads its own writer's name, in any field: while it is a field's last its watermark is
the head's (`last_unread`), and the fold that takes a field reads the name of the writer it
takes it from. -/
theorem own_unread (D : Design) (c : Call) (s : Store) (r : RowId) :
    .name r c.writer ∉ ((push D c).run s).reads :=
  fun h => (within_reads _ _ s (push_within D c) _ h).2 rfl

/-- No push reads another writer's admission: it is its writer's own. -/
theorem admission_own (D : Design) (c : Call) (s : Store) (w : Writer) (h : w ≠ c.writer) :
    .adm w ∉ ((push D c).run s).reads :=
  fun hm => h (within_reads _ _ s (push_within D c) _ hm)

/-- **A verdict alone makes no other writer lose.** A push whose run changed no application row
changes nothing another writer's push reads or writes, on any snapshot: plain Convex's run of
it wrote nothing, and nothing it writes here is checked against another writer. -/
theorem verdict_harmless (c c' : Call) (s s' : Store) (hw : c.writer ≠ c'.writer)
    (quiet : ∀ r v, (Doc.row r, v) ∉ changed s ((push .law c).ans s).2)
    (p : Doc × Option Val) (hp : p ∈ changed s ((push .law c).ans s).2) :
    p.1 ∉ ((push .law c').run s').reads ∧ p.1 ∉ ((push .law c').ans s').2.map (·.1) := by
  have hb : p ∈ ((push .law c).ans s).2 := (List.mem_filter.mp hp).1
  have own : p.1 = .adm c.writer ∨ ∃ j, p.1 = .pass c.row c.writer c.counter j := by
    rcases writes_own c s p hb with h | h
    · exact .inl h
    · obtain ⟨d, v⟩ := p
      cases d with
      | row r => exact absurd hp (quiet r v)
      | pass r w n j =>
        obtain ⟨rfl, rfl, rfl⟩ := h
        exact .inr ⟨j, rfl⟩
      | head r =>
        obtain ⟨_, _, _, _, _, hm⟩ := shared_moves c s _ hb r rfl
        exact absurd hm (quiet _ _)
      | body r i =>
        obtain ⟨_, _, _, _, _, hm⟩ := shared_moves c s _ hb r rfl
        exact absurd hm (quiet _ _)
      | name r w =>
        obtain ⟨_, _, _, _, _, hm⟩ := shared_moves c s _ hb r rfl
        exact absurd hm (quiet _ _)
      | adm w => exact absurd h id
      | contract => exact absurd h id
  refine ⟨fun hr => ?_, fun hm => ?_⟩
  · have := within_reads _ _ s' (push_within .law c') _ hr
    rcases own with e | ⟨j, e⟩
    · rw [e] at this
      exact hw this
    · rw [e] at this
      exact this
  · obtain ⟨q, hq, e⟩ := List.mem_map.mp hm
    rcases writes_own c' s' q hq with h | h
    · rcases own with e' | ⟨j, e'⟩
      · rw [← e, h] at e'
        injection e' with e'
        exact hw e'.symm
      · rw [← e, h] at e'
        cases e'
    · rcases own with e' | ⟨j, e'⟩
      · rw [e, e'] at h
        exact h
      · rw [e, e'] at h
        exact hw h.2.1

/-! ## A commit is the transaction alone -/

/-- An attempt that wrote, and that Convex commits, did what its transaction does begun at the
commit with none between: every document it read stands as it read it. So what is proved of a
push's writes taken alone holds of every push committed among others. An attempt that wrote
nothing is never lost and changes nothing, and its answer is its snapshot's, not the commit's
(`late_stale`). -/
theorem commit_alone (x0 x x' : Dep) (p : Prog (α × Batch))
    (kept : ∀ d, d ∉ (x.commits.drop x0.commits.length).flatten → x.store d = x0.store d)
    (h : x.commit (x0.begin p) = some x') :
    ((x0.begin p).writes = [] ∧ x' = x) ∨
      (p.run x.store = p.run x0.store ∧ x' = (x.take p).1) := by
  unfold Dep.commit at h
  split at h
  · next e =>
    left
    exact ⟨by simpa using e, by simpa using h.symm⟩
  split at h
  · simp at h
  · next lost =>
    right
    have same : p.run x.store = p.run x0.store := by
      apply run_agree
      intro d hd
      apply kept
      intro hm
      apply lost
      obtain ⟨ds, hds, hdd⟩ := List.mem_flatten.mp hm
      refine List.any_eq_true.mpr ⟨ds, hds, List.any_eq_true.mpr ⟨d, hdd, ?_⟩⟩
      simp [Attempt.deps, Dep.begin, hd]
    refine ⟨same, ?_⟩
    simp only [Option.some.injEq] at h
    rw [← h]
    simp [Dep.take, Dep.begin, same]

/-- A transaction with none between always commits: a writer whose pushes run one after another
loses to nothing of its own, for the design runs no job between them. -/
theorem alone_commits (x : Dep) (p : Prog (α × Batch)) : (x.commit (x.begin p)).isSome := by
  unfold Dep.commit
  split
  · rfl
  · simp [Dep.begin]

/-! ## Histories -/

/-- A note `cat` in row 1, its field started or not, and a counter in row 2. -/
def note (started : Bool) (last : Option (Writer × Nat) := none) : Store
  | .row 1 => some (.row ⟨"cat".toList, 0, []⟩)
  | .row 2 => some (.row ⟨[], 0, []⟩)
  | .head 1 => if started then some (.head (lay 0 "cat".toList last)) else none
  | _ => none

/-- Writer `w`'s record `n`: one character typed at a place of its own, its device's text after
it `text`. -/
def typed (w n place : Nat) (ch : Char) (text : String) : Call :=
  { writer := w, counter := n, form := .fresh, row := 1, on := (0, "cat".toList),
    retired := false, ops := [.ins (place, w + 1) ch], argument := text.toList, does := .wrote,
    taps := [] }

/-- What a push costs on a store: documents read, documents changed, isolates entered and
crossings, counted from its run. -/
def cost (s : Store) (c : Call) : Nat × Nat × Nat × Nat :=
  let t := (push .law c).run s
  (t.reads.length, (changed s t.answer.2).length, t.contexts, t.crossings)

def text (s : Store) (r : RowId) : Option String :=
  ((s (.row r)).bind Val.row?).map fun v => String.ofList v.text

/-- Two transactions that overlap: both begin, the first commits, then the second, which Convex
runs again where it lost. -/
def race (p q : Prog (α × Batch)) (s : Store) : Occ α :=
  Occ.run ⟨s, []⟩ [p, q] [.begin 0, .begin 1, .commit 0, .commit 1, .commit 1]

/-- **The losing B.** A's handler leaves the field unwritten, B edits, A commits first. Under
the law B commits, as plain Convex's B does, and its text stands. The fold core review stopped
wrote the head for A, and main's fold the row's mark: B lost. With B first, A's attempt is run
again, its own, where plain's A wrote nothing and is never checked; B pays nothing. -/
theorem losing_b :
    let A := { typed 0 1 64 's' "cats" with does := .unwritten }
    let B := typed 1 1 64 '!' "cat!"
    (race (push .law A) (push .law B) (note true)).lost = [] ∧
      text (race (push .law A) (push .law B) (note true)).dep.store 1 = some "cat!" ∧
      (race (plain A) (plain B) (note true)).lost = [] ∧
      (race (push .cut A) (push .cut B) (note true)).lost = [1] ∧
      (race (push .marked A) (push .marked B) (note true)).lost = [1] ∧
      (race (push .law B) (push .law A) (note true)).lost = [1] ∧
      (race (plain B) (plain A) (note true)).lost = [] := by
  decide

/-- What end `p` shows of row `r` after a history. -/
def shown (D : Design) (s : Store) (steps : List Step) (p : Writer) (r : RowId) :
    Option (Nat × List (Writer × Nat)) :=
  (((World.after D s steps).ends p).shows r).map fun x => (x.1, x.2.2)

/-- **The unstarted first edit.** End 1 holds A's first edit of an unstarted field from a room
frame; A's handler leaves the field unwritten. Under the law A's device signs the verdict naming
the field's unit and the peer takes the cell back, no head made. Told by the writer's name, the
peer never learns: no head is made, and a landing of an unstarted field reads no name. -/
theorem unstarted_first :
    let A := { typed 0 1 64 's' "cats" with does := .unwritten }
    let steps : List Step :=
      [.make A, .frame 1 0 0 1, .land 1 1, .send 0 1 false true, .tell 1 0 0 1, .land 1 1]
    shown .law (note false) (steps.take 3) 1 1 = some (0, [(0, 1)]) ∧
      shown .law (note false) (steps.take 5) 1 1 = some (0, []) ∧
      (World.after .law (note false) steps).dep.store (.head 1) = none ∧
      shown .named (note false) steps 1 1 = some (0, [(0, 1)]) := by
  decide

/-- **The late frame.** A's room turn is retracted in a started field; end 2, whose landing came
first, takes the frame late. Under the law whoever streams the frame sends its verdict after it,
and the end never shows the cell. Told by the writer's name, the landing that carried it is
past, and the end shows a record the deployment applied nothing of. -/
theorem late_frame :
    let A := { typed 0 1 64 's' "cats" with does := .unwritten }
    let steps : List Step := [.make A, .send 0 1 false true, .land 2 1, .frame 2 0 0 1]
    shown .law (note true) steps 2 1 = some (0, []) ∧
      shown .named (note true) steps 2 1 = some (0, [(0, 1)]) := by
  decide

/-- **The reset to 10 with B's add.** In one room end 1 holds a count of 0. A's record resets it
to 10 and edits the note's field; end 1 places both and adds 1 above the reset, showing 11. The
deployment commits the reset and finds nothing to fold in the field. Under the law the verdict
names the field's unit alone: the reset stays placed until its own row lands, and the end shows
11 at every step. A verdict that takes the whole frame back shows 1, a value no run produced. -/
theorem reset_add :
    let A : Call := { typed 0 1 64 's' "cats" with does := .unwritten, taps := [(2, .reset 10)] }
    let B : Call := { typed 1 1 0 ' ' "" with row := 2, ops := [], taps := [(2, .add 1)] }
    let steps : List Step :=
      [.land 1 2, .land 1 1, .make A, .frame 1 0 0 1, .make B, .send 0 1 false true,
        .tell 1 0 0 1, .land 1 2, .land 1 1]
    (List.range 5).map (fun k => (shown .law (note true) (steps.take (5 + k)) 1 2).map (·.1)) =
        [some 11, some 11, some 11, some 11, some 11] ∧
      ((World.after .law (note true) steps).ends 0).verdicts = [((0, 1), [.field 1])] ∧
      (shown .whole (note true) (steps.take 7) 1 2).map (·.1) = some 1 ∧
      shown .law (note true) steps 1 1 = some (0, []) := by
  decide

/-- Writers 0 and 1's watermarks in the note's field, by the one function, and the two name
documents as stored. -/
def marks (t : Store) : Option Nat × Option Nat × Option Val × Option Val :=
  (watermark t 1 0, watermark t 1 1, t (.name 1 0), t (.name 1 1))

/-- Writer 0 folded its first record into the note: it is the head's last. -/
def base : Store := after (note false) [typed 0 1 64 's' "cats"]
def taker : Call := typed 1 1 65 '!' "cats!"
def again : Call := typed 0 1 64 's' "cats"
def next : Call := typed 0 2 66 'x' "catsx"

/-- **A takeover racing the old writer.** Writer 0 is the head's last, folded through 1; writer 1
takes the field over. Against writer 0's resend of its filed counter, in either order, neither
loses: the resend writes nothing. -/
theorem takeover_resend :
    marks base = (some 2, none, none, none) ∧
      (race (push .law taker) (push .law again) base).lost = [] ∧
      marks (race (push .law taker) (push .law again) base).dep.store =
        (some 2, some 2, some (.name 2), none) ∧
      (race (push .law again) (push .law taker) base).lost = [] ∧
      marks (race (push .law again) (push .law taker) base).dep.store =
        (some 2, some 2, some (.name 2), none) := by
  decide

/-- Against writer 0's next record one loses and is run again on
the other's head, where its handler's value is stale and it files nothing; sent again prepared
it folds. After each, both watermarks read as their folds left them, one in the head and one in
a name: the writer that takes the field back leaves its own name as it stood, unread, and its
watermark is the head's. -/
theorem takeover_next :
    (race (push .law taker) (push .law next) base).lost = [1] ∧
      marks (race (push .law taker) (push .law next) base).dep.store =
        (some 2, some 2, some (.name 2), none) ∧
      marks (after (race (push .law taker) (push .law next) base).dep.store
          [{ next with form := .prepared }]) = (some 3, some 2, some (.name 2), some (.name 2)) ∧
      (race (push .law next) (push .law taker) base).lost = [1] ∧
      marks (after (race (push .law next) (push .law taker) base).dep.store
          [{ taker with form := .prepared }]) = (some 3, some 2, some (.name 3), none) := by
  decide

/-- **A takeover of a field whose head retired the map of the taker's keys.** The taker is
answered `embeddedRekey` and writes nothing, so both watermarks stand where they were; keyed
again it runs at head, lays the field and moves the old writer's watermark to its name in that
transaction. Retirement itself writes no head and no name (`docs/spec/sync/retention.yaml`,
Retired), so it has no step to interleave. -/
theorem takeover_retired :
    let steps : List Step := [.make taker, .send 1 1 true true, .send 1 1 true true]
    marks (World.after .law base (steps.take 2)).dep.store = (some 2, none, none, none) ∧
      (World.after .law base (steps.take 2)).made.map (·.form) = [.rekeyed] ∧
      marks (World.after .law base steps).dep.store = (some 2, some 2, some (.name 2), none) ∧
      text (World.after .law base steps).dep.store 1 = some "cats!" := by
  decide

/-- **A retraction, then the same writer's next record.** Record 1 is retracted; record 2 was
made on a view that held its text. Its handler's value is stale on the head, which holds none of
record 1, so it files nothing once and goes again prepared: the head moves one generation, the
row's mark passes both counters, and the first record wrote the admission alone. -/
theorem retracted_then_next :
    let r1 := { typed 0 1 64 's' "cats" with does := .unwritten }
    let r2 := typed 0 2 65 '!' "cats!"
    let steps : List Step :=
      [.make r1, .make r2, .send 0 1 false true, .send 0 2 false true, .send 0 2 false true]
    (World.after .law (note true) (steps.take 3)).dep.commits = [[.adm 0]] ∧
      ((World.after .law (note true) (steps.take 4)).made.map (·.form)) = [.fresh, .prepared] ∧
      (World.after .law (note true) (steps.take 4)).dep.commits = [[.adm 0], []] ∧
      text (World.after .law (note true) steps).dep.store 1 = some "cat!" ∧
      watermark (World.after .law (note true) steps).dep.store 1 0 = some 3 := by
  decide

/-- **A backlog of three behind another writer files in four calls.** Writer 1 made three records offline while
writer 0 typed. The first is answered `stale` once, and it and every later record of its writer
in the field go prepared from then, each filed at its next send: four calls for three records,
and both writers' text stands. -/
theorem backlog_linear :
    let offline := [typed 1 1 70 'a' "cata", typed 1 2 71 'b' "catab", typed 1 3 72 'c' "catabc"]
    let s := after (note true) [typed 0 1 64 's' "cats"]
    ((World.after .law (note true) ([.make (typed 0 1 64 's' "cats"), .send 0 1 false true] ++
        offline.map .make ++ [.send 1 1 false true])).made.map (·.form)) =
        [.fresh, .prepared, .prepared, .prepared] ∧
      ((push .law (typed 1 1 70 'a' "cata")).ans s).1 = .stale ∧
      text (after s (offline.map fun c => { c with form := .prepared })) 1 = some "catsabc" ∧
      ((after s (offline.map fun c => { c with form := .prepared })).adm 1).length = 3 := by
  decide

/-- **A lost `stale` answer costs one call.** The same backlog, the first `stale` lost: its record
is still as made, so it goes again and hears `stale` once more, and then the whole backlog is
prepared. Five calls file the three records in order, one for each record, one for the answer
heard and one for the answer lost. -/
theorem backlog_lost :
    let offline := [typed 1 1 70 'a' "cata", typed 1 2 71 'b' "catab", typed 1 3 72 'c' "catabc"]
    let before := World.after .law (note true)
      ([.make (typed 0 1 64 's' "cats"), .send 0 1 false true] ++ offline.map .make)
    let steps : List Step :=
      [.send 1 1 false false, .send 1 1 false true, .send 1 1 false true, .send 1 2 false true,
        .send 1 3 false true]
    ((steps.take 1).foldl (World.step .law) before).made.map (·.form) =
        [.fresh, .fresh, .fresh, .fresh] ∧
      ((steps.take 2).foldl (World.step .law) before).made.map (·.form) =
        [.fresh, .prepared, .prepared, .prepared] ∧
      (((steps.take 4).foldl (World.step .law) before).dep.store.adm 1).length = 2 ∧
      ((steps.foldl (World.step .law) before).dep.store.adm 1).length = 3 ∧
      text (steps.foldl (World.step .law) before).dep.store 1 = some "catsabc" := by
  decide

/-- **Two writers type the same character.** The row holds writer 1's `cats`; writer 0's record
inserts its own `s`. Plain's patch of its whole argument `cats` would be dropped as unchanged;
here the handler is handed the merged `catss`, and both texts stand. -/
theorem same_character :
    let s := after (note true) [{ typed 1 1 64 's' "cats" with form := .prepared }]
    let A := typed 0 1 64 's' "cats"
    text s 1 = some "cats" ∧ ((push .law A).ans s).1 = .stale ∧
      text (after s [{ A with form := .prepared }]) 1 = some "catss" ∧
      changed s ((plain A).ans s).2 = [] := by
  decide

/-- **A row a plain mutation deleted.** The next push into it files its verdict and, the head
standing, starts the pass: a marker and a job no push reads, counted apart from its one write.
A refusal there starts the pass too. The pass deletes the head; a push after it writes its
admission alone. A push that read the head while the pass ran is run again once, finds none, and
starts no second pass. -/
theorem gone_row :
    let s := (Dep.take ⟨note true, []⟩ (do
      let _ ← row 1
      pure ((), [(.row 1, none)]))).1.store
    let A := typed 0 1 64 's' "cats"
    let B := typed 1 1 65 '!' "cat!"
    ((push .law A).ans s).1 = .filed ⟨.retracted, [.field 1]⟩ ∧
      (changed s ((push .law A).ans s).2).map (·.1) =
        [.adm 0, .pass 1 0 1 false, .pass 1 0 1 true] ∧
      ((push .law { A with does := .threw }).ans s).1 = .filed ⟨.refused, [.field 1]⟩ ∧
      (changed s ((push .law { A with does := .threw }).ans s).2).map (·.1) =
        [.adm 0, .pass 1 0 1 false, .pass 1 0 1 true] ∧
      (changed (after s [A]) ((collect 1 0 1 [] false).ans (after s [A])).2).map (·.1) =
        [.pass 1 0 1 false, .pass 1 0 1 true, .head 1] ∧
      (race (collect 1 0 1 [] false) ((fun x => ((), x.2)) <$> push .law B)
        (after s [A])).lost = [1] ∧
      (race (collect 1 0 1 [] false) ((fun x => ((), x.2)) <$> push .law B)
        (after s [A])).dep.commits.getLast? = some [.adm 1] := by
  decide

/-- **The argument is judged before the outcome** (review, round 1). Writer 1's record was made
on `cat` and the head holds `cats`: its handler was handed a value the field no longer renders.
Whatever the handler did with it, wrote, wrote back, left the field and tapped another row, or
threw, the push is answered `stale` and writes nothing. Round 1's order filed the retraction and
the tap. Sent again prepared, the handler is handed `cats!` and its record folds. -/
theorem argument_first :
    let B : Call := { typed 1 1 65 '!' "cat!" with does := .unwritten, taps := [(2, .add 1)] }
    ([Handler.wrote, .back, .unwritten, .threw].all fun d =>
        decide ((push .law { B with does := d }).ans base = (.stale, []))) = true ∧
      ((push .early B).ans base).1 = .filed ⟨.retracted, [.field 1]⟩ ∧
      (changed base ((push .early B).ans base).2).map (·.1) = [.adm 1, .row 2] ∧
      text (after base [{ B with form := .prepared, does := .wrote, taps := [] }]) 1 =
        some "cats!" := by
  decide

/-- The documents a push writes over without having read them. -/
def blind (s : Store) (c : Call) : List Doc :=
  let t := (push .law c).run s
  (t.answer.2.filter fun p => p.2.isSome && (s p.1).isSome && !t.reads.contains p.1).map (·.1)

def turns : List Call :=
  [typed 0 1 64 's' "cats", typed 1 1 65 '!' "cats!", typed 0 2 66 'x' "cats!x",
    typed 1 2 67 'y' "cats!xy"]

/-- **Two writers take a field from each other twice** (review, round 1; one name for a
field's life). After each fold one watermark is the head's and the other its writer's name. The
writer that takes the field back leaves its own name standing with the value the last takeover
gave it: writer 0's name holds 2 while the head holds 3 for it, and `watermark` reads the head.
Every takeover reads 5 documents and changes 4, the first and each after it, where a taker that
deleted its own name changed 5. No takeover writes over a document it did not read, a stale name
planted or not: the name it writes is the displaced writer's, which it read. -/
theorem takeover_twice :
    (List.range 4).map (fun k => marks (after (note false) (turns.take (k + 1)))) =
        [(some 2, none, none, none), (some 2, some 2, some (.name 2), none),
          (some 3, some 2, some (.name 2), some (.name 2)),
          (some 3, some 3, some (.name 3), some (.name 2))] := by
  decide

theorem takeover_cost :
    turns.zipIdx.map (fun p => cost (after (note false) (turns.take p.2)) p.1) =
      [(4, 3, 3, 1), (5, 4, 3, 1), (5, 4, 3, 1), (5, 4, 3, 1)] ∧
      (turns.drop 2).map (blind (after (note false) (turns.take 2))) = [[], []] ∧
      (turns.drop 3).map (blind ((after (note false) (turns.take 3)).set (.name 1 0)
        (some (.name 2)))) = [[]] := by
  decide +kernel

/-- A field's row deleted outside after the calls `cs`, and writer `w`'s next push into it, which
starts the pass. -/
def dead (cs : List Call) (c : Call) : Dep :=
  ((Dep.take ⟨after (note false) cs, []⟩ (do
    let _ ← row 1
    pure ((), [(.row 1, none)]))).1.take (push .law c)).1

/-- What stands of the note's field: its head, three writers' names, and a pass's marker and
job. -/
def stands (s : Store) (w n : Nat) : List Bool :=
  [s (.head 1), s (.name 1 0), s (.name 1 1), s (.name 1 2), s (.pass 1 w n false),
    s (.pass 1 w n true)].map (·.isSome)

/-- **A dead field's names are collected** (review, round 1; one name for a field's life).
Writers 0 and 1 took the field from each other, so both have a name, the last writer's stale;
the row is deleted outside, and a push starts the pass. Its step reads the field's range of
names, takes a page, and leaves its marker, its job and the head; the next ends the pass and
nothing stands, the last writer's own name gone with the rest. Round 1's step, handed an empty
answer, deleted the head and left both names with no job to find them. With three writers, the
last never displaced, two names stand and two steps collect them. -/
theorem names_collected :
    let two := dead (turns.take 3) (typed 0 3 68 'q' "cats!xq")
    let three := dead [typed 0 1 64 's' "cats", typed 1 1 65 '!' "cats!", typed 2 1 66 'z' "cats!z"]
      (typed 2 2 68 'q' "cats!zq")
    stands two.store 0 3 = [true, true, true, false, true, true] ∧
      stands (two.sweep [0, 1] 1 0 3).store 0 3 = [true, false, true, false, true, true] ∧
      stands ((two.sweep [0, 1] 1 0 3).sweep [0, 1] 1 0 3).store 0 3 =
        [false, false, false, false, false, false] ∧
      stands (two.take (collect 1 0 3 [] false)).1.store 0 3 =
        [false, true, true, false, false, false] ∧
      stands three.store 2 2 = [true, true, true, false, true, true] ∧
      stands (three.sweep [0, 1, 2] 1 2 2).store 2 2 = [true, false, true, false, true, true] ∧
      stands ((three.sweep [0, 1, 2] 1 2 2).sweep [0, 1, 2] 1 2 2).store 2 2 =
        [false, false, false, false, false, false] := by
  decide

/-- **A `stale` answer is its snapshot's** (review, round 1). A fresh send begins; the same
record commits prepared on another connection; the fresh attempt wrote nothing, so Convex never
checks it and it answers `stale`, where alone at that commit it would answer the receipt again.
Nothing is filed twice, and a device that hears `stale` for a record it already holds prepared
changes nothing. -/
theorem late_stale :
    let B := typed 1 1 65 '!' "cat!"
    let o := Occ.run ⟨base, []⟩ [push .law B, push .law { B with form := .prepared }]
      [.begin 0, .begin 1, .commit 1, .commit 0]
    o.lost = [] ∧ o.done.map (fun d => (d.1, d.2.ran.answer.1)) =
        [(1, .filed ⟨.applied, []⟩), (0, .stale)] ∧
      ((push .law B).ans o.dep.store).1 = .again ⟨.applied, []⟩ ∧
      o.dep.commits.length = 1 := by
  decide

/-- **The model's layout is one chunk** (review, round 1). A field is laid whole in its head's
first chunk, whatever its length, and no fold splits a chunk. So the counts here are those of
a text within one chunk and of a body that stays within its bound; the first edit of a long
unstarted note, a split, and every size in bytes are not counted by this model. -/
theorem laid_whole (g : Nat) (text : List Char) (last : Option (Writer × Nat)) :
    (lay g text last).route = [] ∧ (lay g text last).first = seed text :=
  ⟨rfl, rfl⟩

/-- A note in two chunks: `cat` in the head and `dog` in a body. -/
def long : Store
  | .row 1 => some (.row ⟨"catdog".toList, 0, []⟩)
  | .head 1 => some (.head { lay 0 "catdog".toList (some (0, 1)) with
      first := seed "cat".toList, route := [(100, 3)] })
  | .body 1 1 => some (.body [((100, 0), 'd'), ((116, 0), 'o'), ((132, 0), 'g')])
  | _ => none

/-- **The work, counted from the runs**: documents read, documents changed, isolates entered
and crossings. Plain Convex's patch is 1, 1, 1 and 0. -/
theorem costs :
    let key := typed 0 1 64 's' "cats"
    [ -- a keystroke, the field's first edit; and steady typing by the head's last writer
      cost (note false) key,
      cost (after (note false) [key, typed 0 2 65 '!' "cats!"]) (typed 0 3 66 '?' "cats!?"),
      -- the first fold after another writer's; and a keystroke in a body
      cost (note true (some (1, 5))) key,
      cost long { typed 0 1 140 's' "catdogs" with on := (0, "catdog".toList) },
      -- a handler that threw, left the field, or wrote the row's value back
      cost (note true) { key with does := .threw },
      cost (note true) { key with does := .unwritten },
      cost (note true) { key with does := .back },
      -- ops that are no work on the head; and a record with no op in the field
      cost (note true) { key with argument := "cat".toList, ops := [.del (99, 1)] },
      cost (note true) { key with argument := "cat".toList, ops := [], taps := [(2, .add 1)] },
      -- a claim the component refuses, thrown across the nested call
      cost (note true) { key with ops := [.ins (64, 9) 's'] },
      -- `stale`; prepared first; an answer again; a run at head, the field laid again
      cost (note true) (typed 0 1 64 's' "dogs"),
      cost (note true) { typed 0 1 64 's' "dogs" with form := .prepared },
      cost (after (note false) [key]) key,
      cost (note true) { typed 0 1 64 's' "dogs" with on := (7, []) } ] =
    [(4, 3, 3, 1), (4, 3, 3, 1), (5, 4, 3, 1), (5, 4, 3, 1), (4, 1, 3, 1), (4, 1, 3, 1),
      (4, 1, 3, 1), (4, 1, 3, 1), (4, 2, 3, 1), (6, 1, 4, 2), (4, 0, 3, 1), (7, 3, 4, 2),
      (3, 0, 3, 1), (4, 3, 3, 1)] := by
  decide

/-- **The same records where another writer is the field's last.** A record that does not fold
reads no name, so it costs what it costs the last writer: a throw, a field left or written back
4 and 1, a component's refusal 6 and 1, `stale` 4 and 0. One that folds reads the displaced
writer's name and writes it: prepared first 8 and 4, a run at head 5 and 4. -/
theorem costs_taken :
    let key := typed 0 1 64 's' "cats"
    let s := note true (some (1, 5))
    [ cost s { key with does := .threw },
      cost s { key with does := .unwritten },
      cost s { key with does := .back },
      cost s { key with ops := [.ins (64, 9) 's'] },
      cost s (typed 0 1 64 's' "dogs"),
      cost s { typed 0 1 64 's' "dogs" with form := .prepared },
      cost s { typed 0 1 64 's' "dogs" with on := (7, []) } ] =
    [(4, 1, 3, 1), (4, 1, 3, 1), (4, 1, 3, 1), (6, 1, 4, 2), (4, 0, 3, 1), (8, 4, 4, 2),
      (5, 4, 3, 1)] := by
  decide

/-! ## Every unit is decided -/

def Part.row : Part → RowId
  | .plain r => r
  | .field r => r

def Part.held : Part → Bool
  | .plain _ => false
  | .field _ => true

theorem mark_self (ms : List ((Bool × Writer) × Nat)) (u : Bool × Writer) (n : Nat) :
    (mark ms u n).lookup u = some n := by
  simp [mark]

theorem mark_other (ms : List ((Bool × Writer) × Nat)) (u u' : Bool × Writer) (n : Nat)
    (h : u ≠ u') : (mark ms u' n).lookup u = ms.lookup u := by
  have hb : (u == u') = false := by simpa using h
  simp only [mark, List.lookup_cons, hb]
  induction ms with
  | nil => rfl
  | cons m ms ih =>
    obtain ⟨k, b⟩ := m
    by_cases e : k = u'
    · subst e
      simp [List.lookup_cons, hb, ih]
    · by_cases e' : u = k
      · subst e'
        simp [e]
      · have hk : (u == k) = false := by simpa using e'
        simp [e, List.lookup_cons, hk, ih]

theorem leaves_plain (c : Call) (t : Option (List Char)) (r : RowId) (v : Row)
    (h : tapped c.taps r v.count ≠ v.count) :
    (c.leaves t r v).marks.lookup (false, c.writer) = some (c.counter + 1) := by
  by_cases ht : (if r = c.row then t.getD v.text else v.text) = v.text
  · simp only [Call.leaves, ite_eq_right h, ht, ↓reduceIte]
    exact mark_self ..
  · simp only [Call.leaves, ite_eq_right h, ht, ↓reduceIte]
    rw [mark_other _ _ _ _ (by simp)]
    exact mark_self ..

theorem leaves_field (c : Call) (text : List Char) (v : Row) (h : text ≠ v.text) :
    (c.leaves (some text) c.row v).marks.lookup (true, c.writer) = some (c.counter + 1) := by
  simp only [Call.leaves, Option.getD_some, ↓reduceIte, ite_eq_right h]
  exact mark_self ..

/-- **Every unit of a filed record is decided**: the receipt withdraws it, which the author's
verdict tells, or the transaction wrote its row with the unit's mark one past the record's
counter, which the row's landing carries. So an end that holds the verdict and landed the rows
shows no cell of the record that the deployment did not apply. -/
theorem units_decided (c : Call) (s : Store) (rc : Receipt)
    (h : ((push .law c).ans s).1 = .filed rc) (u : Part) (hu : u ∈ c.parts) :
    u ∈ rc.withdrawn ∨ ∃ v, (Doc.row u.row, some (Val.row v)) ∈ ((push .law c).ans s).2 ∧
      v.marks.lookup (u.held, c.writer) = some (c.counter + 1) := by
  have plainUnit : ∀ (t : Option (List Char)) (r : RowId),
      ((((rows c.rows).ans s).lookup r).all fun v => tapped c.taps r v.count == v.count) = false →
        ∃ v, (Doc.row r, some (Val.row v)) ∈ c.puts ((rows c.rows).ans s) t ∧
          v.marks.lookup (false, c.writer) = some (c.counter + 1) := by
    intro t r hf
    cases hl : ((rows c.rows).ans s).lookup r with
    | none => simp [hl] at hf
    | some w =>
      simp only [hl, Option.all_some, beq_eq_false_iff_ne, ne_eq] at hf
      exact ⟨_, List.mem_map.mpr ⟨(r, w), lookup_mem _ _ _ hl, rfl⟩, leaves_plain c t r w hf⟩
  generalize hx : (push .law c).ans s = x at h
  have sh := shape c s
  rw [hx] at sh
  cases sh with
  | quiet x q => exact absurd h (q rc)
  | refused ps hps =>
    simp only [file, Answer.filed.injEq] at h
    subst h
    exact .inl hu
  | still v hv ps hps =>
    simp only [still, file, Answer.filed.injEq] at h
    subst h
    by_cases hin : u ∈ c.withdrawn ((rows c.rows).ans s) none
    · exact .inl hin
    · right
      simp only [Call.withdrawn, List.mem_filter, hu, true_and, Bool.not_eq_true] at hin
      cases u with
      | plain r =>
        obtain ⟨w, hm, hk⟩ := plainUnit none r hin
        exact ⟨w, List.mem_cons_of_mem _ (List.mem_append_left _ hm), hk⟩
      | field r =>
        cases hl : ((rows c.rows).ans s).lookup r <;> simp [hl] at hin
  | moved v hv text w H rest hw ne last bodies =>
    simp only [moved, file, Answer.filed.injEq] at h
    subst h
    by_cases hin : u ∈ c.withdrawn ((rows c.rows).ans s) (some text)
    · exact .inl hin
    · right
      simp only [Call.withdrawn, List.mem_filter, hu, true_and, Bool.not_eq_true] at hin
      cases u with
      | plain r =>
        obtain ⟨w', hm, hk⟩ := plainUnit (some text) r hin
        exact ⟨w', List.mem_cons_of_mem _ (List.mem_append_left _ hm), hk⟩
      | field r =>
        have hr : r = c.row := by
          simp only [Call.parts, List.mem_append, List.mem_map, reduceCtorEq, and_false,
            exists_false, false_or] at hu
          split at hu
          · simp at hu
          · simpa using hu
        subst hr
        refine ⟨_, List.mem_cons_of_mem _ (List.mem_append_left _
          (List.mem_map.mpr ⟨(c.row, w), lookup_mem _ _ _ hw, rfl⟩)), ?_⟩
        exact leaves_field c text w ne

/-! ## Every small race, against plain -/

/-- Every act of a handler on the note with every plain write beside it: none, one to the
note's own row, one to another row. -/
def family (w : Writer) : List Call :=
  [Handler.wrote, .back, .unwritten, .threw].flatMap fun does =>
    [[], [(1, Tap.add 1)], [(2, Tap.add 1)]].map fun taps =>
      { typed w 1 (64 + w) 'x' "catx" with does, taps }

/-- The second of two overlapping pushes loses only where plain Convex's second loses, or where
plain's second wrote nothing, which Convex never checks, and plain's first wrote a row. -/
def asPlain (D : Design) (A B : Call) : Bool :=
  (race (push D A) (push D B) (note true)).lost.isEmpty ||
    !(race (plain A) (plain B) (note true)).lost.isEmpty ||
    ((changed (note true) ((plain B).ans (note true)).2).isEmpty &&
      !(changed (note true) ((plain A).ans (note true)).2).isEmpty)

/-- Every pair of the family, the first committing before the second: under the law a writer
loses only as plain's loses, or to a row another's run changed. The stopped fold core breaks it
in 32 of the 144 pairs, and main's fold of a retracted record in 32; a retraction told by the
writer's name, a verdict of the whole frame and round 1's order break none here, their faults
being what a peer is told (`unstarted_first`, `late_frame`, `reset_add`) and what a stale
argument files (`argument_first`). -/
theorem as_plain :
    ((family 0).all fun A => (family 1).all fun B => asPlain .law A B) = true ∧
      [Design.cut, .marked, .named, .whole, .early].map (fun D =>
        ((family 0).flatMap fun A => (family 1).filter fun B => !asPlain D A B).length) =
          [32, 32, 0, 0, 0] := by
  decide
end Embedded.Law
