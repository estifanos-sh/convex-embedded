# Read cost laws

A collaborative field is read whole, as Convex reads a column: a read costs the value it returns
and a logarithmic factor, never the field's hidden or deleted history. On the device every field is
held on the v2 engine as the pages of its canonical version under a generation
(`crates/storage/src/fields`, `paged.rs`), and a mutation's overlay folds the pending records on in
memory. A field is decoded for the operation that reads it and leaves when that operation ends:
what is resident is what in-flight work reads, never the backlog (Principle 7), so the memory the
store holds is the same whether one record is pending or a hundred thousand are. The one field kept
between operations is one a snapshot is being installed into, whose staged pages stand on the stage
it holds until the answer's last page. A field read again is opened from its pages, its pending
records folded on again in counter order as the overlay folds them, at what their writes cost and a
logarithmic factor; a pending record holds its write as its key stores it, decoded only where it is
placed. The engine's blocks are a cache of their own, within the block cache's budget, evicted by
CLOCK (`crates/lsm/src/cache.rs`), and hold no decoded field. On the
deployment a hosted read reads a text's view pages at the head and any other kind's rendered value
from its rope ("App tables and the component"), and a mutation's run its `B` ("Fields"). A rich
text's marks are a view tree of runs beside its text's, so a read of one renders the runs it
returns and no mark history.

The engine and the core count what reads cost as plain integers, read by `Read::Counts`: lookups and
scans asked of the engine, entries scans stepped onto, segment blocks found cached and blocks decoded
from files, and the reads, pages and page bytes the core answered. Counts are reported, never gated.
