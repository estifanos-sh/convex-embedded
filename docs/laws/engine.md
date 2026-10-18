# Engine

A device runs an application's device functions in its own JavaScript engine, QuickJS-ng
(`crates/script`), over the shim (`packages/embedded/src/device`) that defines the globals
Convex's runtime defines. Convex's runtime is the specification: each global a device defines
answers as Convex's V8 answers it, and the compatibility gate (`node scripts/build.ts script
--gate`, `scripts/compat/gate.ts`) runs every function of the gate application in both and
compares their answers row by row.

## No WebAssembly

A device runs no WebAssembly. This is the one deliberate divergence from Convex's runtime, by
the owner's decision: `WebAssembly` is absent from a device's globals, as in a plain QuickJS, and
the device pack (`src/bundler/device.ts`) refuses at build time, `EMBEDDED_DEFINITION`, an
application whose device graph imports a `.wasm` file or reads the `WebAssembly` global, before
it writes anything. A function that needs WebAssembly belongs in an action or on the deployment.

## Pack

A device's immutable bytes beyond its code (Convex's ICU data today) are its pack: entries under
`/`-separated names, installed by the build beside the engine before the device counts as ready,
and named with their digests by a manifest the build signs (`crates/pack`, `Manifest`, Ed25519,
its key baked into every build that reads one). The host owns the bytes and implements `Pack`:
`pack.read(name)` answers synchronously a `Lease` (natively a range of a read-only mapping, in the
browser's worker an allocation filled from the origin-private file system's synchronous access
handle), and dropping the lease is the event that releases them. A read is never lazy over the
network and never waits: an entry is installed or the pack is broken. A read that finds no entry
is a packaging bug, `EMBEDDED_INVARIANT`, which ends the run past every catch; nothing reruns it.

## Intl

`Intl` is ICU4C 77.1 (`crates/icu`, vendored with `convex-embedded.patch`, its build checking
every vendored file against the release) over the data Convex's runtime hands V8:
`deno_core_icudata` 0.77.0's `icudtl.dat` (Chromium's filter, tz 2025b), whose every item but the
conversion tables is the pack entry `icu/<tree>/<name>`. The glue (`crates/icu/glue`) makes ICU's
calls as V8 14.9's `src/objects/js-*.cc` make them; the shim reads options as V8 does and hands
the natives resolved values.

- Nothing of ICU's data occupies memory until a run touches it. ICU's loader is patched below
  resource lookup: the first open of an item reads that one entry, and only it.
- An item the dataset lacks is ICU's own missing resource, which ICU falls back from as V8's does;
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
