# Hosted

A mutation no device ran (internal, scheduled, cron, a client's direct call) writing a collaborative
field.

## Write

Each field it patches is compiled against the head (`sequencer.hosted`) as a record of the field's
hosted writer, placed at the head in the mutation's transaction (`sequencer.write`), so later queries
read it.

## Identity

The hosted writer is `0x02 ‖ H(author, lp("hosted") ‖ lp(field))`, which no replica derives or device
record authors as.

## Placed

A text's hosted write compiles on the head (`Batch.compiled`), loading its rendered value and no order
but a rich text's mark-end pages.

## Light

It writes no queue entry or record row and collects nothing, scheduling the floor pass
(`sequencer.floor`): it touches the head row and version (another kind's rendered value) and its
writer's admission row, nothing a push or pin writes.

## Idempotency

Its idempotency is the mutation's own.

## Atomicity

The record and the mutation's row writes commit or roll back together.

## Counter

The hosted writer's counter (`readyThrough + 1`) and clock are its admission row's, moved in the
mutation's transaction only when it places a record: one that changes nothing, is refused or rolls
back spends none.

## Concurrency

Two hosted writes of a field serialize on the admission row; a hosted write meets a batch only on
the field's value, under OCC, or, writing a filter field of a row whose searched text has a head, on
that head, read for the version it writes, the batch's version reading the row (search/versions.md).

## Convergence

A hosted record is placed as a device's merged record is.
