import Embedded.Flat
import Embedded.Framed

/-!
# The frames against the log, on the trees that broke earlier models

`Embedded.Framed` and `Embedded.Flat` import nothing of each other; this file puts one tree to both.
Each case is a tree a model of these frames once got wrong, with what it should come to written out.
`lake exe search` puts every small tree to both the same way. What both could get wrong together,
`measured` holds to: what whole pushes spent on the bench deployment.
-/

namespace Embedded.Framed

def Metric.kind : Metric → Flat.Kind
  | .documentsRead => .read
  | .bytesRead => .bytes
  | .documentsWritten => .write
  | .filesWritten => .file
  | .functionsScheduled => .job
  | .databaseQueries => .range

def Metric.of : Flat.Kind → Metric
  | .read => .documentsRead
  | .bytes => .bytesRead
  | .write => .documentsWritten
  | .file => .filesWritten
  | .job => .functionsScheduled
  | .range => .databaseQueries

def Amount.flat (a : Amount) : List (Flat.Kind × Nat) :=
  (Metric.all.map fun m => (m.kind, a m)).filter (·.2 != 0)

def Op.flat : Op → Flat.Step
  | .spend all job => .spend (all.map Amount.flat) job
  | .scan x => .scan ⟨x.index, x.low, x.high⟩
  | .get row => .get row
  | .insert row pre filed => .insert row pre filed
  | .name row => .name row
  | .sit m => .sit m
  | .fence row => .fence row
  | .place row field value => .field row field value false
  | .hold row field value => .field row field value true
  | .patch row => .patch row

def Fate.flat : Fate → Flat.Fate
  | .start => .barred
  | .sound => .sound
  | .value => .big
  | .carried => .heavy
  | .invalid => .invalid

def Tree.flat : Tree → Flat.Tree
  | .done => .done
  | .throw => .throw
  | .lost => .lost
  | .op o caught rest => .step o.flat caught rest.flat
  | .call c body rest => .call {
      handed := Metric.all.filterMap fun m => (c.handed m).map (m.kind, ·)
      module := c.module
      load := c.load.flat
      context := c.context.flat
      answer := c.crossing.flat
      fate := c.fate.flat
      caught := c.caught } body.flat rest.flat

/-- What a record came to: what it spent of each metric, what its push then owes of each, what the
application asked, and how it ended. A run that is lost is the deployment's whole, and spends nothing
here. -/
abbrev Verdict := List Nat × List Nat × List Nat × Flat.End

/-- The verdict of the frames. -/
def Tree.design (convex : Metric → Option Nat) (t : Tree) : Verdict :=
  let e := run convex t
  let owed := Metric.all.map fun m => e.state.reserved m - e.state.released m
  let ended (e' : Flat.End) := (Metric.all.map (e.state.spent.with e.state.read), owed,
    Metric.all.map (e.state.asked.with e.state.scanned), e')
  match e.outcome with
  | .lost => ([], [], [], .lost)
  | .answered => ended .answered
  | _ => ended .threw

/-- The verdict of the log. -/
def Tree.reference (convex : Metric → Option Nat) (t : Tree) : Verdict :=
  match Flat.run (fun k => convex (.of k)) t.flat with
  | (_, _, _, .lost) => ([], [], [], .lost)
  | verdict => verdict

/-- Acts none of whose refusals the handler catches. -/
def acts (os : List Op) (rest : Tree) : Tree := os.foldr (.op · false) rest

/-- A call its caller catches. -/
def caught (body rest : Tree) (fate : Fate := .sound) (crossing : Amount := nothing) : Tree :=
  .call { fate, crossing } body rest

/-- Calls one after another that each hold a row, patch it and throw. -/
def thrown (n : Nat) : Tree := many n {} (acts [.hold 1 1 1, .patch 1] .throw) .done

def oneJob : Amount
  | .functionsScheduled => 1
  | _ => 0

def oneFile : Amount
  | .filesWritten => 1
  | _ => 0

/-- A caught call handed one read. -/
def oneOnly (body : Tree) : Tree :=
  .call { handed := upto .documentsRead 1 } body .done

/-- Ranges of one index: two keys apart, one past both, and one over the first two. -/
def low : Op := .scan ⟨3, 1, 1⟩
def high : Op := .scan ⟨3, 3, 3⟩
def far : Op := .scan ⟨3, 7, 7⟩
def over : Op := .scan ⟨3, 0, 5⟩

structure Case where
  tree : Tree
  convex : Metric → Option Nat := fun _ => none
  /-- Documents read, bytes read, documents written, files written, functions scheduled. -/
  spent : List Nat
  owed : List Nat := [0, 0, 0, 0, 0]
  ending : Flat.End := .answered

def Case.right (c : Case) : Bool :=
  let (spent, owed, asked, ending) := c.tree.design c.convex
  (spent.take 5, owed.take 5, ending) == (c.spent, c.owed, c.ending) &&
    c.tree.reference c.convex == (spent, owed, asked, ending)

/-- How a call ends, and what that keeps. -/
def endings : List Case := [
  /- A row inserted, then a value past Convex's bound: nothing was seated, and nothing stays. -/
  { tree := caught (acts [.insert 1 1 false] .done) .done (fate := .value), spent := [0, 0, 0, 0, 0] },
  /- The same, its answer refused past a limit: nothing stays but the read that was refused. -/
  { tree := caught (acts [.insert 1 1 false] .done) .done (crossing := oneRead 5)
    convex := upto .documentsRead 2
    spent := [1, 5, 0, 0, 0] },
  /- A row held, then a value past Convex's bound: read for its hold and never seated. -/
  { tree := caught (acts [.hold 1 1 1] .done) .done (fate := .value), spent := [1, 1, 0, 0, 0] },
  /- A row held, then its answer refused past a limit: seated, and the refused read counts. -/
  { tree := caught (acts [.hold 1 1 1] .done) .done (crossing := oneRead 5)
    convex := upto .documentsRead 6
    spent := [3, 7, 0, 0, 0] },
  /- It carried more than a call may: the run is lost, whatever its caller catches. -/
  { tree := caught .done .done (fate := .carried), spent := [], owed := [], ending := .lost },
  /- Its validator refused what it answered: its write stays, and what its push owes. -/
  { tree := caught (acts [.insert 1 1 false] .done) .done (fate := .invalid)
    spent := [0, 0, 1, 0, 0]
    owed := [2, 2, 2, 0, 0] },
  /- Two reads caught under a limit of one: the record does not answer. -/
  { tree := caught (acts [.spend [oneRead 1, oneRead 2]] .done) .done
    convex := upto .documentsRead 1
    spent := [2, 3, 0, 0, 0]
    ending := .threw }]

/-- What a throw drops of what was reserved. -/
def reservations : List Case := [
  /- One held row, and calls that hold it, patch it and throw: two reads each, and no more owed for
  nine than for one. -/
  { tree := acts [.hold 1 1 1] (thrown 1), spent := [3, 3, 1, 0, 0], owed := [3, 18, 6, 0, 1] },
  { tree := acts [.hold 1 1 1] (thrown 9), spent := [19, 19, 1, 0, 0], owed := [3, 18, 6, 0, 1] },
  /- A held row's patch refused as it writes: the record is pure as before, and its push reads no row. -/
  { tree := acts [.hold 1 1 1] (.op (.patch 1) true .done)
    convex := upto .documentsWritten 6
    spent := [1, 1, 1, 0, 0]
    owed := [2, 17, 6, 0, 1]
    ending := .threw }]

/-- What a function has in memory, and what it then reads again. -/
def memories : List Case := [
  { tree := caught (acts [.get 1, .get 1] .throw) .done, spent := [1, 1, 0, 0, 0] },
  { tree := caught (acts [.patch 1, .get 1] .done) .done
    spent := [2, 2, 1, 0, 0]
    owed := [1, 1, 0, 0, 0] },
  /- A row read, a call that patches it, and the row again: read again where the call answered, and
  not where it threw. -/
  { tree := caught (acts [.get 1] (caught (acts [.patch 1] .done) (acts [.get 1] .done))) .done
    spent := [4, 4, 1, 0, 0]
    owed := [1, 1, 0, 0, 0] },
  { tree := caught (acts [.get 1] (caught (acts [.patch 1] .throw) (acts [.get 1] .done))) .done
    spent := [3, 3, 0, 0, 0] },
  /- A write of the component's own tables between two reads of a row. -/
  { tree := caught (acts [.get 1, .spend [oneRead 9, oneWrite], .get 1] .done) .done
    spent := [2, 10, 1, 0, 0] }]

/-- Which rows are seated, and how often. -/
def seats : List Case := [
  /- A field held at another value and then at its own. -/
  { tree := caught (acts [.hold 1 1 1, .hold 1 1 0] .done) .done
    spent := [1, 1, 0, 0, 0]
    owed := [4, 19, 6, 0, 1] },
  /- Two rows held with room for one patch: the second is tried, counts and is refused. -/
  { tree := acts [.hold 1 1 1, .hold 2 1 1] (caught .done .done)
    convex := upto .documentsWritten 11
    spent := [2, 3, 2, 0, 0]
    owed := [5, 36, 10, 0, 1]
    ending := .threw },
  /- And with room for neither: the second is not tried. -/
  { tree := acts [.hold 1 1 1, .hold 2 1 1] (caught .done .done)
    convex := upto .documentsWritten 10
    spent := [1, 1, 1, 0, 0]
    owed := [5, 36, 10, 0, 1]
    ending := .threw },
  /- A seat refused is tried once, for one call after it as for nine. -/
  { tree := acts [.hold 1 1 1] (many 1 {} .done .done)
    convex := upto .documentsWritten 6
    spent := [1, 1, 1, 0, 0]
    owed := [2, 17, 6, 0, 1]
    ending := .threw },
  { tree := acts [.hold 1 1 1] (many 9 {} .done .done)
    convex := upto .documentsWritten 6
    spent := [1, 1, 1, 0, 0]
    owed := [2, 17, 6, 0, 1]
    ending := .threw }]

/-- Each metric held to its own limit, one charge at a time. -/
def metrics : List Case := [
  { tree := acts [.spend [oneRead 1]] .done
    convex := upto .functionsScheduled 0
    spent := [1, 1, 0, 0, 0] },
  { tree := acts [.spend [oneJob]] .done
    convex := upto .functionsScheduled 0
    spent := [0, 0, 0, 0, 0]
    ending := .threw },
  /- A file, whose upload row the push reads, one read that fits and one that does not, under a limit of two. The second is
  spent, so once the call threw its caller has no read left. -/
  { tree := caught (acts [.spend [oneFile, oneRead 1, oneRead 2]] .done) (acts [.get 7] .done)
    convex := upto .documentsRead 2
    spent := [3, 10, 0, 0, 0]
    ending := .threw },
  /- A call past the one read it was handed, which it caught, inserts a row, and it answers: its write
  stays. One that then holds the row asks for a read of it, and throws. -/
  { tree := oneOnly (.op (.spend [oneRead 1, oneRead 2]) true (acts [.insert 10 1 false] .done))
    spent := [2, 3, 1, 0, 0]
    owed := [2, 11, 2, 0, 0] },
  { tree := oneOnly (.op (.spend [oneRead 1, oneRead 2]) true
      (acts [.insert 10 1 false, .hold 10 1 1] .done))
    spent := [2, 3, 0, 0, 0] },
  /- An index read for no row, past Convex's own ranges: refused, though it spends nothing else. -/
  { tree := acts [low] .done, convex := upto .databaseQueries 0, spent := [0, 0, 0, 0, 0]
    ending := .threw },
  /- The same, read again past what a call was handed, its first refusal caught. -/
  { tree := .call { handed := upto .databaseQueries 0 } (.op low true (acts [low, .insert 1 1 false]
      .done)) .done
    spent := [0, 0, 0, 0, 0] },
  /- A row the record has on its snapshot is no range the transaction read; one a nested call reads
  is. -/
  { tree := acts [.hold 1 1 1] .done, convex := upto .databaseQueries 0, spent := [0, 0, 0, 0, 0]
    owed := [2, 17, 6, 0, 1] },
  { tree := caught (acts [.hold 1 1 1] .done) .done, convex := upto .databaseQueries 0
    spent := [1, 1, 0, 0, 0]
    ending := .threw }]

/-- What a call takes to start: a load and a context of one read each, neither the application's. -/
def loads (handed : Metric → Option Nat) : Tree :=
  .call { handed, load := oneRead 5, context := oneRead 6 } .done .done

/-- Both are asked for before either is spent. -/
def starts : List Case := [
  { tree := loads fun _ => none, convex := upto .documentsRead 1, spent := [0, 0, 0, 0, 0] },
  { tree := loads fun _ => none, convex := upto .documentsRead 2, spent := [2, 11, 0, 0, 0] },
  { tree := loads (upto .documentsRead 0), spent := [2, 11, 0, 0, 0] },
  { tree := loads (upto .documentsRead 1), spent := [2, 11, 0, 0, 0] }]

/-- What the push owes, and from when. -/
def debts : List Case := [
  /- A pure record appends to its row's log and reads no row. -/
  { tree := acts [.hold 1 1 1] .done
    convex := upto .documentsRead 2
    spent := [0, 0, 0, 0, 0]
    owed := [2, 17, 6, 0, 1] },
  /- One that schedules settles its row, whichever came first; so does one of two rows, each. -/
  { tree := acts [.hold 1 1 1, .spend [oneJob]] .done
    spent := [0, 0, 0, 0, 1]
    owed := [3, 18, 6, 0, 1] },
  { tree := acts [.spend [oneJob], .hold 1 1 1] .done
    spent := [0, 0, 0, 0, 1]
    owed := [3, 18, 6, 0, 1] },
  { tree := acts [.hold 1 1 1, .hold 2 1 1] .done
    spent := [0, 0, 0, 0, 0]
    owed := [5, 36, 10, 0, 1] },
  /- An insert owes its lineage, and its row's read again only where a nested call made it. -/
  { tree := acts [.insert 10 1 false] .done, spent := [0, 0, 1, 0, 0], owed := [1, 1, 2, 0, 0] },
  { tree := caught (acts [.insert 10 1 false] .done) .done
    spent := [0, 0, 1, 0, 0]
    owed := [2, 11, 2, 0, 0] },
  /- Two fields held of a row it inserted owe no log: the row is read and written once more. -/
  { tree := acts [.insert 10 1 false, .hold 10 1 1, .hold 10 2 1] .done
    spent := [0, 0, 1, 0, 0]
    owed := [2, 11, 3, 0, 0] },
  /- An insert into a table a collaborative field may name files a row more, each of them, whichever
  of a writer's inserts was the first under its prefix. -/
  { tree := acts [.insert 10 1 true, .insert 11 1 true, .insert 12 1 true] .done
    spent := [0, 0, 3, 0, 0]
    owed := [1, 1, 7, 0, 0] },
  { tree := acts [.insert 10 1 true, .insert 11 1 true, .insert 12 1 true] .done
    convex := upto .documentsWritten 9
    spent := [0, 0, 3, 0, 0]
    owed := [1, 1, 5, 0, 0]
    ending := .threw },
  { tree := acts [.insert 10 1 true, .insert 11 1 false, .insert 12 1 true] .done
    spent := [0, 0, 3, 0, 0]
    owed := [1, 1, 6, 0, 0] },
  { tree := acts [.insert 10 1 false, .insert 11 1 true, .insert 12 1 false] .done
    spent := [0, 0, 3, 0, 0]
    owed := [1, 1, 5, 0, 0] },
  /- A held value set back to what the row holds owes no write of it, so the read it owed is there
  to spend: at once, set anew and back, and not while another field of the row differs. -/
  { tree := acts [.insert 10 1 false, .hold 10 1 1, .hold 10 1 0, .get 1] .done
    convex := upto .documentsRead 2
    spent := [1, 1, 1, 0, 0]
    owed := [1, 1, 2, 0, 0] },
  { tree := acts [.insert 10 1 false, .hold 10 1 1, .hold 10 1 0, .hold 10 1 2] .done
    spent := [0, 0, 1, 0, 0]
    owed := [2, 11, 3, 0, 0] },
  { tree := acts [.insert 10 1 false, .hold 10 1 1, .hold 10 2 1, .hold 10 1 0, .get 1] .done
    convex := upto .documentsRead 2
    spent := [1, 1, 1, 0, 0]
    owed := [2, 11, 3, 0, 0]
    ending := .threw },
  { tree := acts [.insert 10 1 false, .hold 10 1 1, .hold 10 2 1, .hold 10 1 0, .hold 10 2 0] .done
    spent := [0, 0, 1, 0, 0]
    owed := [1, 1, 2, 0, 0] },
  /- What a seat before a call wrote is then what the row holds. -/
  { tree := acts [.insert 10 1 false, .hold 10 1 1]
      (caught .done (acts [.hold 10 1 0, .hold 10 1 1] .done))
    spent := [1, 10, 2, 0, 0]
    owed := [1, 1, 2, 0, 0] },
  /- Past a seat refused, here another row's, nothing waits, so nothing is cancelled. -/
  { tree := acts [.insert 10 1 false, .hold 1 1 1, .hold 10 1 1]
      (caught .done (acts [.hold 10 1 0] .done))
    convex := upto .documentsRead 5
    spent := [1, 1, 1, 0, 0]
    owed := [5, 29, 9, 0, 1]
    ending := .threw },
  /- And nothing, once a seat before a call wrote them. -/
  { tree := acts [.insert 10 1 false, .hold 10 1 1, .hold 10 2 1] (caught .done .done)
    spent := [1, 10, 2, 0, 0]
    owed := [1, 1, 2, 0, 0] },
  /- A row a nested call wrote is read again after the handler, but not where the record read it. -/
  { tree := caught (acts [.patch 1] .done) (acts [.get 1] .done), spent := [3, 3, 1, 0, 0] },
  /- A placed field's bytes, a stored file's upload row and a fence's collection. -/
  { tree := acts [.place 1 1 1] .done, spent := [0, 0, 0, 0, 0], owed := [6, 17, 4, 0, 1] },
  { tree := acts [.place 1 1 1] .done
    convex := upto .bytesRead 16
    spent := [0, 0, 0, 0, 0]
    ending := .threw },
  { tree := acts [.spend [oneFile]] .done, spent := [0, 0, 0, 1, 0], owed := [1, 2, 0, 0, 0] },
  { tree := acts [.fence 1, .fence 2] .done, spent := [0, 0, 0, 0, 0], owed := [0, 0, 3, 0, 1] },
  /- A read refused where, under no limit, the run is lost after it. -/
  { tree := acts [.get 1] .lost, spent := [], owed := [], ending := .lost },
  { tree := acts [.get 1] .lost
    convex := upto .documentsRead 0
    spent := [1, 1, 0, 0, 0]
    ending := .threw }]

theorem right :
    (endings ++ reservations ++ memories ++ seats ++ metrics ++ starts ++ debts).all Case.right =
      true := by decide

/-- A call handed `amount` more of a metric on a local plain Convex backend
(`convex-local-backend` `precompiled-2026-12-21`), which caught each refusal: what it used of the
metric then, by its own `getTransactionMetrics`; and which of its acts, and calls of its own, by
their place, were refused. -/
structure Plain where
  acts : List (Op ⊕ Call × List Op)
  metric : Metric
  amount : Nat
  used : Nat
  refused : List Nat

/-- The acts one after another, each caught, but for the one at `bare`. -/
def Plain.body (bare : Nat) : Nat → List (Op ⊕ Call × List Op) → Tree
  | _, [] => .done
  | n, .inl o :: rest => .op o (n != bare) (body bare (n + 1) rest)
  | n, .inr (c, inside) :: rest =>
    .call { c with caught := n != bare } (Framed.acts inside .done) (body bare (n + 1) rest)

/-- The frames refuse what plain Convex refused, for an act not caught there ends the call; count
what it counted, caught; and answer. What Embedded spends to start each call
and answer it is not seen. -/
def Plain.right (p : Plain) : Bool :=
  let start : State := { State.first with own := { nested := true } }
  let from_ := start.asked.with start.scanned
  let limits := Limits.within ⟨fun _ => none, fun _ => none⟩ { handed := upto p.metric p.amount } from_
  let within (bare : Nat) : End :=
    framed limits [] start (Plain.body bare 0 (p.acts.map fun
        | .inl o => .inl o
        | .inr (c, inside) => .inr ({ c with load := oneRead 8, context := (oneRead 9).and oneWrite
                                             crossing := (oneRead 7).and oneWrite }, inside)))
  let caught := within p.acts.length
  caught.outcome == .answered && caught.state.asked.with caught.state.scanned p.metric == from_ p.metric + p.used &&
    (List.range p.acts.length).all fun n =>
      ((within n).outcome != .answered) == p.refused.contains n

/-- A call of the same module, of another the transaction had not loaded, and what each does. -/
def own (os : List Op) : Op ⊕ Call × List Op := .inr ({}, os)
def other (os : List Op) : Op ⊕ Call × List Op := .inr ({ module := 1 }, os)
def scheduled : Op ⊕ Call × List Op := .inl (.spend [oneJob])

def wrote : Op ⊕ Call × List Op := .inl (.insert 10 1 false)
/-- A call handed one index range, which reads one and patches a row. -/
def oneRange : Op ⊕ Call × List Op :=
  .inr ({ handed := upto .databaseQueries 1 }, [low, .patch 1])

def spanned : List (Op ⊕ Call × List Op) := [low, high, far, over, far, low].map .inl
def mingled : List (Op ⊕ Call × List Op) :=
  [low, high, .get 1, .spend [oneJob], .get 1, over].map .inl

def plain : List Plain := [
  /- A row read twice: two documents and one index range, each counted where it is refused. -/
  ⟨[.inl (.get 1), .inl (.get 1)], .documentsRead, 2, 2, []⟩,
  ⟨[.inl (.get 1), .inl (.get 1)], .documentsRead, 1, 2, [1]⟩,
  ⟨[.inl (.get 1), .inl (.get 1)], .databaseQueries, 1, 1, []⟩,
  ⟨[.inl (.get 1), .inl (.get 1)], .databaseQueries, 0, 1, [0, 1]⟩,
  /- A row patched, whole or in a collaborative field: read, then written. -/
  ⟨[.inl (.patch 1)], .documentsRead, 1, 1, []⟩,
  ⟨[.inl (.patch 1)], .documentsRead, 0, 1, [0]⟩,
  ⟨[.inl (.patch 1)], .documentsWritten, 1, 1, []⟩,
  ⟨[.inl (.patch 1)], .documentsWritten, 0, 1, [0]⟩,
  ⟨[.inl (.patch 1)], .databaseQueries, 0, 1, [0]⟩,
  ⟨[.inl (.hold 1 1 1)], .documentsRead, 1, 1, []⟩,
  ⟨[.inl (.hold 1 1 1)], .documentsRead, 0, 1, [0]⟩,
  ⟨[.inl (.hold 1 1 1)], .documentsWritten, 1, 1, []⟩,
  ⟨[.inl (.place 1 1 1)], .documentsWritten, 0, 1, [0]⟩,
  ⟨[.inl (.get 1), .inl (.patch 1)], .documentsRead, 2, 2, []⟩,
  ⟨[.inl (.get 1), .inl (.patch 1)], .documentsRead, 1, 2, [1]⟩,
  ⟨[.inl (.get 1), .inl (.hold 1 1 1)], .documentsRead, 1, 2, [1]⟩,
  /- Rows inserted. -/
  ⟨[wrote, .inl (.insert 11 1 false)], .documentsWritten, 2, 2, []⟩,
  ⟨[wrote, .inl (.insert 11 1 false)], .documentsWritten, 1, 2, [1]⟩,
  /- A row the transaction inserted is read and patched at no index range, by whoever inserted it or a
  call of it. -/
  ⟨[wrote, .inl (.get 10)], .databaseQueries, 0, 0, []⟩,
  ⟨[wrote, .inl (.get 10)], .documentsRead, 1, 1, []⟩,
  ⟨[wrote, .inl (.patch 10)], .databaseQueries, 0, 0, []⟩,
  ⟨[wrote, .inl (.patch 10)], .documentsRead, 1, 1, []⟩,
  ⟨[wrote, .inl (.hold 10 1 1)], .databaseQueries, 0, 0, []⟩,
  ⟨[wrote, .inl (.hold 10 1 1)], .documentsRead, 1, 1, []⟩,
  ⟨[wrote, own [.get 10]], .databaseQueries, 0, 0, []⟩,
  ⟨[wrote, own [.patch 10]], .databaseQueries, 0, 0, []⟩,
  /- A row a value names is not read, so the read asked for next is a range. -/
  ⟨[.inl (.name 1), .inl (.get 1)], .databaseQueries, 1, 1, []⟩,
  ⟨[.inl (.name 1), .inl (.get 1)], .databaseQueries, 0, 1, [1]⟩,
  /- A schedule is checked before it is counted, and reads its function's module every time, refused
  or not. -/
  ⟨[scheduled], .functionsScheduled, 1, 1, []⟩,
  ⟨[scheduled], .functionsScheduled, 0, 0, [0]⟩,
  ⟨[scheduled, scheduled, own [], wrote], .functionsScheduled, 1, 1, [1]⟩,
  ⟨[scheduled, scheduled, own [], wrote], .databaseQueries, 1, 1, []⟩,
  ⟨[scheduled, scheduled, own [], wrote], .databaseQueries, 0, 1, [0, 1, 2]⟩,
  ⟨[scheduled, scheduled, own [], wrote], .documentsWritten, 0, 1, [3]⟩,
  /- Its function's module is loaded where the caller is of it, or a call or a schedule read it. -/
  ⟨[.inl (.spend [oneJob] 0)], .databaseQueries, 0, 0, []⟩,
  ⟨[scheduled, .inl (.spend [oneJob] 1)], .databaseQueries, 2, 2, []⟩,
  ⟨[scheduled, .inl (.spend [oneJob] 1)], .databaseQueries, 1, 2, [1]⟩,
  ⟨[other [], .inl (.spend [oneJob] 1)], .databaseQueries, 1, 1, []⟩,
  ⟨[other [], .inl (.spend [oneJob] 1)], .databaseQueries, 0, 1, [0, 1]⟩,
  ⟨[.inl (.spend [oneJob] 1), other []], .databaseQueries, 1, 1, []⟩,
  ⟨[.inl (.spend [oneJob] 1), other []], .databaseQueries, 0, 1, [0, 1]⟩,
  /- A nested call: its module's first load is one index range, and what it does counts for both. -/
  ⟨[own [], own []], .databaseQueries, 0, 0, []⟩,
  ⟨[other [], own []], .databaseQueries, 1, 1, []⟩,
  ⟨[other [], own []], .databaseQueries, 0, 1, [0, 1]⟩,
  ⟨[own [.get 1]], .databaseQueries, 0, 1, [0]⟩,
  ⟨[own [.get 1]], .documentsRead, 1, 1, []⟩,
  ⟨[own [.get 1]], .documentsRead, 0, 1, [0]⟩,
  ⟨[other [.get 2]], .databaseQueries, 2, 2, []⟩,
  ⟨[other [.get 2]], .databaseQueries, 1, 2, [0]⟩,
  /- A write refused within one goes with its throw. -/
  ⟨[own [.insert 10 1 false]], .documentsWritten, 1, 1, []⟩,
  ⟨[own [.insert 10 1 false]], .documentsWritten, 0, 0, [0]⟩,
  /- Past the documents read, a call starts, an insert lands and an index is read for no row. -/
  ⟨[.inl (.get 1), .inl (.get 1), own [], .inl (low)], .documentsRead, 1, 2, [1]⟩,
  ⟨[.inl (.get 1), .inl (.get 1), own [], .inl (low)], .databaseQueries, 1, 2, [3]⟩,
  ⟨[wrote, own [], .inl (.insert 11 1 false), own []], .documentsWritten, 1, 2, [2]⟩,
  /- A call handed more than its caller has left is held to that. -/
  ⟨[.inl (.get 1), .inr ({ handed := upto .databaseQueries 9 }, [low, .get 2]),
      own [], wrote], .databaseQueries, 3, 3, []⟩,
  ⟨[.inl (.get 1), .inr ({ handed := upto .databaseQueries 9 }, [low, .get 2]),
      own [], wrote], .databaseQueries, 2, 3, [1, 2]⟩,
  /- A row its caller read is no new index range to a call that patches it. -/
  ⟨[.inl (.get 1), oneRange], .databaseQueries, 2, 2, []⟩,
  ⟨[.inl (.get 1), oneRange], .databaseQueries, 1, 2, [1]⟩,
  ⟨[oneRange], .databaseQueries, 2, 2, [0]⟩,
  /- An index read for no row, and again: it adds none, and is refused again. -/
  ⟨[.inl low, .inl low], .databaseQueries, 1, 1, []⟩,
  ⟨[.inl low, .inl low], .databaseQueries, 0, 1, [0, 1]⟩,
  /- A range over two others leaves one, and room for another. -/
  ⟨[.inl low, .inl high, .inl over, .inl far], .databaseQueries, 2, 2, []⟩,
  ⟨[.inl low, .inl high, .inl over, .inl far], .databaseQueries, 1, 2, [1, 3]⟩,
  ⟨spanned, .databaseQueries, 3, 2, []⟩,
  ⟨spanned, .databaseQueries, 2, 2, [2]⟩,
  ⟨spanned, .databaseQueries, 1, 2, [1, 2, 3, 4, 5]⟩,
  ⟨mingled, .databaseQueries, 4, 3, []⟩,
  ⟨mingled, .databaseQueries, 3, 3, [3, 4]⟩,
  ⟨mingled, .databaseQueries, 2, 3, [2, 3, 4, 5]⟩,
  ⟨mingled, .functionsScheduled, 0, 0, [3]⟩]

theorem plainly : plain.all Plain.right = true := by decide

/-- A caught call that reads two ranges and throws keeps both: measured of the same backend, its
caller, handed 3 ranges, reads one more and, handed 2, does not; and one over the two leaves room. -/
theorem kept :
    let caller (amount : Nat) (after : List Op) := ((run fun _ => none)
      (.call { handed := upto .databaseQueries amount, caught := false }
        (caught (acts [low, high] .throw) (acts after .done)) .done)).outcome
    caller 3 [far] = .answered ∧ caller 2 [far] = .threw .body ∧
      caller 2 [over, far] = .answered := by decide

/-- A whole push on the bench deployment (`core brimmed answer`, `nests`): the documents it read and
wrote past what the push of an empty record does. -/
structure Push where
  tree : Tree
  read : Nat
  wrote : Nat

/-- What a frame holds back past what a push was seen to read, on purpose: for a field's log and view
its declared documents, which a device does not see are absent, and for an insert's prefix one, which
a record before it may have filed. -/
def State.declared (s : State) : Nat :=
  let born := s.facts.list.filterMap fun | .born row => some row | _ => none
  (s.facts.list.filter fun
    | .chunked | .prefix _ => true
    | .field row _ => !born.contains row
    | _ => false).length

/-- Its reads are foreseen exactly but for those, and its writes at least. -/
def Push.foreseen (p : Push) : Bool :=
  let e := run (fun _ => none) p.tree
  e.state.total .documentsRead == p.read + e.state.declared &&
    decide (p.wrote ≤ e.state.total .documentsWritten)

def inserted : List Op := [.insert 10 1 false, .hold 10 1 1]

def measured : List Push := [
  { tree := acts [.hold 1 1 1] .done, read := 0, wrote := 1 },
  { tree := acts [.hold 1 1 1, .spend [oneJob]] .done, read := 1, wrote := 3 },
  { tree := acts [.hold 1 1 1, .hold 2 1 1] .done, read := 2, wrote := 6 },
  { tree := acts [.hold 1 1 1] (caught .done .done), read := 2, wrote := 4 },
  { tree := acts [.hold 1 1 1] (caught (acts [.hold 1 1 2] .done) .done), read := 5, wrote := 5 },
  { tree := caught (acts [.hold 1 1 1] .done) .done, read := 4, wrote := 4 },
  { tree := caught (acts [.hold 1 1 1, .hold 2 1 1] .done) .done, read := 8, wrote := 8 },
  { tree := caught (acts [.hold 1 1 1] .throw) (acts [.hold 1 1 2] .done), read := 2, wrote := 3 },
  { tree := caught (acts [.patch 1] .done) .done, read := 3, wrote := 1 },
  { tree := caught (acts [.patch 1] .done) (acts [.patch 1] .done), read := 4, wrote := 2 },
  { tree := caught (acts [.patch 1] .done) (caught (acts [.patch 2] .done) .done)
    read := 6
    wrote := 2 },
  { tree := acts inserted .done, read := 1, wrote := 3 },
  { tree := caught (acts inserted .done) .done, read := 2, wrote := 3 },
  { tree := caught (acts inserted .done) (acts [.hold 1 1 1] .done), read := 3, wrote := 6 },
  { tree := acts [.hold 1 1 1] (caught (acts inserted .done) .done), read := 4, wrote := 7 },
  { tree := acts [.insert 10 1 true, .insert 11 1 true, .insert 12 1 true] .done
    read := 0
    wrote := 9 },
  { tree := acts [.insert 10 1 true, .insert 11 1 false, .insert 12 1 true] .done
    read := 0
    wrote := 8 },
  { tree := acts (inserted ++ [.hold 10 1 0]) .done, read := 0, wrote := 2 },
  { tree := acts (inserted ++ [.hold 10 2 1, .hold 10 1 0]) .done, read := 1, wrote := 3 }]

theorem seen_spent : measured.all Push.foreseen = true := by decide

/-- What runs cost that earlier counts missed: an act of N charges, N rows touched before N empty
calls, and N such calls past a refused seat. Each grows as N does. -/
theorem counted :
    let cost (t : Tree) := cost { handed := fun _ => none, convex := fun _ => none } [] .first t
    let held (n : Nat) := oneOnly (acts [.hold 1 1 1] (many n {} .done .done))
    let touched (n : Nat) := acts ((List.range n).map .get) (many n {} .done .done)
    [1, 10, 20].map (fun n => cost (acts [.spend (.replicate n (oneRead 1))] .done)) = [2, 11, 21] ∧
      [1, 10, 20].map (fun n => cost (touched n)) = [13, 130, 260] ∧
      [1, 10, 20].map (fun n => cost (held n)) = [71, 170, 280] := by decide

end Embedded.Framed
