# Engine

A device runs an application's device functions in its own JavaScript engine, QuickJS-ng
(`crates/runtime`), over the shim (`packages/embedded/src/runtime`) that defines the globals
Convex's runtime defines. Convex's runtime is the specification: each global a device defines
answers as Convex's V8 answers it, and the compatibility gate (`node tools/build.ts runtime
--gate`, `packages/embedded/bench/compat/gate.ts`) runs every function of the gate application in both and
compares their answers row by row.

## Handlers

The core owns the engine. `crates/kernel` opens one warm `runtime::Engine` from the application's
device pack when the host installs it (`CoreInput::Install`: the path of the pack's manifest, whose
schema and module graph hashes are the ones the core's pushes name), and every function an
application registers runs there (`crates/kernel/src/handlers.rs`, `dispatch.rs`): a call is one input, its
answer one effect. Nothing about a run crosses to the host between them.

- A query or mutation runs to its end inside the exchange that serves it. Its reads, writes,
  nested calls and `ctx.meta` are the handler port's operations (`src/runtime/context/port.ts`),
  answered in process by `handlers/session.rs` from the store: a query reads the version it pinned
  at its start, a mutation holds the store's gate from its start to its finish and stages its
  writes in the store's run, which commits them with its receipt, its schedules and its push in
  one transaction. An `await` is a QuickJS job the engine drains before the run answers. A nested
  call of an application function draws from a generator its caller's next draw seeds
  (`random.enter` and `random.leave`), as Convex seeds a nested function's, so a replay draws
  what the device drew ("Settlement and durability").
- An action runs until it awaits an effect, which the core answers itself where the store can
  (`runQuery`, `runMutation`, `runAction` as calls of the core's own, `ctx.scheduler`,
  `ctx.storage`) and otherwise hands to the host: `fetch` is the `Fetch` effect, its reply the
  `Fetched` input, and `setTimeout` is the core's schedule wake (`Step::Idle`), never a host timer.
  An action holds no gate between effects.
- A replicated run is held to Convex's execution limit by the engine's interrupt budget
  (`budget.rs`) and to its transaction limits by the core's meter (`handlers/meter.rs`); a run
  past either answers `EMBEDDED_INADMISSIBLE` `limitExceeded` and writes nothing. A local run, an
  action's included, is held to neither ("Identity and lifecycle laws", Bounds).
- A watch's query runs here too. What it read (whole tables, rows, index points and windows,
  disclosed fields) the core matches against each commit to rerun only the watches it reaches,
  and what it answers the core decides (`crates/kernel/src/watches/hosted.rs`): while the store
  replicates, online from the deployment's copy of what it read, loading until that copy lands,
  and offline from the store ("Watches", Online). The core forms each watch's hosted subscription and
  its pins, holds the scope they make with the replication client, and publishes an answer only
  when it moved, once for every subscriber of the watch, with the edits from the answer they hold
  ("Watches", Fan, Edits); every host hands what it publishes to the subscribers it names.
- The embedded component's `rev` functions run here as the pack's module `_component/embedded/rev`
  (`src/component/local.ts`): a nested call by a component reference runs one in the component's
  scope, where its table names address the store's own, held under the `__e_` prefix.
- The hosts hold no handler: no realm of the application's, no `ctx`, no entropy or clock swap,
  and no row walker on a run's path. A host that cannot supply a pack (a build that did not run
  the bundler) opens no runner.

## Modules

Opening the engine evaluates the shim alone. An application module evaluates at the first call
that names one of its functions, a nested call's included, with its static imports, as Convex
loads only the called function's module graph (`crates/isolate/src/environment/udf/phase.rs`,
`UdfPhase`); a module no call reaches is never evaluated, so open time and the engine's heap
cost the modules the device's calls reach, not every module the pack holds. The pack's entry
registers each function module by its Convex module id as the pack module that holds it
(`src/bundler/device.ts`), and the engine evaluates it by name (`__native.module.evaluate`), the
module a static import already read being that same module.

A module's top level runs in Convex's import phase, never in the calling run: it reads the
engine's import clock and seed, the clock and seed the engine opened at, the seed's generator
fresh for each module graph evaluated, as Convex's reads its push's `import_phase_rng_seed` and
`import_phase_unix_timestamp` whatever request first reaches it, and it spends a budget of its
own, Convex's per-request limit where the calling run is held to one (`budget.rs`), never what
the calling run has left; the run's own clock, draws and spent work resume after it unchanged.
The top level runs as the calling run's kind, as Convex evaluates a module in the environment of
the request that loads it: an action's may draw cryptographic randomness
(`environment/action/mod.rs`, `crypto_rng`), a query's or a mutation's may not; and in an
action's, `fetch`, `formData()` and the timers are refused with Convex's "… unsupported at import
time" (`environment/action/phase.rs`, `require_executing`). What it keeps is the module's state
for every call after, as the warm engine keeps it.

A module whose import fails fails the call that reached it and every later call of its functions,
as Convex's evaluation for each request fails again, each the same way: a top level that throws
throws that error; one that leaves a promise rejected with no handler when it ends throws that
reason; one past its budget ends the call `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's
timeout text; one that meets an uncatchable developer error ends it with that error's text. The
import's clock, seed and budget are its own, so a later evaluation would end as the first did.
A module graph that does not link (the pack lacks a module it imports) fails with
`EMBEDDED_RUNTIME`, and so does every module evaluation after it: QuickJS keeps the half-linked
graph and finds its modules by name for any later import.

A top level that awaits is refused, as Convex refuses it ("Top-level awaits in source files are
unsupported", `crates/isolate/src/execution_scope.rs`, `instantiate_and_eval_module`): the pack
compiler evaluates every module when it records the pack's functions, so such a module fails the
build `EMBEDDED_DEFINITION` with that text, and a device that meets one fails the call with it.

## No WebAssembly

A device runs no WebAssembly. This is one of the deliberate divergences from Convex's
runtime (the others are the environment, below, and the local function's unbounded transaction, `identity.md` Bounds), by the owner's decision: `WebAssembly` is absent from a device's globals, as in a plain QuickJS, and
the device pack (`src/bundler/device.ts`) refuses at build time, `EMBEDDED_DEFINITION`, an
application whose device graph imports a `.wasm` file or reads the `WebAssembly` global, before
it writes anything. A function that needs WebAssembly belongs in an action or on the deployment.

## No code generation from strings

A device's context has no eval intrinsic (`context`, `crates/runtime/src/engine.rs`), the effect of
V8's `--disallow-code-generation-from-strings` in Convex's isolate: `eval`, indirect `eval` and the
`Function`, `AsyncFunction` and `GeneratorFunction` constructors throw
`EvalError: Code generation from strings disallowed for this context`, in every function a device
runs, and `typeof eval` stays `"function"`. The pack compiler compiles module source ahead of time in
a context of its own, so a pack still carries bytecode.

## No environment variables

A device holds none of the deployment's environment variables, another deliberate divergence:
a deployment's secrets never ship to a device. `process.env` checks a name as Convex does
(`src/runtime/globals/process.ts`, with Convex's text for a name it refuses) and reads every valid
one as `undefined` (`op::ENVIRONMENT`, `crates/kernel/src/handlers/session.rs`), on the device
alone; a replicated function's run on the deployment reads Convex's own.

## Pack

A device's immutable bytes (the application's bytecode, the shim's and Convex's ICU data) are its
pack: entries under `/`-separated names `<section>/<item>`, installed by the build beside the
engine before the device counts as ready. A pack is rooted at its manifest (`crates/pack`,
`manifest.rs`), the one small file a host names in `CoreInput::Install`'s `root`, which names the
engine it was built for, the application's module graph and store schema hashes, and each section
by its name, its SHA-256 and its length; each section is the file `<digest>.sec` beside the
manifest. The engine is the `runtime` contract the bytecode was compiled under and is the
manifest's version: QuickJS reads bytecode unchecked, so the core refuses a manifest of any other
engine, and a pack whose `icu` section is not the ICU data the engine pins (`icu::DATA`), before it
reads anything else, `EMBEDDED_DEFINITION`. A change to the manifest's layout rotates the `runtime`
contract (`contracts.md`).

A manifest may be signed. A build given the developer's Ed25519 signing key (the bundler plugin's
option `pack: { signingKey }`, a PKCS #8 PEM read from an environment variable in CI; the same
option on the unplugin, Vite and Metro adapters, and `Bundle.compile(signingKey)`) appends the
key's public half and its signature of every byte before it, the public half included
(`Manifest::sign`); a build given none writes a manifest that says it is unsigned and carries
neither. The trusted key is the public half the build writes into the application's own code,
never one read from a pack or fetched with one: the registry module a JavaScript bundle carries
(`pack.key`, the browser's and React Native's), and the generated contract a Node or Bun worker
imports (`packKey`). The host hands it to the core with the pack it installs (`CoreInput::Install`'s
`key`), and the core verifies the manifest under it (`Manifest::verify`) at every open of the pack,
so before the store is set up for the pack's schema and before any of its bytes runs: a manifest
with no signature, another key's, or bytes that changed since it was signed (a hash, a section's
digest, the key or the signature itself) is refused `EMBEDDED_DEFINITION`, the install answers that
refusal, and no handler is installed, so every call answers that the application's pack is not
installed. A pack a development server serves is verified the same way before any of its
sections is fetched: its manifest streams first and is renamed into place last. One path serves
every host, the core's; an application built without a key hands none and its device installs
the pack its build named unverified, as the platform delivered it (an iOS code signature, a signed
APK or bundle, the origin a page and its pack come from). The Swift and Gradle plugins
take the same key (the environment variable `CONVEX_EMBEDDED_SIGNING_KEY` the Swift plugin and
`platform.mjs pack` read, the Gradle extension's `signingKey` which sets it for the task) and write
the public half as `<name>.key` beside the bundled pack, in the app's bundle or assets, which the
Swift and Kotlin hosts hand the core as `key`; a build without a key writes none. No host has an
option for any of this; the key travels with the application's build, and changing it takes a new build. The packer reads
the key's seed from a file it is named, never an argument, and the bundler deletes that file when
the packer ends. Verifying costs one encoding of the manifest (one allocation of its length) and
one Ed25519 verification, twice an install (the schema's read and the handlers' open each open the
pack) (`bench scale sign`).

A directory of packs keeps three when it prunes (`pack::Kept`): the pack the application bundled,
which a device that never connects runs and which is never deleted; the current one; and the one
before it, so a deployment that names it again needs no download. Each keeps its sections and its
manifest, the bundled one under `manifest` and every other under `<digest>.manifest`, its digest
the SHA-256 of the manifest's bytes, signature included; every other file, and a part a process
ended before sealing it, is deleted. Placing a bundled pack keeps it as bundled and current and the
pack it replaced as previous.

Every section is one file in one container format, ICU's common data file (`udata.cpp`'s offset
table), which `Dat` reads and `pack::encode` writes:

- `app` is the bytecode of each of the application's modules as the item `<module name>`, beside
  the items `entry` (the entry module's name), `schema` (the store's schema as the core's
  binding encodes it) and `functions` (what the modules register: each function's path, kind,
  visibility, placement and validators' JSON, as a value's encoding). The packer evaluates the
  modules once to record `functions`, as Convex's deployment records a module's functions when it
  is pushed; a device reads the item and never asks its engine, so no validator's JSON is built
  on a device. The packer evaluates at a fixed clock and seed, so a registration whose validators
  or kind read the clock or `Math.random` as its module evaluates is recorded as that evaluation
  made it, as Convex's push analysis records it.
- `shim` is the shim's bytecode, minified and compiled without its source
  (`JS_WRITE_OBJ_STRIP_SOURCE`), so a global it defines prints as V8's own do, `[native code]`:
  the module `shim/<item>` is its item `<item>`. Its bytes depend only on the package, so every
  application of one package version places the same file.
- `icu` is `icudtl.dat` itself.

The host places the files and implements `Place` (`crates/pack`): the manifest is read whole, each
section's length is checked against it at install, and a section is opened at the first read of
one of its entries and never before, so an engine that never touches `Intl` opens none of ICU's
data. A file is verified once, when the build or the host places it under its digest; reads never
hash. `pack.read(name)` answers synchronously a `Lease`, and dropping the lease is the event that
releases the bytes. A read is never lazy over the network and never waits: an entry is installed
or the pack is broken. A read that finds no section of the name is a packaging bug,
`EMBEDDED_INVARIANT`, which ends the run past every catch; nothing reruns it. A read of an
installed section's item its table lacks answers `Absent`, which is no failure: it is the dataset's
own answer to a reader that probes.

The packer (`crates/runtime`, `pack`, run by `src/bundler/packer.ts`) writes a pack's directory:
each section placed under its digest unless it is there already, the manifest last through one
rename, so a reader sees the old pack or the new one whole, and every section the new manifest
does not name deleted after it. The ICU data is Convex's `icudtl.dat` as the package ships it
(`dist/icu/icu.dat`, written by `node tools/build.ts icu`), which the manifest names as the `icu`
section but the pack's directory never holds, so no application's tree carries a copy: Node and
Bun map the package's own file in place (`CoreInput::Install`'s `icu`), a browser downloads it
from the package's asset, and a native build places it from the package beside the other
sections (the Gradle plugin's `packConvexEmbedded<Variant>`, which runs `platform.mjs pack`; React Native's `place`); its items are the entries
`icu/<name>`, and `Dat` reads the file's table once and an item's range at its first use, never
the whole file. A packer built for another engine than the package's (a contract rotated since
`node tools/build.ts packer` last ran) writes a manifest the app would refuse, so the bundler
refuses it at the build, naming the rebuild. An embedding command (`react-native bundle`,
`expo export:embed`) that names no `--bundle-output`, `--platform`, or for iOS `--assets-dest` is
refused at the build too, since the pack would ship nowhere. A plain `expo export` (web builds,
which use WebAssembly and no native pack, and over-the-air updates) is not refused; whether an
update carries a pack is open.

Natively `root` is a path, and the core maps each section read-only from the manifest's directory,
so a lease is a range of the mapping, the operating system pages in what an item touches, and no
copy is made at open: Node and Bun install the directory the bundler wrote beside the application's
generated contract (`embedded.generated.pack/`). A native host whose build put the files where
nothing maps them places them through the core (`pack::Install`, reached as `host::place`, the C
`cem_place` and Kotlin's `Native.place`): each file is copied once, streamed, into a directory of
the device's own (Android the pack its assets carry, compressed or not, through the NDK's asset
manager; a React Native release build the files Metro wrote beside its JavaScript bundle, which the
app's assets or bundle carry, and the ICU data the package ships there), into a `.part` that is
verified against the digest its name spells as its bytes are written (`pack::Verifier`, so a
placed file is hashed once and never read back) before it is renamed to that name, the
manifest written last, every other file of the directory deleted after it, and a section whose
digest-named file is there already kept. A React Native app whose JavaScript bundle a Metro server
serves names `CoreInput::Install` the files that server serves (`PACK_SERVED`), ICU's among them,
and the core places each it does not hold the same way, streamed in by the performer's `download`
effect, one at a time and the manifest last, before it installs the pack. In a browser's worker `root`
is the manifest's OPFS name: the worker places each file into OPFS once under its name (the
manifest under its own digest, ICU's section downloaded), the sections at once while the store
opens and the manifest after them, each streamed into a `.part` the core verifies chunk by chunk
(`pack_verifier_open`, `_update`, `_finish`) before it is renamed, and holds it by a read-only
synchronous access handle, a lease being one allocation filled from it by range. A section's
download bypasses the HTTP cache (`cache: "no-store"`): OPFS keeps the file under its digest, so a
cached copy is never read again. A browser without OPFS has no
store to hold the files in, and its open is refused as any store's is.

## Intl

`Intl` is ICU4C 77.1 (`crates/icu`: the release archive, fetched by its digest, with
`convex-embedded.patch` applied) over the data Convex's runtime hands V8:
`deno_core_icudata` 0.77.0's `icudtl.dat` (Chromium's filter, tz 2025b), whose every item is the pack
entry `icu/<name>`. `crates/icu` makes ICU's calls through ICU4C's C API as V8 14.9's
`src/objects/js-*.cc` make them through its C++ API (the one step only C++ has, a locale's alias
replacement, ported over the same `metadata` bundle); the shim reads options as V8 does and hands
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
  sharing the engine's memory, instantiated at the first call into it, so the
  engine module is as small as one without `Intl`. Its data and stack lie in pages just past the
  engine's own, which the memory holds from its creation, so the engine's heap never grows into
  them; an engine that read no item of ICU's data closes without calling into ICU.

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

The browser's worker places the pack into OPFS under the files' digest names (`opfs.ts`): the
bundler serves each section and the manifest from a URL of its own, never inside the worker's code,
and the worker streams each file it does not hold whole into `<name>.part`, never holding a file in
memory, sections first and the manifest last. The core verifies the streamed file once
(`pack::Verifier`, which the module's `pack_verifier_open`, `_update` and `_finish` stream the placed bytes through) and only then is it renamed to
its digest name, so a file under a digest name is whole and verified, and a file that hashes to
another digest is removed with the `Malformed` refusal. Each store keeps the list of the files its
pack names beside its files (`<path>.pack`), written before anything is placed; a placed file or
`.part` no store's list names is removed at the end of an install, under the one Web Lock that
serializes installs, so an application's build that changes a section never leaves the old one
behind and a section shared by two applications stays while either names it. A file a worker still
holds open cannot be removed and stays until the next install prunes it.
