# Sequencer

The driver that places every field's queued records in batches (`Driver`,
`component/sequenced/driver.ts`).

## Queue

A push decides each record and queues it (`queue`, beside its immutable `records` row); a call's first
queued write schedules one wake for the call.

## Driver

One driver action, started by a wake and running under a term, lists every queue at once and starts a
batch for each field with records and none running.

## List

The list is a snapshot read that meets no push, skipping `by_field` field to field, one document per
id handed out, so a hot backlog neither fills it nor hides another field.

## Batch

A batch is one transaction: its records placed at the head, each merged on its writer's branch, one
immutable log page, the field's state and head row written once, and replica records below its release
point deleted (storage/component/records.md, Release).

## Stop

The driver stops only by clearing its row under its term, then lists once more and resumes for a
record queued before; one queued after wakes a fresh driver.

## Term

Each list carries the row's term; a term seeing a newer one starts no batch and ends once those it
started do, so one term starts batches.

## Handles

Batches call the search handles the wake was handed (search/handles.md, Wake, Refused, Revive): new
handles start the next term, and a batch refused `EMBEDDED_DEFINITION` stops its term until the next
wake or device call hands handles (`revive`).

## Wake

A wake reads the driver's row and job, no queue.

## Halve

A batch failing otherwise (OCC retries lost, time limit, a refused text version) fails its field alone,
which runs again half as large.

## Alone

A failing batch of one is its record's own failure, decided by the event with no count or clock,
unless it lost OCC retries: contention never refuses a valid write.

## Reject

That failure refuses the record (`sequencer.reject`) as a Head writing nothing (fields/merge.md,
Unplaceable) carrying the error, archived on its device, and the field goes on: at most one failed
batch per halving of `sequencerBatch` and one refusal.

## Rest

A record that lost to contention, or whose refusal fails, stays queued and holds its field, which the
term lists nothing at or after; the next term tries it again.

## Meets

A batch meets a push only by moving a floor past the oldest version a record's `B` stands on, or under
a later read-ahead segment or `ahead`, which read the call's own writes in its transaction.

## Bounds

The driver's declared bounds are `LIMITS` `sequencerBatch`, `sequencerRelay`, `snapshotPages` and
`snapshotBytes`; all else is metered against Convex's limits (`Meter`).
