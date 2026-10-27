# Pages

A paginated query reads as Convex's does, online and offline. A page watch's first complete answer
pins the page's end, as Convex's query journal does: a page not done at its `continueCursor`, a
done page at the end of the range, which then grows with every row written past its start. While
the device is connected, every watch with a hosted subscription, paginated or not, answers only
once the deployment's copy of what it reads has landed, and is loading (`undefined`, as Convex's
`useQuery`) until then; a device that replicates is connected from the moment it starts to, since
no event has yet said the deployment is out of reach, and offline only once its replication reports
`offline`, `error` or `closed`. While it is offline, it answers from the store, which is then the
device's whole truth. A deployment that cannot speak to this build (`EMBEDDED_PROTOCOL_MISMATCH`,
replication's terminal `error`) is no such reach: it answered, and its answer is the refusal, so
every watch with a hosted subscription, and every watch, call and mutation of the deployment's own,
answers that error, as Convex's client answers a query the deployment fails (`useQuery` throws it,
`onUpdate`'s error callback receives it), until a session reads an identity the deployment accepts;
none renders the store's rows as a stand-in for the copy it cannot have
(`crates/kernel/src/watches/hosted.rs`, `refuse`). A query with no hosted subscription (local-only)
answers from the store as ever. A query call answers as Convex's client does, with the first answer of a watch the core
opens for it (`crates/kernel/src/dispatch.rs`, `first_answer`), so online it too loads until the
deployment's copy lands, a row the device never held as much as any other, never answering from
what the store holds of it. A run that throws waits as one that returns does: online, an
application's refusal of a caller or a row its store lacks yet (a middleware's `NOT_SIGNED_IN`
right after a sign-in) loads until that copy lands, and only then, or once the deployment refuses
the query itself, answers its error (`crates/kernel/src/watches/hosted.rs`, `failed`). So no application renders, or saves against, an answer the store holds only part of online, however its
queries subscribe, drop and subscribe again. So a list read as `usePaginatedQuery` reads one, its pages in order up to the
first still loading (`LoadingMore`), is a gapless prefix of the deployment's order while
connected and of the store's while offline, and a connectivity flip moves it between the two,
never to a mixture. Convex's `usePaginatedQuery` runs over the client unchanged: it watches
each page as the query at its arguments with `paginationOpts` `{ numItems, cursor, id }`, the first
at `cursor: null` and each later one at the `continueCursor` the page before answered, and the `id`
of its pagination session keeps one session's pages apart from another's, so each page is its own
watch and the core pins its end as the watch's first complete answer does, which is what Convex's
query journal carries (the client's watches answer no `journal`, and a journal handed to
`watchQuery` has nothing to restore). A page is `undefined` while it loads, so the hook's list is
the gapless prefix, `LoadingMore` at the first page still loading; `splitCursor` and `pageStatus`
answer as the device's run of the query sets them, and the hook splits a page as Convex's does:
each half is the query at `{ numItems, cursor, endCursor }`, and its watch's hosted subscription
carries that `endCursor` as the page's pinned end, so the deployment's copy of a half runs to it as
the device's run does, never only its first `numItems` rows. The deployment counts a pinned page's
rows to the end's position, not to its row, so once the half's subscription is formed with its
`endCursor` its copy is the deployment's page to that end, and answers with that `endCursor` as its
`continueCursor`, as Convex's `paginate` answers a page read to one, even once the deployment
deleted the end's row or moved its index key and the copy's last row stands before it. A watch
holds one pinned end, the `endCursor` beside the `cursor` in one pagination options object or the
end its journal pinned: a watch whose arguments carry an `endCursor` in other options than their
`cursor`, or one beside an end its journal pinned, forms no hosted subscription, as one with two
cursors does (`crates/kernel/src/watches/hosted.rs`, `form`). A copy the device cannot answer with a
device cursor at its end (no row it holds names that end, or the watch pinned its read at another)
is no answer: while connected the watch loads until a copy it can name the end of lands, and the
device's own run answers in its place only when it agrees with the copy row for row or reads the
device's own write (`own`), never as a stand-in that a later copy swaps
(`crates/kernel/src/watches/hosted.rs`, `end`).
Convex's `usePaginatedQuery_experimental`, whose pages Convex's own client splits and merges, is
refused `EMBEDDED_UNSUPPORTED`. An answer the store gave before the deployment's copy of the page reached the device is
not complete: a done one pins nothing, so a device that answers before its rows land never pins
its first page to the whole table. Every cursor an application
sees is a device cursor; the deployment's own cursors never leave row sync. A done page's
`continueCursor` is its provisional end, wherever the page first pins, never a key the device may
later contradict: a page chained from it starts at the end of the range until then and re-anchors
in place at the pin, so pages tile whatever order their loads and the first complete answer come
in. The device sends its
pin with the page's subscription, the deployment's page ends there too, and a pin that moves
keeps the pages that already end there (a deployment page holds the end its open tiled, which is
where a first complete answer pins it) and otherwise reopens them in place, the pages it leaves
released only behind the new pages' writes (and never a page the deployment answers again under
its old id), so no row or field an answered new page holds leaves the store or its feed. A page member the device holds no id mapping for is a row to adopt, never
a desync: the device lands the row the page carries under a mapping again; a page the deployment refuses has its refusal reported once and is never asked again on a clock, as Convex's client never retries a query that failed: its watch, a Convex query subscription, answers again when Convex runs it again, once what the refused run read changes or a push changes the deployment's functions (a page naming a function the deployment lacks), and Convex sends only an answer that changed. The first answer of rows after a refusal is read whole once, a re-run, since the refusal cleared the part a watch's change would apply to. An open the deployment does not grant, read before it had a key, opens again on the answer of the hold that made the key, which no write removes, so a second ungranted open is withheld as a refused hold is. A hold the deployment refuses, typed, holds nothing, and one group of a hold it refuses (a group whose grant does not sign it) holds nothing of that group alone: an open's query reports the refusal once, with its code, and is asked for again only when the session connects again or the deployment rebases, never on a clock; a re-run's pages are dropped and read whole as an open. A page the store refuses even after one whole re-read answers what this store cannot hold: a whole re-read carries every row, so no desync remains, and what is left is the deployment's answer itself (a table or shape the device's bundle does not place, a payload the protocol does not allow), which no change of the store can make holdable while the store is open. It is refused as the deployment's refusal is, never asked again on a clock: it stays held, its part cleared so its query loads, the rows, files and fields it held before stay in the store, and its query's watch reports the store's refusal once, with its code. It is read whole again only on its event: its watch answering something other than the answer the store refused (an answer at the base that answer left, changing nothing, is the deployment holding what it answered, and is taken up as nothing), or the session connecting again, which runs every query again as Convex's client does; a store opened again, its bundle perhaps newer, holds the page at no base, so its watch's first answer reads it whole. A write of a refused page that carries no row is the store's own failure, never the page's. A page the deployment refuses keeps the rows, files and fields it held until it answers again: only its record and its part of the result change, a part with no page, so its query loads. Its watch reports the refusal as the run was refused: a run past Convex's limits (the handler's own `PAGE_LIMITS`, a nested call's load among them) `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's text, any other Embedded error with its code and refusal, an application's `ConvexError` as Convex's client throws the hosted query's (a `ConvexError` reading `[CONVEX Q(<path>)] Server Error` and `Called by client`, its `data` the value the handler threw, which travels as Convex hands it from a function, its Convex JSON text, and data that is no Convex value within Convex's bounds is dropped as Convex drops it, the refusal reading as any other error's; data that would carry the run's return or the call's answer past Convex's limit on a function's result, counted in one budget with the pages' rows as the bytes the transaction read, is refused in its place `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's text for that result, so the call never fails), and any other application error as Convex's redaction leaves it, under `EMBEDDED_REPLICATION`; the session's other queries and pushes go on. A page naming a query the deployment does not place as a replicated one (a deployment older or newer than its device's bundle) is refused as its run would be, never a failure of the call carrying it: `EMBEDDED_INVALID_ARGUMENT` with Convex's text for a call of a function a deployment lacks, or `EMBEDDED_UNSUPPORTED` for a function of another kind or placement. A device keeps a row only while a query it holds lists it or its own write to it is pending: a row an applied settlement wrote that no held page lists leaves the device once every held page has answered at or after the settlement's deployment time. A row leaves only by such a release, never because a page dropped it: a page that stops listing a row the device's own pending write stands on leaves the row in place, held by that write. Its settlement queues it for release: applied, at the deployment time the run committed at, whether the answer carries the row or the write touched only collaborative fields (which no answer carries; the row then takes the deployment's last answer if one landed while the write was pending); refused, with nothing committed, as soon as the next release runs, the row back at the deployment's last answer and the write's version archived as a `rejected` revision. A release runs only once every held page has landed and nothing is opening, closing or untaken, and lets go of each queued row no held query lists then. A page whose watch's latest answer the device has taken up answers at every later transition, since Convex sends a query's result only when it changes. A page the app releases stops on the deployment at once, but its rows leave the store only once every scope entry holds a page again, its release staged after the writes of the pages the same scope write opened: a query swapped for another in one scope write (a list for its detail) never takes a row out from under the page that discloses it next, as Convex answers the queries one query set change adds in the transition that drops the ones it removes. A close the deployment answers naming none of the pages it asked to close is a protocol-integrity failure, reported at once, never waited on. No run of a page's query asks for more
rows than the device asked for. A row in the store is replaced only by a version read at
a later snapshot: a page's rows carry the snapshot they were read at (the transition or mutation
response that answered them), never one the turn reached afterwards, so an older page staged after
a settlement never overwrites the settled row.

The deployment runs a page through the query's transport, never through the query itself: an
internal query the bundler generates for each replicated query (`embeddedTransport/<module>`,
exporting each under its name, beside the application's `embedded.generated.ts`), which takes the
query's own arguments and the reserved `embeddedTransport` (its installation, the stack of queries
the run is nested in, and the page's boundary, measure, built fields and watch), runs the same
handler, and answers its result with the rows and reads the run captured, or the run's refusal
(`server/transport.ts`, `server/query.ts`). The handler's `ctx.meta.getFunctionMetadata()` answers
the query's own name and visibility, never the transport's (`Transport.ctx`), as Convex answers
them for the function a client calls. A replicated query a page's run calls is run through
its own transport, which joins its rows and reads to the caller's; one already on the stack is
refused `EMBEDDED_DEFINITION`. So the query's own function registers exactly the arguments and
return value its definition declares, its static type under Convex's code generator is the
handler's, and a call of it, from a client or another function, runs the handler under the same
projection and answers only its result.

A paginated query's retained result is held on the device a part per page: each page's own
result and the rows it holds, written with the page (the parts of every page of a query one turn
answers land in one write, so no read joins one page's new part beside another's old one), and
joined in page order on read (`ResultEntry::join`). A page the deployment has not answered yet
(a tiling's pending piece, or one refused until its watch answers again) holds a part with no page, and parts that
do not join are no result: the query's watch loads, and pins nothing, until every page of it has
answered. A page that leaves keeps its part, and the rows
it discloses, until the next write of its query's result replaces or drops it in that write's
transaction, so a reopened entry's result never shrinks before it grows. The page's record keeps
only whether it answered, where a later page continues it and the base its members and part stand
at (see below), never a second copy of its part. A
page that arrives costs that page, never the whole list; a read costs the result it returns.

A result holds a collaborative value by reference: any value of it equal to a collaborative value
the run read at seq S, or to a member of one, is answered as where it stands in the result and the
field and seq it names (`resultFields`), never its bytes, which the field's feed already carries;
the device reads it from its own field store at exactly S (`Read::Field`, the canonical version
without its pending records), and its watch loads until the field reaches S, so the answer is still
the deployment's copy at its snapshot. A device's own write reads back at once, online and offline,
as a Convex optimistic update does: a watch whose run read a field holding a record of this replica
the deployment has not placed back answers from its local evaluation, as it does for a plain field
its pending write changed (`Read::Ahead`, read for every field the run read in one `read` call).
A row counts as changed while a write of this device to it is pending, whatever value that write
left, a write that restores the deployment's value included: Convex invalidates a read on any write
to the document it read, not on a changed value. The watch runs again and answers what that run
returns; whether the answer then shows an edit is that run's output against the deployment's copy,
compared by bytes, never a second notion of a write that restores. A run that read such a row, or
one the deployment never received (the device's own insert), answers itself, online and offline,
over the deployment's copy and over the deployment's refusal of the query alike
(`crates/kernel/src/watches/hosted.rs`, `own`): a value the handler builds around a row, a read the
store cannot answer whole (a read with no index), and a query the deployment refused that the
device's write lets return all show the device's commit, as its query calls and a store opened
again do. Once the write settles, a page's watch answer from before the commit of the push the
deployment answered is taken up only once the results reach that commit
(`crates/remote/src/driver/rows.rs`, `pushed`), as Convex's client holds a mutation's result
until a transition reaches it, and so is a page's read (`embedded:pull`, an open's or a re-run's)
whose result a transition from before that commit brought: no answer older than the device's
settled write replaces it. A read taken up before the push was answered, whose hold the deployment
answers after it, is as old: a re-run's page keeps the answer it held and is read whole again, and
an open holds none of the pages it read, so its entry's query has no copy of the deployment's
(online it loads, offline the store answers): each page the hold registered, a split's pieces
among them, is closed and the entry opens again, read whole once (`crates/remote/src/driver/rows.rs`,
`held`, `behind`). A page that held such an answer would answer it as the deployment's copy,
without the device's settled row, for as long as nothing caught it up: a page closed while its
close is unanswered, or held at open. Each such read again is paid by one push the deployment
answered inside the round trip before it, never by a clock, so a writer landing a push inside
every open's or re-run's round trip delays the page until its writes pause; the page loads online,
and the store answers its query offline, meanwhile.
Reading a retained result back over a rerun asks the store only of the rows a write of this device
reached since the last run read it back, and of the edits still pending among its rows, never of
every row it returns; the run's value is decoded once.

A page answers from its rows and each collaborative field's head ("App tables and the component"),
read with the rows' collaborative values in one call a read batch: the lineage id of a row a replica
inserted offline, and each field's `fieldRef`, the seq its head stands at and, for a field the run
read, the capability that discloses it (`{seq, cap}`). Reads a run makes while such a call is in
flight (`Promise.all` over `ctx.db.get`) go together in the next, which that call's answer sends,
never a wait for more. A stream (`for await` over a query) costs a call a row it yields and reads
none ahead: Convex's read set covers only the rows a stream has yielded, so a row read ahead would
run the page again on writes its handler never reached. Those reads are the page run's,
so its watch runs again when the sequencer moves a field its run read, or another field of its rows
starts. A page's answer discloses exactly that of each row it carries, which for a watch's answer is
each row that changed: its lineage, and each field's kind and `fieldRef` with its `{seq, cap}`, or as
a lazy manifest (no seq, no capability) for a field no run read. Opening a page reads its rows and
their page membership whatever their fields hold. A device follows each field a held page discloses
through the field's feed (`embedded:pull` `feed`): the canonical entries past the seq it holds, one
answer page at a time, under the newest capability a page or a feed answer handed it, each answer
handing the capability of the seq it reaches. A feed read or a snapshot under no capability or
another caller's or field's, and a feed read under one minted at a seq below the log's floor, is
`EMBEDDED_INVALID_ARGUMENT` (`capabilityMissing`, `capabilityForeign`, `capabilityStale`), as is a
snapshot of a field its row's deletion collected (`capabilityStale`), and a
fresh page answer discloses the field again; a device refused so reports it under that code and
refusal, keeps the field's
snapshot owed and opens it again once a page discloses the field under another capability, and no
refusal ends its replication or holds it in `error`: the deployment is still reachable, so no watch
answers from the store for it; any other failure of a feed read or a snapshot request is the
session's failure. A field the device never held, or one whose log is collected past the seq it holds,
installs a snapshot instead, as does one it holds at seq 0 while a page discloses a later seq, and one whose feed answers nothing past
the seq it holds under a capability past it, since the log keeps every entry from the floor up:
every field that owes one installing at once, each apart (the deployment holds each replica's
hold of each field apart, and the store stages each field apart), and each step of every install
the device owes travelling as one request for all of them (as many as Convex's limits on a
function's arguments allow), each field answered or refused in it apart, so a page disclosing many
fields waits for one install's round trips, not their sum, and the deployment runs one function per
step, not one per field: `embedded:push` `open` pins the head's version under a hold (its seq, root and tops, and which of
the device's pending records it already holds) and answers its first page, `embedded:pull` `snapshot` pages the rest, one answer
from where the last left off (its place on the path down the version's trees, so an answer reads
the pages it returns and the path above the first, never the tree again), each page
`key ‖ page` in the engine's page codec, an order page carrying only the opener's own writers'
overrides and marks (a text's order, view and mark view pages; any other kind's directory pages and
the pages of each container that has rows of its own, the rest travelling in its directory's
entries, `Kinds.snapshot`), and `close` releases it once installed; the field answers from the
installed snapshot once its last page is staged, before the close answers, and the device then follows the
feed from the hold's seq.

A device keeps each page it holds current by watching it: `embedded:pull`'s `watch` of the page is
a Convex query subscription, which Convex runs again at a snapshot whenever what it read changes,
and which answers the page's rows against the members the deployment holds for it: only what changed
of them, a whole document for each row whose hash differs (a member from then on) and the rows it no
longer returns, never the members it leaves alone, so an answer costs what changed, never the page;
or `split` when the page no longer fits one page. The device applies that change to the membership
it holds in the page's own write, reading only the rows the answer names, so the page appears whole
when the write lands, never in part. Its result goes the same way, against the part the device last
acknowledged: a page's part (the skeleton, each row it splices in by reference and each
collaborative value it names) has a digest that never covers a row's body, the deployment's page
record keeps the digest of the part the device last took up, and an answer carries the part whole
only when its run's digest differs (`resultHash`), else none. A row whose value changed
changes no part, so an answer that changes rows in place costs those rows, never the result; a part
whose skeleton changes (a row added, dropped or moved, a collaborative value's seq, or what the
handler returns around its rows) goes whole, at the size the handler returns. An answer that leaves
its part standing writes no part, and the members its write lets go of leave with it. A member's hash
is its body's (`plainHash`) for a row with no collaborative field and no file; for any other it
covers, beside its body's hash, the row's merge manifest (each field's `fieldRef`, kind, and `{seq,
cap}` or laziness) and, of each file the row names, what the deployment holds of it, and the answer
names it (`hash`). An answer carries a row's manifest and its files (`files`, each named once,
whole, or `null` once the deployment holds no such file) exactly when it carries the row, so a
field that moves or a file that goes changes its row and costs that row, and a row neither changed
nor moved costs nothing, whatever the page holds. An open or a re-run reads the page whole, its part
included, and names every member. Those members are what the device last told the deployment it
holds: once the store holds an answer that carried a body, dropped a row or carried its part, the
device sends `embedded:page` `ack` with what that answer changed: each row it carried, with its
member hash, each row it no longer returns, and the digest of the part it carried. One `ack` names
every page the device owes one, as many as Convex takes as one function's arguments, so a store
whose held pages all answered on a reconnect is acknowledged in a round trip, never one a page; the
deployment applies them in order while its transaction holds back as much as the largest one
spent, the first always, answers how many it applied, and the device sends the rest in the next.
The deployment applies each to the members the answer was made against, so the watch's next answer
carries only what changed after, and an `ack` costs what the answers changed, never the pages: the deployment keeps
a page's members in buckets of about `PAGE_ROWS` (the rows of one page piece) by a hash of each
row's table and id, so an `ack` rewrites the buckets of the rows it names and the page record's
base, never the page's other members. The `ack` writes what the watch read, so Convex runs the watch
once more after it, and that run answers the base the device already holds: a change costs its page
two runs. No answer can depend on an `ack` without reading what the `ack` writes, so the second run
is the price of the `ack`. The device takes up no later answer of that page until the `ack` is
answered and the watch has run again after it: an answer made against members older than the store's
would leave out a row that changed back, and the device would keep the version it holds. The page's
members and part stand
at a base, which the deployment's page record keeps: an `ack` names the base its answer was made
against and moves the page on by one, changing nothing when the page stands at another; an open
writes a new page at 0, and a re-run writes the page it replaces two past its base, which no device
holding the page it replaces can hold (a device holds a base the deployment answered, or one past
it while its `ack` is owed), so no answer made against one write of a page is taken up over
another. Every answer names its base, and the device keeps the base it holds in its record of the
page, written in the transaction that lands both the page's membership and its part: the
answer's base for an open's or a re-run's answer and for a watch's answer that owes no `ack`, and
one past it for one that does, as the deployment holds it once that `ack` is applied. A page whose
part another page's write lands (the parts of a query's pages land in one write, staged after
theirs) holds no base in its own write; the write landing the part writes its base. A watch's
answer is taken up only when its base is the one the store holds; otherwise the device reads the
page again (`rerun`) before applying anything, never applying rows or leaving a part standing
over members or a part the answer was not made against: the store closed after the page's write
and before its `ack` went (it holds one past the deployment's base) or before the write landing
its part (it holds none), or a refused answer cleared the part (it holds none). A re-run names
the base the device holds each page at, and its answer leaves out the bodies of rows whose hash
the page's members hold only when that is the deployment's base; at another, every body goes, as
the members it was acknowledged at are not the ones the store holds. Keeping the base costs a
number on the page record and on the store's record of the page, never a walk of the members. The device reads a page it opens, and re-runs one its watch answered `split`,
through `embedded:pull` (`open`, every page the device opens at once; `rerun`, one page) at one snapshot, tiling it into pieces
of at most twice `PAGE_ROWS` rows, `PAGE_ROWS` while the device's count owes more, one run of the
page's query each. Convex runs at most one paginated read in a query, a nested query sharing its
caller's, and refuses a second (`MultiplePaginatedDatabaseQueries`); a page's run over an index
spends none of it: its paginated read seeks the index ranges past its start (the range's own, the
row its cursor names, or a device's boundary) and reads them in order as a stream, which Convex
does not count, answering as Convex's `queryPage` does (`Scan`, `server/hosted.ts`), and every
cursor it hands on names the index key of the row a piece ends at. So one read runs piece after
piece until the page is tiled, each row read once, and a page opens in one read however many
pieces it holds. A page's run refuses a second paginated read with Convex's text, as the device's
does. What one read cannot take is one pending page, whose watch answers `split`, so the device
re-runs it on that answer, never on a clock: the rest past a search, which ranks rather than seeks
and spends the read's one Convex `paginate` (a search of a collaborative text pages its versions,
so its cursor is over versions, and a page answers the rows its hits count for, ordering rows of
equal score within the page: "Search", rule R), and the rest past a run once the read's transaction no
longer holds back as much as its largest run spent of Convex's limits. A page whose end is pinned
runs to its end, as Convex runs a page with its `endCursor`, its run's one render of the
rows (`sequencer.render`) taking the next row only while what the transaction has left of
Convex's limits holds what its costliest row so far cost, and the rest past its last row the next piece, so
a page that grew between two runs of its watch is split, never refused; one the device's count says holds more is read
`PAGE_ROWS` at a time with the rows it counted; a run that reads the row the device pinned
an open's end past before its last reads the page again to exactly that row's count. A watch runs
its page once and answers `split`, with the page's base, when that run is not the whole page: a
re-run that leaves the page pending again under its own id moves its base, so its watch answers
anew and the device takes the next run on that answer. `embedded:page` `hold` then registers the pages that read answered: page records, which no write reaches, so the
registration reads no row a writer writes; the device keeps each current by its watch alone. The read's registration names each
page's record but not its members, which the device rebuilds from the page's answer: each row its
`members` names, with the member hash of the row the answer carried, and a row the answer
left out (a re-run at the deployment's base) is held at the hash the page it replaces holds it at,
which the `hold` reads, refusing the group as closed when that page has moved off the base the read
wrote two past. So each member's id and hash goes down once, in the answer, and up once, in the
`hold`. Before the deployment has a key no registration is granted: a read then runs no page and
answers each closed, the `hold` it asks for makes the key, and the device opens the page again. A
granted group its grant does not sign (members the device did not rebuild from the answer)
is refused `EMBEDDED_INVALID_ARGUMENT`, writing nothing, since the key it was signed with is
never removed; each group carries its own grant, over the group at its place in the registration,
so the hold refuses that group alone and holds the others.

## Watched answers

The core owns a device's watches on every host (`crates/kernel/src/fan.rs`, `outbox.rs`). A host
opens one subscriber per subscription, as Convex's SDKs do; the core files every subscriber of the
same provider and query request under one watch, which it runs once and whose answer it encodes
once, however many subscribe. The watch reads the deployment's copy while any of its subscribers
asks for it, and closes with its last subscriber. Each answer leaves as one publication naming the
subscribers it reaches, in the order the core released it: after the answers of every commit
before it, and before the settlement of any write whose commit changed it, so a host that hands
its subscribers what the core released in order holds no answer back and checks none for
staleness. A publication carries the edits from the answer the watch last published, which every
one of its subscribers holds (`edits.rs`): objects field by field, strings by their common prefix
and suffix in UTF-16 units, arrays by the same window, matched by `_id` when their lengths differ,
a file URL set whole; an edit names where its payload stands in the new answer. A first answer, a
subscriber's first (the answer the watch last published, handed to a subscriber that joins it at
once), and an answer replaced at its root go whole. A subscriber asking for the deployment's
copy that joins a watch so far reading only the store, while the store replicates, is handed
loading instead of the store's answer, and the watch's next answer goes whole to every subscriber;
a watch that waits for an install to route opens with the scope of the subscribers it has by then.
A publication naming files holds their local URLs until each subscriber it names has been handed
it or has closed, and gives up those no subscriber holds then. A host whose API hands whole values (Swift,
Kotlin) hands each subscriber the answer; the browser's leader posts a page the edits, and the page
applies them to the answer it holds. The optimistic updates of the mutations in flight stay the
host's: they run the application's callbacks over the results by query.

| Law      | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Converge | Once writes stop, every watched page a device holds lists exactly its span's rows, each as the deployment holds it, whatever the writers and devices and however they interleave.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Race     | A watch is a query: it reads at a snapshot and never loses an OCC race to a writer of what it reads.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Shared   | A commit that changes a query's answer runs that query once and encodes its answer once, however many subscribers watch it; what grows with them is the subscribers its one publication names.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Cost     | A watch's re-run costs what the page returns: its rows and their fields within a log factor, never the table beneath them. The bodies it sends are the rows whose member hash changed since the device's last `ack`, with their manifests and files and no other row's, and its result part only when the part changed since, so a page held across K changes sends K bodies in all, never K², and a change in place sends no part.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| Catch-up | A page a device holds but does not watch (offline, reopened) is caught up by its watch once the device watches again; a field a page disclosed is caught up by its feed from the seq the store holds it at, or, when the feed cannot continue that seq, by a snapshot.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Held     | A query's pages leave the device only when the app drops it: a scope written this session names it and a later one does not. A page the store held at open stays held, its rows kept and caught up by its watch, whatever partial scopes the app writes while it subscribes again, online or offline, so nothing it served leaves under a mutation that reads it. Closing the client is not the app dropping a query: the host ends its watches with the store's close, never by unsubscribing them first, so no scope write releases their pages. A watch that closes, the store's own close among them, leaves its query's retained result in place: the result goes only with the query's last page, once a scope write has dropped the query, so a watch of a query whose pages the store holds answers from them again however quickly it closes and subscribes. The cost: a query the app never subscribes to again keeps its rows until the partition is reset. A field is held, and its feed followed, exactly while a held page discloses it (the last landed answer that carried its row did), or while a record of the device is pending in it; once neither holds, its feed ends and the field leaves the store (the after-images of its refused writes stay), a manifest again. The store keeps, with each row a page holds, the `fieldRef` of each field the page discloses of it, written in the page's own write, and a write changes it only for the rows it carries or lets go of: a crash between a page's write and its `ack` loses no disclosure, and an answer made against a base the store does not hold is read again whole. A store opened, or moved to a partition, follows every field it holds again, each held by the pages its record of their rows names, and releases the rest.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Taken    | A page's disclosure of a field is held only once the page's rows land, and a field's feed answer is taken up only once the store has applied its entries in one transaction; an answer that does not continue the seq the store holds installs a snapshot instead, and the field's feed follows on from the seq it installed.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Order    | The rows lane holds one page request on the wire. A query's first page, which a watch or a call waits on, opens ahead of the hold's own traffic (later pages of a held list, re-runs, `ack`s, closes, every page owed a close going in one request as Convex's limits on a function's arguments allow, a retired replica's removal): a scope write is taken up as soon as no request is on the wire, and an entry it adds goes once a hold round trip has answered since it arrived, or at once when the hold has nothing to send. Every first page waiting when the lane may send goes in one request: one `embedded:pull` `open` names them all, the deployment reads them at one snapshot in the order named, one registration group each, and one `embedded:page` `hold` holds them, so the queries an application subscribes together answer in one read and one hold, never a round trip each. The request is cut only at Convex's limits: the device names as many opens as Convex takes as one function's arguments, and the deployment reads them while its transaction holds back as much as the largest one spent (the first always) and stops after one that spent the query's one Convex `paginate` (a search), or after a later one whose run crossed a transaction limit, which it drops with no group, since only an open that was the first of its request, with the whole budget, is refused `limitExceeded`, as a lone Convex call is; an open it answers no group for is asked for again on the next request, an interactive first page at the front of the lane, never on a clock. An open that fails in the read is refused alone, in its group's place, as a refused hold is, and the opens beside it answer. The registration grants each open's group apart, and the hold refuses only a group its grant does not sign, answering that group's refusal in its place while the others are held: the refused query reports it once, as a withheld open, and the queries beside it answer, as Convex fails one query of many alone; none is sent again for it. The pass's own opens (later pages of a held list, an entry the pass opens again, a later page that opens alone from its cursor) go the same way, every one ready at once in one request. So the hold delays a first page by at most one round trip of its own, the one on the wire when it arrived or the one after its batch, and the hold sends one request for each batch of first pages that arrived while the one before was on the wire, counted by answers, never by a clock, so neither class waits forever. |
