# Cost

A collaborative field is read whole, as a column: a read costs the value it returns times a log
factor, never hidden or deleted history.

## Pages

A device field is the pages of its canonical version under a generation (`crates/storage/src/fields`,
`paged.rs`) and, while records are pending, an overlay of the pages it does not share, in the
generation's overlay half past `OVERLAY`, named by the field's meta with the version it was drawn on.

## Resident

A decoded field stays only while operations of its kind keep touching it: the next local write puts
out the fields the last local writes touched and it did not, the next feed or answer those of feeds
and answers, so neither kind puts out what the other is working on. A field put out is rebuilt from
its log when next touched. Resident memory is what in-flight work reads, never the backlog, the same
for one pending record or a hundred thousand, with no size bound, no count and no clock. What stays
past that is its rendering (Rendered).

## Rendered

A field renders once per version: its value as a read rendered it stays, stamped with the meta the
store held it under, and every read of the field under that meta, the store's own or a pinned
version's, takes it in place of rendering again. The store keeps at most one rendering a field, the
value the read returns and no other form of it, and drops it once an operation moves the field, the
field leaves the store, a transaction rolls back or the partition moves: no size bound and no
eviction.

## Staged

The one field kept between operations is one a snapshot installs into, its staged pages standing on
the stage it holds until the answer's last page.

## Reopen

A field reopens from its pages and, once read, its overlay's pages with the records past the newest
they fold placed on: with `n` pending a read or edit costs the value, those records and a log factor,
never `n`. A pending record keeps its write as its key stores it, decoded only where placed.

## Blocks

The engine's blocks are their own CLOCK cache within the block budget (`crates/lsm/src/cache.rs`),
holding no decoded field.

## Hosted

The deployment opens a field of another kind in part (storage/component/trees.md, Lazy): a batch reads the
directory entries, view and order pages its records touch and the paths above, a `B` its directory and
views whole and orders where its steps reach, a compile what `B`'s frame lacks. A hosted read reads a
text's view pages at the head, another kind's rendered value from its rope, and a mutation its `B`
(fields/base.yaml); a rich text's marks render only the runs returned.
