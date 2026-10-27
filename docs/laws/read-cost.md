# Read cost laws

A collaborative field is read whole, as Convex reads a column: a read costs the value it returns
and a logarithmic factor, never the field's hidden or deleted history. On the device every field is
held on the v2 engine as the pages of its canonical version under a generation
(`crates/storage/src/fields`, `paged.rs`), and, while records are pending, its overlay as the
pages it does not share with that version, under the generation's overlay half at versions past
`OVERLAY`, named by the field's meta with the version it was drawn on. A field is decoded for the operation that reads it and leaves when that operation ends:
what is resident is what in-flight work reads, never the backlog (Principle 7), so the memory the
store holds is the same whether one record is pending or a hundred thousand are. The one field kept
between operations is one a snapshot is being installed into, whose staged pages stand on the stage
it holds until the answer's last page. A field read again is opened from its pages, its overlay,
once an operation reads it, from the overlay's with the records past the newest one they fold
placed on: a read or an edit with `n` records pending costs the value, the records past the kept
pages and a logarithmic factor, never the `n` records. A field opens at its tops: the order tree of
a plain text, and of each list and text a field of another kind holds in rows, is read only
where a walk steps onto it, an item it looks up found through the run index each persist files
(`FieldRuns`), and its overrides and own-authored-delete marks are the ones its version keeps
beside its tops (`Meta::lists`), whether its pages are rows or its directory entry's (decoded
only once a walk reads them); the directory of a field whose kind declares a list is read where a
lookup steps (`View::lazy`), every list item's entries waiting there: an item is restored only
once a walk names the item, a write's diff reads the value whole (`Field::whole`) or a render
reads it, which reads an item whose containers stand in their directory entries alone (a map's or
set's leaves, a count, a cell) off its entries without restoring it and restores one holding a
text or a list; an item holding a map's or set's rows, or a text or a list that may hold history
(a tombstone, a dropped run, an override or an own-authored-delete mark), whose entries its
version names beside its tops (`Field::lists`), is restored at open, so expiry and collection
reach every container that holds history, a reclaim reaches the containers restored and an item
restored after it reads the reclaims of the list holding it ("Retention and recovery"), and an
edit of one item of a list whose items hold texts reads that item, never the others; a list's view
held in rows opens at its top as a text's does, read whole only by what reads the whole value; an item a
move places again keeps the leaf it rendered, so the root rebuilds it, and restores it, only when
its containers changed; a field of another kind whose overlay the store keeps reads its canonical
version only once an operation needs it, so a read or a write on that overlay opens one version, not
two; a tree opens at its root list: every other sibling list waits in its directory entry, and
which list holds a placement is filed in the directory too, one entry a run of placement keys
(`List::run`, a purge taking its keys out of the run), so a lookup of a node reads the run filing
it, the sibling list it names (opened at its tops) and the same for each node above it
(`Field::climb`), a root rebuilds a node whose children changed off the slot its leaf holds
while its containers wait, and a sibling list holding history (`Field::lists`) is restored at
open as an item holding history is; a render or a diff reads every sibling list and run; the
older version a pending record's after-image replays is still read whole. A text's view tree, plain or rich, opens at its top in the
same way: a view page is read where a walk or an edit's offsets step onto it (`Held::Stub`,
`crates/sequence/src/v2/view.rs`), and its rope holds the chunks of the pages read, the rest holes,
each a range of a subtree's scalars that an edit splits or trims without reading it; regenerating
the view around an edit reads the pages its walk steps onto, so an answer entry or a keystroke costs
the paths it touches; what reads the whole value (a render, the diff a write is taken against, a
searched field's chunks) reads every page. A rich text's mark view opens at its top too, and is an interval tree its pages persist: its
leaves are ordered by the rank their stretch starts at, each weighing how far past the stretch
before it its own starts, and each item carries how far the stretches under it reach. A change
finds the stretches it meets by one stab of the view, which descends only into items that reach
it, and moves the first stretch past it by rewriting that one leaf's weight, so a keystroke costs
O(log M + stretches meeting it) mark pages, never every mark or every key; a render reads the mark
view whole and places each stretch by the weights before it. Beside it the starts, a second view
tree its pages persist, hold one leaf a stretch, ordered by key and then by the rank of the
stretch's first scalar, which the order ranks where a descent compares it: an assignment finds its
own key's stretches by one descent of the starts, never stepping over another key's stretch. The
starts hold no rank, so an insert or a removal moves none of their leaves; a keystroke that cuts
stretches adds one leaf each for their right halves, placed by one descent that ranks the first
scalars of that key's stretches it compares against, and the edits that meet one starts page
rewrite it once. The starts are a function of the mark view, one leaf for each of its stretches'
(key, first scalar), so a text's root digest, which names its value, does not hash them. A text a field of another kind holds in rows, plain or rich, opens the same way
(`Text::paged`): an edit in one large text an item holds reads the pages it touches, and a render
or a diff reads it whole (`Field::read`). The deployment opens a field of another kind
in part too ("App tables and the component"): a batch reads the directory entries, view and order
pages its records touch and the paths above them, a `B` its directory and views whole and its
orders where its steps reach, and a compile what its `B`'s frame does not carry. The overlay's pages are written again as the
canonical version is checkpointed, once the records folded past them, summed over every operation
that folded them, weigh as much as their pages did: a record's page bytes may be many times its own
(a set member's), so its own bytes alone could never pay for the pages, and every operation would
fold all `n`. The pages written stay a constant share of the folding they save, and the records past
them stay as many as one write of their pages pays for; each
page the new overlay stops reaching is deleted in the same step, since only the newest is read. An
answer page moves the overlay as it moves the canonical version, entry by entry: another writer's
entry is applied to both, and the replica's own placed record lands where its fold already stands,
taking the entry's tags ("Conflicts", Positions), so an answer costs its entries and a logarithmic
factor, never the `n` records; the kept overlay it moved is written again in the same step, past
every canonical page that step's checkpoint retired. A list item or a tree's sibling list waiting
in the directory on either version so names no retired page: a checkpoint retires only the pages
the steps it covers rewrote, and the overlay took each of those entries itself, restoring what
they touched, or was folded again from the canonical version. The canonical version's own steps are logged
past its checkpoint the same way: each weighs its bytes and the page bytes its answer read
replaying the steps before it and projecting, which every later open reads again, and the next
checkpoint is written once the steps weigh as much as the last checkpoint wrote; for a field of
another kind, as much as it wrote a step it covered, since a step placing items that hold texts
writes pages many times its own weight, so weighed whole each log would outgrow the one before it
with the field's history. A field's first
checkpoint writes every page and sets no weight, so the step after it is a checkpoint and the log
never grows with the whole value. The first step after a field's first checkpoint so writes a
checkpoint of its own, once per field. What takes a record out of the overlay other
than by its own entry (a Head, a refusal, a reclaim, a snapshot), and an entry the overlay cannot
take where a fold stands (another writer's move of an item a pending record placed, a count it
would carry past 2^53, an own entry whose tags its fold does not hold), folds the pending records on again
in counter order, once, at what their writes cost, and the next step writes the pages that fold
changed; with none pending the overlay is the canonical version and its pages are cleared. A pending record holds its write as its key stores
it, decoded only where it is placed. The engine's blocks are a cache of their own, within the block cache's budget, evicted by
CLOCK (`crates/lsm/src/cache.rs`), and hold no decoded field. On the
deployment a hosted read reads a text's view pages at the head and any other kind's rendered value
from its rope ("App tables and the component"), and a mutation's run its `B` ("Fields"). A rich
text's marks are a view tree of runs beside its text's, so a read of one renders the runs it
returns and no mark history.

A query of a virtual system table (`_storage`, `_scheduled_functions`) walks the store by its
index, `by_creation_time` or `by_id`, from its range's near end in the query's order, and stops at the
first row past the far end, so a bounded range reads the rows it returns and one more, never the
rows before it (`system_seek` and `system_beyond`, `crates/kernel/src/handlers/query.rs`).

The engine and the core count what reads cost as plain integers, read by `Read::Counts`: lookups and
scans asked of the engine, entries scans stepped onto, segment blocks found cached and blocks decoded
from files, and the reads, pages and page bytes the core answered. Counts are reported, never gated.
