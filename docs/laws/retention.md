# Retention and recovery

A collaborative field is sequenced: a push decides each record and queues it
(`queue`, beside the immutable `records` row), and one driver action, started by a push's wake (one
a call: its first record to queue a write schedules it for every record the call commits) and
running under a term (`Driver`, `component/sequenced/driver.ts`), places every field's queue in
batches: a query lists every queue at once (a snapshot read that meets no push, skipping the `by_field` index from field to field and reading one document for each id it hands out, so a hot field's backlog neither fills it nor hides another field), each field with
records and no batch running starts one, and each batch is one transaction that places its records
at the head, each merged on its writer's branch, writes one immutable log page, the field's own
state and its head row once for the batch, and deletes the replica records below a release point
its records carried (`storage/component/records.md`, Release). The driver stops only by clearing its row under its
term, then lists once more, and resumes for a record queued before its stop; a record queued after
it wakes a fresh driver. Its batches call the search handles its wake was handed ("Search",
Handles): a wake whose handles are not the running term's starts the next term, and a term a batch
of which is refused `EMBEDDED_DEFINITION` stops at once, for the next push's wake or the next
device call that hands the component handles (`revive`). Each list carries the driver row's term,
and a term that lists a newer one starts no batch: it ends once the batches it already started do,
so at most one term starts batches. A wake reads the driver's row and job and no queue, so it meets
no push. A batch that fails otherwise (its optimistic concurrency retries lost, Convex's time
limit, a version of its text refused) fails its field alone: the field runs again half as large,
and every other field's batches go on. A batch of one record that fails is that record's own
failure, the event that decides it, with no count and no clock, unless it lost its optimistic
concurrency retries: contention is no failure of the record's, which never refuses a valid write
(Principle 5). The record's own failure refuses it (`sequencer.reject`), placed as a Head of its
Head writer that writes nothing ("Fields", Refusal), which carries the batch's error and its
device archives as a `rejected` revision naming it, and the field's chain goes on past it, so a
record that cannot be placed costs at most one failed batch per halving of `sequencerBatch` and
one refusal. A record that lost to contention, and one whose refusal itself fails, rests: it stays
queued and holds its field, which the term lists nothing at or after (so no later record of the
field is placed ahead of it), while every other field goes on; the next term a wake starts tries
it again. A push's first read-ahead reads on its snapshot, so a batch meets a push
only by moving a floor past the oldest version a record's `B` stands on, or under a later read-ahead
segment or `ahead`, which read in the push's transaction what the call's own records wrote.
The bounds the driver and its answers keep are declared protocol bounds (`LIMITS`:
`sequencerBatch`, `sequencerRelay`, `snapshotPages`, `snapshotBytes`);
everything else is metered against Convex's own limits (`Meter`).

Each batch writes its field's version, once for the batch: the pages its placements changed, as
new rows of their positions at its seq, one `versions` row, one log page, the head row, a
`placements` row for each record it placed, and one retirement entry (another for each further
8,192 rows) naming the page rows (and a text's `ids` rows) the version replaced; nothing
written is changed again, so a later push reads its `B` from documents a batch only adds to past
its head. A text's batch places on its order and view (`component/sequenced/place.ts`), any other
kind's on its v2 `Field` opened whole (`composite.ts`, `Kinds.write`), a hosted write the same in its
own transaction. A field's floor stands on a version: the newest at or below the lowest of its
pins, its open snapshots' seqs, its queued records' `needs` (the oldest seq a placement reads) and
its head, and it never moves down. The transaction that moves it deletes every version below that
one (`Retention.settle`), as many as its meter allows, the floor standing on the oldest left when
it cannot take them all, so a `B` read below the floor reads the floor's state; the field keeps
that version and everything past it, so canonical state at every seq from the floor up is built.
A field's floor is a row of its
own (`floors`), which only a batch and the floor pass write: the pass (`sequencer.floor`) runs on an
event that may let the floor move with no batch to move it (a pin released, a hold closed, a hosted
write) and writes nothing while a record of the field is queued, so no hosted write or push meets
the floor. A batch reads the queue only below where the pins and holds let its floor go, since a
pinned replica's records need nothing below its pin, so a push of one meets no batch's floor read.
A field's collection below a floor runs in metered slices of its own (`sequencer.collect`,
`component/sequenced/sweeps.ts`), one sweep a field at a time: a floor move starts one unless one
owns the field (its `sweeps` row, standing from its scheduling through its last slice), and the
last slice reads the floor again and carries on below one moved since. A slice reads no head, pin
or queue: the rows the retirement entries at or below the floor's version name, then those
entries, the versions below it, the log pages and `placements` through it, the spaces replaced
fold cursors left (`foldSpaces`, with their pages), and the fold cursors standing below the floor.
A row a version replaced is read
by no version from that one on, so collection never takes a row a retained version reads.

Inside a text, a list or a tree, collection is a causal event (`component/sequenced/drops.ts`,
`sequence/v2/collect.ts`). When a batch moves the floor, every writer's overrides, marks and
own runs (`Order::own`, "Conflicts", Positions) at or below it expire, and a tombstone whose delete
and `named` watermark the floor has passed is dropped by an entry of the deployment's writer that
carries the ordinal of the commit it rides with and applies after that commit's records ("Fields"),
which takes it out of every view at that ordinal on, on every replica, as many runs as the batch's log page has room for, the rest in
a later batch. In a text, no queued record may name it (`queueNames`: an insert's left origin and a range's
ends, one row each beside the record's queue row and gone with it when it is placed, so a batch reads
only the names of the runs it would drop); in a list or a tree, its
delete or retraction stands at or below the oldest `needs` of the field's queued records. A record
standing past the drop passes over it: it is absent from that record ("Conflicts", Positions). A dropped run's bytes
are purged once the floor has reached its drop's ordinal (a commit earlier than a drop at a seq of
its own would allow, and no later: a record based at that ordinal already reads the run absent) and
passed its `named` watermark (the newest seq a
placement made it readable at as an origin, or as a tombstone in the gap an insertion point
opens), and, at a text's head, once its drop stands at or below the lowest floor of the text's
standing overrides, unless an override carries or names it: the items it parents take its place under its
parent, and no origin naming it is rewritten. A head keeps the least seq a run of its text stands
dropped at (`heads.droppedAt`), set by a drop and recomputed by each purge walk that finishes, and a
batch whose floor is below it walks for no purge, so the walks over a drain of dropped runs cost
what the runs cost, not what they cost again at each floor the drain passes through; a floor that
moves again walks the tombstones again, which the order's summaries pass over unless they are due
(a position cannot stand for the walk: an insert shifts it and a tombstone behind it comes due as the
floor moves). A device applies drops from its feed and purges on
its own events, once no pending record of its own stands below; when either side purges changes
no result.

A deleted row's fields are collected whole (`detached`, `component/sequenced/detached.ts`): each
field its row's deletion detached is deleted by a pass of its own, its head first, so every path
that finds a field by its head reads it as gone from the first slice, then its floor and sweep,
log, `placements`, versions, standing tracks, fold cursors and their spaces, id index, retirement
entries and pages, rendered rope, and its hosted writer's admission row. A searched text's
versions go first, while the head names where they are, through the handles of the call that
scheduled the slice ("Search", Hosted versions, Handles, Adoption):
every settlement its row owes runs, by its job or adopted once its job ended, and every version its
remaining marks name is deleted with the marks. Such a field's pass begins when the job of the
settlement its deletion owes, if any, has ended, which wakes it, so the two never run at once; it
waits, with nothing scheduled, while another settlement's job may still run, marking that
settlement waited, and its `retire`, which reads it, wakes the pass when it ends, settled or on a
stale view that leaves the settlement to the pass. A search mark holds nothing back
otherwise: a version's deleter deletes its mark with it, so marks are the versions standing, and
no floor or sweep collects them. Each
slice is one mutation, bounded by its meter, that schedules the next with `ctx.scheduler`; nothing
collects them from a caller. The pass never runs while a pin or a snapshot hold of the field
stands or a record of it waits in the queue: it waits, with nothing scheduled, for the event that
ends the last of them (a pin released, a hold closed, a batch placed), never for time. A revision
holds its row's values, never a field's documents, and a restore writes them over a row that
stands, which a deleted row does not, so no revision holds a deleted row's fields back, and every
revision of the row is kept ("Settlement and durability", Retention). The row's lineage
(`insertions`, `mints`) is kept, so no later row claims it.

A replica pins each field its device holds (`pins`, `component/sequenced/pins.ts`): every push
carries, for each field whose pin the deployment holds otherwise, the lowest floor among the
device's unresolved records of the field (a record's floor, of any kind, is the lowest of its base
and the floors of its writer's records pending when it was authored, which its `B` folds) and the
lowest floor a queued mutation's read of it folds (its envelope's `bases`: the lowest pin of the
field's pending records when it ran, held until the mutation is answered, whether or not those
records resolved on the device since), or the seq it holds the field at when it has none, so no
record the device may still push, offline or behind a slow push, stands below it. The pins are a table of their own that only the replica's
pushes write, and a batch reads them only below where its floor would move, so no push meets a
batch. A pin moves only up, and only by an event, never by
time: its device raises it once the feed's `kept` (the oldest seq the field keeps but for pins)
passes it, a field leaving the device releases it, and every pin of a replica that will never push
again goes with it: one a push of whose writer is answered `reclaimed` or `acked`, and one its device retired
(a cleared store), whose removal (`rows.remove`) the device sends from the store's record of the
replicas it left, kept until the deployment takes it, so a retired replica's pins never hold a
floor. A first pin shows the capability a page or feed handed the device, so a replica pins only
what was disclosed to it; a push takes up as many pins as half of what it has left holds and
answers each, in order: taken, or a first pin refused for its capability (`EMBEDDED_INVALID_ARGUMENT`
with its `CAPABILITY_CODES` refusal), which pins nothing; the device carries the rest again. A push that answers a record merged or Head'ed also pins, in the record's own transaction, each field its answer's `follow` names at the seq the record's write stands on, where the replica holds no pin of it, and the device keeps that pin as taken with the answer (`Pins.follow`): a field the same push's later record detached (its row deleted) keeps the record's entry until the device reads it and resolves the record, since no first pin could show a capability before the answer handed one. The
device keeps only the pins the deployment took, in its store (`FieldPins`), so a reopened replica
raises or releases a pin of a field it no longer holds, and no pin stays behind its replica; a
replica the store takes on (a clear, a partition move) holds none of another's and pins every field
it holds. A refused first pin is held nowhere: as a refused feed read does, its device reads the
pages that disclose the field again and pins it once one discloses it under another capability. A
pin covers the branch a later `B` loads: each of the device's pending records holds it at its
floor, the lowest of its own base and the floors of the records pending when it was authored, which
its `B` places at those floors (the device's `floor`, the deployment's `Folds.resume`), so no
record a pending record's `B` folds falls below the pin. An offline replica so holds the floor where
it left it: the field keeps every version, page and log entry written past its pin until it
returns. A `B` reads its writer's own records from their rows, kept while a record its device may
still send names them, never the other writers' entries between them, and a batch places a
writer's consecutive records on one branch, replaying the log past the branch's floor once. A
branch never loads below the floor: a writer's entry standing on an older base, or a record whose
pin was released or never landed, stands on the floor's state, so a device naming its pending
records wrongly changes only its own outcome, never what the sequencer can place. A snapshot hold
(`snapshots`) pins its version's rows, and is ended by an event, never a timer: its device's
`close`, its next `open`, a reset, or its replica's retirement, which releases its holds with its
pins (`sequencer.unpin`, a slice at a time).

The device holds one lineage per field (`crates/storage/src/fields`): its canonical version, the
shared tree its feed builds with its replica's own unexpired overrides and marks, verified per answer
page (each op's expected ids, then the root); and its own pending records, each its resolved edits
on its base and the records before it, folded on into the overlay a handler reads, which the
store keeps as its pages while records are pending ("Read cost"). A
field of every kind is stored as one checkpoint of its canonical version (its pages and tops, under
the field's generation, `paged.rs`) and the steps past it (`[FieldSteps]`, `fields/steps.rs`): each
answer page's entries as they changed the canonical version (another writer's ops by id, an own
record or Head with the placing and mint it was placed with) and the pin its expiry and purge ran
at, which an open replays on the checkpoint. A new checkpoint is written once the steps since the
last weigh as much as it wrote, so an answer page stores what its entries changed, never the pages
they dirty, and an open replays at most one checkpoint's weight. It installs a snapshot page by
page under the field's next generation and swaps it in once the root checks, carrying its pending
records over (the ones the open holds leave, the rest fold on the snapshot as authored, each at its
own floor); a snapshot's switch or a reclaim writes a checkpoint. A pending record's after-image is
rendered only when an archive asks for it, from the checkpoint its version stood on and the steps
through that version, one replay serving every record authored on it; that checkpoint's pages and
steps stay until no such record names it. Before a step a lazy after-image cannot stand across (a
record that leaves, a reclaim renaming ids, a snapshot replacing the pages), every pending record
the step does not resolve keeps the after-image its device showed, or that it showed none (its
fold no longer holds), so no record names a checkpoint the step reclaims.

A revision restore is a write, never a reinstated history: a revision holds values, a restore
patches them over the row as the restoring mutation's record, and the field's log keeps every
entry that ever landed. Nothing a revision carries is placed as a record of its own.

A replica restored from an older copy of its store can push below its reclaimed sequence; that push
is refused as `EMBEDDED_REPLAY_RECLAIMED`, and the replica settles those records as rejected, takes
a fresh `replicaId`, and pushes the rest. The copy's pushes reach admission because the copy's
Convex session is its own: a store's files hold no session, so a reopened copy never sends a push
under a request id its original sent, which the deployment would answer with the original's
outcome without running it (`sync/hosted.md`, Unwritten). Precisely (`driver/dispatch.rs` `reclaim`,
`store/fields.rs` `fields_rotate`), each record the copy holds unresolved under the old writer ends
one way, and none is lost or pushed twice:

- At or below the counter the deployment settled the replica through (`readyThrough`), a record
  is sent under the old writer until it is answered: a receipt when the copy pushed it as this store
  holds it (its true outcome, settled as any answer), and otherwise `reclaimed`, or `acked` once
  its receipt retired, both `EMBEDDED_REPLAY_RECLAIMED`: settled rejected, its write archived as a
  `rejected` revision, never sent again. The counter is marked on the replica in the store
  (`reclaimed`), so a restart before the rotation still takes it.
- Past it, a record the batch carried is answered `out-of-order` and is not settled; one the batch
  did not carry is held. Once none at or below the counter is unanswered and no record a push
  answered awaits its entries (only the writer that pushed it takes them as its own), the store
  takes a fresh replica in one transaction (`Replica::rotate`): a fresh id under the root it keeps
  (`ReplicaRecord`), the writer that id derives, and every unresolved record moved to it, its clocks
  kept, each id it minted renamed to the fresh writer's in the record and in its fields' pending
  state, and held for the next batch. The device keeps counting its records where it was; the wire
  counts the fresh writer's from 0 (`Replica.base`, the counter of its first record, which a push,
  a snapshot's `pending` and `held`, and a feed's entries of the writer are translated by). A
  moved record whose renamed ids resolve otherwise on its `B` on the deployment settles Head: the
  deployment's run of its handler stands and its after-image is archived.
- The fresh writer takes the old one's frame, and no run moves. A field's reclaims are a map from
  each retired writer to the writer holding its frame now (`Aliases`, `sequence/v2/aliases.ts`,
  `crates/sequence/src/v2/aliases.rs`), resolved as each pair is added, so a chain of reclaims is
  one lookup; every own-run test reads a run's author through it, and a version's tops carry it, so
  every version and snapshot past the head that took it holds it. On the device a reclaim reaches
  the containers the field holds, not a list item or a tree's sibling list waiting in its
  directory entries (which holds no override or mark): each text and list an item holds is
  restored reading its authors through the reclaims of the list holding the item
  (`Field::aliased`), and each sibling list through those its tree's root list holds, so the cost stays the overrides, marks
  and pairs, and the item reads its authors as one restored before the reclaim does. The retired
  writer's overrides and marks become the fresh writer's. The device adds its pair in the
  rotation's transaction to
  each field holding a record the rotation moves (a field holding none keeps no override or mark of
  the retired writer, its pin there being the seq it holds); the deployment adds it to a field's
  head at the first batch placing a record
  of the fresh writer, and to every `B` of it, from the writers its root pushed as before
  (`ancestry`, filed by each writer's first admitted push). A reclaim costs its overrides, marks and
  pairs, never the order.
- The replica it left is retired: the rows lane opens every page again under the fresh one and asks
  the deployment to remove the old one's pages and pins (`rows.remove`); the deployment
  already releases its pins at the reclaimed answer (`sequencer.unpin`). The store holds no pin of the fresh replica (`FieldPins`
  cleared), so the push lane pins every field it holds again.

Until the answer, the device cannot tell its own record from the copy's under the same writer and
counter, so a feed page holding an entry of the replica's writer for a record its push has not
answered waits unread (`Fed::Wait`), and a snapshot whose `pending` would name one is not opened,
until the push answers it; the push lane sends meanwhile, whatever records await their entries.
Two live copies of one store each rotate on their first reclaimed answer.

A replica's pages are collected in metered slices: a page's stale generations (`rows.prune`) and a
retired epoch or replica's pages (`Collection`, through the pages' own indexes), each page's
members forgotten with it.

A rotation of the wire contract collects every table above at once (`sync/reset.md`, Cleared): the
reset's slices delete every field's state, every replica's pins, holds, pages and admission and
every pass's marker, a meter at a time, heads first, and no pass, push or read runs on what they
leave until the last slice stamps the state current. It waits for nothing: no pin, hold or queued
record outlives the contract that wrote it, since no device of that contract is admitted once the
release lands.

## Scheduled jobs

A scheduled job that succeeded, failed or was canceled stays in the store for exactly as long as
Convex keeps it (`SCHEDULED_JOB_RETENTION`, one week, counted from the time it finished:
`completed_ts` there, the job's `updated_time` here), then is deleted with its id mapping. Until
then `ctx.db.system.get("_scheduled_functions", id)` and `ctx.db.system.query("_scheduled_functions")`
show it with its state, as Convex's do; after, the get answers `null` and the query lists no such
job, as Convex's do once its garbage collector has run. A pending or running job is never expired.

The expiry is a deadline in the queue the scheduled-job wake already serves, not a clock of its
own (`Step::Idle { wake }` names the earlier of the next job's run time and the earliest expiry,
and the host's one timer arms it). Each finished job is one entry of a queue ordered by its
expiry (`SchedulesByExpiry`), written when it finishes and deleted with it, so the earliest
deadline is the queue's front and no scan reads a finished job. A core turn that finds the deadline
reached, or a store that opens past it, deletes the expired jobs in batches of 100 (Convex's
`SCHEDULED_JOB_GARBAGE_COLLECTION_BATCH_SIZE`), a commit to a batch, until none is left. A
job's cost is O(log n), and the store holds the live jobs and those within the window, no more
(scale gate `job churn`).
