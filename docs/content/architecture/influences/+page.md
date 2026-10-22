---
title: Influences
description: The databases, papers, engines and Convex sources the system's design draws from, what was taken from each, and where it shows up.
---

Convex Embedded is a database that runs on a phone or in a browser tab, but most of its designs
come from systems built for servers: log-structured storage engines, a financial database's
compaction pacing, protocol libraries that do no I/O, and Convex's own client and backend. This
page maps each outside design to the place it shaped, and to what we changed. Only designs the
code, the laws or the commit history name as a source appear here. For the decisions themselves,
see [design history](/architecture/decisions).

## Convex itself

Convex is the specification (the first Principle). Where the device does something Convex does,
it does it Convex's way, and the code names the Convex source it follows.

| From Convex                                                      | Taken for                                                           | Where                                   |
| ---------------------------------------------------------------- | ------------------------------------------------------------------- | --------------------------------------- |
| `BaseConvexClient`, the sync protocol's messages                 | the messages the replication driver sends and receives              | [remote](/architecture/crates/remote)   |
| `WebSocketManager` (`nextBackoff`, `hasSyncedPastLastReconnect`) | the reconnect backoff, the first of the device's three clocks       | [remote](/architecture/crates/remote)   |
| `AuthenticationManager`                                          | pausing the session while a token changes                           | [remote](/architecture/crates/remote)   |
| convex-backend `SYNC_MAX_SEND_TRANSITION_COUNT`                  | inbound backpressure: a slow reader gets fewer, coarser transitions | [remote](/architecture/crates/remote)   |
| read sets and subscriptions                                      | a commit reruns only the watches whose reads it reaches             | [kernel](/architecture/crates/kernel)   |
| the isolate's `UdfPhase`, `run_udf`, `TransactionLimits`         | lazy module evaluation, nested calls, the meter on replicated runs  | [runtime](/architecture/crates/runtime) |
| the ICU data Convex's V8 reads, V8's `src/objects/js-*.cc`       | `Intl` answers identical to the deployment's                        | [icu](/architecture/crates/icu)         |

Where we differ, the difference is the device's: offline, the store is the device's whole truth,
and a write the deployment refuses is kept as a `rejected` revision rather than lost.

## Concurrency control

How a device's write is decided, [the CAS model](/architecture/cas), is compare-and-swap at the
grain of a mutation: the device's run is an optimistic attempt and the deployment's run of the same
handler, on Convex's own optimistic concurrency control, decides it. That page compares it with each
source below.

| Source                                                        | Taken                                                                                 | Changed                                                                                         |
| ------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| Compare-and-swap (Herlihy, 1991)                              | write only if what is there is what was expected                                      | the expectation is a mutation's decision, and the losing write is kept as a revision            |
| Optimistic concurrency control (Kung and Robinson, 1981)      | run on local copies, validate, then write                                             | validation is the deployment re-running the handler; a failed one is not restarted              |
| HTTP conditional requests (RFC 9110 §13), DynamoDB conditions | a write conditional on the current state, against the lost update                     | the condition is the application's handler                                                      |
| Git fast-forward and `--force-with-lease`                     | a ref moves only from the state the pusher based on                                   | collaborative edits name identities, so they land on top of everything since their base         |
| Bayou (SOSP 1995), Coda disconnected operation (TOCS 1992)    | tentative writes shown at once, replayed and checked at a server that fixes the order | the check and the resolution are one thing, the application's mutation; nothing waits on a user |

## Storage engines

| Source                                | Taken                                                                                   | Changed                                                                                | Where                                     |
| ------------------------------------- | --------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | ----------------------------------------- |
| LevelDB                               | the memtable contract (one writer, lock-free readers); a read pins an immutable version | the memtable's nodes live in an arena of atomic words, without `unsafe`                | [lsm](/architecture/crates/lsm)           |
| LevelDB and RocksDB                   | compaction holds its own lock and takes the commit lock only to publish                 | maintenance is a counted state machine the host steps, never a background thread       | [lsm](/architecture/crates/lsm)           |
| TigerBeetle, `src/lsm/compaction.zig` | compaction paced as work remaining over room remaining, recalculated every commit       | paced by log bytes toward a backlog rather than by beats                               | [lsm](/architecture/crates/lsm)           |
| RocksDB's queue guidance              | a queue remembers its first key, so pops never step over deletion markers               | the front is a record written in the same transaction as each push and pop             | [storage](/architecture/crates/storage)   |
| WiscKey (FAST 2016)                   | large values kept only as their place in the log                                        | reversed: on OPFS it made recent reads touch a file; file bytes live in arenas instead | [lsm](/architecture/crates/lsm)           |
| SQLite's `opfs-sahpool` VFS           | a pool of OPFS sync access handles opened once, files reused by name                    | the pool serves an LSM's logs and segments, 48 files                                   | [lsm](/architecture/crates/lsm)           |
| FoundationDB's tuple layer            | an order-preserving tuple encoding for keys                                             | keys are typed per keyspace, with a fixed-order record codec                           | [storage](/architecture/crates/storage)   |
| Turso (SQLite)                        | the device store's first engine                                                         | replaced by `crates/lsm` and typed keyspaces in 2026-09                                | [design history](/architecture/decisions) |

## Data structures

| Structure                                                            | Where it is used                                                                                                                                 |
| -------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| Skip list (Pugh, 1990)                                               | the memtable, `crates/lsm/src/memtable.rs`                                                                                                       |
| Blocked Bloom filter (Bloom, 1970; Putze, Sanders and Singler, 2007) | one per segment, every probe in one 64-byte line, `crates/lsm/src/filter.rs`                                                                     |
| CLOCK replacement (Corbató, 1969)                                    | the block cache, `crates/lsm/src/cache.rs`                                                                                                       |
| Treap (Seidel and Aragon, 1996)                                      | memtable range deletions (`crates/lsm/src/ranged.rs`); index ranges a watch read, as an interval tree (`crates/kernel/src/watches/intervals.rs`) |
| Counted B+ tree (Comer, 1979)                                        | a field's order tree, its rope and its marks, `crates/sequence/src/tree.rs`                                                                      |
| Rope (Boehm, Atkinson and Plass, 1995)                               | a text's visible scalars, `crates/sequence/src/v2/rope.rs`                                                                                       |
| XXH64                                                                | frame and block checksums, chosen over CRC32C because a browser has no CRC instruction                                                           |

## Collaborative text

| Source                                                   | Taken                                                                                  | Changed                                                                                        | Where                                     |
| -------------------------------------------------------- | -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | ----------------------------------------- |
| FugueMax (Weidner and Kleppmann, "The Art of the Fugue") | placement from the left origin that keeps concurrent runs from interleaving            | a record names only its left origin; ties go to the deployment log's sequence, not replica ids | [sequence](/architecture/crates/sequence) |
| Eg-walker (Gentle and Kleppmann)                         | merging a version by replaying the edits since a common version onto the current state | the history is the deployment's linear log, so pending records fold on in counter order        | [sequence](/architecture/crates/sequence) |

## Engines and platforms

| Source                            | Taken for                                                                                          | Where                                                                                                           |
| --------------------------------- | -------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| QuickJS (Bellard), QuickJS-ng     | the one JavaScript engine every host runs handlers in, patched to answer as Convex's V8            | [runtime](/architecture/crates/runtime)                                                                         |
| V8 isolates                       | the specification of every global and error text the device's engine answers with                  | [runtime](/architecture/crates/runtime)                                                                         |
| ICU4C and ICU's `.dat` format     | `Intl` on the device, and the container every pack section uses                                    | [icu](/architecture/crates/icu), [pack](/architecture/crates/pack)                                              |
| temporal_rs                       | `Temporal`, as V8 binds it                                                                         | [runtime](/architecture/crates/runtime)                                                                         |
| Sans-I/O protocol libraries       | the replication driver and the core as state machines of inputs and effects; the host does the I/O | [remote](/architecture/crates/remote), [kernel](/architecture/crates/kernel), [host](/architecture/crates/host) |
| Apple's `F_BARRIERFSYNC` guidance | ordering, not flushing, for maintenance writes                                                     | [lsm](/architecture/crates/lsm)                                                                                 |
| WASI, OPFS sync access handles    | the browser module's target and its synchronous files                                              | [node](/architecture/crates/node)                                                                               |

## Sources

Papers (the first two are background to the log-structured design as a whole, rather than
sources the code names):

- P. O'Neil, E. Cheng, D. Gawlick, E. O'Neil, [The Log-Structured Merge-Tree (LSM-Tree)](https://doi.org/10.1007/s002360050048), Acta Informatica 33(4), 1996.
- M. Rosenblum, J. Ousterhout, [The Design and Implementation of a Log-Structured File System](https://doi.org/10.1145/146941.146943), ACM TOCS 10(1), 1992.
- L. Lu, T. S. Pillai, A. C. Arpaci-Dusseau, R. H. Arpaci-Dusseau, [WiscKey: Separating Keys from Values in SSD-conscious Storage](https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu), FAST 2016.
- W. Pugh, [Skip Lists: A Probabilistic Alternative to Balanced Trees](https://doi.org/10.1145/78973.78977), CACM 33(6), 1990.
- B. H. Bloom, [Space/Time Trade-offs in Hash Coding with Allowable Errors](https://doi.org/10.1145/362686.362692), CACM 13(7), 1970.
- F. Putze, P. Sanders, J. Singler, [Cache-, Hash- and Space-Efficient Bloom Filters](https://doi.org/10.1007/978-3-540-72845-0_9), WEA 2007.
- F. J. Corbató, [A Paging Experiment with the Multics System](https://multicians.org/paging-experiment.pdf), 1969.
- R. Seidel, C. R. Aragon, [Randomized Search Trees](https://doi.org/10.1007/BF01940876), Algorithmica 16, 1996.
- M. Weidner, M. Kleppmann, [The Art of the Fugue: Minimizing Interleaving in Collaborative Text Editing](https://arxiv.org/abs/2305.00583), IEEE TPDS 36(11), 2025.
- J. Gentle, M. Kleppmann, [Collaborative Text Editing with Eg-walker: Better, Faster, Smaller](https://arxiv.org/abs/2409.14252), EuroSys 2025.
- D. Comer, [The Ubiquitous B-Tree](https://doi.org/10.1145/356770.356776), ACM Computing Surveys 11(2), 1979.
- H.-J. Boehm, R. Atkinson, M. Plass, [Ropes: an Alternative to Strings](https://doi.org/10.1002/spe.4380251203), Software: Practice and Experience 25(12), 1995.

Concurrency control (each compared in [the CAS model](/architecture/cas)):

- M. Herlihy, [Wait-free synchronization](https://doi.org/10.1145/114005.102808), ACM TOPLAS 13(1), 1991.
- H. T. Kung, J. T. Robinson, [On optimistic methods for concurrency control](https://doi.org/10.1145/319566.319567), ACM TODS 6(2), 1981.
- [RFC 9110, §13 Conditional Requests](https://www.rfc-editor.org/rfc/rfc9110.html#section-13); Amazon DynamoDB, [Condition expressions](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/Expressions.ConditionExpressions.html); [`git push`](https://git-scm.com/docs/git-push).
- Convex, [OCC and atomicity](https://docs.convex.dev/database/advanced/occ).
- D. B. Terry et al., [Managing update conflicts in Bayou, a weakly connected replicated storage system](https://doi.org/10.1145/224056.224070), SOSP 1995.
- J. J. Kistler, M. Satyanarayanan, [Disconnected operation in the Coda File System](https://doi.org/10.1145/146941.146942), ACM TOCS 10(1), 1992.

Projects and design documents:

- [LevelDB implementation notes](https://github.com/google/leveldb/blob/main/doc/impl.md);
  RocksDB, [Universal Compaction](https://github.com/facebook/rocksdb/wiki/Universal-Compaction)
  and [Implement Queue Service Using RocksDB](https://github.com/facebook/rocksdb/wiki/Implement-Queue-Service-Using-RocksDB).
- TigerBeetle, [`src/lsm/compaction.zig`](https://github.com/tigerbeetle/tigerbeetle/blob/main/src/lsm/compaction.zig).
- SQLite, [Persistent Storage Options](https://sqlite.org/wasm/doc/trunk/persistence.md) (`opfs-sahpool`).
- FoundationDB, [Data Modeling](https://apple.github.io/foundationdb/data-modeling.html) (the tuple layer).
- [xxHash specification](https://github.com/Cyan4973/xxHash/blob/dev/doc/xxhash_spec.md).
- Apple, [Reducing disk writes](https://developer.apple.com/documentation/xcode/reducing-disk-writes).
- [Sans-I/O protocol libraries](https://sans-io.readthedocs.io/).
- [QuickJS](https://bellard.org/quickjs/); [QuickJS-ng](https://github.com/quickjs-ng/quickjs) and its [documentation](https://quickjs-ng.github.io/quickjs/).
- [Getting started with embedding V8](https://v8.dev/docs/embed).
- [ICU](https://icu.unicode.org/) and [ICU Data](https://unicode-org.github.io/icu/userguide/icu_data/); [`deno_core_icudata`](https://crates.io/crates/deno_core_icudata); [temporal_rs](https://github.com/boa-dev/temporal).
- [WASI](https://wasi.dev/), [wasi-sdk](https://github.com/WebAssembly/wasi-sdk); MDN, [Origin private file system](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system) and [FileSystemSyncAccessHandle](https://developer.mozilla.org/en-US/docs/Web/API/FileSystemSyncAccessHandle).
- Convex: [`BaseConvexClient`](https://github.com/get-convex/convex-js/blob/main/src/browser/sync/client.ts), [`WebSocketManager`](https://github.com/get-convex/convex-js/blob/main/src/browser/sync/web_socket_manager.ts), [convex-backend](https://github.com/convex/convex-backend), and [How Convex Works](https://stack.convex.dev/how-convex-works).
