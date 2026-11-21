# Durability

A power cut keeps each file's synced bytes plus any subset of later writes; these hold, reopened, after
a cut at any file operation.

## Fence

A write is durable once `flush` or `close` returns, a lifecycle edge's fence (Edges) or a
migration's FULL cutover commit: a fence syncs
the log (`F_FULLFSYNC` on Apple, flushing the device cache) and only orders every other file it covers
(the outbox, a cleaned arena), so it flushes the device's cache once.

## Edges

Each host fences once on every lifecycle edge after which its process may be frozen or ended with no
close: a browser page that turns hidden, and its leader's worker as it departs (`pagehide`,
`freeze`), in the task it closes the store's files; iOS `didEnterBackground`, as long as the system
lets it run, and `willTerminate`, before it returns; Android's UI hidden (`TRIM_MEMORY_UI_HIDDEN`,
the process's `ON_STOP`); React Native's `AppState` `background`, which on iOS holds a background task until the fence
completes (each store's fence belongs to its background cycle, and a store that closes ends its part on the close) or the system takes the time back. On iOS the fence is followed, within the same time, by the store's letting its lease go (storage/owner.yaml, Suspended). Node and Bun have no such edge: an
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

## Order

A log precedes the manifest naming the next, a segment (synced when finished) the manifest naming it,
and a manifest the deletion of the files it retires.

## Ownership

A fold or merge owns its output until a manifest names it: a failed step, close or discard retires it
unless its publish may have landed (`Indeterminate`); an open deletes unnamed segments and logs.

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

A transaction's outbox frames precede its log commit, and every fence orders the outbox before the
log's sync; its compaction overwrites the older file only once the current is synced, or no call is live
(storage/outbox.md, Compact).
