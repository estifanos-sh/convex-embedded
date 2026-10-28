# Segments

What the engine merges, the files it holds, and how reads see it.

## Fold

A fold is a merge whose newest source is the frozen memtable, taking in the newest segments the tier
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
in the logs are folded at the backlog like any commit.

## Pool

Every host's store is a pool of 48 reused files (OPFS sync access handles in the browser, where WebKit
refuses past about 250), two of them the file arenas (`Options::reserved`).

## Bound

The file bound is four segments and merge outputs per level, which the pool holds for ten levels, so
files stay bounded and replayed logs within three backlogs at any depth.

## Pin

A read pins the engine's version (the live memtable to its last commit, the frozen one, the segments),
swapped whole by each commit, fold and merge, taking neither the state nor the work lock.

## Arc

The version's mutex is held only to clone or swap its `Arc`, the replaced one dropped after
(`Engine::publish`); the block cache's mutex is held with no IO under it.

## Memtable

The memtable has one writer and readers on any thread (LevelDB's contract) and holds its values, at
most about twice the backlog, so no read touches the log.

## Retired

A replaced segment is deleted once no pinned version reads it.

## Amplification

Each appended byte is written about once per level; a merge orders sources by a heap (a logarithm of
them in comparisons per entry) and reads each byte once however many steps it spans.

## Hot

A merge caches each block it writes over blocks reads were hitting, keeping the hot set cached.
