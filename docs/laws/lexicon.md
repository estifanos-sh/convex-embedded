# Lexicon

The naming contract for public APIs, component functions, storage interfaces, and bindings. A
deliberate vocabulary change updates it in the same change. Convex APIs, generated code, external
protocols, and tool configuration keep their native spelling.

## Patterns

- Entity verbs: `get`, `list`, `create`, `update`, `upsert`, `remove`. The application names its
  functions with them: `review.get`, `review.update`, `documents.list`, `files.remove`.
- Storage verbs, as the binding's receivers use them: `read`, `write`, `delete`, `clear`, `list`,
  `pull`, `commit`, `close`, `wake`, `step`; a migration's `prepare`, `copy`, `bind`,
  `materialize`, `check`, `unbind`, `finalize`, `cutover`; and the reads named by the subset they answer,
  `ahead`, `pending`, `since` (`Read::Ahead`, `id.pending`, `result.since`);
  the handler port's `read`, `write`, `sync` and `effect` (`src/runtime/context/port.ts`), and the
  store run's `start`, `finish`, and a nested call's `mark` and `rewind` (`run.start`,
  `run.rewind`), which the core calls itself; on the deployment, a replicated run's join
  (`protocol.join`, `protocol.joined`, `protocol.flush`, `protocol.heads`, `protocol.values`,
  `protocol.checkpoint`, `protocol.drain`, `protocol.leave`, and the `sweep` pass after it), the
  `ledger` it holds
  (`server/ledger.ts`), which a run `flush`es to the join before a nested call, `hold`s from its
  counters after, and `absorb`s back as its handler returns, and a nested call's `answer`
  (`server/run.ts`); and the core's `read`, which answers many `Read`s to a call, in order,
  at one state, a failing read answering `failed` alone (`crates/kernel/src/reads.rs`); and the application's file calls (`crates/kernel/src/files.rs`): `stage` opens a transfer to write a file's bytes (spending an upload URL's token, which `Urls::token` minted), `open` one to read them, `write` publishes
  a stage, `release` lets a transfer go; and a searched text's hosted versions (`docs/laws/search.md`): the
  `version` that `convex/embedded.ts` exports writes one and `retire` deletes versions, a
  version is settled once, and a stale view older than its transaction is `EMBEDDED_SNAPSHOT_STALE`; and the store's outbox (`store.outbox`,
  [`storage/outbox.md`](../spec/storage/outbox.md); "outbox" means the frozen file of unsent writes alone, and the core's
  queue of answers and effects, `Outbox` in `crates/kernel/src/outbox.rs`, is its release queue
  in prose): `carry` reconciles the queue with the outbox and answers the calls the
  store does not hold, `replay` queues one again.
  Native Convex primitives (`ctx.db.patch`, `ctx.db.delete`, `query`, `mutation`, `action`) keep
  their names, and so does the client: it is a drop-in for Convex's `ConvexReactClient`, so its
  members are Convex's (`watchQuery`, `prewarmQuery`, `setAuth`, `clearAuth`, `connectionState`,
  `subscribeToConnectionState`, `url`, `logger`) and the device adds only `open`, `flush`,
  `reset` and `trace`. What only the package's adapters reach (the upload path, the device's own
  connection state, the store window) is behind the client's internal `handle`.
- Receivers are one-word nouns and compose as `noun.noun.verb` (`watch.open`, `query.run`,
  `store.field.read`). Shared runtime state is built once (`Core`) and handed to receivers
  whole, never as a bag of callbacks.
- `ensure` throws the closed owner's error before a call proceeds (`loop.ensure`); it answers nothing.
- Derivable state is a getter on the object that owns it (`change.empty`); there are no `is*`
  functions.
- A decoder takes untrusted input and returns the typed value or `undefined`; a wire decoder
  throws a typed refusal instead. It is `X.decode` when `X` is a class (`ReplicaId.decode`;
  Rust `Id::decode`), and `decodeX` when `X` is a record or union (`decodeShape`).
- The core is `crates/kernel` (the store, its replication client and the handlers); the runtime is
  `crates/runtime` (QuickJS-ng, the engine the handlers run in).
- A device's pack (`crates/pack`) is its installed immutable bytes by name: `pack.read(name)`
  answers a `Lease`, whose drop releases the bytes; a `Manifest` names each entry's digest
  (`Manifest::decode`, `manifest.digest`), which the developer's key signs and a key verifies
  (`manifest.sign`, `manifest.verify`).
