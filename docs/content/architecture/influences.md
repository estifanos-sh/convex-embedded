---
title: Influences
description: The databases, papers, engines and Convex sources the system's design draws from, what was taken from each, what was changed, and where it shows up.
---

Convex Embedded is a database that runs on a phone or in a browser tab, but most of its designs
come from systems built for servers: log-structured storage engines, a financial database's
compaction pacing, protocol libraries that do no I/O, and Convex's own client and backend. This
page maps each outside design to the place it shaped, and to what we changed. Only designs the
code, the laws or the commit history name as a source appear here. For the decisions themselves,
see [design history](/architecture/decisions), whose [history](/architecture/decisions#history) tells
where the project began.

Every source is named once, in one form: its linked name, then its authors and venue and year for
a paper, or its project for code and documentation. Each row says what was taken, what was
changed (a dash where nothing is recorded) and where it lives. The [references](#references) list
every source once.

## Convex

Convex is the specification (the first Principle). Where the device does something Convex does,
it does it Convex's way, and the code names the Convex source it follows.

| Source                                                                                                                                     | Taken                                                                                | Changed                                                                         | Where                                                              |
| ------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------- | ------------------------------------------------------------------ |
| [BaseConvexClient](https://github.com/convex/convex-js/blob/main/src/browser/sync/client.ts), convex-js                                    | the messages the replication driver sends and receives                               | the driver is a state machine of inputs and effects that owns no socket         | [remote](/architecture/crates/remote)                              |
| [WebSocketManager](https://github.com/convex/convex-js/blob/main/src/browser/sync/web_socket_manager.ts), convex-js                        | the reconnect backoff, the first of the device's three clocks                        | the driver names the wake instant and the host's one timer performs it          | [remote](/architecture/crates/remote)                              |
| [AuthenticationManager](https://github.com/convex/convex-js/blob/main/src/browser/sync/authentication_manager.ts), convex-js               | pausing the session while a token changes                                            | —                                                                               | [remote](/architecture/crates/remote)                              |
| [knobs.rs](https://github.com/convex/convex-backend/blob/main/crates/common/src/knobs.rs), convex-backend                                  | inbound backpressure: a slow reader gets fewer, coarser transitions                  | —                                                                               | [remote](/architecture/crates/remote)                              |
| [How Convex Works](https://stack.convex.dev/how-convex-works), Convex                                                                      | read sets and subscriptions: a commit reruns only the watches whose reads it reaches | the device keeps the index ranges a watch read in an interval tree              | [kernel](/architecture/crates/kernel)                              |
| [phase.rs](https://github.com/convex/convex-backend/blob/main/crates/isolate/src/environment/udf/phase.rs), convex-backend                 | lazy module evaluation: a function's module graph loads at its first call            | —                                                                               | [runtime](/architecture/crates/runtime)                            |
| [async_syscall.rs](https://github.com/convex/convex-backend/blob/main/crates/isolate/src/environment/udf/async_syscall.rs), convex-backend | how a nested call runs                                                               | a nested call reuses the value its caller already decoded                       | [runtime](/architecture/crates/runtime)                            |
| [execution_size.rs](https://github.com/convex/convex-backend/blob/main/crates/database/src/execution_size.rs), convex-backend              | the meter on a replicated run                                                        | local runs are not metered                                                      | [kernel](/architecture/crates/kernel)                              |
| [deno_core_icudata](https://docs.rs/deno_core_icudata), Deno                                                                               | the ICU data file Convex's runtime hands V8, pinned by digest                        | read an item at a time from the pack                                            | [icu](/architecture/crates/icu), [pack](/architecture/crates/pack) |
| [src/objects](https://github.com/v8/v8/tree/main/src/objects), V8                                                                          | how an `Intl` option resolves, so answers are identical to the deployment's          | ICU4C's C API is called where V8 calls its C++ API; alias replacement is ported | [icu](/architecture/crates/icu)                                    |

Where we differ, the difference is the device's: offline, the store is the device's whole truth,
and a write the deployment refuses is kept as a `rejected` revision rather than lost.

## Concurrency control

How a device's write is decided, [the CAS model](/architecture/cas), is compare-and-swap at the
grain of a mutation: the device's run is an optimistic attempt and the deployment's run of the same
handler, on Convex's own optimistic concurrency control, decides it. That page compares it with each
source below.

| Source                                                                                                                                           | Taken                                                                                     | Changed                                                                                            | Where                          |
| ------------------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- | ------------------------------ |
| [Wait-free synchronization](https://doi.org/10.1145/114005.102808), Herlihy, ACM TOPLAS 1991                                                     | write only if what is there is what was expected                                          | the expectation is a mutation's decision, and the losing write is kept as a revision               | [CAS model](/architecture/cas) |
| [On optimistic methods for concurrency control](https://doi.org/10.1145/319566.319567), Kung and Robinson, ACM TODS 1981                         | run on local copies, validate, then write                                                 | validation is the deployment re-running the handler; a failed one is not restarted                 | [CAS model](/architecture/cas) |
| [RFC 9110, section 13](https://www.rfc-editor.org/rfc/rfc9110.html#section-13), Fielding, Nottingham and Reschke, IETF 2022                      | a write conditional on the current state, against the lost update                         | the condition is the application's handler                                                         | [CAS model](/architecture/cas) |
| [Condition expressions](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/Expressions.ConditionExpressions.html), Amazon DynamoDB | a write conditional on the item's current state                                           | the condition is any code the handler runs                                                         | [CAS model](/architecture/cas) |
| [git push](https://git-scm.com/docs/git-push), Git                                                                                               | a ref moves only from the state the pusher based on                                       | collaborative edits name identities, so they land on top of everything since their base            | [CAS model](/architecture/cas) |
| [OCC and atomicity](https://docs.convex.dev/database/advanced/occ), Convex documentation                                                         | on the deployment, each replayed mutation is a transaction validated against its read set | across a disconnection the device's run is the optimistic attempt and the deployment's run decides | [CAS model](/architecture/cas) |
| [Managing update conflicts in Bayou](https://doi.org/10.1145/224056.224070), Terry et al., SOSP 1995                                             | tentative writes shown at once, replayed and checked at a server that fixes the order     | the check and the resolution are one thing, the application's mutation; nothing waits on a user    | [CAS model](/architecture/cas) |
| [Disconnected operation in the Coda File System](https://doi.org/10.1145/146941.146942), Kistler and Satyanarayanan, ACM TOCS 1992               | a disconnected client logs its writes and replays them at the server                      | each write is decided alone, by its handler, and its version kept per row                          | [CAS model](/architecture/cas) |

## Storage engines

| Source                                                                                                                                          | Taken                                                                                                     | Changed                                                                                | Where                                   |
| ----------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | --------------------------------------- |
| [The Log-Structured Merge-Tree](https://doi.org/10.1007/s002360050048), O'Neil et al., Acta Informatica 1996                                    | the log-structured merge design: appends, a memtable, immutable sorted segments                           | tiering, not levelling                                                                 | [lsm](/architecture/crates/lsm)         |
| [The Design and Implementation of a Log-Structured File System](https://doi.org/10.1145/146941.146943), Rosenblum and Ousterhout, ACM TOCS 1992 | background to the log-structured design as a whole                                                        | —                                                                                      | [lsm](/architecture/crates/lsm)         |
| [skiplist.h](https://github.com/google/leveldb/blob/main/db/skiplist.h), LevelDB                                                                | the memtable contract: one writer, lock-free readers                                                      | the memtable's nodes live in an arena of atomic words, without `unsafe`                | [lsm](/architecture/crates/lsm)         |
| [impl.md](https://github.com/google/leveldb/blob/main/doc/impl.md), LevelDB                                                                     | a read pins an immutable version; compaction holds its own lock and takes the commit lock only to publish | maintenance is a counted state machine the host steps, never a background thread       | [lsm](/architecture/crates/lsm)         |
| [Universal Compaction](https://github.com/facebook/rocksdb/wiki/Universal-Compaction), RocksDB                                                  | tiered compaction, which the tier rule resembles                                                          | a merge takes the newest run once it weighs half the next older segment                | [lsm](/architecture/crates/lsm)         |
| [compaction.zig](https://github.com/tigerbeetle/tigerbeetle/blob/main/src/lsm/compaction.zig), TigerBeetle                                      | compaction paced as work remaining over room remaining, recalculated every commit                         | paced by log bytes toward a backlog rather than by beats                               | [lsm](/architecture/crates/lsm)         |
| [Implement Queue Service Using RocksDB](https://github.com/facebook/rocksdb/wiki/Implement-Queue-Service-Using-RocksDB), RocksDB                | a queue remembers its first key, so pops never step over deletion markers                                 | the front is a record written in the same transaction as each push and pop             | [storage](/architecture/crates/storage) |
| [WiscKey](https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu), Lu et al., FAST 2016                                    | large values kept only as their place in the log                                                          | reversed: on OPFS it made recent reads touch a file; file bytes live in arenas instead | [lsm](/architecture/crates/lsm)         |
| [Persistent Storage Options](https://sqlite.org/wasm/doc/trunk/persistence.md), SQLite                                                          | a pool of OPFS sync access handles opened once, files reused by name                                      | the pool serves an LSM's logs and segments, 48 files                                   | [lsm](/architecture/crates/lsm)         |
| [Data Modeling](https://apple.github.io/foundationdb/data-modeling.html), FoundationDB                                                          | an order-preserving tuple encoding for keys                                                               | keys are typed per keyspace, with a fixed-order record codec                           | [storage](/architecture/crates/storage) |
| [Reducing disk writes](https://developer.apple.com/documentation/xcode/reducing-disk-writes), Apple                                             | `F_BARRIERFSYNC`: ordering, not flushing, for maintenance writes                                          | `F_FULLFSYNC` is kept for a durability fence                                           | [lsm](/architecture/crates/lsm)         |
| [LZ4 block format](https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md), LZ4 project                                                    | a segment's blocks stored as LZ4 blocks                                                                   | —                                                                                      | [lsm](/architecture/crates/lsm)         |

## Data structures

| Source                                                                                                                                                                                                                                                      | Taken                                                                                       | Changed                                                                       | Where                                                                                                                                          |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| [Skip Lists: A Probabilistic Alternative to Balanced Trees](https://doi.org/10.1145/78973.78977), Pugh, CACM 1990                                                                                                                                           | the memtable                                                                                | nodes in an arena, written without `unsafe`                                   | [lsm](/architecture/crates/lsm) (`crates/lsm/src/memtable.rs`)                                                                                 |
| [Space/Time Trade-offs in Hash Coding with Allowable Errors](https://doi.org/10.1145/362686.362692), Bloom, CACM 1970; [Cache-, Hash- and Space-Efficient Bloom Filters](https://doi.org/10.1007/978-3-540-72845-0_9), Putze, Sanders and Singler, WEA 2007 | one filter per segment, every probe in one 64-byte line                                     | —                                                                             | [lsm](/architecture/crates/lsm) (`crates/lsm/src/filter.rs`)                                                                                   |
| [A Paging Experiment with the Multics System](https://multicians.org/paging-experiment.pdf), Corbató, 1969                                                                                                                                                  | the CLOCK replacement of the block cache                                                    | —                                                                             | [lsm](/architecture/crates/lsm) (`crates/lsm/src/cache.rs`)                                                                                    |
| [Randomized Search Trees](https://doi.org/10.1007/BF01940876), Seidel and Aragon, Algorithmica 1996                                                                                                                                                         | the treap: memtable range deletions, and the interval tree of the index ranges a watch read | an interval tree built as a treap whose priorities are the readers' ids mixed | [lsm](/architecture/crates/lsm) (`crates/lsm/src/ranged.rs`), [kernel](/architecture/crates/kernel) (`crates/kernel/src/watches/intervals.rs`) |
| [The Ubiquitous B-Tree](https://doi.org/10.1145/356770.356776), Comer, ACM Computing Surveys 1979                                                                                                                                                           | the B+ tree under a field's order, its rope and its marks                                   | each node counts the items and visible scalars beneath each child             | [sequence](/architecture/crates/sequence) (`crates/sequence/src/tree.rs`)                                                                      |
| [Ropes: an Alternative to Strings](https://doi.org/10.1002/spe.4380251203), Boehm, Atkinson and Plass, Software: Practice and Experience 1995                                                                                                               | the rope of a text's visible scalars                                                        | —                                                                             | [sequence](/architecture/crates/sequence) (`crates/sequence/src/v2/rope.rs`)                                                                   |
| [xxHash specification](https://github.com/Cyan4973/xxHash/blob/dev/doc/xxhash_spec.md), xxHash project                                                                                                                                                      | XXH64 for frame and block checksums                                                         | chosen over CRC32C because a browser has no CRC instruction                   | [lsm](/architecture/crates/lsm)                                                                                                                |

## Sync and merge

| Source                                                                                          | Taken                                                                                              | Changed                                                                                        | Where                                                                                                           |
| ----------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| [The Art of the Fugue](https://arxiv.org/abs/2305.00583), Weidner and Kleppmann, IEEE TPDS 2025 | placement from the left origin that keeps concurrent runs from interleaving                        | a record names only its left origin; ties go to the deployment log's sequence, not replica ids | [sequence](/architecture/crates/sequence)                                                                       |
| [Eg-walker](https://arxiv.org/abs/2409.14252), Gentle and Kleppmann, EuroSys 2025               | merging a version by replaying the edits since a common version onto the current state             | the history is the deployment's linear log, so pending records fold on in counter order        | [sequence](/architecture/crates/sequence)                                                                       |
| [Network protocols, sans I/O](https://sans-io.readthedocs.io/), Sans-I/O documentation          | the replication driver and the core as state machines of inputs and effects; the host does the I/O | every wait is a state one named input ends                                                     | [remote](/architecture/crates/remote), [kernel](/architecture/crates/kernel), [host](/architecture/crates/host) |

## Runtime and platforms

| Source                                                                                                                                                                                                                                         | Taken                                                                                                    | Changed                                                        | Where                                                              |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------- | ------------------------------------------------------------------ |
| [QuickJS](https://bellard.org/quickjs/), Bellard; [QuickJS-ng](https://github.com/quickjs-ng/quickjs), QuickJS-ng project                                                                                                                      | the one JavaScript engine every host runs handlers in                                                    | patched to answer as Convex's V8                               | [runtime](/architecture/crates/runtime)                            |
| [Getting started with embedding V8](https://v8.dev/docs/embed), V8                                                                                                                                                                             | isolates and contexts: the specification of every global and error text the device's engine answers with | one warm engine per store, a fresh `ctx` per run               | [runtime](/architecture/crates/runtime)                            |
| [ICU](https://icu.unicode.org/), Unicode; [ICU Data](https://unicode-org.github.io/icu/userguide/icu_data/), ICU documentation                                                                                                                 | `Intl` on the device, and the `.dat` container every pack section uses                                   | data read an item at a time from the pack                      | [icu](/architecture/crates/icu), [pack](/architecture/crates/pack) |
| [temporal_rs](https://github.com/boa-dev/temporal), Boa project                                                                                                                                                                                | `Temporal`, as V8 binds it                                                                               | —                                                              | [runtime](/architecture/crates/runtime)                            |
| [WASI](https://wasi.dev/), WebAssembly; [wasi-sdk](https://github.com/WebAssembly/wasi-sdk), WebAssembly                                                                                                                                       | the browser module's target and toolchain                                                                | —                                                              | [node](/architecture/crates/node)                                  |
| [Origin private file system](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system), MDN; [FileSystemSyncAccessHandle](https://developer.mozilla.org/en-US/docs/Web/API/FileSystemSyncAccessHandle), MDN | the browser's durable files, read and written synchronously                                              | the files are a pool the worker opens before the module starts | [node](/architecture/crates/node), [lsm](/architecture/crates/lsm) |
| [Asynchronous context tracking](https://nodejs.org/api/async_context.html), Node.js                                                                                                                                                            | `AsyncLocalStorage`: continuation data kept across awaits                                                | the engine keeps it in a patch                                 | [runtime](/architecture/crates/runtime)                            |
| [FIPS 180-4, Secure Hash Standard](https://csrc.nist.gov/pubs/fips/180-4/upd1/final), NIST                                                                                                                                                     | SHA-256, the digest naming every pack section                                                            | —                                                              | [pack](/architecture/crates/pack)                                  |

## Predecessors

The projects and engines below were tried on the way to the current design and left; none is an
authority for it. They appear because the [history](/architecture/decisions#history) names them,
with the commit that took each in and the one that took it out.

| Source                                                                 | Taken                                                                                  | Changed                                                                                         | Where                                      |
| ---------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- | ------------------------------------------ |
| [convex-test](https://github.com/convex/convex-test), Convex           | the TypeScript original's runtime, ported from it                                      | replaced by the Rust core running handlers in QuickJS-ng                                        | [history](/architecture/decisions#history) |
| [Convex Rust client](https://github.com/convex/convex-rs), Convex      | the `convex` crate's `base-client`, the replication client on `wasm32` from 2026-06-23 | replaced on 2026-09-26 by our own sans-I/O sync client, the state machine `BaseConvexClient` is | [remote](/architecture/crates/remote)      |
| [RxDB](https://github.com/pubkey/rxdb), RxDB project                   | Replicate's first replication layer                                                    | replaced by Automerge on 2025-10-24                                                             | [history](/architecture/decisions#history) |
| [Automerge](https://github.com/automerge/automerge), Automerge project | Replicate's CRDT, conflict resolution without hand-written handlers                    | replaced by Yjs on 2025-11-04                                                                   | [history](/architecture/decisions#history) |
| [Yjs](https://github.com/yjs/yjs), Yjs project                         | the CRDT under Replicate's and the TypeScript original's fields                        | replaced by Loro at the restart in June 2026                                                    | [history](/architecture/decisions#history) |
| [Loro](https://github.com/loro-dev/loro), Loro project                 | fields and their branch history, then run as WebAssembly inside the hosted component   | deleted on 2026-09-07: a Loro update is opaque to the component                                 | [history](/architecture/decisions#history) |

## References

**Convex**

- [BaseConvexClient](https://github.com/convex/convex-js/blob/main/src/browser/sync/client.ts), convex-js
- [WebSocketManager](https://github.com/convex/convex-js/blob/main/src/browser/sync/web_socket_manager.ts), convex-js
- [AuthenticationManager](https://github.com/convex/convex-js/blob/main/src/browser/sync/authentication_manager.ts), convex-js
- [knobs.rs](https://github.com/convex/convex-backend/blob/main/crates/common/src/knobs.rs), convex-backend
- [phase.rs](https://github.com/convex/convex-backend/blob/main/crates/isolate/src/environment/udf/phase.rs), convex-backend
- [async_syscall.rs](https://github.com/convex/convex-backend/blob/main/crates/isolate/src/environment/udf/async_syscall.rs), convex-backend
- [execution_size.rs](https://github.com/convex/convex-backend/blob/main/crates/database/src/execution_size.rs), convex-backend
- [How Convex Works](https://stack.convex.dev/how-convex-works), Convex
- [OCC and atomicity](https://docs.convex.dev/database/advanced/occ), Convex documentation
- [Limits](https://docs.convex.dev/production/state/limits), Convex documentation
- [Paginated queries](https://docs.convex.dev/database/pagination), Convex documentation
- [Data types](https://docs.convex.dev/database/types), Convex documentation
- [src/objects](https://github.com/v8/v8/tree/main/src/objects), V8
- [deno_core_icudata](https://docs.rs/deno_core_icudata), Deno

**Concurrency**

- [Wait-free synchronization](https://doi.org/10.1145/114005.102808), Herlihy, ACM TOPLAS 1991
- [On optimistic methods for concurrency control](https://doi.org/10.1145/319566.319567), Kung and Robinson, ACM TODS 1981
- [RFC 9110, section 13](https://www.rfc-editor.org/rfc/rfc9110.html#section-13), Fielding, Nottingham and Reschke, IETF 2022
- [Condition expressions](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/Expressions.ConditionExpressions.html), Amazon DynamoDB
- [git push](https://git-scm.com/docs/git-push), Git
- [Managing update conflicts in Bayou](https://doi.org/10.1145/224056.224070), Terry et al., SOSP 1995
- [Disconnected operation in the Coda File System](https://doi.org/10.1145/146941.146942), Kistler and Satyanarayanan, ACM TOCS 1992

**Storage engines**

- [The Log-Structured Merge-Tree](https://doi.org/10.1007/s002360050048), O'Neil et al., Acta Informatica 1996
- [The Design and Implementation of a Log-Structured File System](https://doi.org/10.1145/146941.146943), Rosenblum and Ousterhout, ACM TOCS 1992
- [skiplist.h](https://github.com/google/leveldb/blob/main/db/skiplist.h), LevelDB
- [impl.md](https://github.com/google/leveldb/blob/main/doc/impl.md), LevelDB
- [Universal Compaction](https://github.com/facebook/rocksdb/wiki/Universal-Compaction), RocksDB
- [Implement Queue Service Using RocksDB](https://github.com/facebook/rocksdb/wiki/Implement-Queue-Service-Using-RocksDB), RocksDB
- [compaction.zig](https://github.com/tigerbeetle/tigerbeetle/blob/main/src/lsm/compaction.zig), TigerBeetle
- [WiscKey](https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu), Lu et al., FAST 2016
- [Persistent Storage Options](https://sqlite.org/wasm/doc/trunk/persistence.md), SQLite
- [Data Modeling](https://apple.github.io/foundationdb/data-modeling.html), FoundationDB
- [Reducing disk writes](https://developer.apple.com/documentation/xcode/reducing-disk-writes), Apple
- [LZ4 block format](https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md), LZ4 project
- [xxHash specification](https://github.com/Cyan4973/xxHash/blob/dev/doc/xxhash_spec.md), xxHash project

**Data structures**

- [Skip Lists: A Probabilistic Alternative to Balanced Trees](https://doi.org/10.1145/78973.78977), Pugh, CACM 1990
- [Space/Time Trade-offs in Hash Coding with Allowable Errors](https://doi.org/10.1145/362686.362692), Bloom, CACM 1970
- [Cache-, Hash- and Space-Efficient Bloom Filters](https://doi.org/10.1007/978-3-540-72845-0_9), Putze, Sanders and Singler, WEA 2007
- [A Paging Experiment with the Multics System](https://multicians.org/paging-experiment.pdf), Corbató, 1969
- [Randomized Search Trees](https://doi.org/10.1007/BF01940876), Seidel and Aragon, Algorithmica 1996
- [The Ubiquitous B-Tree](https://doi.org/10.1145/356770.356776), Comer, ACM Computing Surveys 1979
- [Ropes: an Alternative to Strings](https://doi.org/10.1002/spe.4380251203), Boehm, Atkinson and Plass, Software: Practice and Experience 1995

**Sync and merge**

- [The Art of the Fugue](https://arxiv.org/abs/2305.00583), Weidner and Kleppmann, IEEE TPDS 2025
- [Eg-walker](https://arxiv.org/abs/2409.14252), Gentle and Kleppmann, EuroSys 2025
- [Network protocols, sans I/O](https://sans-io.readthedocs.io/), Sans-I/O documentation

**Runtime and platforms**

- [QuickJS](https://bellard.org/quickjs/), Bellard
- [QuickJS-ng](https://github.com/quickjs-ng/quickjs), QuickJS-ng project
- [QuickJS-ng documentation](https://quickjs-ng.github.io/quickjs/), QuickJS-ng project
- [Getting started with embedding V8](https://v8.dev/docs/embed), V8
- [ICU](https://icu.unicode.org/), Unicode
- [ICU Data](https://unicode-org.github.io/icu/userguide/icu_data/), ICU documentation
- [temporal_rs](https://github.com/boa-dev/temporal), Boa project
- [WASI](https://wasi.dev/), WebAssembly
- [wasi-sdk](https://github.com/WebAssembly/wasi-sdk), WebAssembly
- [Origin private file system](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system), MDN
- [FileSystemSyncAccessHandle](https://developer.mozilla.org/en-US/docs/Web/API/FileSystemSyncAccessHandle), MDN
- [Asynchronous context tracking](https://nodejs.org/api/async_context.html), Node.js
- [FIPS 180-4, Secure Hash Standard](https://csrc.nist.gov/pubs/fips/180-4/upd1/final), NIST

**Other projects and standards**

- [Turso](https://github.com/tursodatabase/turso), Turso project
- [SQLite](https://sqlite.org/), SQLite project
- [redb](https://github.com/cberner/redb), redb project
- [LMDB](http://www.lmdb.tech/doc/), LMDB project
- [sled](https://github.com/spacejam/sled), sled project
- [Indexed Database API 3.0](https://www.w3.org/TR/IndexedDB/), W3C
- [Hermes](https://github.com/facebook/hermes), Meta
- [JavaScriptCore](https://docs.webkit.org/Deep%20Dive/JSC/JavaScriptCore.html), WebKit
- [V8](https://v8.dev/), Google
- [ICU4X](https://github.com/unicode-org/icu4x), Unicode
- [RFC 7932, Brotli Compressed Data Format](https://www.rfc-editor.org/rfc/rfc7932), Alakuijala and Szabadka, IETF 2016
- [LevelDB](https://github.com/google/leveldb), Google
- [RocksDB](https://rocksdb.org/), Meta

**Origins and predecessors**

- [Replicate](https://github.com/trestleinc/replicate), trestleinc
- [convex-embedded (TypeScript)](https://github.com/robelest/convex-embedded), robelest
- [Concave](https://concave.dev/), Concave project
- [convex-test](https://github.com/convex/convex-test), Convex
- [Convex Rust client](https://github.com/convex/convex-rs), Convex
- [RxDB](https://github.com/pubkey/rxdb), RxDB project
- [Automerge](https://github.com/automerge/automerge), Automerge project
- [Yjs](https://github.com/yjs/yjs), Yjs project
- [Loro](https://github.com/loro-dev/loro), Loro project
