---
title: storage
description: The device store, typed keyspaces over the log-structured engine, reached through views that hold the store's lock.
---

`crates/storage` is the device's whole durable state. Documents and their indexes, search
postings, collaborative fields, the ledger of mutations and their receipts, id mappings and
revisions, the replication state (watermarks, held pages, retained results), scheduled jobs, file
metadata, and the records that drive schema migration are all keyspaces of one `lsm` engine, with
file bytes and the outbox of unsent writes beside it (below). The crate does no networking:
`crates/remote` drives replication through it, and `crates/kernel` runs handlers against it.

## The idea

The store is a document database built on an ordered key-value engine, the way most modern
databases layer a data model over a key-value core. Every kind of state is a **keyspace**: a key
prefix with a typed key and a fixed-order record codec, so a table's rows, each index, search
postings, field pages and queues are all ranges of one sorted key space. Keys use an
order-preserving tuple encoding, as [FoundationDB's tuple layer](https://apple.github.io/foundationdb/data-modeling.html) does, so the engine's byte order is
the index's order and an index scan is one range read. There is no SQL: the queries Convex functions run need ranges,
not a planner ([design history](../decisions.md#why-the-store-is-its-own-log-structured-engine)).

Two things deliberately sit beside the engine rather than in it. File bytes go to append-only
arenas, written before the commit that names them and cleaned by copying the live records out of
a sealed arena, so large values never pass through the engine's log and merges. And the writes a
device has not yet sent go to the outbox, whose format is frozen from the stable release (1.0)
(`docs/spec/storage/outbox.md`), so from then a later build that cannot read the store can still replay them.
The outbox is the engine's log as well: each commit's engine batch rides as a record in the outbox
frame that holds the same transaction's calls, so a commit is one write and one seal, and the
engine keeps no log file of its own.

A queue in an ordered store has a classic trap: popping from the front leaves deletion markers
that every later read of the front steps over, until a merge drops them, so K pops cost O(K²).
Each queue here keeps its front, the first key it holds, in a record written with each push and
pop, and every read starts there (`keyspace/fronts.rs`), as [RocksDB's queue guidance](https://github.com/facebook/rocksdb/wiki/Implement-Queue-Service-Using-RocksDB) keeps each
queue's first sequence id, so a read and a pop each cost a seek however many entries were popped.

## Where it sits

- **Depends on:** `lsm`, `sequence` (the field engine), `value`; `pack` in the browser build, where
  the store's [OPFS](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system) files also serve the pack.
- **Used by:** `kernel`, `remote`, `binding`, `host`, `node`, and the bench crates and `tools/derive`.

## Main types

| Type                 | Role                                                                                                                                                               |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `EmbeddedStore`      | the store: `open`, `close`, `job`, `delete`, and one view per receiver (`store.documents()`, `store.writes()`…)                                                    |
| `Txn`                | the held operation lock; `Txn::atomic` runs one engine transaction and nested calls join it                                                                        |
| `Driver`             | owns the engine, the arenas, the open transaction, the staged outbox frames and the maintenance debt                                                               |
| `Keys`               | typed keyspace work inside one engine transaction: `read`, `scan`, `visit`, `write`, `delete_range`                                                                |
| `Key`, `Record`      | the order-preserving tuple key, and the fixed-order column codec                                                                                                   |
| `Plan`, `PlanAnswer` | the query executor's input (index, bounds, order, limits) and output                                                                                               |
| `query::Expression`  | Convex's filter expression, evaluated over stored rows                                                                                                             |
| `held`, `fields`     | collaborative fields: a field held on the `sequence` chunk core, and the device's field log on its fold                                                            |
| `room::Room`         | one room at this end: frames checked against the conviction index, placed by rank, decided by landed marks and signed facts, rendered by standing reset            |
| `Rooms` (view)       | each room's frame records and signed facts, kept by key in place and read back at open (`docs/spec/storage/durability.md`, Marker)                                 |
| `Outbox`, `Carried`  | the outbox (format 12): a commit's records (calls, bases, `settled`, `bound`, framing, the kept index) and its engine batch in one frame, and what a reset carries |
| `Arenas`             | file bytes in 1 MiB sealed chunks                                                                                                                                  |
| `Clock`              | the store's creation clock, monotonic and durably floored                                                                                                          |
| `StorageError`       | the crate's error, with its lexicon `code()` and `refusal()`                                                                                                       |

## Views

A caller never touches the engine. It asks the store for a receiver (`store.documents()`,
`store.writes()`, `store.files()`, `store.lifecycle()`, …), with narrower views nested under it
(`store.writes().run()`), and each call on a
view takes the store's operation lock as a `Txn` for its duration. A few reads (documents by id,
the clock, the deployment record, files, ids) read a pinned snapshot of the engine instead, which
takes no lock. Work a view does inside a transaction joins it; work outside one runs in its own
engine transaction and commits at once.

The run of a mutation is the one long-held view: `store.writes().run().start` holds the store's gate until
`finish` or `rewind`, so no replication job interleaves with a handler's reads and writes.

## Inside

- `store/`: `EmbeddedStore`, `Txn`, and every receiver's implementation: `core.rs` (open, close,
  jobs, layout, commit), `documents.rs` and `plan.rs` (tables, scans and the executor), `run.rs`
  (a mutation's run and staging), `fields/` and `collaborative.rs` (field writes),
  `remote.rs` (applying pages and settlements), revisions, files, schedules, ids, migration, and
  the receivers, a domain's `view.rs` or a file of their own, listed in `receivers.rs`.
- `keyspace/`: one file per keyspace (documents, search, fields, content, schedules, mappings,
  memberships, results, remote, replicas, revisions, ledger and others), plus the key and record
  codecs and `records.txt`.
- `fields/`: the device's field log on the `sequence` fold (`docs/spec/fields/log.yaml`): the
  rows a field knows, folded on demand, its kinds, names and renames.
- `held/`: a field held on the `sequence` chunk core: the head the deployment last answered, in
  chunks under a router, and the device's pending records over it.
- `query/`: the filter expression. `types/`: the public data shapes. `json/`: the Convex JSON
  codec. `opfs.rs`: the browser's files, over the worker's OPFS handles.

## Commit and durability

`Txn::atomic` opens one engine transaction. At commit the store raises its creation-time floor
and commit-sequence mark inside the same transaction; a commit that queued a push leaves the mark,
since the queue's entry holds its sequence, and the mark takes that sequence when the queue's last
push leaves. The engine's commit hands its batch to the outbox, which lays it in one frame with
the transaction's staged records (a transaction that writes no key appends its records as a frame
alone). A failed append cuts what it laid before the failure is answered, so the commit fails
whole, nothing of it in the store or the outbox (`docs/spec/storage/outbox.md`, Withdrawn). A mutation's rows, its receipt, its push record and its
envelope commit together; a settlement's id bindings, revisions and outbox records commit together.

## Opening

`EmbeddedStore::open` checks the store's layout identity (the hashes of its manifests, including
the digest of `records.txt`). A store it cannot read is emptied and reopened once, while the
outbox is kept, so the writes it held are replayed into the new store; an outbox it cannot read
is a refusal, never a deletion, save one sealed under a key the store no longer holds, which opens
empty (`docs/spec/storage/outbox.md`, Key). A store the deployment reset under is read before it is emptied:
its local rows, `rejected` revisions and files awaiting upload are kept in the outbox and restored
after the replay.

## Invariants

- **One transaction, one outbox frame**; a mutation's reply and its record settle in one store
  transaction (`docs/spec/sync/push.yaml`, Settles; `docs/engineering/shape.yaml`, Run).
- **The outbox.** A commit's frame, its records and its batch, is appended forward into zeros held
  past the last frame, every fence syncs the outbox (the log's one file), an open zeroes any tail
  past the frames it read, compaction rewrites the live batches and calls when dead bytes reach the
  live bytes, the kept rows it must write again through renames and a reserve's worth, and before 1.0 a
  store of another outbox format is emptied with it (`docs/spec/storage/outbox.md`, Frozen).
- **A panic in a store job ends the instance**: later calls answer `Ended`, and the core reopens
  the store (`docs/spec/storage/end.md`, Panic).
- **A decoded field stays only while an event holds it** (a live follower, the last local write,
  a pending row past an answer) and leaves at that event's end, never at a size or count, so a
  read costs what it returns, not the field's history (`docs/spec/storage/fields/cost.md`,
  Resident).
- **Files**: the arenas hold at most about twice the live bytes, and a chunk is written before
  the commit that names it (`docs/spec/files/storage.yaml`, Publish).
- **Queues read from a stored front**, so popped entries are never rescanned (`docs/spec/principles.yaml`,
  Cost).
- **A mutation's run holds the gate**, so search and indexes see one consistent table (`docs/spec/search/consistency.yaml`,
  Queue).

## Where the cost lives

- **Documents:** a point read is one key. A creation-order or index scan walks the order or index
  entries and reads each row: two engine touches a row. An update rewrites only the index entries
  that changed. Table, index and field names are small ordinals cached in memory.
- **Queries:** the executor walks the index in chunks that start at the page size and double up to
  a cap, bounded by one engine step of bodies, and lays the open run's staged rows over the stored
  ones. Rows are counted before filters, as Convex counts them.
- **Search:** postings keyed by term then id; a query reads one key a term; an update moves only
  the changed terms, found by tokenizing the row it replaces.
- **Fields:** a read costs the value it returns times a logarithm; a write touches the pages its
  edits reach (`held/paged.rs`).
- **Outbox:** a commit's append is one write; opening reads both files' headers and only the
  current file's frames; compaction is linear in live bytes, amortised by its trigger.
- **Maintenance:** each commit owes engine work, which the host runs between turns as bounded steps;
  arena cleaning shares them.
- **What grows:** the engine's levels, the arenas (at most about twice the live file bytes), the
  outbox (at most about twice the live calls), and the in-memory name ordinals.

## Further reading

- [Data Modeling](https://apple.github.io/foundationdb/data-modeling.html), FoundationDB: the tuple layer's order-preserving key encoding.
- [Implement Queue Service Using RocksDB](https://github.com/facebook/rocksdb/wiki/Implement-Queue-Service-Using-RocksDB), RocksDB: why a queue remembers its first sequence id instead of iterating over tombstones.
- [The lsm crate](./lsm.md), and [design history](../decisions.md) for
  why the store is built on it.
