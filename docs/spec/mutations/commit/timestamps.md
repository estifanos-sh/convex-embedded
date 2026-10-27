# Timestamps

`db.vars.commitTs` and `ctx.meta.getSnapshotTs()` on the device.

## Clock

One clock per store, in nanoseconds, its floor kept durably (`commit_ts_floor_ns`).

## Allocate

A commit writing `commitTs` takes `max(wall, floor + 1)` from the host's reading and raises the floor
to it; a page landing rows, and every settlement, raises it to the newest deployment timestamp its
session saw (a transition's or mutation response's), so every held row is at or below the floor.

## Snapshot

`getSnapshotTs()` is the floor, read at a run's first call and shared with every run it nests; a
mutation holds the store's gate, so its commit allocates past its snapshot and no run reads a later
commit. A run on the deployment reads Convex's clock.

## Staged

The device enforces a table's own validator; `.staged()` is the deployment's, applied to the hosted
projection reduced to server fields.

## Written

Inside a mutation `commitTs` is `Int64(i64::MAX)` (convex-backend `range_value`): a row may store it,
`q.eq(field, db.vars.commitTs)` matches only rows the mutation wrote with it, `v.int64()` and
`v.commitTs()` accept it in arguments, returns and documents, and any function in the mutation may
return it.

## Arguments

A function a mutation calls takes it in arguments, a stale-snapshot query included; a query that
query calls does not.

## Refused

A client's or scheduled call's arguments, a `.filter` literal, a search filter value and a top-level
query's return refuse it `EMBEDDED_INVALID_ARGUMENT`.
