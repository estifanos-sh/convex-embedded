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

## Hosted

A hosted write's record has no row or queue entry.

## Kept

A replica's record, merged or Head, stays while its device names it pending, since later pushes fold
on it.

## Release

A push moving its replica's release point (the lowest counter the device names, on the admission row)
carries it on its first queue row, and the batch placing that row deletes the replica's records below
it as its meter allows, later moves taking the rest, so a push spends nothing on it but that point.
The Head entries kept for the replica's records below it (`replaced`, fields/disclosure.yaml,
Receipt) go with them.
