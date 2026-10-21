---
title: lsm
description: The log-structured key-value engine every device store runs on, its formats, maintenance and recovery.
---

`crates/lsm` is the storage engine under the device store: an ordered key-value engine with
transactions, a checksummed commit log, immutable sorted segments and a two-slot manifest, over an
abstract file interface. It knows nothing of documents, Convex or replication; `crates/storage`
gives its keys meaning.

## Where it sits

- **Depends on:** `value`, only for its varint helpers (`Lax`, `Writer::varint`); `libc` on Apple
  platforms for the ordering barrier.
- **Used by:** `storage` (its driver, arenas, outbox and OPFS files) and `bench`. The core reaches
  it only through the store.

## Main types

| Type                         | Role                                                                                                 |
| ---------------------------- | ---------------------------------------------------------------------------------------------------- |
| `Engine`                     | `open` (recovery), `transaction`, `snapshot`, `commit`, `flush`, `close`, `maintenance`, `counters`  |
| `Transaction`                | `read`, `read_many`, `scan`, `visit`, `write`, `delete`, `delete_range`, `commit`, over an overlay   |
| `Options`                    | `backlog` (log bytes before a fold), `cache`, `files`, `reserved`                                    |
| `Maintenance`                | the counted state machine: `wake` answers whether a step is owed and its budget; `step` does it      |
| `Io`, `File`                 | the file interface: `read`, `write`, `sync`, `order` (a barrier that defaults to `sync`), `truncate` |
| `FsIo`, `PoolIo`, `MemoryIo` | native files; named files over a fixed set of slots; memory                                          |
| `STEP`                       | the most one maintenance step writes: 256 KiB                                                        |
| `Error`                      | `Io`, `Corrupt`, `Indeterminate`, `Withdrawn`, `Ended`, `Closing`                                    |

## How it works

**Commit.** A transaction buffers its writes in an overlay. `commit` appends them to the log as
one frame (`[length][checksum][sequence][payload]`, checksum the low 32 bits of XXH64) and inserts
them into the memtable, a skip list whose readers take no lock. A commit is durable only when it
asks to be or when `flush` or `close` syncs the log; the store asks for durability on the commits
its laws name.

**Maintenance.** Past `backlog` bytes of log, the memtable is frozen and a fresh log begins.
Maintenance then folds the frozen memtable into a new segment, in steps of at most `STEP` bytes,
and merges segments by a tier rule: each segment must weigh more than twice all newer segments
together. Each step is owed by commits, never by time: commits accrue debt, and a commit pays at
once only as back-pressure, keeping replay within three backlogs. The host runs owed steps
between turns.

**Publishing.** A new segment is ordered (a barrier, `F_BARRIERFSYNC` on Apple) before the
manifest that names it; the manifest slot is ordered before the files it replaced are deleted.

**Reads.** A reader pins a `Version` (the live and frozen memtables and the segment list) and
reads without the engine's state or work locks (pinning clones one `Arc` under a mutex). Replaced segments wait until no pinned version reads them.

**Recovery.** `open` deletes every file the newest manifest does not name, opens the segments it
names, replays the frozen log if there is one, then the live log's checksum-valid prefix of
consecutive frames, and cuts the rest.

## Formats

- **Log frame**: length, checksum, sequence, then write, delete and range-delete ops.
- **Segment**: 4 KiB blocks with a restart every 16 entries, then a table of the block index,
  range deletions, a blocked Bloom filter (10 bits a key) and the segment's id, then a footer.
- **Manifest**: two 4096-byte slots, each holding its version, generation, the log ids and the
  segment ids; the newest valid slot wins.

## Files on each host

Natively the store opens a `PoolIo` over 48 files beside the store's path. In the browser,
`crates/storage/src/opfs.rs` implements `File` over the OPFS sync access handles the worker opened
before the module started, again as a pool; there `order` is a full sync. A `:memory:` path uses
`MemoryIo`. The store's options are smaller on the browser, iOS and Android (4 MiB of backlog,
8 MiB of cache) than on desktop (8 MiB and 32 MiB).

## Invariants

The Settlement and durability law (`docs/laws/settlement.md`, its paragraph on maintenance and its
power-cut table) governs this crate:

- Maintenance is counted, never timed; at most one step is outstanding.
- Only `flush`, `close` or a durable commit syncs the log; maintenance only orders.
- Log before manifest, segment before manifest, manifest before deleting.
- An open owns its directory: what the manifest does not name is deleted.
- The files a store holds stay within its pool.

## Where the cost lives

- **Commit:** one frame append and a skip-list insert, O(log n) in the memtable.
- **Point read:** the memtables, then each segment newest first: a Bloom probe (one 64-byte
  line), a binary search of the block index, and a walk of at most 16 entries in one block.
  Blocks come through a CLOCK cache. `read_many` shares block lookups across ascending keys.
- **Segments:** about log₃(stored bytes / backlog) + 1 of them, so a read touches a logarithmic
  number of files.
- **Merge:** a k-way merge, O(log sources) per entry; range deletions are swept through an
  ordered set, and memtable range deletions live in a treap.
- **Resident memory:** each segment's block index and filter (`Engine::resident`), the memtables
  up to `backlog`, and the cache.
