# Admission

A record's verdict is a function of its bytes, its replica's admission row and its run on the
deployment, never of delivery order or path.

## Internal

`runnerId` (routes a transient browser or process), `replicaId`, writers, `mutationId` (one mutation
from commit to receipt) and `convexClientHeader` (the `Convex-Client` header) are internal:
applications never create, persist or authorize with them.

## Writer

A push admits only its replica id's writer's records; another is `EMBEDDED_INVALID_ARGUMENT`.

## Counter

Records are admitted in the replica's counter order across fields, next `readyThrough + 1`; a later
one is answered `out-of-order` with `readyThrough`, writing and settling nothing, and resent from
there.

## Clock

A record minting below its replica's clock is answered `clock` with it, writing nothing; every
settled record, whatever its outcome, moves the clock past every id it minted.

## Claim

`record-claim` over the record and its envelope: deployment, replica, mutation id, logical
fingerprint, runtime, function, arguments, id paths, time, seed, schedules, uploads, revisions,
inserts.

## Resend

A settled counter resent with the same claim gets its receipt, with another `reclaimed`
(`EMBEDDED_REPLAY_RECLAIMED`), at or below the acknowledged counter `acked`.

## Copies

Either of the last two means a store copy pushed under the replica: the batch's later records past
`readyThrough` are answered `out-of-order` and go again under the device's fresh replica.

## Receipts

One document a record (`receipts`, by writer and counter) above the acknowledged counter (`acked`,
which retires them), with its outcome, the run's other effects (inserted rows, scheduled functions,
upload URLs, revisions) and a refusal's error, so a resend is answered as the first send; settling
writes only its own.

## Empty

A mutation writing no collaborative field is a fieldless record in the same counter; a run writing
nothing a field lacks settles `none`, its plain writes applied.

## Verdict

`merge`, `head` and `none` apply the run's writes; `rejected` (the handler threw) and `limitExceeded`
(a Convex limit or record bound) write only the receipt; all spend the counter, decided per record,
a batch's in sequence.
