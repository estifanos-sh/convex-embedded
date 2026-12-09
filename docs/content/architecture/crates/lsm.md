---
title: lsm
description: The log-structured key-value engine every device store runs on, its formats, maintenance and recovery.
---

`crates/lsm` is the storage engine under the device store: an ordered key-value engine with
transactions, immutable sorted segments and a two-slot manifest, each unit sealed under
AES-256-GCM, over an abstract file interface, its commit log kept in a journal its owner holds (the
store's outbox). It knows nothing of documents, Convex or replication; `crates/storage` gives its
keys meaning.

## The idea

A device store is written in small transactions (a mutation's rows, a settlement, a keystroke's
pages) and read in two ways: point reads by key, and ordered scans of a range (an index, a
table's creation order, a queue). A B-tree updates pages in place, which costs a random write and
a page rewrite per small change. A **log-structured merge tree** turns every write into an
append: a commit goes to a sequential log and an in-memory sorted table (the memtable), and
background work later folds the memtable into immutable sorted files and merges those files
together, so writes are sequential and reads consult a few sorted runs, newest first. The design
descends from [O'Neil, Cheng, Gawlick and O'Neil's LSM-tree paper](https://doi.org/10.1007/s002360050048) and from
[log-structured file systems](https://doi.org/10.1145/146941.146943); [LevelDB](https://github.com/google/leveldb) and [RocksDB](https://rocksdb.org/) made it the
common embedded engine.

What `crates/lsm` keeps from that lineage, and where it says so:

- **The [memtable contract](https://github.com/google/leveldb/blob/main/db/skiplist.h) and [version pinning](https://github.com/google/leveldb/blob/main/doc/impl.md) of LevelDB.** One writer, readers on any thread
  holding a lock only to clone one `Arc`; a read pins an immutable version (memtables plus segment list) by cloning one
  `Arc`, as LevelDB pins its version (`memtable.rs`; `docs/spec/storage/segments.md`, Pin). The memtable is
  a [skip list](https://doi.org/10.1145/78973.78977), Pugh's structure, in an arena of chunks that never move, written without `unsafe`.
- **Compaction outside the commit lock.** As [LevelDB's `DoCompactionWork`](https://github.com/google/leveldb/blob/main/db/db_impl.cc)
  and [RocksDB's `BackgroundCompaction`](https://github.com/facebook/rocksdb/blob/main/db/db_impl/db_impl_compaction_flush.cc)
  release the database mutex while they compact and retake it only to install the result, a
  maintenance step writes holding only its own work lock and takes the commit lock to read its
  inputs and to publish. A commit waits on a publish at most, unless it is paying back-pressure
  past its backlog, and a read waits on neither lock.
- **[TigerBeetle's](https://github.com/tigerbeetle/tigerbeetle/blob/main/src/lsm/compaction.zig) compaction pacing.** Each commit accrues the share of owed work that its bytes
  take of the room left before the log reaches its backlog, recalculated at every commit as
  TigerBeetle's `src/lsm/compaction.zig` paces compaction (values remaining over beats remaining).
- **A blocked [Bloom filter](https://doi.org/10.1007/978-3-540-72845-0_9)** per partition of a segment: every probe of a key falls in one 64-byte cache line,
  at 10 bits a key, so a key the partition does not hold passes about 1% of the time.
- **[RocksDB's partitioned index and filters](https://github.com/facebook/rocksdb/wiki/Partitioned-Index-Filters).** Each run of blocks is
  followed by its partition of the block index, then that partition's filter as a unit of its own,
  about 4 KiB together, read through the block cache: a point read probes the filter before the
  partition, and a scan never reads a filter; a segment keeps only its table of partitions resident, and a builder holds one
  partition, never a whole segment's index and filter. At 100,000 rows of 100 bytes the resident
  tables take 7 KB, where the whole index and filter took 0.9 MiB (`docs/spec/storage/segments.md`,
  Partitions).
- **A [CLOCK](https://multicians.org/paging-experiment.pdf) cache** for blocks and partitions, the classic one-hand approximation of LRU. Only a
  query's reads admit blocks; a write's admit partitions, and a merge's nothing, so neither evicts
  what queries keep reading (`docs/spec/storage/segments.md`, Admission).

What it changes:

- **Tiering, not levelling.** A merge takes the newest run once it weighs half the next older
  segment, so every segment weighs more than twice all newer ones together, and a store keeps
  about log₃(bytes / backlog) + 1 segments. Levelled compaction rewrites a byte many more times;
  the tier rule writes each byte about once a level.
- **Counted, never timed.** No background thread: maintenance is a state machine whose steps the
  host runs between turns, each bounded by `STEP`, and owed by commits (Principle 3).
- **[AES-256-GCM](https://csrc.nist.gov/pubs/sp/800/38/d/final), its tag the one integrity check.** Every block, table, manifest slot and arena
  record is one message under the store's key, sealed in place, its nonce the open's salt plus a
  count, its additional data the unit's kind, the store's id and where it lies
  (`docs/spec/storage/cipher.md`); no unit carries a checksum beside its tag. XXH64 (not CRC32C, which a browser has no
  instruction for) is left to the pool's header and the outbox.
- **Values stay in the memtable.** The engine once kept values of 1 KiB or more only as their
  place in the log, [WiscKey's](https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu) key-value separation; measured on OPFS, every read of a recent value
  then read a file, and values went back into the memtable (`a2d2f077346d`). File bytes are kept
  apart instead, in the store's arenas.
- **Barriers, not full syncs, for maintenance** on [Apple platforms](https://developer.apple.com/documentation/xcode/reducing-disk-writes): `F_BARRIERFSYNC` orders a
  segment before the manifest that names it, where a durability fence still uses `F_FULLFSYNC`.
- **The outbox is the log.** The engine keeps no log file: each commit's batch rides as a record
  in the outbox frame that holds what the same transaction wrote there, so a commit is one write
  and one seal, and a frozen log is a span of the outbox's batches that its fold's publish leaves
  dead for the outbox's compaction (`docs/spec/storage/outbox.md`, Batch, Recycled).

Why the device store is this engine at all, and not the SQLite-based store it replaced, is told on
[design history](/architecture/decisions).

## Where it sits

- **Depends on:** `value`, only for its varint helpers (`Lax`, `Writer::varint`); `aes` and
  `ghash` for the cipher; `lz4_flex` for block compression; `libc` on Apple platforms for the
  ordering barrier.
- **Used by:** `storage` (its driver, arenas, outbox and OPFS files) and the bench crates
  (`bench/store`, `bench/trace`). The core reaches it only through the store.

## Main types

| Type                         | Role                                                                                                                    |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| `Engine`                     | `open_with` (recovery), `transaction`, `snapshot`, `commit`, `flush`, `close`, `maintenance`, `counters`                |
| `Transaction`                | `read`, `read_many`, `scan`, `visit`, `write`, `delete`, `delete_range`, `savepoint`, `commit`, over an overlay         |
| `Journal`                    | where the commits lie: `append`, `sync`, `order`, `replay`, `retire`; the store's outbox implements it                  |
| `Options`                    | `backlog` (log bytes before a fold), `cache`, `files`, `reserved`, `filtered` (the keys a segment's Bloom filter holds) |
| `Maintenance`                | the counted state machine: `wake` answers whether a step is owed and its budget; `step` does it                         |
| `Io`, `File`                 | the file interface: `read`, `write`, `sync`, `order` (a barrier that defaults to `sync`), `truncate`                    |
| `FsIo`, `PoolIo`, `MemoryIo` | native files; named files over a fixed set of slots; memory                                                             |
| `STEP`                       | the most one maintenance step writes: 256 KiB                                                                           |
| `Error`                      | `Io`, `Corrupt`, `Limit`, `Indeterminate`, `Withdrawn`, `Ended`, `Fenced`                                               |

## How it works

**Commit.** A transaction stages its writes in an overlay: its keys and values end to end in one
buffer, ordered by a treap whose nodes lie in one vector, which the engine keeps for its next
transaction once the commit empties them. `commit` hands them to the journal as
one batch (its sequence, the first sequence no completed sync covered, and its operations), which
the outbox lays as a record of the commit's one sealed frame, and
inserts them into the memtable, a skip list whose readers take no lock; once it holds as many
bytes as the log's sorted run, the commit sorts it into that run, one entry a key in a segment's
block encoding, and a fresh memtable takes the next commits. A commit is durable only
when it asks to be or when `flush` or `close` syncs the log; the store asks for durability on the
commits its laws name.

**Maintenance.** Past `backlog` bytes of log, the memtable is sorted into its run and frozen, and
the next log begins at the next batch of the same journal: a freeze opens no file.
Maintenance then folds the frozen run into a new segment, in steps of at most `STEP` bytes,
and merges segments by a tier rule: each segment must weigh more than twice all newer segments
together. Each step is owed by commits, never by time: commits accrue debt, and a commit pays at
once only as back-pressure, keeping replay within three backlogs. The host runs owed steps
between turns. Once the deletions the logs hold and the bytes segments hide weigh half the store
(and a step's work), a clear freezes the log and merges every segment, so a first page behind deleted
rows walks about what it returns however many were deleted. Once one scan walks a step's work of dead
entries, a clear merges only the keys it walked them in, beside the merges under way, into a
segment whose range deletion hides them in the segments behind it, which scans then seek past: its
cost follows those keys, never the store, and the scans' waste pays it.

**Publishing.** A new segment is ordered (a barrier, `F_BARRIERFSYNC` on Apple) before the
manifest that names it; the manifest slot is ordered before the files it replaced are deleted, and
the journal is told to retire every batch below the first log frame the manifest names.

**Reads.** A reader pins a `Version` (the live memtable and its run, the frozen run and the segment list) and
reads without the engine's state or work locks (pinning clones one `Arc` under a mutex). Replaced segments wait until no pinned version reads them.

**Recovery.** `open_with` deletes every file the newest manifest does not name, opens the segments
it names, and replays the journal's batches from the frozen log's first (the live log's when no
fold is under way), each one sequence past the one before. The journal reads no frame past its torn
tail and cuts it; a batch out of sequence, or a store needing a batch the journal no longer holds,
is the store's bytes lost: the open answers `Corrupt`, and the store empties and reopens.

## Formats

- **Batch**: the engine's write, delete and range-delete operations, each a kind byte, the key's
  length and the key, and for a write the value's length and the value. The outbox stores it as a
  record (kind `0x81`) of the commit's frame: its sequence, the first sequence no completed sync
  had covered, the operations as one LZ4 block, then their length, sealed with the frame
  (`docs/spec/storage/outbox.md`, Records).
- **Segment**: 4 KiB blocks with a restart every 16 entries, each stored as one [LZ4 block](https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md) behind
  its packed length and size, sealed at its number under the segment's salt, and its tag; each
  run of blocks followed by its partition of the block index and a blocked Bloom filter (10 bits
  a key, over the keys the owner's `Options::filtered` admits), sealed at 2^63 past its number;
  then a sealed table of the partitions, range deletions and the segment's id, then a footer
  holding the salt.
- **Manifest**: two 4096-byte slots, each sealed and holding its version, the store's id, the live
  log's generation and first sequence, the frozen log's while a fold is under way, and the segment
  ids; the newest slot that opens wins.

## Files on each host

Natively the store opens a `PoolIo` over 48 files, the store's path and 47 beside it, two of them
reserved for the file arenas; the outbox's four files lie beside the pool. In the browser,
`crates/storage/src/opfs.rs` implements `File` over the [OPFS sync access handles](https://developer.mozilla.org/en-US/docs/Web/API/FileSystemSyncAccessHandle) the worker opened
before the module started, again as a pool; there `order` is a full sync. The pool is the design of [SQLite's
`opfs-sahpool` VFS](https://sqlite.org/wasm/doc/trunk/persistence.md): every handle is opened once, up front, so every read and write after that is
synchronous, and files are reused by name rather than created and deleted. A `:memory:` path uses
`MemoryIo`. The store's options are the same on every host: 4 MiB of backlog and 8 MiB of cache.

## Invariants

`docs/spec/storage/maintenance.md`, `docs/spec/storage/segments.md` and
`docs/spec/storage/durability.md` govern this crate:

- Maintenance is counted, never timed; at most one step is outstanding.
- Only `flush`, `close` or a durable commit syncs the log; maintenance only orders.
- Log before manifest, segment before manifest, manifest before deleting: a freeze orders the
  outbox before the manifest that names the next log.
- An open owns its directory: what the manifest does not name is deleted.
- The files a store holds stay within its pool.

## Where the cost lives

- **Commit:** one batch in the outbox's frame and a skip-list insert, O(log n) in the memtable,
  and the sort of the memtable into the run whenever it reaches the run's bytes: the sorts write
  about twice the bytes logged.
- **Point read:** the memtables and their runs (a search of the run's restarts by their keys,
  then a walk of one restart run), then each segment newest first: a binary search of its table,
  the partition holding the key, a Bloom probe (one 64-byte line; none for a key the filters leave
  out), a binary search of the partition's block index, and a walk of at most 16 entries in one
  block. Blocks and partitions come through a CLOCK cache. `read_many` shares block lookups
  across ascending keys.
- **Segments:** about log₃(stored bytes / backlog) + 1 of them, so a read touches a logarithmic
  number of files.
- **Merge:** a k-way merge, O(log sources) per entry; range deletions are swept through an
  ordered set, and memtable range deletions live in a [treap](https://doi.org/10.1007/BF01940876).
- **Resident memory:** each segment's table, some 24 bytes and a key a partition
  (`Engine::resident`), the logs' writes up to `backlog` each (a sorted run, about half to four
  fifths of its logged bytes, and a memtable within half of the two), and the cache.

## Further reading

- [The Log-Structured Merge-Tree](https://doi.org/10.1007/s002360050048), O'Neil et al., Acta Informatica 1996: the design as a whole.
- [The Design and Implementation of a Log-Structured File System](https://doi.org/10.1145/146941.146943), Rosenblum and Ousterhout, ACM TOCS 1992.
- [impl.md](https://github.com/google/leveldb/blob/main/doc/impl.md), LevelDB: the log, memtable, levels and version files; [skiplist.h](https://github.com/google/leveldb/blob/main/db/skiplist.h), LevelDB: the memtable's thread safety; [db_impl.cc](https://github.com/google/leveldb/blob/main/db/db_impl.cc), LevelDB: compaction outside the mutex.
- [db_impl_compaction_flush.cc](https://github.com/facebook/rocksdb/blob/main/db/db_impl/db_impl_compaction_flush.cc), RocksDB: the same, for RocksDB's background compactions.
- [Universal Compaction](https://github.com/facebook/rocksdb/wiki/Universal-Compaction), RocksDB: the tiered strategy the tier rule resembles.
- [compaction.zig](https://github.com/tigerbeetle/tigerbeetle/blob/main/src/lsm/compaction.zig), TigerBeetle: compaction paced across beats.
- [version_set.cc](https://github.com/facebook/rocksdb/blob/main/db/version_set.cc), RocksDB: a file's size compensated for its deletions at the average value; [compact_on_deletion_collector.h](https://github.com/facebook/rocksdb/blob/main/utilities/table_properties_collectors/compact_on_deletion_collector.h), RocksDB: compaction a deletion ratio calls for; [version_set.cc](https://github.com/google/leveldb/blob/main/db/version_set.cc), LevelDB: wasted seeks that pay for a compaction (`allowed_seeks`); [compaction_picker_universal.cc](https://github.com/facebook/rocksdb/blob/main/db/compaction/compaction_picker_universal.cc), RocksDB: every sorted run merged once space amplification reaches its bound; [merging_iterator.cc](https://github.com/facebook/rocksdb/blob/main/table/merging_iterator.cc), RocksDB: a child iterator sought past a covering range tombstone; [log_format.h](https://github.com/facebook/rocksdb/blob/main/db/log_format.h), RocksDB: recycled log records that carry their log's number. The clear weighs dead entries, and scans skip what it hides, as these do.
- [WiscKey](https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu), Lu et al., FAST 2016: tried here and reversed.
- [Skip Lists: A Probabilistic Alternative to Balanced Trees](https://doi.org/10.1145/78973.78977), Pugh, CACM 1990.
- [Space/Time Trade-offs in Hash Coding with Allowable Errors](https://doi.org/10.1145/362686.362692), Bloom, CACM 1970; [Cache-, Hash- and Space-Efficient Bloom Filters](https://doi.org/10.1007/978-3-540-72845-0_9), Putze, Sanders and Singler, WEA 2007.
- [Randomized Search Trees](https://doi.org/10.1007/BF01940876), Seidel and Aragon, Algorithmica 1996: the treap that holds memtable range deletions.
- [Persistent Storage Options](https://sqlite.org/wasm/doc/trunk/persistence.md), SQLite: the `opfs-sahpool` VFS the browser's file pool follows.
- [Reducing disk writes](https://developer.apple.com/documentation/xcode/reducing-disk-writes), Apple: `F_BARRIERFSYNC`.
- [xxHash specification](https://github.com/Cyan4973/xxHash/blob/dev/doc/xxhash_spec.md), xxHash project; [LZ4 block format](https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md), LZ4 project.
