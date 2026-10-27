# Lexicon

The naming contract of public APIs, component functions, storage interfaces and bindings. A
deliberate vocabulary change updates it in the same change. Convex APIs, generated code, external
protocols and tool configuration keep their native spelling.

## Entities

Entity verbs are `get`, `list`, `create`, `update`, `upsert` and `remove`; an application names its
functions with them (`review.get`, `review.update`, `documents.list`, `files.remove`).

## Storage

The binding's receivers use `read`, `write`, `delete`, `clear`, `list`, `pull`, `commit`, `close`,
`wake` and `step`, and name a read by the subset it answers: `ahead`, `pending`, `since`
(`Read::Ahead`, `id.pending`, `result.since`).

## Migration

A migration's verbs are `prepare`, `copy`, `bind`, `materialize`, `check`, `unbind`, `finalize` and
`cutover`.

## Port

The handler port's verbs are `read`, `write`, `sync` and `effect` (`src/runtime/context/port.ts`);
the store run's are `start` and `finish`, and a nested call's `mark` and `rewind` (`run.start`,
`run.rewind`), which the core calls itself.

## Join

On the deployment, a replicated run's join is `protocol.join`, `joined`, `flush`, `heads`, `values`,
`checkpoint`, `drain` and `leave`, with the `sweep` pass after it. The run's `ledger`
(`server/ledger.ts`) is `flush`ed to the join before a nested call, `hold`s from its counters after
and is `absorb`ed back as its handler returns; a nested call's result is its `answer`
(`server/run.ts`).

## Reads

The core's `read` answers many `Read`s to a call, in order, at one state; a failing read answers
`failed` alone (`crates/kernel/src/reads.rs`).

## Files

The application's file calls (`crates/kernel/src/files.rs`): `stage` opens a transfer to write a
file's bytes, spending an upload URL's token (minted by `Urls::token`); `open` opens one to read
them; `write` publishes a stage; `release` lets a transfer go.

## Versions

A searched text's hosted versions (search/versions.md): the `version` that `convex/embedded.ts`
exports writes one, `retire` deletes versions, a version is settled once, and a stale view older
than its transaction is `EMBEDDED_SNAPSHOT_STALE`.

## Outbox

"Outbox" is the store's frozen file of unsent writes alone (`store.outbox`, storage/outbox.md):
`carry` reconciles the queue with it and answers the calls the store does not hold, `replay`
queues one again. The core's queue of answers and effects (`Outbox`, `crates/kernel/src/outbox.rs`)
is its release queue in prose.

## Identities

`runnerId` (routes a transient browser or process), `replicaId`, writers, `mutationId` (one mutation
from commit to receipt) and `convexClientHeader` (the `Convex-Client` header) are internal:
applications never create, persist or authorize with them.

## Native

Convex's primitives keep their names (`ctx.db.patch`, `ctx.db.delete`, `query`, `mutation`,
`action`).

## Client

The client is a drop-in for Convex's `ConvexReactClient`, so its members are Convex's
(`watchQuery`, `prewarmQuery`, `setAuth`, `clearAuth`, `connectionState`,
`subscribeToConnectionState`, `url`, `logger`); the device adds only `open`, `flush`, `reset` and
`trace`. What only the package's adapters reach (the upload path, the device's own connection
state, the store window) is behind the client's internal `handle`.

## Receivers

Receivers are one-word nouns composed as `noun.noun.verb` (`watch.open`, `query.run`,
`store.field.read`). Shared runtime state is built once (`Core`) and handed to receivers whole,
never as a bag of callbacks.

## Ensure

`ensure` throws the closed owner's error before a call proceeds (`loop.ensure`) and answers nothing.

## Getters

Derivable state is a getter on the object that owns it (`change.empty`); there are no `is*`
functions.

## Decoders

A decoder takes untrusted input and returns the typed value or `undefined`; a wire decoder throws a
typed refusal instead. It is `X.decode` when `X` is a class (`ReplicaId.decode`, Rust
`Id::decode`) and `decodeX` when `X` is a record or union (`decodeShape`).

## Core

The core is `crates/kernel` (the store, its replication client and the handlers); the runtime is
`crates/runtime` (QuickJS-ng, the engine the handlers run in).

## Pack

A device's pack (`crates/pack`) is its installed immutable bytes by name: `pack.read(name)` answers
a `Lease`, whose drop releases the bytes; a `Manifest` names each entry's digest
(`Manifest::decode`, `manifest.digest`), which the developer's key signs and a key verifies
(`manifest.sign`, `manifest.verify`).
