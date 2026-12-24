# End

How a store instance ends under the core, and what follows.

## Sync

A failed durable sync, or a marker write its host refuses (storage/durability.md, Marker), ends the
instance, and later calls answer `EMBEDDED_STORE_ENDED`. A flush whose sync failed, and a commit
whose cut failed (storage/outbox.md, Withdrawn), wait for the reopened store's scan of the outbox
(Reopen), as Convex's client waits for its server to settle a mutation, and each answers by its own
frames, those the failed sync or cut left unsure: the frames laid past what the last sync or fence
made durable (storage/durability.md, Asked), as far as it was handed, or the cut's own. Where the
scan reads all of them whole, the flush answers done and the commit its run's own value; where it
reads the file they were laid in and none of them whole, each lost or rotted (storage/outbox.md,
Rot), `EMBEDDED_STORAGE`, none of them applied (errors/codes.yaml, Storage); and where it reads
some whole and passes others as rot or stops short of them, or reads another file, which a
compaction may have carried their calls into or out of (storage/outbox.md, Compact),
`EMBEDDED_COMMIT_INDETERMINATE`. A call answered before the failed sync is
never answered again. A commit whose write failed before any cut was tried, a reopen that fails, a
close that comes first, and a commit whose value carries its commit timestamp, which only its
landing names, answer `EMBEDDED_COMMIT_INDETERMINATE`: no failed cut names frames of the first, and
no store reads the others' (Watches).

## Reopen

The core then reopens the same path on every host: it stops the replication client, and the
device's peer endpoint where it stood open, asking it again behind that stop and carrying any other
state of it over (sync/peers.yaml, Connection; runtime/kernel.yaml, Listened), so no link outlives
the ended instance, nor any message held for its fence or its marker (storage/durability.md, Asked,
Marker), opens a new
instance with the same keys, and gives it what the host asked and has not withdrawn (the pack last
installed, never one it heard refused, jobs, token providers, replication options, watches, routed
once the pack installs), so the host serves on with no step of its own; an install the ended instance had not answered, its pack placing or its
schema's setup underway, is asked again under the host's call, so the reopened instance answers it
once; the reopened store decides whether the commit landed. A refused install leaves the pack that
served before it serving, installed again when the end left nothing serving, while the store stands
on the generation that pack was answered on (an emptied store on none); once the refused install's
cutover moved the store, the refusal stands and no pack serves, for none may migrate it back.

## Corrupt

A tag (storage/cipher.md, Tamper) or structure failure the engine raises at any time (a segment block a read or a merge
meets, an arena record, a replay the open refuses (Torn)), or a record of the store's own that its
codec refuses or that decodes to what its reader cannot take (storage/layout.md, Emptied), which the
step that read it ends, ends the instance as an unreadable store does at open:
that call answers `EMBEDDED_STORE_ENDED`, and the core's reopen deletes the store's files
first, its outbox kept and replayed (storage/outbox.md, Recovery); its unreadable bytes keep
nothing beyond what the outbox already holds, its local rows and `rejected` revisions restored
(storage/outbox.md, Kept, Restored). The calls in flight and those
taken after are carried to the reopened instance as an emptying reset carries them (sync/reset.md,
Carried), a scheduled job's run excepted; a mutation it deferred to the deployment, whose barrier the
unreadable store cannot name, waits until the reopened outbox places its kept forward and answers
as that forward does (mutations/online.yaml, Offline).
Once: damage met again in an instance whose open emptied the store refuses the next open
`EMBEDDED_STORE_ENDED`. The refusal lasts as long as the path is held: a launch that meets
damage again empties once more, since a refusal kept across launches would need an event to end it
and would leave a device with one bad write unusable. A call carried into a reopen that fails is
answered as a close answers it: `EMBEDDED_HOSTED_INDETERMINATE` once it left the device for the
deployment or while the outbox keeps it for the deployment, `EMBEDDED_COMMIT_INDETERMINATE` while
the outbox keeps it to run on the device, and `EMBEDDED_STORE_ENDED` when nothing kept it
(errors/codes.yaml, Store).

## Failed

A read the platform fails (an I/O error reading a segment block or an arena record,
a file OPFS or the file system refuses) is no damage: that call fails `EMBEDDED_STORAGE`
(errors/codes.yaml, Storage), nothing is emptied, cut or written in its place, the instance serves
on (a refused marker write is no read and ends it as a failed sync does, Sync), and the next call that needs those bytes reads them again, as the outbox leaves a range it
cannot read where it lies and goes on (storage/outbox.md, Damaged). Only bytes read whole that a tag,
a structure check or a store record's codec refuses are Corrupt: every decode of bytes the store wrote
(a document, a field's rows, a revision and its snapshot, an origin record, a kept room frame or
landing, a migration's marker) fails through the one decode of a store record, which ends the
instance (Corrupt). A decode of input the store is handed is no damage of the store and no storage
failure: that call fails with its boundary's code, writes nothing, and the instance serves on. A
host's argument or a run's or a commit's document answers `EMBEDDED_INVALID_ARGUMENT`
(errors/codes.yaml, Argument); a frame or row the deployment sent fails replication
`EMBEDDED_REPLICATION` (sync/link.yaml, Failed); a peer's frame is refused at its link
`EMBEDDED_PEER_REFUSED` (errors/codes.yaml, PeerRefused). Every external byte enters the store
only after the same codec and structure check its readers enforce, at the door it enters by
(deployment, peer); a stored structure that then fails a check is the store's own damage
(Corrupt). The outbox's own frames keep their handling (storage/outbox.md, Damaged).

A store step remembers the first failure the engine, arena or outbox hands it. Even if its work
catches the failure and returns success, each later keyspace commit in the step rolls back and
the step answers that first failure, whether or not it tried to commit. A nested step on the
same thread shares the latch until the outer step exits. The store's thread alone can borrow
it, including for a pinned snapshot. An end still ends the instance (Sync, Corrupt).

For work with no caller, its owner holds the first failed read with the input it owes
(storage/lifecycle.yaml, Owed). Only that input's landing or cancellation retires the debt.
A second failure of the same input ends the store with the first failure, however many turns
or other inputs intervened (runtime/kernel.yaml, Broken). A failure no reread can mend ends
the work at once. A step to be run again writes at most once, as its last fallible act.

## Torn

A store's log is a span of its outbox's batches (storage/outbox.md, Batch), which the outbox reads
up to its torn tail, passing rot, and cuts past (storage/outbox.md, Tail, Rot and Cut). The open
replays the batches from the first its manifest names, each the next sequence; one out of sequence,
a batch the store needs that the outbox no longer holds, or a replay rot may have taken a batch of
(storage/outbox.md, Rot), is corrupt (Corrupt), since the outbox was ordered before every manifest
naming the batches after it (storage/outbox.md, Recycled), and a torn tail the outbox cut held no
batch a sync had covered: a frame that fails with one that holds after it is rot, never a tail. A
store whose first manifest its open publishes never committed, and replays nothing.

## Watches

Restored watches publish on from the ended instance's commit sequence, and a held settlement waits for
their publications. A commit of the device's store held across a reopen answers as the reopened store
holds it: the reopen reads back every frame the log holds, an unfenced tail included, writes them again and
syncs them before it opens unless a clean close shut the file (storage/outbox.md, Rewritten), so a failed sync or a panic
loses none, and the commit answers as it was only once that sync made it durable. A corrupt end empties the store,
keeping only what the outbox holds, its calls and the items its commits kept (Corrupt). A held commit of the device's store whose push the outbox
replays (storage/outbox.md, Reconcile) answers as that replay settles: as the device answered it once
the deployment applies it, with the deployment's typed refusal once refused, and
`EMBEDDED_COMMIT_INDETERMINATE` (Unknown) where the deployment's outcome is not known here or the
instance closes first; one that queued no push answers as it was, for every row it wrote is a local
table's row or a revision whose item its frame carries, which the emptied store restores
(storage/outbox.md, Kept, Restored). A failed reopen, after which no watch publishes and no store decides
whether a commit landed, releases every held settlement, and every call waiting on a replay, with
`EMBEDDED_COMMIT_INDETERMINATE`; a call the deployment answered answers as it did.

## Stopped

A call arriving while the instance stops answers `EMBEDDED_STORE_ENDED`; a failed reopen ends the core
with the `ended` effect.

## Panic

A panic in a store job ends it the same way: that call answers `EMBEDDED_INVARIANT` naming the
panic, and nothing waits on the dead job.

## Unwind

Native artifacts unwind: the host library's core, the Node and Bun addon's among them
(runtime/addon.yaml, Hosted), catches a job's panic (`EmbeddedStore::step`) and serves on, and
one in the replication client ends it alone (`RemoteDriver::panicked`). A panic anywhere else in
the core is caught where the host entered it: the host library's pass fails its store
(runtime/host.yaml, Failed): its effects report `EMBEDDED_INVARIANT`, and every later call and
its close answer it until the store is opened again, as a trap abandons the browser module. A
Bonjour callback's panic is caught at its C boundary and raised again in the host library's pass
once the callback returned, which fails its store; a resolve thread's panic answers its lookup
failed, as a host it cannot find does. No panic ends the host's process.

## Trap

The browser module aborts: the call traps, the worker's `WasmInstance` answers in its place, never
entering the module again, and the store is abandoned.

## Turn

A host loop turn that throws (the exchange, or reading or performing what it released) ends the core
as a trap does (`Host.end`): waiting calls reject, open and later watches answer the failure
(`EMBEDDED_RUNTIME` unless it carries a code), the local connection reads `failed`, and a worker
abandons the store and fails its pages.

## Unknown

A call an instance's end leaves unanswered on its host (a throwing turn, a trap, a panic of the
host's thread, a reply the host cannot read or hand its application) answers as the end does, but a
mutation or a row write, which may have committed: `EMBEDDED_COMMIT_INDETERMINATE`, never a code a
retry reads as nothing done. A call the core never started is not left to its host: the turn a step
broke settles it refused `EMBEDDED_STORE_ENDED` before it replies its failure, a mutation too, for
nothing of it committed (runtime/kernel.yaml, Broken).

## Events

An instance ends only by an event (failed sync or refused marker write, corrupt bytes, panic or trap, a throwing turn,
another open's or a delete's take of its lease while it was suspended
(storage/owner.yaml, Suspended), its owner's close);
a slow store is waited for, and one that stops with no event hangs.
