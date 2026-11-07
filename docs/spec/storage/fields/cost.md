# Cost

A collaborative field is read whole, as a column: a read costs the value it returns times a log
factor, never hidden or deleted history.

## Log

A device field is the value its row holds (fields/log.yaml, Rendered) and its log: every row the field
was filed, in arrival order (`crates/storage/src/keyspace/fields.rs`). Nothing compacts the log, so its
length `L` is the field's lifetime history, not its value's size.

## Resident

A decoded field stays while one of these holds, and each ends at an event, never a size, a count or
a clock:

- It has a live follower: a feed read stands on it, a fact the driver sets when it subscribes the
  read and clears when the read ends, never read off a held capability, which a field keeps asleep.
  It leaves at the follow's end: a refused capability, a read the driver stopped, or the field
  leaving the store, or once the write or answer that held it past that end is done.
- The last local write that touched a field touched it. It leaves at the next local write that
  touches a field; a mutation that touches none changes nothing, so a plain mutation between
  keystrokes rebuilds nothing.
- An answer found it resident or rebuilt it, and the field holds a pending row past the one
  answered. It leaves when that field's last pending row is answered. An accepted answer touches no
  fold, so a queue of one row a field holds one fold.

A field put out is rebuilt when next touched (Reopen), so each operation of a followed field costs
what it touches, and `n` refusals across `k` fields cost at most one reopen a field. Resident memory
is one fold for each followed field a feed, an answer or a write has touched, and what in-flight work
reads, never the backlog. Two fields nothing follows, written in turn, reopen at each turn. What stays
past that is its rendering (Rendered).

## Rendered

A field renders once per version: its value as a read rendered it stays, stamped with the meta the
store held it under, and every read of the field under that meta, the store's own or a pinned
version's, takes it in place of rendering again. The store keeps at most one rendering a field, the
value the read returns and no other form of it, and drops it once an operation moves the field, the
field leaves the store, a transaction rolls back or the partition moves: no size bound and no
eviction.

## Reopen

A read of a field reads its row and reopens nothing. A write, feed or answer of a field no fold holds
reopens it: every row of its log is decoded and folded in arrival order, the held rows after them, so
a reopen costs `L` rows and the value they build, whatever the value's size and however many records
are pending elsewhere. A reopen stands on no checkpoint and not on the rendered value.

## Blocks

The engine's blocks are their own CLOCK cache within the block budget (`crates/lsm/src/cache.rs`),
holding no decoded field.

## Hosted

The deployment opens a field of another kind in part (storage/component/trees.md, Lazy): a batch reads the
directory entries, view and order pages its records touch and the paths above, a `B` its directory and
views whole and orders where its steps reach, a compile what `B`'s frame lacks. A hosted read reads a
text's view pages at the head, another kind's rendered value from its rope, and a mutation its `B`
(fields/base.yaml); a rich text's marks render only the runs returned.
