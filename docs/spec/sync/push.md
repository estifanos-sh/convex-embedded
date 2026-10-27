# Push

How a device authors its records and sends them (`crates/remote`, `driver/dispatch.rs`).

## Author

A replicated mutation's record is authored in its committing transaction (`fields().author`): each
collaborative value diffed against its overlay at seq S, under the replica's next counter and clocks,
held unsent; a mutation changing no field has a record of no field.

## Judged

A record is judged at its authored base: authored again only over a snapshot it installs, its ids
minted again only for a `clock` answer or a reclaim.

## Batch

One `embedded:push` call carries the queued mutations with their records as authored, oldest first,
as many as one Convex array and `functionArgumentBytes` (measured as Convex does) hold, naming the
newest counter whose answer the device holds (`acked`).

## Serial

One call at a time over the replica's one session: the next goes once the last is answered and no
merged record awaits its entries through the feed.

## Past

Records past what a call answered go at once: after a split at a record boundary, an `out-of-order`
answer (from `readyThrough + 1`), or a `clock` answer, after which they mint again past the clock,
each id renamed wherever named.

## Waiting

Every queued record goes at once while a feed page or snapshot waits on one of the replica's records.

## Reclaimed

A replica answered `reclaimed` or `acked` rotates before sending past what was settled
(sync/reclaim.md, Rotate).

## Sent

Only carried records are marked sent; one held back (a bound, an upload, a row an earlier record
inserts) goes later as authored, a bound's at once once the call is answered.

## Stub

A record alone past the argument bound goes as a stub (counter, first clock, mutation, size,
`oversize`), refused `limitExceeded` in Convex's words, spending its counter; it is archived as any
refusal.

## Settles

Each answer settles its mutation then its record in one store transaction: a record leaves only once
answered and, if merged, once the feed brings its entries.

## Lost

An admitted record whose answer was lost goes again byte for byte and is answered from its receipt,
or reclaimed once retired.

## Snapshot

A snapshot opens only on the pushes' session, after them, so `held` names exactly the records placed;
no batch goes while one installs.

## Caught

After a refusal, Head, `none` or install, the next batch waits for the feeds to reach the
deployment's state at that answer.

## Untyped

A call the deployment failed untyped is never resent as it was: once the reconnect clock allows, each
of its records goes alone, without pins, until the last is answered.

## Failed

A one-record call failing untyped is followed by its stub naming the failure (`failed`), which the
deployment refuses `EMBEDDED_REJECTED` in Convex's words unrun, spending its counter; the device keeps
a `rejected` revision.

## Pins

A one-record call that carried pins and failed counts as its pins' failure and goes again without
them; the next batch carries pins again.

## Reported

Each failure is the tick's `push.error`, and its refusal is logged as any refused write is.
