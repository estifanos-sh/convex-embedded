# Shape

One design system holds in TypeScript and Rust. Data is a record; behaviour is a class. A shape
that only carries values is an `interface` (Rust: a `struct` with derives) and stays a frozen plain
object; anything with methods or state is a `class` (Rust: `impl` blocks). No method bags returned
from functions.

Construction is `new`; the only factory is `static open(...)`, for construction that does I/O
(Rust: `Type::new`, `Type::open`). There are no `createX`, `buildX`, `bindX`, or `makeX` functions.
`create` is reserved for persisted entities (`revisions.create`, `store.fields().create`).

Nouns are fields; `noun.noun.verb` is composition: `client.trace.subscribe`,
`store.remote.pending.read`. Rust composes through borrowing views — `store.remote().pending()
.read()` — and the transaction is a receiver: a view reaches the store only through its lock, a
`Txn`, whose keyspace is handed to a closure (`driver.keys(&mut |keys| ..)`), so what needs the
lock cannot be called without it; there are no `_unlocked` suffixes.

Ports are interfaces; adapters are classes that `implements` them (Rust: `trait` and `impl for`).
`StoreBinding` is one port with one adapter, `NativeStore`, composed over `NativeBinding`: the
receiver table every artifact answers, which one generated `CallBinding` (`src/storage/call.ts`)
reaches on every host by encoding each call into the request its host's `Transport` carries (the
Node addon's and the browser module's `call`, `Loop`; the host ABIs' `call(handle,
request)`, `StoreHandle`), never as a hand-maintained command table per transport. What the table
answers typed is consumed typed; the binding contract pins the declarations to the Rust behind them.
A mutation's writes cross one port, the store's run (`store.run`: `start`, `read`, `write`,
`finish`, and `mark` and `rewind` for a nested call; `crates/storage/src/store/run.rs`): the
handler's side (`src/runtime/context`) hands each written value to the port once, and the run,
which the core holds in process (`crates/kernel/src/handlers/session.rs`), reads the row it stands on, checks the row it leaves against the table's validator and Convex's
document bounds, measures and stages it, and authors the commit, its push and its receipt. Nothing
on the handler's side copies, validates or encodes a written row again. The replication client
crosses it too: its calls (`remote.start`, `remote.close`, `remote.network`)
are inputs of the device core, which supervises the driver on its store's owning thread
(`crates/kernel/src/replication.rs`). The core's
encoded effects reach the host through `exchange`; one performer (`src/storage/performer.ts`)
answers them on every JavaScript host. Each completion returns as an input. The native host loop
(`crates/host/src/runner.rs`) consumes the native socket's `taken` acknowledgements and its own
shutdown answer, and hands each turn's other effects, in order, to the platform's performer: the
host library's table (`crates/host/src/abi/c/performer.rs`), `perform` for a reply of the effects
the platform performs and `app` for a reply holding the rest, or the Kotlin SDK's, which takes the
whole reply. A completion returns by `cem_give` (`Native.give`), which answers the number the core
gave a call or watch the input opens. The loop
waits on its inbox or the core's wake, never a poll, and runs again at once only while the core
reports busy. There is no host-call codec, second host-operation ID table, separate replication
driver thread or store-job bridge.

Time and entropy enter through the host. Every core call takes one validated `value::Time`
reading; the store's creation-time and commit clocks and the driver's timestamps read that
reading, never an OS clock. Opening hands the core 32 bytes of host entropy. Its independent
store and session streams derive draws with the registered keyed hash and a unique counter;
replica, lease, session and page identities make no OS-random call. A reading causes no wake.
Durations inside one synchronous turn belong to the host's measurement, not to driver phase
timestamps computed from one unchanged reading.

Host operation and socket ids advance for the lifetime of the open core, across replication
session replacements. One operation-table value belongs to that lifetime: the idle core holds
it, the active client uses it, and ending the client returns it with its identifier high-water
mark and stale count intact. No scalar cache reconstructs a replacement table. A refused start
leaves the idle table owned by the core. Retiring the ended driver's waits removes their context
before another client starts.
The active client stays inline in the core; replacing it allocates no client container.
A completion is looked up by both id and kind before its operation leaves
the table: an old answer is counted as stale; a wrong-kind answer to a live operation is a host
protocol violation, `EMBEDDED_INVARIANT`, and cannot consume that wait.
Exhausting the identifier representation refuses further operations with `EMBEDDED_INVARIANT`,
never wraps to an earlier id.
Live sockets stay in that same operation table until the link goes down or ends; a socket event
must name a socket before it can advance the link's state.

The device pack's shim (`src/runtime`, run by QuickJS-ng, `crates/runtime`) is Convex's runtime, not
a design of ours: a handler's `ctx` is built as Convex's `convex/server` builds it, each member one
call of the engine's port (`src/runtime/context/port.ts`, its operations Convex's syscalls), and the
globals are the ones Convex's runtime defines (`src/runtime/globals`), computed in Rust where they
compute (`crates/runtime/src/native`). Its objects keep Convex's shapes (a `ctx.db` of own
functions an application may spread) and its errors Convex's classes and texts.

The replication driver and the crates it stands on keep no `async`, executor, channel, lock or
thread: a wait is a named state of an explicit `enum` its input ends. Held by
`.ast-grep/rules/no-core-async.yml` (`async`, `.await`), `crates/remote/clippy.toml`
(`disallowed-types` and `disallowed-methods`: locks, `Condvar`, channels, `park`, `sleep`, thread
spawning and `join`) and `deny.toml` (channel and executor crates), each **enforced**. The
driver's store jobs are direct calls on that thread (`crates/remote/src/store.rs`),
which cross no channel and waits on no other thread.

Builders are the one higher-order function: a method on a receiver that takes a definition and
returns a registered thing to export — `replicated.query(def)`, `replicated.mutation(def)`. A
builder keeps no state and is never a free `buildX`.

A long-lived process is an explicit state machine: a class with a `state` union and transition
methods (Rust: an `enum` and `impl`), never a closure holding locals. A check on untrusted input
is a decoder, `ReplicaId.decode(input)` (Rust: `Id::decode`), returning the value or
`undefined`; there is no `is*`, `normalize*`, `to*`, or `from*`. One observable primitive,
`Signal<T>` with `get`, `subscribe`, `write`, serves every observed value.

Lifecycle is `open` and `close`; a class holding a resource implements `Symbol.asyncDispose`
(Rust: `Drop`). There is no module-level state and no side table: what belongs to a value is a
field on it. Each component function module exports `experimental_reuseContext`, so Convex keeps
its evaluated context for the next call it serves and a warm call evaluates no module; that is
sound only because no module keeps state. One composition root, `new ConvexEmbeddedClient(url, options)`, builds the tree;
collaborators arrive through constructors. A file holds one receiver (Rust: one `impl` block per
receiver per file). A package entrypoint (a `src/*.ts` the build names as an entry; `src/public.ts` is the surface
they re-export) is an exit, never a module another source file imports.

Types are the boundary: no `any`, non-null `!`, or value `as` in TypeScript. In Rust, borrow
rather than `.clone()`, return errors rather than `unwrap`/`expect`, and never waive a clippy lint
without a `reason`. Read time only through `lib/time.ts` (TypeScript; a component function through `component/time.ts`)
or the host's clock adapter (Rust), which supplies the core's reading.

No path is quadratic. Every read, write, sync, fold, admission and recovery path costs work
bounded by what it touches or returns times a logarithmic factor, never by the product of two
sizes (history × marks, table × lookups, keys × pages), including the distinct writers per field
as well as the history. A quadratic path found in existing code is a bug, never a slow path to
live with.

Each behaviour has one implementation. Placing records is the sequencer's (`Place` for a text,
`Composite` for any other kind, in the batch that places them); the device applies canonical entries and snapshots and compiles
nothing for any other writer. The engine has two ports and no third, `crates/sequence` on the
device and `src/sequence` on the deployment, held to one output line for line by `bench/run.ts
--race merge` (the v2 engine over every trace and generated history, and model A and the v2 field
over every kind's).
A second implementation standing beside the product one as a "reference" or "oracle" is dead
code, and dead code is deleted.

Where the specification is Convex's own algorithm, the device runs that algorithm as Convex does,
as Search runs Convex's ranking. `.filter` is the expression convex-js serializes
(`server/impl/filter_builder_impl.ts`) evaluated as convex-backend's `Expression::eval` evaluates
it (`crates/common/src/query.rs` at `35d505238218a365d24b381a12c4410cc0716943`): its operations,
its index value order and its refusals, word for word. It has two hosts and no third:

- On the device, the store, in Rust (`crates/storage/src/query/expression.rs`): its query
  executor's index reads, and the rows of a search and of a virtual system table, which the
  runtime hands it.
- On the deployment, TypeScript (`src/server/expression.ts`), for the rows it rebuilds a page
  from.

No harness compares the two: each is held to `Expression::eval` by reading it. Neither side
evaluates a filter anywhere else.
