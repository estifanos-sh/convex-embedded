# Maintenance

Folding the log and merging segments: the engine's one state machine (`lsm::Maintenance`), counted,
never timed.

## Machine

It keeps its debt (work paid for, not done) and extent (work under way or called for) as counters and
hands out at most one step at a time.

## Debt

A commit does no fold or merge work: it accrues the share of the work owed (the frozen log's fold and
the merges under way or called for, less accrued debt) its bytes take of the room left before its log
reaches the backlog, recalculated each commit as TigerBeetle paces compaction
(`src/lsm/compaction.zig`), or what a deletion owes when that is more (storage/segments.md, Clear).

## Owed

Debt never passes the work owed, which counts each fold's and merge's entries and its sealed table,
and a called clear's merge (storage/segments.md, Clear) before it is planned;
steps pay it.

## Locks

Steps run one at a time under the engine's work lock, never the store's, taking the state lock only
to read what they slice, write the log's zeros, and publish (a freeze past the backlog, a segment a
synced manifest names, the pinned version), so a commit or a wake waits on a publish at most and a
read on neither.

## Backpressure

A commit pays at once only while its log is past the backlog with its fold under way or unfrozen: its
share of that fold (and the merges the file bound holds it behind) against the room left before the
replayed logs reach three backlogs, rounded down; a failed payment is left to the next step, which
surfaces it.

## Bounded

Every job is a bounded step of work units (bytes read and written, each sync at its weight), at most
one write of the segment it builds (`lsm::STEP`), so an author waits behind at most one step.

## Unit

Each `Core::exchange` (`crates/kernel`) runs at most one step, the one the last commits owe
(`maintenance.due`) else an idle wake's, and answers `Busy` when one ran; the host continues on an
event of its own (`storage/loop.ts`), so queued calls run between steps.

## Behind

Every host call asks for that turn, so a commit's step runs behind its call; the native host thread
(`crates/host`) checks its input queue before every continuation and waits only on `Idle`.

## Gate

While a mutation holds the gate the core runs no replication input or maintenance; a mutation runs
start to finish inside one exchange, so the gate is released before the host sees the call's answer,
the waiting inputs running behind it in the same exchange.

## Called

Only a log past its backlog, a close or a clear (storage/segments.md, Clear) calls for a fold; an idle wake
never creates work, the counts of what commits and scans left dead do.

## Zeros

A live log with less than a step of zeros past its last frame gets a step more from the next step
(one write under the state lock, no sync, paying no debt, its fold and merge taking what its budget
leaves), so a commit never grows the file. A log the outbox keeps holds the outbox's zeros instead
(storage/outbox.md, Reserve).

## Recycle

A folded log's file is kept, and the next freeze makes it the new log, written over from its start;
a fold that finishes with the live log past its backlog freezes it in the publish that names its
segment, onto the spare when one is kept and onto the folded log's own file otherwise, so only the
first freeze after an open makes a new file. A recycled file's bytes stand for zeros, so a log is grown only past what its file held before, and a
store whose logs fold before they outgrow their files writes no zeros at all. A frame records its
sequence, which every log continues, so an old frame left in a recycled file carries a sequence
before the new log's first: an open stops at it as at a torn frame and cuts it with the rest (storage/end.md,
Torn), and a torn frame written over it is never vouched for by one (as RocksDB's recyclable records
carry their log's number, `db/log_format.h`, `kRecyclableFullType`). The kept file is one more the
file bound leaves room for; an open deletes it with every file its manifest does not name. A store's
log is its outbox (storage/outbox.md, Batch), so it keeps no file of logs: a folded log's batches are
dead there, and the outbox's compaction reclaims them (storage/outbox.md, Recycled); a log file is
the bench's engine alone.

## Growth

Growing a file is an APFS metadata transaction queued behind other processes' syncs: measured, about
3 ms at the median and up to hundreds, against about 10 µs into held zeros.

## Cut

Zeros never parse as a frame; an open cuts them with any frameless tail.

## Fence

Only a fence (`flush`, close, a FULL commit) syncs the log, and one with nothing appended since the
last syncs nothing.

## Ordered

Maintenance only orders its writes (storage/durability.md, Order).

## Close

A fold at the file bound waits on the merges under way, and a close finishes them, so no merge begun
restarts after a reopen.
