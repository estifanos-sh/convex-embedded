# Transactions

Convex's transaction and execution limits on a replicated run.

## Convex

A replay, hosted replicated mutation or replicated query that would cross a Convex limit (documents
scanned, data read, index ranges read, documents or data written) is refused `EMBEDDED_INADMISSIBLE`
`limitExceeded` with Convex's text before Convex fails it untyped, whether the handler or the compile
and placement after it cross it; a hosted mutation counts its whole transaction, no other bound binds.

## Component

The component's work counts toward the run: reads of `B`, the record's enqueue and settlement,
rereads of the rows it wrote, and a join's rows its nested calls share.

## Query

A device's replicated query is held, offline too, to what the deployment's run of its page may read
(`PAGE_LIMITS`: `pageDocumentsRead`, `pageBytesRead`, `pageIndexRanges`); its paginated read's rows,
which the deployment reads as pieces each a run of its own, and the deployment's render of fields
count toward Convex's limits alone.

## Handed

Each run gets what its transaction has left; a pinned page's run ends at the last row it had room for,
the rest its next piece.

## Predicted

A device's run of a mutation it will push holds its reads and writes plus a prediction of the
replay's to Convex's limits, so a write the replay would carry past one is refused
`EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's text on the device and lands nothing.

## Terms

The prediction (`Replay`) sums upper bounds read from the deployment's code, declared once in
`LIMITS`:

| Term                     | Counts                                                                                                                                                                                                                                                                                                                                                                              |
| ------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Push                     | its hold-back for the record (`Meter.SETTLE`), a call's load (`Meter.CALL`) for the run's call and enqueue                                                                                                                                                                                                                                                                          |
| Record                   | its own rows, once                                                                                                                                                                                                                                                                                                                                                                  |
| Insert                   | lineage rows, its reread, each `mints` page its ids reach                                                                                                                                                                                                                                                                                                                           |
| Stored row               | each reread by a write                                                                                                                                                                                                                                                                                                                                                              |
| Field written            | `Meter.FIELD` (its `B` read, record and queue rows); the sequencer wake the first schedules                                                                                                                                                                                                                                                                                         |
| Fielded row read/deleted | its lineage; a deleted row's fields detached, reaps scheduled                                                                                                                                                                                                                                                                                                                       |
| Nested call              | its function's load once (module reads merge with the last); a mutation's join, opened at the first: a `joinFields` row per field read or written, the protocol's load, its sweep; at start and return a flush of rows, effects and values since the last, written by the join and read back by the drain, values' JSON included, a value's parts read and deleted before rewriting |
| Value                    | its Convex JSON as the join stores it (`Fits::json`; an edit no shorter goes whole), beside its row size                                                                                                                                                                                                                                                                            |

## Named

A record names no more collaborative fields than a push starts a record of, beside its reserve and
the call's and read-ahead's load.

## Undercounted

Nothing is undercounted, so the device refuses every write the deployment would for what the run
did, maybe one within its bounds' slack (`bench/ceiling.ts`). What it cannot see (a `B` whose log
past its base costs more than its bound, replay reads of rows it lacked) the replay refuses and
archives, never lost.

## Join

A join costs what each nested call writes and reads, bases and checkpoints written once, its rows
deleted by a pass after commit.

## Replay

A replay runs on what its push left less a refusal's settling cost (`Meter.SETTLE`, from
`getTransactionMetrics`): a first record crossing a limit settles refused, archived `rejected`, never
retried; a later one ends the call at a record boundary.

## Device

A device's replicated run, nested calls included, is also held to the scheduling limits (functions,
argument bytes) and file limits (files and bytes stored and read; a stored file's replay reads its
upload row, `uploadBytesRead`), counted as Convex counts, refused `EMBEDDED_INADMISSIBLE`
`limitExceeded` with Convex's text from one table (`lib/limit.ts`).

## Execution

A replicated run is held to the 1 s execution limit, counted in QuickJS interrupt polls matched to
V8's work, never timed: past it the run ends `EMBEDDED_INADMISSIBLE` `limitExceeded` (`Function execution timed out (maximum
duration: 1s)`) and nothing it staged lands.
