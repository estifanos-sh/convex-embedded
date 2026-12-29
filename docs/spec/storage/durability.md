# Durability

A power cut keeps each file's synced bytes plus any subset of later writes; these hold, reopened, after
a cut at any file operation.

## Fence

A write is durable once `flush` or `close` returns, a lifecycle edge's fence (Edges) or a
migration's FULL cutover commit: a fence syncs
the log, which is the outbox's current file (storage/outbox.md, Batch) (`F_FULLFSYNC` on Apple,
flushing the device cache), and only orders every other file it covers (a cleaned arena), so it
flushes the device's cache once.

## Asked

A fence the core asks syncs off its thread: asking numbers it after every fence begun and takes the
log's file as it stands, a sync of that file alone, which the host runs on a thread of its own
(runtime/host.yaml, Synced) and which changes nothing else the store holds but a failure it leaves
on that file (storage/outbox.md, Rewritten), and the core takes its completion at its next run, or
in the same turn where the host syncs inline. One is handed at a time: an ask while one is out asks
the next, handed once it returns, so the number an ask waits for is the one after every fence begun.
A sync that fails ends the store, as a fence's does (storage/end.md, Turn). A fence returned covers
every write before it began, so the store counts the fences begun and the highest number returned,
by either kind, an instance reopened in place (storage/end.md, Reopen) from its own open. The
store's thread never waits on an asked fence, save a sync or an order of that file of its own, which
waits for the host's to return: what else waits for it is a send (Sent), so a frame another end sent
lands while this store's own fence syncs.

## Sent

No call leaves the device, to the deployment or to a device that carries it there
(sync/peers.yaml, Carried), until a fence returned that covers the commit that ran it or laid it: a
cut takes back nothing the deployment may have run, so what still holds the call after the cut, the
outbox, a page's stage (runtime/tabs.yaml, Stranded) or a scheduled job, makes its first run
(`lean/Embedded/Cut.lean`, `Sent.once`). A keyring append is no call and waits on no fence: a cut
that takes its record back loses nothing sealed under it, for every call so sealed waits on a fence
that holds the record too. The send alone waits: the call's own answer and the
watches it moves go at its commit. The fence is asked at the commit, or, while an earlier call is
out, once that call has gone, and covers every call queued by then, so `n` calls cost `n` syncs at
most. A push the fence does not yet hold is unsent and its call queued: a fence that never returns
sends nothing and refuses nothing, and one that fails ends the store (storage/end.md, Sync), whose
reopen sends what its outbox kept.

## Commit

A commit returns once its frame is written to the log's file, which keeps it past any end of the
process (storage/opfs.md, Written), and syncs nothing: a power cut keeps it once a fence returned
(Fence), and until then a power cut or a failed sync may drop it. Each host's sync is its own:
`flush()` of the sync access handle on OPFS, `F_FULLFSYNC` on Apple, `fdatasync` on Android and
Linux. One fence syncs once however many commits it covers, at the edges (Edges), a `flush` or
`close`, and before a send (Sent); a migration's cutover commits
FULL, each synced before it returns. A store that was sending when it ended opens
with its marker set (Marker) and writes under a fresh writer from then on, so no record it mints
takes the counter of one it sent before (sync/reclaim.yaml, Fresh): a sent record whose answer the
cut took back is answered from its receipt, neither refused nor run twice.

## Marker

The first send after an open or an edge, a push (a carried push's too) or a frame, follows a fence that keeps the
store's marker and its writer; a batch fence keeps the marker, and only an edge's fence or a
`close` clears it, in the commit it syncs. Every host's edge reaches the core as one path, a
`flush` (the browser's hidden page and departing worker, Android's and React Native's background,
an application's own `flush()`), or iOS's suspension, the store's letting its lease go, which
fences first: each clears the marker with its fence, so a process ended after an edge reopens under
its writer, and only one ended in a foreground stretch that sent takes a fresh one. An edge or
a `close` clears it only for an instance that has taken its writer, and none while an upgrade's
candidate stands (storage/migration.md, Candidate), whose copy of the replica may be a writer that
crashed: it fences and leaves the marker, so the store takes a fresh writer once the upgrade ends. A store that
opens with its marker set was sending when it ended, and takes a fresh writer
(sync/reclaim.yaml, Fresh). The marker is set in the commit the stretch's first fence covers and
costs no fence of its own before a push (Sent); a call that names a retired writer sealed follows
one of its own (sync/reclaim.yaml, Sealed);
a record on the wire at an edge stays queued, and the next send arms again. A room frame goes only
in a send burst whose fence holds it: each send burst, the frames and pushes one turn of the
replication driver sends from what was committed when the turn began, that carries a room frame
its store wrote and no earlier fence holds asks one fence (Asked) that syncs it however many it
carries, and its link messages leave once that fence returned, none in a burst that carries none (a relayed frame is another store's, whose own fence holds it),
so a cut never takes back a room frame another end holds and the store's room author continues its
turns across its writers (sync/peers.yaml, Forked). Every frame a room holds, its own and every
other end's it took, is kept in the store's room frames in the transaction of the event that took
or wrote it (its own in the commit of the write it projects, beside the frames that write's push
carries), before that fence, as one record keyed by its author and turn: its wire form (its
signed header, its signature, its writes by name), with the verdicts that name it
beside it and, for an own frame, whether its record's answer or its verdict is owed (sync/peers.yaml,
Unsigned), the record rewritten in
place as the frame is decided and dropped once it holds neither. The room's signed facts (a
membership delete, a proof of least cut, a unit's last landing) are kept the same way, each under
its own key. The records the decisions since a room's last render changed are kept in the commit
that renders the rows they moved (sync/peers.yaml, Committed). An open takes the facts again,
then the frames in author and turn order, then the landings of the units those frames write over
them, one point read a unit, so the room's order, its conviction index and its own turns stand
as they stood, it reads what the room holds and never its history, and nothing that decides a
frame's fate lives only in memory. On Apple and Android each fence that counts a send, a
stretch's first send (a push, a carried push or a frame) and each burst that carries a room frame,
writes the count of sends the store has fenced into its slot's marker, after the fence for a push
and beside the burst's asked fence for a frame, the two syncing at once, a file no backup
holds (sync/keys.yaml, Slot): one atomic write and sync each, none for a later push of a stretch
already armed, so a store rolled back behind any send it made counts fewer than its marker. The
count is the store's, kept in the commit that sets the marker and in the commit of each own room
frame's write, every partition's together, and no clear takes it back, nor the core's own emptying
of the store (storage/outbox.md, Recovery; sync/reset.md, Epoch), whose open reads the count of
the store it empties and lays it into the fresh store's bootstrap, so only a restore, which carries
nothing of the store it replaces, or a store whose count itself rotted, counts fewer than its marker; a send fenced before the
store held its device key is written into the marker once it does. An emptying also lays a lift
two past the old store's beside the count, and starts every room's turns at or past their sum
(sync/peers.yaml, Forked), which every turn signed is below, each frame having added one to the
count. The count takes no lift, so the marker is compared with it alone. A count that cannot be
read reads as none, and a host with no marker then signs its rooms from the lift, or past the frame
records a restore wrote back (storage/outbox.md, Restored). A process that ends between the
emptying and its setup's commit loses the count and the lift, and such a host then repeats a turn
in a room whose last kept frame is lost too. A push goes beside its write,
asked before it, never waiting for its answer. Every link message of the turn whose burst writes
the marker or asks a fence, and of each turn after it until both returned, waits for the write's
answer and the fence's return, in its order, so a record's custody never leaves ahead of its frame
and no frame leaves ahead of a durable marker that counts it. A marker written beside its fence may
count a send a cut then takes back with the fence's frames: the store's count stands below its
marker, so it opens under a fresh writer, which never takes a counter it used, and nothing the
cut took left the device. One write is asked at a time and a host performs one slot's writes in the order asked, so
the count that stands is the last asked: a burst's write while an earlier one is unanswered waits
for that answer, the latest such write standing for every one before it, and the messages after
it wait for it in turn. A refused write is a failed durable write of the device's own storage and
ends the instance as a failed sync does (storage/end.md, Sync): what waited for it never leaves,
the reopen carries the unsent writes and the room frames the store keeps under a fresh writer, and
its first burst that carries one asks its fence and write again, so no frame leaves past a marker
that does not count it. A host that keeps no marker says so in its answer to the slot's read
(sync/keys.yaml, Slot), and the store asks it no write: its frames wait on the fence alone.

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
nothing; one opened over an empty transaction, under no savepoint that notes, takes back by emptying
it, so the writes staged under it note nothing; under any other, a write notes its key in an undo
log the transaction keeps until its commit. Taking a savepoint back costs what its unit staged, so a unit refused costs only its
own work and no other unit's.
A room's order an event lent to a transaction is returned to the store's residents seated only where
the event's work and every store call it made held, and dropped where not, as it is when the
transaction rolls back after the lend, as a rolled-back transaction drops the folds it touched: the
order is never ahead of a store that refused what moved it.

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
