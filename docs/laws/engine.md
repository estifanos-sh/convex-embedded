# Engine

A device runs an application's device functions in its own JavaScript engine, QuickJS-ng
(`crates/script`), over the shim (`packages/embedded/src/device`) that defines the globals
Convex's runtime defines. Convex's runtime is the specification: each global a device defines
answers as Convex's V8 answers it, and the compatibility gate (`node scripts/build.ts script
--gate`, `scripts/compat/gate.ts`) runs every function of the gate application in both and
compares their answers row by row.

## Handlers

The core owns the engine. `crates/device` opens one warm `script::Engine` from the application's
device pack when the host installs it (`CoreInput::Install`: the pack's bytes beside the schema and
module graph hashes, which the host reads from the build), and every function an application
registers runs there (`crates/device/src/handlers.rs`, `dispatch.rs`): a call is one input, its
answer one effect. Nothing about a run crosses to the host between them.

- A query or mutation runs to its end inside the exchange that serves it. Its reads, writes,
  nested calls and `ctx.meta` are the handler port's operations (`src/device/context/port.ts`),
  answered in process by `handlers/session.rs` from the store: a query reads the version it pinned
  at its start, a mutation holds the store's gate from its start to its finish and stages its
  writes in the store's run, which commits them with its receipt, its schedules and its push in
  one transaction. An `await` is a QuickJS job the engine drains before the run answers.
- An action runs until it awaits an effect, which the core answers itself where the store can
  (`runQuery`, `runMutation`, `runAction` as calls of the core's own, `ctx.scheduler`,
  `ctx.storage`) and otherwise hands to the host: `fetch` is the `Fetch` effect, its reply the
  `Fetched` input, and `setTimeout` is the core's schedule wake (`Step::Idle`), never a host timer.
  An action holds no gate between effects.
- A run is held to Convex's execution limit by the engine's interrupt budget (`budget.rs`) and to
  its transaction limits by the core's meter (`handlers/meter.rs`); a run past either answers
  `EMBEDDED_INADMISSIBLE` `limitExceeded` and writes nothing.
- A watch's query runs here too. What it read (whole tables, rows, index points and windows,
  disclosed fields) the core matches against each commit to rerun only the watches it reaches,
  and what it answers the core decides (`crates/device/src/watches/hosted.rs`): while the store
  replicates, online from the deployment's copy of what it read, loading until that copy lands,
  and offline from the store (`pages.md`). The core forms each watch's hosted subscription and
  its pins, holds the scope they make with the replication client, and publishes an answer only
  when it moved; every host hands what it publishes to the watch's subscribers.
- The embedded component's `rev` functions run here as the pack's module `_component/embedded/rev`
  (`src/component/local.ts`): a nested call by a component reference runs one in the component's
  scope, where its table names address the store's own, held under the `__e_` prefix.
- The hosts hold no handler: no realm of the application's, no `ctx`, no entropy or clock swap,
  and no row walker on a run's path. A host that cannot supply a pack (a build that did not run
  the bundler) opens no runner.

## No WebAssembly

A device runs no WebAssembly. This is the one deliberate divergence from Convex's runtime, by
the owner's decision: `WebAssembly` is absent from a device's globals, as in a plain QuickJS, and
the device pack (`src/bundler/device.ts`) refuses at build time, `EMBEDDED_DEFINITION`, an
application whose device graph imports a `.wasm` file or reads the `WebAssembly` global, before
it writes anything. A function that needs WebAssembly belongs in an action or on the deployment.

## Pack

A device's immutable bytes (the application's bytecode and Convex's ICU data) are its pack:
entries under `/`-separated names `<section>/<item>`, installed by the build beside the engine
before the device counts as ready. Every section is one file in one container format, ICU's
common data file (`udata.cpp`'s offset table), which `Dat` reads and `pack::encode` writes: the
application's `app` section is the bytecode of each module as the item `<module name>` beside the
items `contract` and `entry` (the `script` contract it was compiled under, which the engine
refuses to read any other of, and the entry module's name), and `icu` is `icudtl.dat` itself.
The host owns the bytes and implements `Pack` (`crates/pack`): `pack.read(name)` answers
synchronously a `Lease`, and dropping the lease is the event that releases the bytes. A read is
never lazy over the network and never waits: an entry is installed or the pack is broken. A read
that finds no section of the name is a packaging bug, `EMBEDDED_INVARIANT`, which ends the run past
every catch; nothing reruns it. A read of an installed section's item its table lacks answers
`Absent`, which is no failure: it is the dataset's own answer to a reader that probes.

The ICU data is one installed file, Convex's `icudtl.dat` as the package ships it
(`dist/icu/icu.dat`, written by `node scripts/build.ts icu`), and its items are the entries
`icu/<name>`: `Dat` reads the file's table once, and an item's range at its first use, never the
whole file. The host installs the file and names its bytes in `CoreInput::Install`'s `data`: the
`length` bytes at `offset` of `file`. Natively `file` is a path, which the core maps read-only, so a
lease is a range of the mapping and the operating system pages in what an item touches, and no
copy of the file is made: Node and Bun name the package's file, iOS the resource in the
application's bundle, Android the application's package file and the range of the uncompressed
`icu.dat` asset in it (`AssetManager.openFd`). In a browser's worker `file` is the OPFS file's
name, downloaded into OPFS once and held by a read-only synchronous access handle, a lease being
one allocation filled from it by range. A browser without OPFS has no store to hold the file in,
and its open is refused as any store's is.

## Intl

`Intl` is ICU4C 77.1 (`crates/icu`, vendored with `convex-embedded.patch`, its build checking
every vendored file against the release) over the data Convex's runtime hands V8:
`deno_core_icudata` 0.77.0's `icudtl.dat` (Chromium's filter, tz 2025b), whose every item is the pack
entry `icu/<name>`. The glue (`crates/icu/glue`) makes ICU's
calls as V8 14.9's `src/objects/js-*.cc` make them; the shim reads options as V8 does and hands
the natives resolved values.

- Nothing of ICU's data occupies memory until a run touches it. ICU's loader is patched below
  resource lookup: the first open of an item reads that one entry, and only it.
- An item the dataset lacks (the pack's `Absent`) is ICU's own missing resource, which ICU falls
  back from as V8's does;
  an item the dataset has that the pack cannot answer fails the call, whatever ICU would have
  fallen back to.
- What ICU read stays resident until the last engine's ICU closes and ICU is torn down
  (`u_cleanup`): ICU's process-wide caches keep pointers into it, so no item is released sooner.
- A formatter is built once per locale and options and kept for the engine's life.
- Natively ICU4C links into the engine; in the browser it is a WebAssembly module of its own,
  sharing the engine's memory and function table, instantiated at the first call into it, so the
  engine module is as small as one without `Intl`.

## Temporal

`Temporal` is always on, computed by `temporal_rs` 0.2.6, the release Convex's V8 links through
`temporal_capi`. The shim implements V8's object model and argument reading
(`src/objects/js-temporal-objects.cc`); the natives compute what V8 asks `temporal_capi` for, and a
`temporal_rs` error reaches the application as V8 words it, `Temporal error: <message>`.

- Time zone rules are ICU's `zoneinfo64.res`, the pack entry `icu/zoneinfo64.res`, read at the
  first call that needs a zone and held for the engine's life, never `temporal_rs`'s bundled data.
- `Temporal.Now` is Convex's: its instant is `Date.now()`'s and its time zone `UTC`.
- A Temporal object and an `Intl` object are refused by `structuredClone`, as V8's serializer
  refuses them.
