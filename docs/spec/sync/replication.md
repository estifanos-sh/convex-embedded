# Replication

The core supervises replication (`crates/kernel/src/replication.rs`); a host performs its effects and
shows what it reports.

## Start

`start` names the deployment and is answered once the core took it; `stop` once the client ended.

## Pulls

The core starts its client, reads the accepted identity, and pulls once attached, on each local commit
and reconnect, and while a turn drains queued uploads.

## Restart

It restarts the client after a failure once the reconnect clock allows, after a partition move, and
under a `start` with different options.

## Identity

It holds every start while the store holds an identity no provider holds the session for, so no
session signs a held identity out before a client sets or clears its source.

## Last

The last replicating client leaving stops replication.

## Mismatch

One failure ends replication, reported once by `ended`: `EMBEDDED_PROTOCOL_MISMATCH`, decided once a
connection, its socket closed with no reconnect clock.

## Again

Only the host's next `start`, or its network coming back up, connects again, rereading the identity.

## Waiting

Until accepted, every answer waiting on the deployment is that error (queries/watches.md, Mismatch),
and committed writes stay in the outbox, counted in flight, for a session that is accepted: for another
contract, the store a build of it opens.

## Data

Its `data` is the deployment's: `expected` its contracts, `received` the device's offer; digests, so
neither says which is newer.

## Ended

An ended store is no mismatch: the core reopens it and replicates on the new instance.
