# Cost

A collaborative field is read whole, as a column: a read costs the value it returns times a log
factor, never hidden or deleted history.

## Log

A device field is the value its row holds (fields/log.yaml, Rendered) and its log: every row the field
was filed, in arrival order (`crates/storage/src/keyspace/fields.rs`). Nothing compacts the log, so its
length `L` is the field's lifetime history, not its value's size.

## Resident

A decoded field stays only while work touches it, and each reason ends at an event, never a size, a
count or a clock:

- The last local write that touched a field touched it. It leaves at the next local write that
  touches a field; a mutation that touches none changes nothing, so a plain mutation between
  keystrokes rebuilds nothing.
- An answer found it resident or rebuilt it, and the field holds a pending row past the one
  answered. It leaves when that field's last pending row is answered. An accepted answer touches no
  fold, so a queue of one row a field holds one fold.

Following a field keeps no fold: a field a held page lists, a feed follows or a room prepares is
rebuilt when an answer carrying records, a write or a placement touches it, and leaves when that
work ends, so scrolling a list holds no fold for the rows it shows, whose reads take the rendering
(Rendered). A field put out is rebuilt when next touched (Reopen), so each operation costs what it
touches, and `n` refusals across `k` fields cost at most one reopen a field. Resident memory is one
fold for each field a write or a pending row holds, and what in-flight work reads, never the backlog
or the fields followed. What stays past that is its rendering (Rendered).

## Rendered

A field renders once per version: its value as a read rendered it stays, stamped with the meta the
store held it under, and every read of the field under that meta, the store's own or a pinned
version's, takes it in place of rendering again. The store keeps at most one rendering a field, the
value the read returns and no other form of it, and drops it once an operation moves the field, the
field leaves the store, a transaction rolls back or the partition moves: no size bound and no
eviction.

## Replica

The field replica record, one an identity, is read from the store once a version: a job reads it
where the last commit left it, that commit's own writes folded in, so a turn's reads of the writer,
its front and what it reclaimed read nothing more. A transaction that rolls back drops what it read,
and a commit the device did not make leaves it to be read again.

## Reopen

A read of a field reads its row and reopens nothing. A write, feed or answer of a field no fold holds
reopens it: every row of its log is decoded and folded in arrival order, the held rows after them, so
a reopen costs `L` rows and the value they build, whatever the value's size and however many records
are pending elsewhere. A reopen stands on no checkpoint and not on the rendered value.

## Blocks

The engine's blocks are their own CLOCK cache within the block budget (`crates/lsm/src/cache.rs`),
holding no decoded field.
