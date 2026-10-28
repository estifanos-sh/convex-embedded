# Codes

Every error a caller can see is typed, and a caller branches on its code, never its message.

## Typed

A device error is an `EmbeddedError` with its `EmbeddedErrorCode`; a deployment error a `ConvexError`
whose data carries the code, which Convex forwards where it redacts others.

## Constructed

`lib/error.ts` alone constructs an `Error` (`shape/no-untyped-error`), but at a site rebuilding an
application's error crossing a boundary or in source importing nothing, which carries the rule's
disable comment and its reason.

## Inadmissible

A write past a bound, on either side, is `EMBEDDED_INADMISSIBLE` with a `refusal` from the shared
`ADMISSION_CODES` (`limitExceeded`), naming the same bound in `EmbeddedError.refusal` and
`data.refusal`, inline value bounds and the 256-command record among them.

## Malformed

A value no record could spell (one its kind refuses, a set member outside its validator, an `_id` its
base lacks) is `EMBEDDED_INVALID_ARGUMENT`.

## Capability

`EMBEDDED_INVALID_ARGUMENT` with a `CAPABILITY_CODES` refusal (`capabilityMissing`,
`capabilityForeign`, a feed read's `capabilityStale`) refuses a feed read or snapshot under a
capability not minted for its caller, field and seq, a feed read under one whose seq the log no longer
keeps, and a first pin whose capability was not minted for its caller and field, answered beside the
push.

## Head

A snapshot serves the head, so the caller's capability for the field at any seq discloses it.

## Settled

A same-id retry of a write settled without applying is rejected with its settlement code
(`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`, `EMBEDDED_REPLAY_RECLAIMED`).

## Argument

`EMBEDDED_INVALID_ARGUMENT` is developer input the API refuses (a missing document, another table's
id, a written system field, a value its validator or kind refuses), in Convex's text where Convex
documents one.

## Invariant

`EMBEDDED_INVARIANT` is a broken engine or binding assumption no caller can reach, naming what broke:
a bug, never a condition to handle.

## Definition

`EMBEDDED_DEFINITION` is a definition the runtime cannot use, an application the bundler cannot
build, or a component job whose search handle names a function the deployment no longer has
(search/handles.yaml, Moved).

## Pending

`EMBEDDED_FIELD_PENDING` refuses offline, committing nothing, a read or write of a field held only as
a manifest, no held page disclosing it (fields/disclosure.yaml); online the query loads it and the
deployment runs the mutation.

## Landing

A disclosed field whose state has not landed is refused only offline; online its reader waits.

## Stale

`EMBEDDED_SNAPSHOT_STALE` names a stale view (`useStaleSnapshot`) answering a snapshot below its
transaction's (`getSnapshotTs()`), which a mutation's search over hosted versions refuses
(search/versions.yaml, Stale); a `retire` job meeting one raises nothing (it settles nothing, wakes a deleted row's pass waiting on it, and its settlement is adopted), and no device path reaches it.

## Incompatible

`EMBEDDED_STORE_INCOMPATIBLE` refuses an open whose outbox this version cannot read
(storage/outbox.md, Incompatible), leaving every byte, until the application resets the store.

## Runtime

`EMBEDDED_RUNTIME` is every failure of the device's own runtime, a tab of another application version
among them.

## Mismatch

`EMBEDDED_PROTOCOL_MISMATCH` names only one wire contract against another: a device's against a
deployment's, or a component's state against its code's until a reset ends (sync/reset.md, Refused).
