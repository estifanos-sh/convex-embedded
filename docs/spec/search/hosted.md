# Hosted

What a deployment search through a searched text's versions answers.

## Versioned

A `withSearchIndex` naming a collaborative text runs Convex's search over `embeddedSearch_<table>`
with the application's filter (`server/versioned.ts`).

## Counts

A ranked version is a hit, counted when its mark stands with no newer one (`sequencer:selected`, one
call per read's hits, reading each hit's mark and the first mark above it) and its row stands with
the searched filters and passes `.filter`.

## Final

Rows answer by score, then newer row. Equal scores stream newest version first and a version is no
older than its row, so once a version created at `c` is reached, counted hits of that score with
rows newer than `c` are final.

## Facts

Hits of one score are told apart by facts (`server/terms.ts`: each scorable term's frequency, the
field norm), each run ordered by row; an uncounted hit ends no run.

## Take

A read takes what is still asked (`take`, `first`) or twice its last (`collect`, iteration), stopping
once that many are final, past its answer only its last tie run.

## Bounds

Needing a version past Convex's 1,024 only to order held rows is `EMBEDDED_INADMISSIBLE`
`limitExceeded`; asking past them meets Convex's refusal.

## Page

`paginate` is Convex's page of versions, its cursor over versions, answering its counted hits' rows,
ties ordered within it.

## Mutation

A mutation reads versions (`embedded:hits`) and marks on a stale view (`useStaleSnapshot`), refusing
one older than its transaction `EMBEDDED_SNAPSHOT_STALE`, then each counted hit's row and version in
its transaction, so a real change to either conflicts.

## Parts

Versions part from one document per row thus: statistics and candidate slots count versions awaiting
settlement (one per filter write in flight, or an unsettled `retire` until adopted), never results;
a text change is versioned at its placement's commit, a filter write's at its own, settled by
`retire`; no device builds a version; a mutation sees versions at its snapshot, not its own, and
validates no newly matching row; a search reads about three documents per hit plus its tie run, and a
placement writes a version, a mark and a delete, bytes growing with the text.

## Dashboard

A write running no function writes no version until the next function's; a dashboard delete detaches
nothing and places no later device record (docs/spec/mutations/delete.yaml, Detach), so its versions
stay in statistics, never results.

## Ties

Equal scores from different terms order newest version first, not newest row; equal facts order by
row.
