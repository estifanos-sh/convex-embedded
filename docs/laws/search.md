# Search

A `searchIndex` on a replicated or local table is kept by the device store as well as by the
deployment, and the device answers `withSearchIndex` with Convex's own algorithm, over the rows it
holds. The algorithm is read from convex-backend at `306d92ae7c6dd52069ada3cf191f3688895a34a9`
(`crates/search/src/{constants,lib,query,aggregation,convex_query}.rs`,
`searcher/searcher.rs`, `memory_index/{mod,term_table,term_list}.rs`,
`crates/database/src/query/search_query.rs`) and get-convex/tantivy at
`2bb95afa29cc2ac94e303ea68ca4e16222d8e777` (`tokenizer/{simple_tokenizer,remove_long,
lower_caser}.rs`, `query/bm25.rs`, `fieldnorm/code.rs`):

- Terms (`convex_en`): a field's text splits at every character that is not alphanumeric
  (`char::is_alphanumeric`); a token of 32 UTF-8 bytes or more is dropped before lowercasing
  (`RemoveLongFilter` keeps `len < 32`); each character is lowercased alone, so `Σ` folds to `σ`
  wherever it stands. Every row of the table is in the index, a row whose field holds no string
  with no tokens.
- Query: its first 16 tokens, repeats counted, each distinct one scored once. Each token matches the term it spells, and the last
  also every longer term it prefixes. The index terms scored are chosen as Convex's
  `TokenMatchAggregator` chooses them: every spelled term some row holds and every filter term,
  then the terms the last token prefixes in byte order, until 64 distinct terms. A spelled term
  weighs 1 and a term only the prefix reaches weighs 0.5. There is no typo tolerance. An empty
  query matches nothing.
- Match: a row matches when it holds a scored term and every `eq` filter holds (`undefined`
  names a missing field); at most 8 filters.
- Rank: Tantivy's `Bm25Weight` in `f32`: per scored term `idf × 2.2 × weight × tf / (tf + 1.2 ×
  (0.25 + 0.75 × norm / avg))`, `idf = ln(1 + (N − df + 0.5) / (df + 0.5))`, where `N` counts
  every row, `avg` their tokens over `N`, `df` every row holding the term whatever the filters,
  and `norm` the row's token count rounded down to what a one-byte field norm encodes (exact to
  40). A row's score sums its terms in byte order. Rows order by score, then the newer row, then
  the greater internal id (a deployment id's sixteen bytes; an id minted offline orders below
  every deployment id).
- Results: a search ranks its first 1024 rows (`MAX_CANDIDATE_REVISIONS`). A read from the start
  that asks past the 1024th fails `EMBEDDED_INVALID_ARGUMENT` with Convex's
  `SearchQueryScannedTooManyDocumentsError` text, whether or not more rows match; a page past a
  cursor ends at the last of them. `order` on a search is refused. A page's cursor is the last
  row's (score, creation time, id); pages chained by `continueCursor` tile the answer while the
  table is unchanged, and a write between pages moves the statistics every score reads.
- Consistency: postings are written in the commit that writes the row, merged by the engine's own
  compaction, and never rebuilt on open. A mutation's search reads its own staged writes as a query
  run after it commits would, as Convex's `TransactionTextSnapshot` does, as its stream's first
  read finds them: they are encoded once a stream and every chunk ranks over the same rows, since
  Convex's `SearchQuery` ranks once, at its first `next`, so a write the mutation makes between
  chunks reaches a later stream and never this one. Every answer is one
  store state's: the ranking reads the bodies of the rows it was asked for in the same read, and
  each later chunk of twice as many reads its bodies only while the store stands at the version the
  ranking read (the engine's commit count, `Engine::version`; the engine keeps no older state to
  read). A chunk the store moved under ranks again with every body up to it and carries on only when
  the rows already taken stand as they were; otherwise a query that has handed none to its handler
  starts over on the new ranking, and one that has runs again (`Disclosure.stale`), answering
  nothing. A mutation cannot run twice, so it holds the store's gate from its run's start to its finish
  (`store.run`, `crates/storage/src/store/run.rs`; the gate is
  `crates/storage/src/store/views/gate.rs`). Its start, every read and write, and its finish run
  inside one exchange on the core's owning thread, in the engine the core holds
  (`engine.md`, "Handlers"). While the gate is held, replication inputs wait in the core's queue,
  in order, and maintenance waits for the run's finish. A finish that committed or failed releases
  the gate, and the inputs that waited run in the same exchange: no replication work runs between
  a mutation's start and finish. Every
  other write to a table runs in the runner's queue behind the mutation. Nothing but the mutation's own staged writes, which its search reads from
  the start, changes a table under it; a commit that writes no table (a receipt, a cached result,
  a leader fence) moves the version, and the chunk ranks again and finds its rows standing. So a
  mutation's search streams its chunks as a query's does, and a taken row that does not stand
  there is `EMBEDDED_INVARIANT`. So a `take`, a page or a `collect` is one read, a short one
  re-ranks a logarithmic number of times, and an iteration that stops at its first match reads
  one body, in a query and a mutation alike. A watch of a search re-runs on every write to its
  table.
- Cost: a search reads one key for each term it may score, the term's document frequency: each
  spelled term's, then the terms the last token prefixes in byte order until it has the first
  `64 − spelled − filters` some row holds, never their postings. It then reads the postings of the
  terms it scores, the head of each row they name, the index's totals and the rows it returns,
  never the table; a mutation's search also reads the stored row of each row it staged over and
  tokenizes it (or renders a searched collaborative text) for the terms it counts out of those
  frequencies. A row's write costs its own terms, and a write that
  leaves the searched field, every filter field and the creation time as they were reads and
  writes nothing of the index. It ranks document at a time: the scored terms' postings are merged
  in row order, a chunk of each at a time, each row's score summed over its terms in byte order,
  and only the best 1024 rows (`MAX_CANDIDATE_REVISIONS`) are held, so its memory is the terms and
  those rows, never every row it matches.
  The index keeps postings `[term][row] → frequency`, each term's document frequency `[term] →
  rows`, and each row's head `[row] →` its id, creation time, length and filter values,
  frequencies, counts, lengths and widths as varints, and no list of a row's terms. A row there
  is its number: a searched table's row takes the next one at insert, kept beside the table's
  row count (so an insert reads and writes no more keys), and carries it in its stored value
  after its creation time, so a rewrite or delete finds its index keys by the read of the row it
  already does, and a query learns each row's id from its head; a number is never
  taken twice, even once the table holds no row. Rows, index entries and the creation order
  stay keyed by id. A rewrite or delete tokenizes the row it replaces, read as it stands, with the one function that indexed it, its stored bytes the only
  input, so the terms it finds are exactly those the index holds of the row. A rewrite moves only
  the terms whose frequency changed and the frequencies of the terms it adds or drops. Postings
  are read only by ranges and an edit's point reads of the terms its window moved, so the
  engine's Bloom filters leave them out, as they leave out index entries and the creation order.

- Collaborative text: a `searchIndex` may name a collaborative text (`e.text()`) as its search
  field; its filter fields stay plain. The device indexes the field's rendered text, the overlay
  a read renders, in the transaction that moves it (`store/fields.rs` `index`): a mutation's
  record on the overlay, an answer page applied, a refused record leaving it, a snapshot
  installed; it keeps the row's creation time and filter values, and a write of the row's plain
  fields moves those and keeps the text's terms. The index holds exactly the terms of the text
  the store renders for the row: a row written where the index holds none of it takes its
  text's terms, rendered as it stands, a row deleted drops them, rendered the same way, and a
  field released (the Held law) drops its terms with it; a row filed under its hosted id leaves
  its minted id before its field moves, so each id's terms are rendered from the field it names. The deployment keeps a searched text
  as versions ("Hosted versions" below), which its search reads (rule R); the app row holds none
  of the text ("App tables and the component"). A device search and a hosted search over the same
  titles agree once the device holds what the deployment does (`bench/run.ts --host node --venue backend
  --workloads search`). A plain text's edit is indexed by what it changed: the overlay's text
  before the operation and after it, two versions of one rope sharing every subtree the
  operation left, are told apart by walking both from either end a shared subtree at a time,
  and the window between widened on either side to the nearest character that is not
  alphanumeric (`Rope::window`, `crates/sequence/src/v2/rope.rs`); only the row's number (one
  read of its row), the postings of the terms whose count that window moved, the row's length
  and the totals are read and written. So indexing an edit
  reads and writes keys, and reads text, bounded by the words it changed and the paths to them,
  never by the text's length or its terms; a text built whole (a snapshot, a repair that replaced
  a prediction) shares nothing with the text before it and is compared whole, and only the terms
  whose frequency changed move.

The same rows and queries give the same rows in the same order on the device and on the
deployment. Where they can part, precisely:

- Statistics are over the rows each side holds. A device that holds a subset of a table (its
  sync scope) ranks by that subset's `N`, `avg` and `df`; the match set is the same.
- Convex's in-memory index (the writes since its last segment flush) counts a term held only by
  a row deleted or rewritten since that flush as a term the index holds, so with more than
  `64 − spelled − filters` terms under the last token, a dead term can take one of the 64 places
  on the deployment; the device counts live terms only.
- A score that sums three or more terms is added in an order the deployment's own history
  decides, so two rows whose sums are equal but for `f32` rounding may order either way; the
  device sums in byte order. Each term's part is the same `f32` on both sides (Tantivy's
  `Bm25Weight::score` over the same field norm and statistics); only the order of the additions
  differs, and Convex has no one order to match: its memory index adds in the order of its term
  table's slab keys, handed out and reused as revisions and tombstones since its last flush
  arrive (`memory_index/term_list.rs`, `matches_with_score`), and a disk segment's union scorer
  adds the first term, then the rest last to first, as each term's postings run out and
  `swap_remove` moves the last scorer into its place (`query/union.rs`, `refill`), so one row's
  score changes bits when the deployment flushes it. Of 638,280 drawn three-term sums, 229,225
  differ between those orders. Sums of one or two terms are exact, and equal scores order
  newest creation time first, then by internal id, as Convex's `PostingListMatch` does, however
  the rows reached the device (`bench/run.ts --host node --venue backend --workloads ties`).

## Hosted versions

A searched collaborative text has two sources of change: its text, which only a placement knows,
and its row's filter fields, which only the application's writes know. One indexed document per
row would need every writer of one to read the one before it, a validated read that conflicts
with the other source. So the deployment keeps **versions**: documents of a table the bundler
adds to the application's schema for each table a `searchIndex` names a collaborative text of,
`embeddedSearch_<table>`, each `{ row, ts, <text field>, <filter fields> }`, written whole and
never patched, with every such `searchIndex` of the table declared again on it under its own
name, search field and filter fields ("App tables and the component"). `ts` is the version's
commit timestamp (`v.commitTs()`). Beside each version the component keeps its **mark**
(`searchMarks`, by field and `ts`): `snap`, the snapshot its writer read (`getSnapshotTs()`),
whose every commit it holds, and the version's id. Every rule below reads marks, never
another version's text. `convex/embedded.ts` exports, from `defineEmbedded`, the two internal
mutations the component reaches the table through, by the handles each call hands it (Handles
below): `embedded:version` writes one, and `embedded:retire` deletes versions.

- **Handles.** A function handle names a function of the deployment that made it, and the
  application is free to move or delete the function in its next deploy, so the component keeps
  none: a head and a settlement keep only the row and field (`table`, `id`, `field`). Every app
  call that may reach a version (a push's `enqueue` and `begin`, a hosted `write`, `version`,
  `detach`, a snapshot `close`, `unpin`, a replica's `remove`, `contracts.reset`) hands the
  component the handles its own module context made (`SearchCopy.handed`), and the component
  hands them on, as arguments, to each job it schedules on that call's behalf: the sequencer's
  `wake`, `drive`, `sequence` and `relay`, a settlement's `retire`, a deleted row's `reap`, the
  reset's `step`, the next `unpin`. Only a job scheduled before a deploy can hold a handle the
  deploy moved. Convex refuses such a handle before its function runs, a catchable error, and
  only that refusal (`FunctionHandleNotFound`) is refused `EMBEDDED_DEFINITION`; any other failure
  of `version` or `retire` (a version's document past Convex's size) is the call's own, and fails
  it as it is, so a sequencer batch so failed is its field's alone ("Retention", the driver). A
  refused job writes nothing of the work it was refused, and never runs it again by itself: a
  `retire` so refused, and a `reap`, record what they owed (`owed`), and a sequencer term so
  refused stops. The next push's `wake` starts a term with its own handles, as does any wake whose
  handles are not the running term's (`sequencers.handles`, kept only to compare); and every
  device call that hands the component handles but queues nothing (a push's `begin`, a snapshot
  `open` and `close`, `unpin`, a replica's `remove`, `contracts.reset`) reads, on a stale view
  that conflicts with nothing, whether a term is due with its handles while records are queued,
  and in its own transaction whether anything is owed (the `owed` set, which only a refused job
  and a `revive` write, never a push), and only then schedules `revive`, which wakes the sequencer
  as a push's wake does when the term was due and runs each owed settlement and pass again with
  its handles, holding back in each step the scheduled function and its arguments, and the
  `revive` that carries the rest, against Convex's limits. A record queued past the stale view woke
  the sequencer itself when its push queued it, so a lagging view misses nothing a call must start.
  A refusal Convex words so that `FunctionHandleNotFound` is not recognised fails its batch as
  any other failure does ("Retention", the driver): the field shrinks to one record, whose
  refusal fails the same way and leaves it queued for the next term, so each queued record costs
  two failed calls a term and nothing loops. Until then a `retire`
  so ended is still adopted ("Adoption"), and a `reap` so ended is scheduled again by the next
  wake of its pass, which reads the job (`detached.job`); a reset slice reads `stalled`
  ("Contracts", Reset). A schema that searches no collaborative text hands none,
  and the bundler then requires no `version` or `retire`: a placement writes no version, and a
  settlement or collection deletes marks only, leaving the versions they named to the
  application, read by no index its schema declares.

- **V (who writes a version).** Every placement that moves the text (a sequencer batch, a hosted
  write's placement in its mutation, the placement a push makes when it starts the field) is the
  text's **author**: it writes a version of the text it placed and of the filter fields its
  transaction reads in the row (`Search.place`). A replicated mutation's run, hosted or a
  device's record, that changes a filter field of a row whose searched text has a head writes a
  version of the head's text and the row's filters as its own transaction reads them
  (`sequencer.version`), unless a placement of that text in the same transaction wrote one; it
  owes a settlement (`searchDuties`), its `retire` job. A version is written only while its row
  exists: a placement that finds the row gone writes none and settles nothing.
- **Gaps.** **No version's gap `(snap, ts)` holds a mark**, so the versions form a chain whose
  held sets only grow and nothing reads a gap. Every version writer reads
  the field's head and the app row in its own transaction, validated, and every one writes one of
  the two:
  - a sequencer batch (`Batch.place`), and a push's placement that starts a field
    (`Batch.start`): reads the head (`Writes.row`) and patches it (`Place.persist`), and reads the
    row (`embedded:version`'s `get`);
  - a hosted write's placement (`Batch.hosted`, in the replicated mutation's run): reads and
    patches the head as a batch does, and reads the row its mutation wrote;
  - a filter write (`sequencer.version`, after a replicated mutation's run that changed a filter
    field): reads the row's heads (`Fields.named`, `Hosted.read`) and the row (`version`'s
    `get`), which its mutation wrote;
  - a later write of the same transaction rewrites that transaction's version (`replace`), with
    one mark at one commit timestamp, and a delete writes no version.

  So of two writers, each committing inside the other's snapshot window, the later reads what the
  earlier wrote: a placement committed inside a filter write's window conflicts with it on the head,
  a filter write committed inside a placement's on the row, two placements on the head and two
  filter writes on the row; the later runs again on a snapshot holding the earlier's mark. Those
  are the only conflicts versions add, the batch's against an application write, as two Convex
  writers of one document meet ("Fields", Hosted, Concurrency). No writer writes the app row. No
  mark's presence or absence decides another version's standing: a deleter takes the mark of the
  version it deletes at once (D), and no floor or sweep keeps marks. The `search-hosted` check races filter
  writes and placements of one row and counts every mark the backend committed, none with
  another in its gap (`bench/runner/machine.ts`, `gaps`).

- **One version a transaction.** A field takes at most one version, one mark and one settlement
  a transaction: a push runs its records as calls of one transaction, sharing its commit
  timestamp. A writer first looks for the field's mark at `db.vars.commitTs` (an index range
  holds it as the greatest int64 until commit, "Commit timestamps"): a later placement or filter
  write of the same transaction rewrites that version (`replace`) with its text and the filters
  it reads, its mark and settlement standing, and a delete of the row deletes the version, its
  mark and its settlement, and owes its own `gone`, unless that version was an author's: its
  placement already settled what stood before the transaction, so the delete owes nothing.
- **D (settlement).** Each version is settled once: an author's in its own transaction, a filter
  write's by its `retire`. Settling deletes the version nearest below it. A row's delete owes a `retire` too (`gone`),
  which deletes the version nearest below the delete, unless its own transaction's
  placement settled it (One version a transaction): two settlements would then take one version. Each version has one deleter, its
  successor, so settlements delete disjoint documents, read only marks committed below their own
  snapshot, and conflict with nothing. A mark goes with its version, deleted by the version's one
  deleter in the same transaction, whether or not the version's own settlement has run: no rule
  needs the mark of a deleted version. A walk to the version nearest below a point never passes a deleted version's mark but the
  one its own settlement deletes (a version below a pending settlement's own is deleted only by
  that settlement, the versions between being in its gap). A `retire` that finds its own mark gone
  finds its version deleted by its successor, and settles the version nearest below its own. So no mark outlives its version, and no
  settlement reads what another writes: two settlements and a placement meet on no document. The
  marks of a deleted row go with its fields (`Detached`).
- **Stale views.** Every stale view answers its snapshot. Convex documents that a stale view may
  read an older snapshot than its transaction's (`meta.ts`, `getSnapshotTs`); one that did could
  miss the version a settlement must find, so `retire` settles nothing on it and
  leaves its settlement owed (its job ends unsettled, and is adopted), and the optional work a placement or a
  filter write does on one (a hosted mark's deletion, adoption) is skipped.
- **Adoption.** A `retire` whose job ended without settling (it failed, was cancelled, or met a
  stale view) never runs again; the row's next
  filter write adopts it, settling it in its own transaction, and a deleted row's pass adopts the
  rest (`Search.collect`): it begins once the deletion's own `retire` job ended, waits while
  another settlement's job may still run, woken by that `retire` whether it settled or met a stale
  view, so the wait ends on the job's end, adopts each whose job ended, then deletes every version the field's remaining marks
  name, and the marks, before its first slice deletes the head. Adopters serialize on the head, or
  on the pass's marker, so each is adopted once.

At rest each live row whose searched text has a head holds exactly one version, equal to the
text its head renders and to its filters; a deleted row holds none, and no settlement is owed.

**R (what a hosted search answers).** A `withSearchIndex` on the deployment through an index
naming a collaborative text runs Convex's search over `embeddedSearch_<table>`, with the
application's own filter (`server/versioned.ts`). A ranked version is a hit, and a hit counts when
its mark stands and no newer mark of its field does (`sequencer:selected`, one call for
every hit a read takes, reading each hit's mark and the first mark above it), and its row
stands holding the filters the search holds and passing the query's `.filter`. The rows answer in
Convex's order: score, then the newer row. Convex streams equal scores newest version first; a
version is created no earlier than its row, so once the stream reaches a version created at `c`,
every unseen version of that score belongs to a row created at or before `c`, and every counted
hit of that score whose row is newer than `c` is final. Hits of one score are told by their
facts (`server/terms.ts`: the frequency of every term the query may score, and the field norm),
and each run of them is ordered by its rows; a hit that does not count ends no run, since Convex
streams it among its score's versions by its own creation. A read takes what its caller still asks (`take`,
`first`) or twice its last (`collect`, iteration), and stops once that many rows are final: it
reads past its answer only the rest of the tie run its last row stands in. The only bounds are
Convex's: a search that needs a version past the 1,024 Convex ranks only to order rows it already
holds is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, and one whose caller asks past them meets
Convex's own refusal. A page (`paginate`) is Convex's page of versions, its cursor over versions,
answering the rows its hits count for, a run of equal score ordered within the page.

A query reads the versions, marks and rows as Convex reads them. A mutation's search reads the
versions (`embedded:hits`) and their marks on a stale view (`useStaleSnapshot`), so no
settlement or sweep it never sees conflicts with it, and refuses a view older than its
transaction's `EMBEDDED_SNAPSHOT_STALE`; it then reads each counted hit's row and version in its
own transaction, so a real change to either (a placement deletes the version it succeeds)
conflicts, as in Convex.

Where versions part from one indexed document per row:

1. Convex's statistics (`N`, `avg`, `df`) and its candidate slots count every version awaiting
   settlement: at most one more per filter write in flight, never in results.
2. A text's change is in a version from the placement that moves it, at its commit.
3. A filter write's version is its row's newest from its commit; its settlement waits for its
   `retire` job.
4. No device builds a version, so no vanished device holds one back.
5. A `retire` job that ended unsettled counts in the statistics until the row's next
   filter write adopts it, or its deletion's pass does.
6. A write that runs no function (a dashboard edit) writes no version: its row's versions wait for
   the next function's write. A dashboard delete detaches nothing, and no device record of the row
   is placed once it is gone (its replay is refused as a `patch` of a missing document, "Identity",
   Row deletion), so no event reaches its versions: they stay, and count in the statistics, never
   in results (rule R reads the row).
7. A search reads about three documents per hit (the hit, its mark, the row), and past its
   answer the rest of the tie run its last row stands in; writes are a version, its mark and its
   predecessor's delete per placement, and bytes per placement grow with the text, as plain
   Convex's rewrite of the row does.
8. Equal scores from different terms (equal `f32` sums of different term frequencies, which only
   the document frequencies Convex does not expose tell apart) are ordered newest version first,
   not newest row first; equal scores of equal facts are ordered by row, as Convex orders them.
9. A mutation's search reads versions committed at its snapshot: a version its own transaction
   wrote is not in it, and a row that would newly match after its snapshot is not validated.
