# Pagination

How a paginated query's pages are watched, pinned and joined.

## Paginated

`usePaginatedQuery` runs unchanged: each page watches the query at `{ numItems, cursor, id }`,
`undefined` while loading, with `splitCursor` and `pageStatus` as the device's run sets them.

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

## Complete

A store answer given before the deployment's copy arrived is not complete and pins nothing.

## Sent

The device sends its pin with the page's subscription, and the deployment's page ends there too.

## Halves

A split half's hosted subscription carries its `endCursor` as the pinned end, so the deployment's
copy runs to it as the device's run does.

## Position

The deployment counts a pinned page to the end's position, not its row, so a copy formed with an
asked `endCursor` answers it as `continueCursor` even once the end's row is deleted or moved.

## Ends

A watch holds one pinned end, from the options holding its `cursor` or from its journal; arguments
naming two, or an `endCursor` in other options, form no hosted subscription.

## Unnamed

A copy whose end no held row names, or whose watch pinned another end, is no answer: while connected
the watch loads.

## Agrees

Meanwhile the device's own run answers only where it matches the copy row for row or reads the
device's own write.

## Cursors

Every cursor an application sees is a device cursor; the deployment's never leave row sync.

## Provisional

A done page's `continueCursor` is a provisional end the device never contradicts: a page chained
from it re-anchors at the pin, so pages tile in any load order.

## Repin

A moved pin keeps the deployment pages already ending there, reopens the others in place, and
releases what it leaves only behind the new pages' writes, so no answered row or field leaves.

## Parts

A paginated result is a part per page, written with the page and joined in order on read; one turn's
parts land in one write, and an arriving page costs that page, never the list.

## Join

Until every page has answered, none loading or refused, the parts are no result: the query loads
and pins nothing.

## Keep

A page that leaves keeps its part and rows until its query's result is next written, so a reopened
result never shrinks before it grows.

## Tiling

The device reads the pages it opens (`open`) and re-runs a split one (`rerun`) at one snapshot, in
runs of at most twice `PAGE_ROWS` rows.

## Single

A query makes at most one paginated read (`MultiplePaginatedDatabaseQueries`, with Convex's text on
both sides); a run over an index spends none, streaming it as `queryPage` does, each row read once.

## Split

A watch whose run is not the whole page answers `split` with its base, and the device re-runs the
rest: past a search's one `paginate` ("Search", rule R), or past a run once the remaining limits
cannot hold its largest.

## Grown

A pinned page runs to its end, taking each row only while the remaining limits hold its costliest
row so far, so a grown page is split, never refused.

## Asked

No run of a page's query asks for more rows than the device asked for.
