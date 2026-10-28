---
title: Design history
description: Why the device store is our own log-structured engine, why handlers run in QuickJS-ng, and why the device runs a pack compiled ahead of time, with the numbers each decision was made on.
---

Three choices shape the device more than any other: the storage engine under the store, the
JavaScript engine that runs an application's functions, and the pack that engine runs. Each was
settled the way the project settles design questions: a spike that measures the candidates on the
real workload, counting the work each does (allocations, bytes, blocks read, milliseconds on an
idle machine), and the simplest candidate that wins. The numbers below are the ones recorded when
each decision was made. For the systems these designs borrow from, see
[influences](/architecture/influences).

## Origins

The project began as a distant goal, set by the failures of [Replicate](https://github.com/trestleinc/replicate), a local-first
sync engine for Convex that keeps a copy of the data in client-side SQLite and syncs it through
Convex with CRDTs. Judged by its author, Replicate had much worse developer experience and
performance than the goal, no pagination, and did not fix the problems of CRDTs or how they scale.
Convex Embedded set out to be plain Convex on the device instead (the first Principle).

The first version, [convex-embedded](https://github.com/robelest/convex-embedded), was written in TypeScript, inspired by [Concave](https://concave.dev/), a Convex-compatible
runtime that runs the same `convex/` folder on Cloudflare, Bun or Node. The move to WebAssembly came
because of Turso, which ran as WebAssembly in the browser, and because the Convex client, though not
the runtime, could be put on WebAssembly.

What came after is told below: the store became [its own log-structured engine](#why-the-store-is-its-own-log-structured-engine)
and Turso left the tree, the core became Rust, and handlers moved to
[QuickJS-ng](#why-handlers-run-in-quickjs-ng).

## Why the store is its own log-structured engine

**Where it started.** Until late September 2026 the device store was built on [Turso](https://github.com/tursodatabase/turso), a Rust
rewrite of [SQLite](https://sqlite.org/), vendored into the tree (285,780 lines of `turso_core`). The store wrote its
documents, indexes, ledger and replication state as SQL tables, and in the browser Turso ran as
WebAssembly over [OPFS](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system) inside the store's worker.

**What the measurements showed.** The goal set for the browser store was to beat [IndexedDB](https://www.w3.org/TR/IndexedDB/) on
every workload and to be much faster at hydration. Measured in Chromium against IndexedDB and a
prototype of the engine that replaced Turso, in milliseconds:

| Workload            | IndexedDB | Turso                    | New engine |
| ------------------- | --------- | ------------------------ | ---------- |
| Load 10k rows       | 2,103     | 2,747                    | 284        |
| Load 100k rows      | 25,001    | 45,325                   | 4,007      |
| Open                | 0.1–2     | about 70 (WebKit 200)    | 6–7        |
| Hydrate 10k         | 40        | 72                       | 22         |
| Hydrate 100k        | 372       | 589                      | 261        |
| Filter, 200 queries | 136       | 68                       | 37         |
| Point read, 200     | 12        | 9.6                      | 6.3        |
| Durable write, 200  | 77        | 63 (no flush per commit) | 57         |

Four costs stood behind those numbers:

- **Size.** The Turso artifact was 6.69 MB (1.83 MB [brotli](https://www.rfc-editor.org/rfc/rfc7932)). Turso's own code was 1.50 MB of a
  6.14 MB module, almost all of it SQL machinery: its bytecode VM 191 KB, translation and the
  optimizer about 550 KB. The engine that replaced it was
  105 KB (39 KB brotli). The artifact's size was most of the gap in open time and in WebKit's
  compile of the module.
- **Space.** The bench's issue-tracker workload (`packages/embedded/bench/linear`) at 10k issues
  stored a 95.1 MiB file, 5.4 times the application's JSON, where IndexedDB held 20.6 MiB. One
  bookkeeping table alone was 49.0 MiB.
- **Write path.** SQLite's write-ahead log is checkpointed back into the database file: Turso's
  automatic checkpoint backfilled about 150 log pages inside a commit about every 21 commits, so a
  commit's latency depended on which commit it was. Opening wrote the log again (2.4–2.6 ms, 4
  writes and 5 flushes).
- **A planner the store did not need.** Every query a Convex function runs is a range of one
  index. The planner added cost without choice: a cold pull of 10 pages took 9.5 s until every
  statement named its index (`INDEXED BY`), because the planner mis-costed a composite key.

The question "why does the store need SQL at all?" settled it. The store needs ordered keys,
point reads, range scans, range deletes and atomic batches, which is what an LSM engine is.

**The move.** `crates/lsm` was written as an ordered key-value engine with transactions over an
abstract file interface. For one day the store ran a transitional SQL layer over it; then every
area moved to typed keyspaces and the SQL layer (parser, planner, executor and catalog) was
deleted on 2026-09-26, 81 files changed, 1,162 lines added and 5,063 removed. Turso left the build
the same day. There was no switch between the two backends and no migration: a store written by
the old layout opens empty, as every layout change does before release (`docs/spec/storage/layout.md`,
Emptied).

**What it gave.** Measured after the move:

- The shipped browser module is 1,046,901 bytes brotli without Turso's crates (about 1.77 MB of
  them); the engine adds 45,883 bytes.
- The issue-tracker workload at 10k stores 7.4 MiB, against IndexedDB's 13.7 MiB.
- A blocked [Bloom filter](https://doi.org/10.1007/978-3-540-72845-0_9) per segment cut a present key's point read from 1.93 blocks to 0.94, and
  an absent key's from 1.26 to 0.05.
- A [CLOCK](https://multicians.org/paging-experiment.pdf) block cache with readahead: 200 point reads after a 48 MB scan read no file (133
  before).
- Pacing maintenance by the work owed over the room left ([TigerBeetle's](https://github.com/tigerbeetle/tigerbeetle/blob/main/src/lsm/compaction.zig) way) cut a step's p99 from
  3.4 ms to 63 µs.
- Barrier syncs for maintenance on [Apple](https://developer.apple.com/documentation/xcode/reducing-disk-writes) (`F_BARRIERFSYNC`, 0.7–1.2 ms against `F_FULLFSYNC`'s
  4.0–5.3 ms) and values kept in the memtable took a keystroke from 754 to 599 µs, and a hot
  memtable read from 0.46 to 0.26 µs.
- Folding at the backlog and syncing only at fences took a 50 MiB file's write from 2.2–2.6 s to
  0.52–0.67 s.

**What it cost.** The engine is ours to keep: `crates/lsm` is about 6,800 lines and the typed
keyspaces about 8,900. Open is 6–7 ms where IndexedDB opens in under 2. Block compression bought
space (19.9 to 7.4 MiB) but cost load time (1,028 to 1,358 ms), and was removed again in favour of
raw blocks and fewer syncs. [LZ4](https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md) blocks came back once device storage was the larger cost: a
narrow row keeps 44% of its bytes and a wide one 77%, for 0 to 15% more ingest time
(`docs/engineering/size.yaml`, Blocks). Some designs were tried and reversed on measurement: keeping large
values only as their place in the log ([WiscKey's](https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu) separation) made every read of a recent value read
a file on OPFS, and the values went back into the memtable.

**What was not chosen.** [redb](https://github.com/cberner/redb) pays a copy-on-write path per commit: a six-key commit took
135–231 µs against the engine's 14–24 µs. [LMDB](http://www.lmdb.tech/doc/) needs `mmap`, which WebAssembly does not have. [sled](https://github.com/spacejam/sled)
had high space amplification. SQLite in any form is a closed question: what it adds is a query
planner the store does not use. The engine's own design is on the [lsm page](/architecture/crates/lsm).

## Why handlers run in QuickJS-ng

**Where it started.** At first each host ran an application's functions in its own JavaScript
engine: [V8](https://v8.dev/) in Chromium and Node, [JavaScriptCore](https://docs.webkit.org/Deep%20Dive/JSC/JavaScriptCore.html) in Safari and Bun, [Hermes](https://github.com/facebook/hermes) in React Native. That
gave the device four engines whose answers differed from Convex's V8 wherever their built-ins did
(Hermes's `Intl`, Safari's ICU), and it put the handler, its `ctx`, its entropy and its clock in
each host's code rather than the core's.

**The spike.** Four engines ran the same workloads embedded in the core, on the iOS simulator
with JIT off (as Hermes and iOS's JavaScriptCore always run on device):

| Engine         | Cold start | Footprint | Summed p50 per operation | Peak on the items workload |
| -------------- | ---------- | --------- | ------------------------ | -------------------------- |
| QuickJS-ng     | 0.637 ms   | 9.13 MiB  | 1,050 µs                 | 9.3 MiB                    |
| Hermes         | 1.53 ms    | 10.2 MiB  | 1,680 µs                 | 17.7 MiB                   |
| V8             | 1.68 ms    | 11.9 MiB  | 2,100 µs                 | 34.5 MiB                   |
| JavaScriptCore | 6.17 ms    | 12.5 MiB  | 3,150 µs                 |                            |

Cold start and memory were the criteria, then per-operation cost; [QuickJS-ng](https://github.com/quickjs-ng/quickjs) led on each. It also
builds as C for every target the core does, `wasm32-wasip1` included, so one engine runs inside
the core on every host, and V8's Rust embedding had no prebuilt for Android's aarch64. QuickJS-ng was
chosen on 2026-10-17, and two days later the core took over running every handler: the hosts hold
no realm of the application's, no `ctx` and no entropy or clock swap (`docs/spec/runtime/handlers.yaml`,
Owned).

**What we changed in QuickJS-ng.** The engine is QuickJS-ng 0.17.0, fetched by digest
(`tools/sources.ts`) and patched by `crates/runtime/quickjs/convex-embedded.patch`. The patch makes
it answer as Convex's V8 does and run the core's workloads cheaply:

- V8's error messages and callee names, and code generation from strings and dynamic `import`
  refused with V8's text.
- Time in UTC, as Convex runs every function with `TZ=UTC`; `Date`, `performance.now`,
  `Math.random` and `crypto.getRandomValues` read the run's time and seed, so a replay on the
  deployment draws what the device drew.
- An interrupt counter, so a replicated run's 1 s limit is counted in polls rather than wall time:
  10⁹ polls a second, the highest rate measured across six workloads against V8's seconds.
- Continuation data, as V8 keeps for [`AsyncLocalStorage`](https://nodejs.org/api/async_context.html).
- A shorter await path. Measured in instructions: an `await` went from 5,720 to 1,162, an awaited
  read from 13,393 to 9,156, and an empty handler from 9,150 to 7,573; 16 awaits went from 3.64 to
  1.00 µs, where V8 takes 1.4 µs.
- Each allocation size class keeps its last emptied arena, and a run collects no cycle garbage:
  a keystroke's run 25.8% faster with peak memory 441 KB to 350 KB, a 500-row page's peak 2.17 MB
  to 411 KB.

Around the patch: application modules evaluate at their first call, as Convex loads only the
called function's module graph, which took the engine's heap at 400 modules from 15.38 MB to
1.59 MB. WebAssembly was removed from the device (1.50 MB raw of the browser module). A nested call
reuses the value its caller already decoded, and is metered to Convex's limits. The compatibility
gate runs every function of a gate application on both engines and compares the answers row by
row (`node tools/build.ts runtime --gate`).

**`Intl`.** The device's `Intl` is [ICU4C](https://icu.unicode.org/) 77.1 over the exact ICU data file Convex's runtime hands
V8, pinned by digest; the rule was that [ICU4X](https://github.com/unicode-org/icu4x) would replace it only if it differed on no gate
row. ICU4C is called from Rust through its C API, the C++ glue (2,210 lines) deleted, and
patched only to read its data an item at a time from the pack ([icu](/architecture/crates/icu)).

## Why the device runs a pack

**What a pack is.** A device pack is everything the engine reads, compiled at build time: the
application's module bytecode with its entry, schema and function registry (`app`), the runtime's
JavaScript as bytecode (`shim`), and Convex's ICU data (`icu`, 10,822,192 bytes). Each section is
one file named by its [SHA-256](https://csrc.nist.gov/pubs/fips/180-4/upd1/final), in [ICU's `.dat` container](https://unicode-org.github.io/icu/userguide/icu_data/), and a manifest names the engine's digest
and each section's name, digest and size ([pack](/architecture/crates/pack)).

**Why bytecode ahead of time.** [QuickJS](https://bellard.org/quickjs/) can load serialized bytecode without parsing, so the
shipped engine is built without its parser (`QJS_DISABLE_PARSER`), 158 KB less object code, and a
cold start skips the parse: loading bytecode saved 1.24 ms of the 1.88 ms that parsing source
took in the engine spike. Recording each function's metadata at build time too took install from
11.71 to 11.18 ms. The cost moves to the build machine.

**The pack compiler.** The bundler runs the `pack` binary, the runtime crate built with its
`compile` feature (`node tools/build.ts packer`), so the compiler is the same engine the device
runs, with its parser. Because a project's CI may be Linux, `node tools/build.ts linux` builds the
linux-x64-gnu compiler in Docker (`tools/linux.Dockerfile`, Debian bookworm, glibc 2.36); it writes
packs byte-identical to the macOS compiler's. The bundler refuses a stale compiler.

**Verification and installation.** A manifest naming another engine is refused before anything is
read, since QuickJS reads bytecode without checking it. A host places a pack by streaming each file
into place, hashing it as it is copied, renaming it once it matches its name, and writing the
manifest last, so a device counts as ready only once every section it names is present and
verified. Reads never hash again (`docs/spec/runtime/pack/manifest.yaml`, Verified). Whether an application update carries a new
pack is an open question in that law.
