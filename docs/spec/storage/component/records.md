# Records

What a push writes and reads in the component, and how a replica's records are released.

## Push

A push writes its records, queue rows with their `queueNames` (one per id a queued text record names,
by field, writer and clock, deleted with the row), and its replica's admission row.

## Start

For a field its run starts, a push places its write as the field's version past its empty one,
writing the head, both versions and the record's row once, with no queue entry
(storage/component/versions.md, First); a field its run starts and writes nothing of starts empty at seq 0. It touches
only that field's rows; a push lacking the room a placement step keeps back is refused
`limitExceeded`.

## Stale

A call's first read-ahead reads on the push's own snapshot (`useStaleSnapshot`), so a batch placing or
collecting what it read meets no push.

## Reread

What that read stands on and another commit can move is read again in the transaction: the admission
row (in each record's settle, or in `begin` with its pins when no record ran), and in each settle the
oldest version its `B` stands on, which only a passing floor deletes, read once a call.

## Placed

A read asks whether a writer's record is one canonical at a seq holds by its placement at or below
that seq, else by the newest record of the writer's in the field whose placement a sweep took
(`swept`), read at or past the record's counter; canonical at 0 holds none. A batch places past
every version a push reads, and a sweep marks only a writer's records placed below the floor, in
counter order, so a push reading a queued record meets neither the batch that places it nor a sweep
of the writer's older records, and reads no queue row.

## Hosted

A hosted write's record has no row or queue entry.

## Kept

A replica's record, merged or Head, stays while its device names it pending, since later pushes fold
on it.

## Release

A push moving its replica's release point (the lowest counter the device names, on the admission
row) carries the counters it moved across, from the point before, on its first queue row, and the
batch taking that row off the queue deletes the replica's records there as its meter allows, a job
of its own taking the rest, so a push spends nothing on it but that point. Each move crosses
counters no other did, so no two collections read the same rows. A record still queued there is
kept, which only a device naming its pending wrongly leaves: a device names a record pending until
its placement answers (fields/disclosure.yaml, Follow), a record resting for the driver's next term
among them, and a record's `since` is at or below every record its device holds. A slice deletes
the Head entries kept for the replica's records there (`replaced`, fields/disclosure.yaml, Receipt),
then the records, reading the meter before each row, so only the row it reads next counts as large
as a document may be. Each slice of a collection, the batch's and the job's after it, starts past
the last record row the one before read, so a kept record is read once and the job ends once its
range is read, whatever stays queued there.
