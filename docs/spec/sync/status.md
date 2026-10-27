# Status

The client's connection status.

## Cell

Status is one cell: the local runtime's and replication's machines beside the session's Convex facts.

## Derived

Replication's state is derived by the core alone and reported by its `status` effect when it moves;
hosts show it as is.

## Convex

Applications read Convex's `ConnectionState` (`connectionState`, `subscribeToConnectionState`,
`useConvexConnectionState`), told of every moved fact; the two machines reach only the package's
adapters (devtools).

## States

Replication reads `starting` until first attached; `online` while its socket is open and its identity
accepted; `offline` while the network is down or its socket lost; `error` while a pull diagnostic holds
it, after a terminal failure, or from the second failed attempt in a row (start, identity read, or a
connection during the first identity read); `closed` once stopped.

## Facts

The effect carries Convex's `ConnectionState` facts: connected, ever connected, connections and
retries in a row, actions in flight, and mutations in flight with the oldest request's wall time.

## Inflight

A committed device write is a mutation in flight until the deployment settles it, session or not
(counted by the store); each session request (push, page, snapshot, upload) until a transition reaches
its commit, a pending push never counted beside its writes.

## Oldest

The oldest request's time is the earlier of the first queued push's and the session's oldest request.

## Waits

So `hasInflightRequests` false means no write is held unsettled, and an application waiting on it
before reloading onto a new build leaves none only on the device.

## Whole

The deployment's plain queries, mutations and actions share the session, so its facts are the whole
client's: one socket, a hosted mutation waiting for a session counted.

## Unsaved

As with Convex's `unsavedChangesWarning` (on unless `false` where a `window` exists; `true` without one
is `EMBEDDED_UNSUPPORTED`), leaving the page asks confirmation while a mutation is in flight, unsettled
device writes included.

## Local

A device-only client (no `url`) reports nothing in flight.

## Idle

Replication `online` is `idle` only with nothing queued, in flight or owed; each case below reads
`queued` until its own event.

## Settlements

A merged record whose entries have not come back holds the next batch (`RemotePending.settlements`).

## Scope

A page request on the wire, an owed `ack`, a page to close or re-run (queued, or held by the lane's
pass, a restored page no scope names included), and an `ack`, re-run or push until results reach its
commit (sync/pages.md, Ack): `RemotePending.scope`.

## Commit

A local commit reads `queued` until a turn reports.

## Fresh

An empty store, a fresh signed-out one holding no query included, reaches `idle` once attached and
its first pull reports.

## Ready

A `ready` local state is a durable store on every host.

## Spans

Diagnostics are spans published to `trace.subscribe` as they open and close; no status derives from
one.

## Listener

A listener observes a committed transition and cannot change it by throwing.
