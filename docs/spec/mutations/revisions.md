# Revisions

A refused write is never lost: it is recovered through revisions alone.

## Archive

A replay refused (`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`, `EMBEDDED_REPLAY_RECLAIMED`) or applied
as Head or `none` keeps on its device one revision per row it wrote (Head or `none`: per row whose
collaborative fields it wrote).

## AfterImage

That revision is the row's whole after-image: plain values, each collaborative value the write changed
as the device rendered it after the write, every other as held when archived.

## Named

A push names the collaborative fields its write changed, carrying none of their values: the device's
field store renders each at the write's record while it is pending.

## QueuedBase

A plain after-image is stored as its change against the row's queued base, the row's image in the
first push queued for it since the queue was last empty, kept once until it empties.

## Runtime

A push's runtime is held once among the partition's queued runtimes; only archiving, settling or
replaying a queued push rebuilds its images whole (the push lane names a row by id alone), so a
queued keystroke costs what it changed. A read of a queued push names its runtime whole.

## Outbox

A refused write no device row carries (an outbox replay: storage/outbox.md, Rejected) is
archived from its after-image alone.

## When

A refused, Head or `none` record is archived at its answer (`remote_settlement_write`); a Head'ed one
stays shown until the deployment's write lands; a merged one whose feed later brings a Head entry for
it is archived when that lands.

## Origin

A refused write's revision has origin `rejected`, its `mutationId`, and from the receipt, in the
settling transaction, `code` and `data`: the thrown `ConvexError` data, or `{ refusal: "limitExceeded"
}` when inadmissible.

## Sequenced

A record the sequencer refused (fields/merge.md, Failure) names its Head entry's failure, read from
the archiving feed entry; any other Head or `none` names no code or data.

## Mutation

A savepoint or displaced revision a device's mutation retained names that mutation on every replica.

## Denial

A refused write is never stored on the deployment: its revision stays on its device, under the
device's archive id, named by refused write and row (`refused_rev_id`, `archive:` and 32 hex digits),
never by content, so settlement, archive and a restore's replay name it alike.

## Content

Any other revision is named by its content: `revId` hashes table, row and values
(`revisionAddress`), ids the table types named by lineage id, so one state of a row is one revision
on every replica, and a `create` or `retain` of a held state is that revision.

## PerRevId

A replica holds one row per `revId` (`by_table_and_rowid_and_revid`), whichever copy came first.

## Derived

Each side derives the address from what it holds, the deployment never from a replay: a device
savepoint and the replay's are one revision whenever the run found the row as the device did.

## Made

The settlement names the revision the run made for each `create` and `retain` the replay carried; a
device copy the run did not make leaves in the settling transaction, the deployment's arriving by
pages.

## Replicas

A deployment revision replicates like a row: a page reading a row's revisions (`list`, `get`)
discloses each it returns and re-runs on every change to them.

## Restore

`restore` is a write of the calling replicated mutation: it marks the revision `active`, the previous
`retained`, and keeps the row as it stands as `displaced` when it differs (unless a retained revision
already holds it), so every restore is undoable.

## Status

Restoring a refused write's revision, held only by its device, changes no revision's status.

## Decided

A replay names the restore's decision before the refused revision it carries, and the deployment
decides it again from the row its run holds.

## Patch

A restore patches the value over the row, or deletes it: plain fields it lacks are cleared,
collaborative fields it lacks left, and each collaborative value it holds is the record's write,
diffed against `B`, merging with what landed since.

## Savepoint

A savepoint holds every field as a read renders it, an empty or unwritten collaborative field as its
empty value, and restores the same.

## Items

A list item or tree node dropped since is written back as a new item at its saved place under a fresh
`_id`; one still held is kept and moved.

## Bounded

A restore past 256 commands is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, writing nothing and
keeping its revision retained.

## Replayed

A refused write's replay carries its revision, so the deployment replays a restore of a write it never
held; an id in the value names the restoring replica's row on the device and the hosted row on replay.

## Once

The refused bytes are never offered again.

## History

A restore never reinstates history: the field's log keeps every entry that landed, and nothing a
revision carries is placed as a record of its own.

## Helpers

`revisions(table)` registers no function: its receiver's `create`, `get`, `list`, `restore` and
`remove` take the calling function's `ctx` first, so revisions are reached only inside the
application's own replicated functions, after their access checks.

## Kept

A revision is kept until the application `remove`s it; nothing collects one, the active one is never
removed, and a deleted row's are kept.
