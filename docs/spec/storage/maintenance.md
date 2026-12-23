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
to read what they slice and publish (a freeze past the backlog, a segment a
synced manifest names, the pinned version), so a commit or a wake waits on a publish at most and a
read on neither.

## Backpressure

A commit pays at once only while its log is past the backlog with its fold under way or unfrozen: its
share of that fold (and the merges the file bound holds it behind) against the room left before the
frozen and live logs' backlogs reach three backlogs (storage/lsm.yaml, Backlog), rounded down,
and once its backlog fills that room the whole fold through its seal; a failed payment is left to
the next step, which surfaces it: no commit pays again until a segment's write lands, and each step
while it stands ends its one slice by writing the blocks it built, so its owner reads the failure as
the step's own (storage/lifecycle.yaml, Asked).

## Bounded

Every job is a bounded step of work units (bytes read and written, each sync at its weight), at most
one write of the segment it builds (`lsm::STEP`), so an author waits behind at most one step.

## Unit

Each `Core::exchange` (`crates/kernel`) runs at most one step, the one the last commits owe
(`maintenance.due`) else an idle wake's, and answers `Busy` while the machine asks for another
after it (the step it hands out behind the step, kept for `due` as a commit's is, or work under way
or called (Called) the exchange's wake takes, the owed step's exchange included, so a step that
ends work under way still folds the live log it leaves holding writes); a fence the exchange takes
(storage/durability.md, Asked) whose completion asks the next or makes a compaction due answers
`Busy` too. The host continues on an event of its own (`storage/loop.ts`), so queued calls
run between steps. A step that leaves nothing owed answers `Idle`: no exchange comes back to find
nothing.

## Behind

Every host call asks for that turn, so a commit's step runs behind its call; the native host thread
(`crates/host`) checks its input queue before every continuation and waits only on `Idle`.

## Gate

While a mutation holds the gate the core runs no replication input or maintenance; a mutation runs
start to finish inside one exchange, so the gate is released before the host sees the call's answer,
the waiting inputs running behind it in the same exchange. It stages its writes and commits them
with its receipt, schedules and push in one transaction.

## Called

A log past its backlog, a close or a clear (storage/segments.md, Clear) calls for a fold, and so does a
live log holding writes, which an open would replay (storage/lsm.yaml, Opened), at a client's hide
(runtime/calls.yaml, Visible); no flush, fence or other turn folds it, so typing pays no fold a keystroke, and a
kill with no hide once its maintenance is paid replays at most one backlog (a kill while a fold is
under way replays the frozen log and the live one, Backpressure). The counts of what commits and scans left dead call
for merges. A compaction of the outbox its dead bytes made due
(storage/outbox.md, Compact) is called work
too, so the batches a fold left dead are reclaimed while the host is idle, not by the appends after it.
Idleness is no event: an idle wake does only work a count already called.
The live log's sort under way is work under way too (storage/segments.md, Sorted), which no commit's debt
counts.

## Zeros

A log is the outbox's, which holds zeros past its last frame (storage/outbox.md, Reserve), so a
commit never grows a file and a step writes none.

## Recycle

A store's log is its outbox (storage/outbox.md, Batch), so the engine keeps no file of logs: a
frozen log is a span of the outbox's batches, its fold's publish leaves them dead there, and the
outbox's compaction reclaims them (storage/outbox.md, Recycled). A freeze opens no file, so the file
bound leaves room beside the segments for the manifest, a fold's segment and the files the owner
reserves, the arenas (storage/segments.md, Pool); the outbox's four files lie beside the pool
(storage/outbox.md, Files).

## Growth

Growing a file is an APFS metadata transaction queued behind other processes' syncs: measured, about
3 ms at the median and up to hundreds, against about 10 µs into held zeros.

## Cut

Zeros never parse as a frame; an open cuts them with any frameless tail.

## Fence

Only a fence (`flush`, close, a FULL commit) syncs the log, and one with nothing appended since the
last syncs nothing.

## Ordered

Maintenance only orders its writes (storage/durability.md, Order). While a compaction lays the
outbox's other file (storage/outbox.md, Compact), each step first orders what it laid there since
the last order, one piece a step, so the first order that file takes once it is current waits on a
step's copy, never the whole. The log's own appends are ordered by the freeze that names the next
log, which stays their one barrier; a step first starts writing back each step's write (`lsm::STEP`)
appended to the current file since the last start or order (storage/lsm.yaml, Filed), so that order
finds at most a step's bytes unwritten. Measured on Linux: ordering a piece a step instead moved
the freeze's 2 to 4 ms onto one turn in 70 (p99 0.95 to 1.8 ms), since a sync costs the bytes it
writes back. On Apple the freeze's `F_BARRIERFSYNC` does not cost the bytes it finds: measured on an
M5 Max, the queued race's slowest typing freeze found 15 KB unwritten and took 5.2 to 5.4 ms,
while orders that found 200 to 780 KB took 1.0 to 3.0 ms, so ordering the log a piece a step
would not shorten it.

## Fenced

While a fence handed to the sync thread (storage/durability.md, Asked) has not returned, no step
runs: a step's order would wait behind that sync (Apple's `F_BARRIERFSYNC` behind `F_FULLFSYNC`
held 4.2 to 5.8 ms against 1.2 to 1.7 ms without one), so the debt stays owed and the step runs
at the turn the fence's return wakes (runtime/host.yaml, Synced; runtime/addon.yaml, Synced).
Nor does a freeze, whose order of the log waits behind the same sync: a commit's payment
(Backpressure) that would freeze leaves it owed while the fence is out, and the step the fence's
return wakes freezes. Measured on an M5 Max, the freeze a payment took during that sync held its
turn 3.2 to 5.9 ms, its order ending 0.4 to 0.7 ms after the sync.
Nor does an outbox compaction begin a region (storage/outbox.md, Compact): emptying the other
file is a truncate, a metadata write Apple's file system holds behind that sync whichever file it
names, so the outbox, which holds the fence's handoff, leaves a due compaction unbegun while it is
out and the first append after its return begins it. Measured on an M5 Max, a region begun during
that sync held its turn 2.6 to 5.2 ms in its truncate.
Nor does a clear begin (storage/segments.md, Clear): its call freezes the live memtable first, so
its merge reaches the live tombstones, and a clear called while the freeze waits would merge
segments without them and reclaim none of the deletions that called it. The step the fence's return
wakes begins it. Every turn's unit honours this, the install's setup steps as well as maintenance.

## Close

A fold at the file bound waits on the merges under way, and a close finishes them, so no merge begun
restarts after a reopen.
