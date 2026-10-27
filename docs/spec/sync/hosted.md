# Hosted

How a device's calls of deployment functions travel, and when one is indeterminate.

## Session

Every deployment function runs on the core's replication session, the one socket an application
opens to its deployment.

## Indeterminate

`EMBEDDED_HOSTED_INDETERMINATE` is a hosted mutation or action a socket took that had no definitive
result before the client closed: it may have committed, and no session is left to resend it.

## One

The core keeps one Convex session for its life, its id and request counter held by the store instance
and taken over by the one reopening it, each request numbered before a socket takes it.

## Resent

A mutation whose driver ended before its answer (a partition move, new options, a restart) is not
indeterminate: the next driver resends it under the same session and request id, and the deployment,
recording outcomes by the pair, runs it once.

## Unwritten

The session is never stored, since a restored copy of the store would be answered its original's
outcomes for its own writes.

## Wait

A hosted call otherwise waits for its reply: an action whose connection was lost fails with Convex's
error, and a query the close ends is `EMBEDDED_CLOSED`.

## Action

An action goes once on the socket, now or on the connection opening, never resent; with no
deployment configured or reachable it is refused `EMBEDDED_OFFLINE`, never queued.

## Ids

An action's local id argument goes as the hosted id it maps to, waiting for the commit or settlement
mapping it, refused `EMBEDDED_DEPENDENCY_FAILED` once no pending write can.

## Query

A query joins the session's query set while the store stands in its watch's identity, one
transition's results reaching every watch together.

## Mutation

A mutation waits for a session, goes in request order, is resent under its one request id on each
connection and driver, and answers once the session's queries read its commit.

## Handoff

A worker that may replay a hosted call (runtime/tabs.md, Handoff) records that the session took it,
and a successor's replay of it is `EMBEDDED_HOSTED_INDETERMINATE`.

## Offline

With no deployment configured, a hosted query or mutation is refused `EMBEDDED_OFFLINE`.
