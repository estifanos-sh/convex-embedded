# Durability

A power cut keeps each file's synced bytes plus any subset of later writes; these hold, reopened, after
a cut at any file operation.

## Fence

A write is durable once `flush` or `close` returns, a lifecycle edge's fence (Edges) or a
migration's FULL cutover commit: a fence syncs
the log, which is the outbox's current file (storage/outbox.md, Batch) (`F_FULLFSYNC` on Apple,
flushing the device cache), and only orders every other file it covers (a cleaned arena), so it
flushes the device's cache once.

## Commit

A commit returns once its frame is written to the log's file, which keeps it past any end of the
process (storage/opfs.md, Written), and syncs nothing: a power cut keeps it once a fence returned
(Fence). Each host's sync is its own: `flush()` of the sync access handle on OPFS, `F_FULLFSYNC` on
Apple, `fdatasync` on Android and Linux. One fence syncs once however many commits it covers, at
the edges (Edges), a `flush` or `close`, and a sequencer batch of answers (sync/push.yaml,
Durable); a migration's cutover commits FULL, each synced before it returns. Nothing is sent before a fence holds it (Marker), and every open that writes does so under a fresh
writer (sync/reclaim.yaml, Fresh), so a store restored from a backup, which may lack records the
original sent, mints none at their counters: the deployment's record of one the store no longer
holds is adopted as any admitted write, none is refused, and none runs twice.

## Marker

Every open of a store that writes takes a fresh writer, drawn in the commit that mints the open's
first record (sync/reclaim.yaml, Fresh); an open that mints nothing draws none. So a store reopened
after a cut, restored from a backup or copied mints no record at the counter of one it sent before,
and no room frame at a turn of a chain another end holds (sync/peers.yaml, Forked), with no marker
to keep. Each send burst, the pushes and frames (a carried batch's and room frames among them) that
one turn of the replication driver sends from what was committed when the turn began, follows one
fence that syncs them and the writer they go under, so a cut takes back nothing sent and no room
frame waits for an edge: one fence a burst however many records and frames it sends, none in a turn
that sends nothing, and one more before a call that names a retired writer sealed
(sync/reclaim.yaml, Sealed). A record on the wire at an edge stays queued and goes in the next
burst. Every host's edge reaches the core as one path, a `flush` (the browser's hidden page and
departing worker, Android's and React Native's background, an application's own `flush()`), or
iOS's suspension, the store's letting its lease go, which fences first.

## Edges

Each host fences once on every lifecycle edge after which its process may be frozen or ended with no
close: a browser page that turns hidden, and its leader's worker as it departs (`pagehide`,
`freeze`), in the task it closes the store's files; iOS `didEnterBackground`, as long as the system
lets it run, and `willTerminate`, before it returns; Android's UI hidden (`TRIM_MEMORY_UI_HIDDEN`,
the process's `ON_STOP`); React Native's `AppState` `background`. On iOS the fence is the store's letting its lease go, which fences it first, at the background edge or at the expiry of the background time its host holds for it, whichever comes first (storage/owner.yaml, Suspended). Node and Bun have no such edge: an
open client's thread holds its process, which ends by its close, a fence, or a kill, which keeps every
written frame. The edge is the event; nothing is timed.

## Barrier

Maintenance syncs only to order writes (`F_BARRIERFSYNC` on Apple): a cut may lose its latest fold or
merge, never a commit a fence returned.

## Leader

A browser leader's fence is visible to the origin's peers once written and is no durability point:
only in-browser peers read it, and a power cut ends them, so it syncs nothing.

## Atomicity

Every image holds a prefix of committed transactions, each whole, and takes later work.

## Savepoint

A savepoint marks a point in an open transaction that a unit of its work is taken back to alone:
what the unit staged (its writes, deletions and range deletions, and the outbox frames and name
ordinals beside them) is undone, the work staged before it stands, and the transaction goes on; a
savepoint released keeps the unit's work, for the transaction's one commit. Opening one costs
nothing; one opened over an empty transaction takes back by emptying it, so the writes staged under
it note nothing; under any other, a write notes its key in an undo log the transaction keeps until
its commit. Taking a savepoint back costs what its unit staged, so a unit refused costs only its
own work and no other unit's.

## Cached

What the store holds in memory of a transaction's work, its held fields among it (their records,
views and landings, and the refilings, refusals and fallen rows the replication driver takes),
moves only with that transaction's commit: a transaction, or a savepoint of it, taken back takes
back what it moved there, and each held field it touched is read again from the store as the
rollback leaves it, at its next touch. The store outlives the driver: a commit of the driver's that
fails ends it, and the next driver resumes its held state from the store as it holds it, so none
reads what a rolled-back commit moved. No failure is retried in the driver: the lease is held
through every turn (storage/owner.yaml, Suspended), so no store failure in a turn passes on its
own. What a committed transition settled, and the commits that showed the views it moved, reach the
host with its turn whatever fails after it, carried to the tick its host observes. So a commit that
fails leaves memory as the store holds it, and its work, run again by the next driver, runs as if
it never ran: a refused record is still held, and kept as a `rejected` revision when its refusal
runs again, and no change a flush wrote is lost with the flush.

## Order

A log precedes the manifest naming the next, a segment (synced when finished) the manifest naming it,
and a manifest the deletion of the files it retires.

## Ownership

A fold or merge owns its output until a manifest names it: a failed step, close or discard retires it
unless its publish may have landed (`Indeterminate`); an open deletes unnamed segments.

## Names

A file's name is ordered before its first byte, and the store's directory before its own name: creating
a file, or the directory, syncs the directory that holds it (`F_BARRIERFSYNC` on Apple, which orders
and does not flush; the next fence's full sync makes it durable). A file found at open owes that sync
to its first write, one barrier for every file of the directory, unless the store's manifest is found
in the pool: the manifest is written only after the pool's slots and the outbox's four files were
created, each creation syncing its names, so a pool that holds it proves the names of its slots and of
the outbox. Without it (a wipe or a cut run left files, or the pool was never opened) nothing proves
them. A restore a host makes into the directory copies the manifest with the files and proves nothing
of the copy: the host syncs the directory it restored into. An open that writes nothing syncs no
directory and opens no file that holds no bytes; a file unlinked after the open is an error, never
recreated.

## Outbox

A transaction's outbox records ride in the frame of its log commit (storage/outbox.md, Order), and
every fence syncs that file; its compaction overwrites the older file only once the current is
synced, or no call or batch is live (storage/outbox.md, Synced).
