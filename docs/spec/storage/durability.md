# Durability

A power cut keeps each file's synced bytes plus any subset of later writes; these hold, reopened, after
a cut at any file operation.

## Fence

A write is durable once `flush` or `close` returns, or a migration's FULL cutover commit: a fence syncs
the log (`F_FULLFSYNC` on Apple, flushing the device cache) and only orders every other file it covers
(the outbox, a cleaned arena), so it flushes the device's cache once.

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

## Outbox

A transaction's outbox frames precede its log commit, and every fence orders the outbox before the
log's sync; its compaction overwrites the older file only once the current is synced, or no call is live
(storage/outbox.md, Compact).
