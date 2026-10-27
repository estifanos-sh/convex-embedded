# Shape

One design system holds in TypeScript and Rust.

## Records

Data is a record: a value-only shape is an `interface` (Rust: a `struct` with derives), a frozen
plain object. Behaviour is a class (Rust: `impl`); no function returns a bag of methods.

## Construction

Construction is `new`; the one factory is `static open(...)`, for construction doing I/O (Rust:
`Type::new`, `Type::open`). No `createX`, `buildX`, `bindX` or `makeX`; `create` is for persisted
entities (`revisions.create`, `store.fields().create`).

## Composition

Nouns are fields composed as `noun.noun.verb` (`client.trace.subscribe`,
`store.remote.pending.read`); Rust composes borrowing views (`store.remote().pending().read()`).

## Txn

A view reaches the store only through its lock, a `Txn`, whose keyspace a closure is handed
(`driver.keys(&mut |keys| ..)`), so what needs the lock cannot run without it; no `_unlocked`.

## Ports

Ports are interfaces; adapters are classes that `implements` them (Rust: `trait`, `impl for`).

## Binding

`StoreBinding` has one adapter, `NativeStore`, over `NativeBinding`: the receiver table every
artifact answers, reached on every host by one generated `CallBinding` (`src/storage/call.ts`)
encoding each call into the request its host's `Transport` carries (the Node addon's and browser
module's `call`, `Loop`; the host ABIs' `call(handle, request)`, `StoreHandle`), never a hand-kept
table per transport. What it answers typed is consumed typed; the binding contract pins the
declarations to the Rust.

## Run

A mutation's writes cross one port, the store's run (`store.run`: `start`, `read`, `write`,
`finish`, and `mark`, `rewind` for a nested call; `crates/storage/src/store/run.rs`), held in
process by the core (`crates/kernel/src/handlers/session.rs`). The handler's side
(`src/runtime/context`) hands it each written value once; the run reads the row it stands on,
checks the row it leaves against the validator and Convex's document bounds, measures and stages
it, and authors the commit, push and receipt. The handler's side never copies, validates or encodes
a written row again.

## Replication

The replication client's calls (`remote.start`, `remote.close`, `remote.network`) are core inputs;
the core supervises the driver on its store's owning thread (`crates/kernel/src/replication.rs`).

## Effects

The core's encoded effects reach the host through `exchange`; one performer
(`src/storage/performer.ts`) answers them on every JavaScript host, each completion returning as an
input.

## Loop

The native host loop (`crates/host/src/runner.rs`) consumes the socket's `taken` acknowledgements
and its own shutdown answer and hands each turn's other effects, in order, to the platform's
performer: the host library's table (`crates/host/src/abi/c/performer.rs`; `perform` for the
platform's effects, `app` for the rest) or the Kotlin SDK's, which takes the whole reply. A
completion returns by `cem_give` (`Native.give`), answering the number the core gave the call or
watch it opens. The loop waits on its inbox or the core's wake, never polling, and runs again at
once only while the core reports busy. No host-call codec, second host-operation id table, driver
thread or store-job bridge exists.

## Time

Every core call takes one validated `value::Time` reading, which the store's creation-time and
commit clocks and the driver's timestamps read, never an OS clock; a reading wakes nothing.
Durations within one synchronous turn are the host's measurement, never phase timestamps of one
unchanged reading. Code reads time only through `lib/time.ts` (a component function:
`component/time.ts`) or, in Rust, the host's clock adapter.

## Entropy

Opening hands the core 32 bytes of host entropy; its store and session streams derive draws by the
registered keyed hash and a unique counter, so replica, lease, session and page identities make no
OS-random call.

## Operations

Host operation and socket ids advance for the open core's lifetime, across session replacements,
in one operation table: the idle core holds it, the active client uses it, and the ending client
returns it with its high-water mark and stale count. No scalar cache rebuilds it, a refused start
leaves it with the core, and the ended driver's waits lose their context before another client
starts. The active client lives inline in the core; replacing it allocates no container.

## Completions

A completion is matched by id and kind before its operation leaves the table: an old one counts as
stale; a wrong-kind one for a live operation is `EMBEDDED_INVARIANT` and consumes no wait. Ids
never wrap: exhausting them refuses operations `EMBEDDED_INVARIANT`. A live socket stays in the
table until its link goes down or ends, and a socket event names its socket before it advances the
link.

## Shim

The device pack's shim (`src/runtime`, run by QuickJS-ng, `crates/runtime`) is Convex's runtime,
not our design: `ctx` is built as `convex/server` builds it, each member one call of the engine's
port (`src/runtime/context/port.ts`, Convex's syscalls), and the globals are Convex's
(`src/runtime/globals`), computed in Rust where they compute (`crates/runtime/src/native`). Objects
keep Convex's shapes (a spreadable `ctx.db` of own functions) and errors Convex's classes and texts.

## Waits

The replication driver and the crates under it hold no `async`, executor, channel, lock or thread:
a wait is a named state of an explicit `enum` its input ends. **Enforced** by
`.ast-grep/rules/no-core-async.yml` (`async`, `.await`), `crates/kernel/clippy.toml` and
`crates/remote/clippy.toml` (locks, `Condvar`, channels, `park`, `sleep`, spawning and joining
threads) and `deny.toml` (channel and executor crates). The driver's store jobs are direct calls on
its thread (`crates/remote/src/store.rs`).

## Builders

Builders are the one higher-order function: a receiver's method taking a definition and returning
a registered thing to export (`replicated.query(def)`, `replicated.mutation(def)`), stateless and
never a free `buildX`.

## Machines

A long-lived process is a class with a `state` union and transition methods (Rust: an `enum`),
never a closure holding locals.

## Decoders

A check of untrusted input is a decoder, `ReplicaId.decode(input)` (Rust: `Id::decode`), answering
the value or `undefined`; no `is*`, `normalize*`, `to*` or `from*`.

## Signal

One observable, `Signal<T>` (`get`, `subscribe`, `write`), serves every observed value.

## Lifecycle

Lifecycle is `open` and `close`; a class holding a resource implements `Symbol.asyncDispose` (Rust:
`Drop`).

## State

No module-level state or side table: what belongs to a value is its field. Every component function
module exports `experimental_reuseContext`, so a warm call evaluates no module, sound only because
none keeps state.

## Root

One composition root, `new ConvexEmbeddedClient(url, options)`, builds the tree; collaborators
arrive through constructors.

## Files

A file holds one receiver (Rust: one `impl` block per receiver). A package entrypoint (a `src/*.ts`
the build names; `src/public.ts` is what they re-export) is an exit no source file imports.

## Types

TypeScript has no `any`, non-null `!` or value `as`. Rust borrows rather than `.clone()`s, returns
errors rather than `unwrap` or `expect`, and waives no clippy lint without a `reason`.

## Quadratic

Every read, write, sync, fold, admission and recovery path costs what it touches or returns times a
logarithmic factor, never the product of two sizes (history × marks, table × lookups, keys ×
pages, or a field's distinct writers). A quadratic found is a bug, never a slow path to keep.

## Once

Each behaviour has one implementation. The sequencer places records (`Place` for a text,
`Composite` for other kinds, in the placing batch); the device applies canonical entries and
snapshots and compiles nothing for another writer.

## Engines

The engine has two ports, `crates/sequence` (device) and `src/sequence` (deployment), held to one
output by `bench/run.ts --race merge` (the v2 engine over every trace and generated history; model A
and the v2 field over every kind's). A "reference" or "oracle" copy beside them is dead code, and
deleted.

## Convex

Where the specification is Convex's own algorithm, the device runs it as Convex does, as search
runs Convex's ranking.

## Filter

`.filter` is the expression convex-js serializes (`server/impl/filter_builder_impl.ts`) evaluated
as convex-backend's `Expression::eval` (`crates/common/src/query.rs` at
`35d505238218a365d24b381a12c4410cc0716943`), operations, index value order and refusals word for
word, in two hosts: the device's store in Rust (`crates/storage/src/query/expression.rs`), for its
index reads and the rows of a search or virtual system table the runtime hands it, and the
deployment in TypeScript (`src/server/expression.ts`), for the rows it rebuilds a page from. Each is
held to `Expression::eval` by reading, no harness compares them, and no other code evaluates a
filter.
