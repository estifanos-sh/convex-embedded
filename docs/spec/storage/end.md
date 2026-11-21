# End

How a store instance ends under the core, and what follows.

## Sync

A failed durable sync ends the instance: that call answers `EMBEDDED_COMMIT_INDETERMINATE`, later
calls `EMBEDDED_STORE_ENDED`.

## Reopen

The core then reopens the same path on every host: it stops the replication client, opens a new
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
meets, an arena record, a log frame at open) ends the instance as an unreadable store does at open:
that call answers `EMBEDDED_STORE_ENDED`, and the core's reopen deletes the store's files
first, its outbox kept and replayed (storage/outbox.md, Recovery); its unreadable bytes keep
nothing else (storage/outbox.md, Kept). The calls in flight and those
taken after are carried to the reopened instance as an emptying reset carries them (sync/reset.md,
Carried), a scheduled job's run excepted.
Once: damage met again in an instance whose open emptied the store refuses the next open
`EMBEDDED_STORE_ENDED`. The refusal lasts as long as the path is held: a launch that meets
damage again empties once more, since a refusal kept across launches would need an event to end it
and would leave a device with one bad write unusable.

## Failed

A read the platform fails (an I/O error reading a segment block, an arena record or a log frame,
a file OPFS or the file system refuses) is no damage: that call fails `EMBEDDED_STORAGE`
(errors/codes.yaml, Storage), nothing is emptied, cut or written in its place, the instance serves
on, and the next call that needs those bytes reads them again, as the outbox leaves a range it
cannot read where it lies and goes on (storage/outbox.md, Damaged). Only bytes read whole that a tag
or a structure check refuses are Corrupt.

## Torn

Each log frame records the first frame no completed sync had covered when it was written, never one
past itself. A frame that fails where a frame after it records a sync that covered it is corrupt
(Corrupt); any other failed frame is a torn tail, cut with what follows. The frames after it are
those that follow it whole, each the next sequence, and each is read by its header alone, not its
tag: they are sealed under their run's salt, which the failed frame may be the one to carry
(storage/cipher.md, Nonce), so rot in that salt is corrupt, never a tail cut with every durable
frame of the run; and a frame written before the sync that made the failed one durable vouches for
nothing, so the ones after it are read on. A garbled length field or salt mark leaves no next frame
to find, so it reads as a torn tail, as does damage to a durable frame no frame after it vouches
for.

## Watches

Restored watches publish on from the ended instance's commit sequence, and a held settlement waits for
their publications. A commit of the device's store held across a reopen answers as the reopened store
holds it: the reopen reads back every frame the log holds, an unfenced tail included, so a failed
sync or a panic loses none, and the commit answers as it was. A corrupt end empties the store,
keeping only the outbox's calls (Corrupt). A held commit of the device's store whose push the outbox
replays (storage/outbox.md, Reconcile) answers as that replay settles: as the device answered it once
the deployment applies it, with the deployment's typed refusal once refused, and
`EMBEDDED_COMMIT_INDETERMINATE` (Unknown) where the deployment's outcome is not known here or the
instance closes first; any other, a row write or a commit that queued no push, answers
`EMBEDDED_COMMIT_INDETERMINATE`. A failed reopen, after which no watch publishes and no store decides
whether a commit landed, releases every held settlement, and every call waiting on a replay, with
`EMBEDDED_COMMIT_INDETERMINATE`; a call the deployment answered answers as it did.

## Stopping

A call arriving while the instance stops answers `EMBEDDED_STORE_ENDED`; a failed reopen ends the core
with the `ended` effect.

## Panic

A panic in a store job ends it the same way: that call answers `EMBEDDED_INVARIANT` naming the
panic, and nothing waits on the dead job.

## Unwind

Native artifacts unwind: the Node addon's and host library's core catch a job's panic
(`EmbeddedStore::job`) and serve on, and one in the replication client ends it alone
(`RemoteDriver::panicked`).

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
retry reads as nothing done.

## Events

An instance ends only by an event (failed sync, corrupt bytes, panic or trap, a throwing turn,
another open's or a delete's take of its lease while it was suspended
(storage/owner.yaml, Suspended), its owner's close);
a slow store is waited for, and one that stops with no event hangs.
