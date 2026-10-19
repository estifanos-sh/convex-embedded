# Read cost laws

A collaborative field is read whole, as Convex reads a column: a read costs the value it returns
and a logarithmic factor, never the field's hidden or deleted history. On the device every field is
held on the v2 engine as the pages of its canonical version under a generation
(`crates/storage/src/fields`, `paged.rs`), and a mutation's overlay folds the pending records on in
memory. A decoded field is a cache over its pages, as a block is: the device holds both within one
budget, the block cache's (8 MiB on a phone and in the browser, 32 MiB elsewhere), evicted by
CLOCK, one used since the hand last passed it kept a pass more (`crates/lsm/src/cache.rs`), and a
field that leaves is read again from its pages, its pending records folded on again as the
overlay folds them; only one with a snapshot installing never leaves, and the one in use stays even
alone past the budget. A field weighs the heap its structures hold, counted from them (each tree's
slots, runs and chunks, each view's leaves, each record, each at its size and a text's scalars at
their UTF-8 bytes): its canonical version, while a record is pending only the
part of its overlay the canonical version does not share (what the folded records grew it by and
the paths they copied), its records, and its entry among the resident fields, so resident bytes
follow what is in use and never the unsynced backlog. A field of containers is counted again
once as many operations have passed as that count walked entries (each container, and a list's
values and sibling lists). On the
deployment a hosted read reads a text's view pages at the head and any other kind's rendered value
from its rope ("App tables and the component"), and a mutation's run its `B` ("Fields"). A rich
text's marks are a view tree of runs beside its text's, so a read of one renders the runs it
returns and no mark history.

The engine and the core count what reads cost as plain integers, read by `Read::Counts`: lookups and
scans asked of the engine, entries scans stepped onto, segment blocks found cached and blocks decoded
from files, and the reads, pages and page bytes the core answered. Counts are reported, never gated.
