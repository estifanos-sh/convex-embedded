# Segments

What the engine merges, the files it holds, and how reads see it.

## Fold

A fold is a merge whose newest source is the frozen log's sorted run (Sorted), taking in the newest segments the tier
rule would merge while its work stays within what the store writes of each byte anyway (once by the
fold, once a level), so commits owe no more a byte than the store's depth; a deeper run follows as a
merge, which replay does not wait on.

## Weight

The tier rule weighs a segment by its entries' work plus the older bytes its deletions hide, found as
it is written (a deletion: the entry the newest older segment holds for its key; a range deletion: the
older blocks whose first key it covers, by block index). A deletion or range deletion that hides
nothing there is not written: no older segment gains a key while the merge runs, since older
segments only merge among themselves and folds add only newer data.

## Tier

A merge takes the newest run through the oldest segment that all newer ones together reach half the
weight of.

## Rest

So at rest each segment outweighs twice all newer together, hidden bytes are under half the
oldest's, and segments hold at most twice the live entries' work (key, value and nine bytes each),
however many were deleted; a deletion in a segment always hides an older entry, and deletions still
in the logs stand to Clear.

## Clear

What is dead is cleared two ways, each once what is dead has paid for it.

Every key: what is dead weighs the bytes segments hide and a mean value for each deletion the logs
hold (as RocksDB compensates a file's size for its deletions at the average value,
`db/version_set.cc`, `ComputeCompensatedSizes`). Once that reaches half the work stored and a step's
work (as RocksDB's universal compaction merges every sorted run once the space they take reaches
twice the live data, `db/compaction/compaction_picker_universal.cc`,
`max_size_amplification_percent`), a step freezes the live log once no fold is under way and, its
fold published and no merge under way, merges every segment, so nothing older is left to hide and
every deletion goes. It writes at most twice the dead bytes that called for it.

The keys scans walked: a scan that steps onto dead entries past twice its due (what it returned and
a restart's) marks the keys from the first dead entry it stepped onto to the last (as RocksDB marks
a file whose window of entries holds enough deletions,
`utilities/table_properties_collectors/compact_on_deletion_collector.h`, and LevelDB's wasted seeks
call for a compaction, `db/version_set.cc`, `allowed_seeks`). Once one scan wasted a step's work
there, a step freezes the live log and, its fold published, merges every segment over the marked
keys alone into a segment set in front of them: what is live there, and a range deletion of those
keys hiding what the segments behind it hold there. It runs beside the merges under way, sliced
before them: it reads their runs, which stay whole until it publishes in front of them. The
segments behind it stay as they are; the tier rule's merges drop what the range hides as they reach
it (Weight). A walk moves a source a range hides past it by the source's block index (as RocksDB's
merging iterator seeks a child past a covering range tombstone, `table/merging_iterator.cc`), or
among the entries it already read when they reach the range's end, so no later scan steps onto
what the clear hid and none passes what lies past it. Such a clear reads what the marked keys hold
in each segment and writes what is live there: it costs what scans walked dead, never the size of
the store, and the part of a store no scan walks dead is never rewritten for it. What it adds to the
writes is a fold of the live log before its backlog, whose batches the outbox then holds dead
(storage/maintenance.md, Recycle).

While a clear is under way a deletion accrues four times what it hides, and a scan that walks dead
entries accrues what it wasted, so a clear's freeze, fold and merge are paid by the reads that
called for it: a clear ends a few reads after it is called, before the deletions after it hide a
quarter of what it merges. A queue `D` rows deep and read at each pop walks at most about a step of
dead entries a read, whatever else the store holds.

## Pool

Every host's store is a pool of 48 reused files (OPFS sync access handles in the browser, where WebKit
refuses past about 250), two of them the file arenas (`Options::reserved`).

## Bound

The file bound is four segments and merge outputs per level, which the pool holds for ten levels, so
files stay bounded and replayed logs within about three backlogs at any depth (storage/lsm.yaml,
Backlog).

## Partitions

A segment's block index and Bloom filter are cut into partitions, each the index of a run of
consecutive blocks, closed once it and the filter of their keys reach 4 KiB, and written right
after its run, the filter a unit of its own right after it (as RocksDB partitions its index and
filters, wiki "Partitioned Index/Filters", `metadata_block_size`). A segment keeps resident only
its table: each partition's first key, its place and its filter's size, its range deletions and
its counts, some 24 bytes and a key a partition: 7 KB at 100,000 rows of 100 bytes, where the
whole index and filter took 0.9 MiB. An open reads each segment's footer and table and nothing
else, as every read routes by them and every commit paces by their work. A point read finds the partition by the table, probes its
filter, and only where the filter may hold the key reads the partition and then its block; a scan
reads the partition and its blocks and never a filter, which is some 60% of a partition's bytes.
A scan reads a segment only once its keys are reached: its merge orders each segment at the nearer
of the scan's near bound and the segment's own near key, which the table holds, and a scan from
past a segment's keys reads nothing of it, so a short scan reads the segments its keys reach, not
every one at rest.
Each is read through the block cache; a scan's read of blocks ahead stays within one partition.
A builder holds the open block, the open partition's index and its keys' hashes, and the
partitions' first keys and places: a fold or merge never holds a whole segment's index or filter.

## Admission

Only a query's reads admit blocks to the cache. A write's reads admit the partitions their lookups
go through and never a block, and a merge's reads, and bytes read once in sequence, admit
neither, so neither evicts what queries keep reading nor raises the cache past the blocks queries
hold. A builder admits each partition and filter it seals, as the first write to look through the
new segment would, within the same budget, and never a block; a segment its engine retires
unpublished leaves the cache with them. A block or partition already cached is read from the cache
whatever the read admits, and a hit that admits nothing leaves the cache's order as it was.

A use that admits no block holds some of the blocks it reads, beside the cache and for itself alone,
and fetches none of those again; the hold admits nothing to the cache, changes no order, and is
dropped when the use ends. A write transaction is one use, holding what its lookups read and the
first two blocks of each scan, save one that reads bytes once in sequence, which holds none: a
scan's later blocks it drops as it passes them, so a second scan fetches them again. A maintenance
step is one, holding every block, partition and filter its folds and merges read. A close's write
transaction and the folds that follow it are one, from the close's first step until it is closed or
ended, holding every block a write reads or hits; a fold's read of a held block takes it, ending
that block's hold.

## Pin

A read pins the engine's version (the live memtable to its last commit and its sorted run, the
frozen run, the segments), swapped whole by each commit, fold and merge, taking neither the state
nor the work lock.

## Arc

The version's mutex is held only to clone or swap its `Arc`, the replaced one dropped after
(`Engine::publish`); the block cache's mutex is held with no IO under it.

## Memtable

The memtable has one writer and readers on any thread (LevelDB's contract) and holds its values, so
no read touches the log. A commit's values are copied once, one after another, into one shelf set in
its slot before any of its versions is published, and each version names its shelf and offset: a
point read hands the value to its reader borrowed. The memtable's values are then one block a
commit, freed with it, never one small block a value left among the commit's transient allocations,
where it would keep the allocator's pages dirty after the commit freed its own. Its arena chunks are
sized to a page allocator's size classes (7 KiB, nine to a 64 KiB span), so each takes what it holds
and not the next class up. The tables naming its chunks and its shelves' slots are racks that never
move, the `k`th holding `1 << k` entries and made when its first entry is taken, so a table costs
under twice what it has taken and its first entry costs one: a memtable a seal has just made costs
its head, in a chunk its own size, and the commit that first touches it its first whole chunk and
what it stores, whichever commit that is, so no count of a commit's work moves with where the sorts
fall.

## Staged

A transaction stages its writes, deletions and range deletions over the engine, and its reads see
them first. Its keys and values lie one after another in one buffer, each key copied in and each
value copied in or encoded there by its writer, which then builds no buffer of its own; its keys
are the nodes of one vector, a treap ordered by key (Seidel and Aragon, "Randomized Search Trees",
Algorithmica 16, 1996) whose priorities are a bijective hash of each node's place, each node linked
to its neighbours in key order: a write is a search and a copy, a scan steps from entry to entry by
one link, and the commit reads them in key order. A key rewritten where no savepoint notes it takes
its value's room again when the new value fits it or ends the buffer, an encoded value moved there
from the buffer's end. A range deletion takes the
nodes it covers out and leaves their slots, so the buffers only grow until the commit, which
empties them; the engine keeps them for its next transaction, so a commit's allocations do not grow
with its writes. Each keeps the room the largest transaction since the engine opened grew it to, so
a commit no larger than one before it reuses it without a copy, up to one block of the page
allocator's largest size class (`value::region`, 8 KiB): a larger buffer is a mapping of its own,
which keeping would charge to the device for good, so what staging keeps is bounded whatever the
store commits. The store's
list of a transaction's outbox frames keeps its room by the same rule.

## Sorted

A log's writes are one memtable over one sorted run: the run holds each key's newest version once,
in a segment's block encoding (prefix-shared keys in restart runs, each value after its key), laid
in slabs made once at their size and filled by whole blocks. Once the memtable reserves as many bytes
as the run (storage/lsm.yaml, Backlog) and no sort is under way, the commit that brought it there seals it, stamped at that
commit, and a fresh memtable takes the next commits; reads search the fresh memtable, then the sealed
one, then the run. Each later commit then pays its share of sorting the sealed memtable into the run,
the sort's work left spread over the bytes the fresh memtable may still take before it holds as many
as the sealed one (as a commit's debt is paced, storage/maintenance.md, Debt), at least one entry, so
no commit pays for the sort whole and the sort ends before the next is due. A sort under way is work under way (storage/maintenance.md, Called): a step its fold and merges leave budget in spends the rest on the sort, so once commits stop, the idle steps that follow finish it and the run replaces the sealed memtable, and a commit after them pays its share of what is left. A sort that ends inside a commit lets that commit seal the next memtable. A version a reader pins holds the sealed memtable as it lies; the sort under way stays with the live log, and a seal makes nothing a share will lay. A sort merges the run's
entries and the
memtable's newest versions, the memtable's winning a key both hold, an entry its log's range
deletions hide left out, a deletion of the memtable's left out where it hides nothing below the log
(the frozen log's newest version of its key, else the entry the newest segment holding the key
holds, as a merge keeps a deletion only where it hides something older, docs/spec/storage/lsm.yaml, Planned;
the sort keeps, from one commit's share to the next, the partition, filter and block each segment's
search last reached, so a share does not read again what the one before it read), so the
run holds no deletion of a key written and deleted since the log began, which would grow it, and
every later sort, with the history, a block of the run whose keys all lie below the memtable's next key and that
no range deletion stamped after the run touches laid in whole, its entries and their tally as they
lie, and the new run stamped at the sealing commit, so a range deletion stamped later
hides its entries and no earlier one does; the run replaces the sealed memtable once both are
merged. A freeze takes the log's layers as they lie, a sort under way left, and the fold merges
them. The commit's frame has
landed before its share, so a share that fails is not the commit's refusal: it answers
`Indeterminate` and ends the engine, as a failed sync does, and one in a reopen's replay answers the
open `Indeterminate`, which the owner retries, never `Corrupt`, which resets the store. A reader pinned before the
sort keeps the memtable and run it pinned, every version it may read among them; a reader pinned
after reads at a stamp no entry of the run is newer than. The memtables hold every version
of each key, three to four times the bytes the run takes for the same writes, so a sort adds about
a third to the run, and the sorts write at most about twice the bytes logged (a geometric sum,
linear in the bytes logged, never quadratic; 1.2 to 1.5 in `bench-store scale memtable`): a log's
writes are resident at about 0.4 to 0.7 of their logged bytes, at a peak of 1.2 to 1.8, where every
version in the memtable held 1.7 to 2 times them, and at most about three backlogs of log are
resident (the live one and the frozen one while it folds). A point read searches the
memtables, then the run's restarts by their keys, compared where they lie, and walks one restart
run; a scan merges the
memtables and the run, the run carrying the log's range deletions, each value read where it lies and
each key copied out once.

## Lengths

A commit's keys and range bounds are under 2^24 bytes, its values under 2^31 and its frame's payload
under 4 GiB, the lengths the memtable's 32-bit arena words and the log's header hold (as Pebble's
`arenaskl` bounds its 32-bit offsets); a commit past any is refused whole, `limitExceeded`, and writes
nothing. Convex's 1 MiB document keeps every key and value the store writes far inside them.

## Retired

A replaced segment is deleted once no pinned version reads it.

## Amplification

Each appended byte is written about once per level; a merge orders sources by a heap (a logarithm of
them in comparisons per entry) and reads each byte once however many steps it spans.

## Hot

A merge caches each block it writes over blocks reads were hitting, keeping the hot set cached. It
looks only through the partitions the cache holds, so the check reads nothing. A hot block carries
no more bytes than it holds: a small segment's block spans the keys of many of a large one's, and
caching every block written over it would grow the cache with the store, not with what reads hit. A
block a merge caches is not one reads were hitting until a read hits it: it joins the cache's warm
list as the blocks it replaced held, so it outlasts one aging as they would have, but the next merge
carries nothing on its account.
