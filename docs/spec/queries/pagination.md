# Pagination

How a paginated query's pages are watched, pinned and joined.

## Paginated

`usePaginatedQuery` runs unchanged: each page watches the query at `{ numItems, cursor, id }`, the
first at `cursor: null`, each later at the `continueCursor` the page before answered, `id` keeping one
pagination session's pages from another's; a page is `undefined` while it loads, with `splitCursor`
and `pageStatus` as the device's run sets them.

## Journal

Watches answer no `journal` and restore none; the pin carries what a journal would.

## Experimental

`usePaginatedQuery_experimental` is refused `EMBEDDED_UNSUPPORTED`.

## Prefix

A list's pages up to the first still loading are a gapless prefix of the deployment's order while
connected and the store's while offline, never a mixture.

## Pin

A page's first complete answer pins its end: a page not done at its `continueCursor`, a done page at
the range's end, which then grows with every row written past its start.

## Reached

A write reaches a page's watch only where it changes a row the page read or its row's index key
falls within the page's window, from its start to its pinned end, or to the last key it read while
unpinned, inside the read's equality prefix and range; so a write to one page of a list runs that
page again, never the pages beside it.

## Stops

A pinned page's read walks the index to its end and the one key past it, which tells it stopped
there, never the keys beyond.

## Complete

A store answer given before the deployment's copy arrived is not complete and pins nothing.

## Sent

The device sends its pin with the page's subscription, and the deployment's page ends there too.

## Halves

A page the hook splits is two watches, each the query at `{ numItems, cursor, endCursor }`, and a
half's hosted subscription carries its `endCursor` as the pinned end, so the deployment's copy runs
to it as the device's run does, never only its first `numItems` rows.

## Position

The deployment counts a pinned page to the end's position, not its row, so a copy formed with an
asked `endCursor` answers it as `continueCursor` even once the end's row is deleted or moved.

## Ends

A watch holds one pinned end, from the options holding its `cursor` or from its journal; arguments
naming two, or an `endCursor` in other options, form no hosted subscription.

## Unnamed

A copy ends where the deployment's `continueCursor` puts it, by the position its key spells past the
read's equality prefix, so a page whose rows were deleted still names its end; one whose cursor names
no position, or whose watch pinned another end, is no answer: while connected the watch loads until a
copy it can name the end of lands.

## Reloaded

A watch whose journal pins nothing yet, as after the store reopens, asks a first page as Convex's
reloaded client does: a held page a previous run left not done opens again unpinned, so it ends in
the deployment's new page, never at an end whose rows the deployment deleted; a done one stays. A
copy holding no row while not done pins nothing, so the page it answers opens again this way.

## Agrees

Meanwhile the device's own run answers only where it matches the copy row for row or reads the
device's own write, never as a stand-in a later copy swaps.

## Cursors

Every cursor an application sees is a device cursor; the deployment's never leave row sync.

## Provisional

A done page's `continueCursor` is a provisional end, wherever the page first pins, which the device
never contradicts: a page chained from it starts at the end of the range until then and re-anchors in
place at the pin, so pages tile in any order their loads and the first complete answer come.

## Repin

A moved pin keeps the deployment pages already ending there, reopens the others in place, and
releases what it leaves only behind the new pages' writes, never a page the deployment answers again
under its old id, so no answered row or field leaves the store or its feed.

## Parts

A paginated result is a part per page, written with the page and joined in order on read; one turn's
parts land in one write, an arriving page costs that page, never the list, and a read costs the
result it returns.

## Join

Until every page has answered, none loading or refused, the parts are no result: the query loads
and pins nothing.

## Record

A page's record keeps only whether it answered, where a later page continues it and the base its
members and part stand at, never a second copy of its part.

## Keep

A page that leaves keeps its part and rows until its query's result is next written, so a reopened
result never shrinks before it grows.

## Tiling

The device reads the pages it opens (`open`, all at once) and re-runs a split one (`rerun`) at one
snapshot, tiling each in runs of at most twice `PAGE_ROWS` rows, `PAGE_ROWS` while the device's count
owes more.

## Single

A query makes at most one paginated read, a nested query sharing its caller's
(`MultiplePaginatedDatabaseQueries`, with Convex's text on both sides); a run over an index spends
none, streaming it as `queryPage` does, each row read once, every cursor it hands on naming the
index key of the row a piece ends at, so a page opens in one read however many pieces it holds.

## Split

A watch whose run is not the whole page answers `split` with its base, and the device re-runs the
rest on that answer, never on a clock: past a search's one `paginate` (`search/hosted.md`, Page), or past a
run once the remaining limits cannot hold its largest.

## Moved

A re-run that leaves the page pending again under its own id moves its base, so its watch answers
anew and the device takes the next run on that answer.

## Grown

A pinned page runs to its end, taking each row only while the remaining limits hold its costliest
row so far, so a grown page is split, never refused.

## Counted

A page the device's count says holds more is read `PAGE_ROWS` at a time with the rows it counted, and
a run that reads the row the device pinned an open's end past before its last reads the page again
to exactly that row's count.

## Asked

No run of a page's query asks for more rows than the device asked for.
