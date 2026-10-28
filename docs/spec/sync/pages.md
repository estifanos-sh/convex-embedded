# Pages

How a device holds, updates and releases its queries' pages.

## Transport

The deployment runs a page through the query's generated internal transport, never the query itself
(`_embedded/transport/<module>`), the same handler with the reserved `embeddedTransport` argument (its
installation, the stack of queries the run is nested in, and the page's boundary, measure, built
fields and watch), answering with the rows and reads the run captured, or the run's refusal.

## Metadata

In a transport run `ctx.meta.getFunctionMetadata()` answers the query's own name and visibility, so
the query registers exactly the arguments and return value it declares, its static type is the
handler's, and a call of it runs the handler under the same projection and answers only its result.

## Nested

A replicated query a run calls runs through its own transport, joining its rows and reads to the
caller's; one already on the stack is refused
`EMBEDDED_DEFINITION`.

## Watch

Each held page's watch (`embedded:pull` `watch`) answers whole the rows whose member hash differs
and the rows it no longer returns, or `split`.

## Span

A page's span (`embedded:pull` `span`) is keyed by its query, arguments, cursor, boundary, pinned
end, order, bounds and built fields (and, before its end is pinned, the rows it counts and the row
it counts to), the runtime and the epoch, never by a replica, and answers the
page's members as packed 8-byte fingerprints in the page's order (each the `member` digest of the
row's table, id and member hash), its result part's digest, its continue cursor, the read it paged
and the fields it built; or `split`, or its refusal. It reads the caller's identity only where the
handler does or a field it renders mints a capability, so one run answers every caller Convex
would answer alike.

## Rows

A page's rows (`embedded:pull` `rows`) runs its span again and answers what the span answers and,
whole, each row the run returns whose fingerprint was asked, with its manifests and files, and the
result part when its digest is not the one named, so it discloses only rows the page returns.

## Whole

An open or a re-run reads the page whole, its part included, and names every member.

## Landed

A watch's answer lands in the page's own write, reading only the rows the answer names, so the page
appears whole.

## Unchanged

A watch's answer made against the base the store holds its page at that carries no row, drops none
and leaves its part standing writes nothing: the page has answered at the transition that carried
it, so a reopened store's first run costs the pages that changed while it was closed, never every
page it holds.

## ResultDigest

An answer carries a page's result part only when its digest, which covers no row body, differs from
the one the device last took up, so rows changed in place cost those rows, never the result; an
answer that leaves its part standing writes none, and the members its write lets go of leave with
it. A part whose skeleton changes (a row added, dropped or moved, a collaborative value's seq, or
what the handler returns around its rows) goes whole.

## Hash

A row's member hash covers its body, its fields' manifests (`fieldRef`, kind, `{seq, cap}` or lazy)
and its files; an answer carries manifests and files exactly with their row, each file named once,
whole, or `null` once the deployment holds none.

## Ack

Once the store holds an answer carrying a body, a dropped row or a part, the device sends
`embedded:page` `ack` with what changed (each row carried with its member hash, each row no longer
returned, the digest of the part carried), writing what the watch read.

## Owed

One `ack` names every page owed one, as Convex's argument limits allow; the deployment applies them
in order while its transaction holds back the largest one's spend, the first always, answers how
many it applied, and the device sends the rest next, so a reconnected store whose pages all answered
is acknowledged in one round trip.

## Buckets

The deployment keeps a page's members in buckets of about `PAGE_ROWS` by a hash of each row's table
and id, so an `ack` rewrites the buckets of the rows it names and the page record's base, never the
other members.

## Await

The device takes up no later answer of a page until its `ack` is answered and the watch ran again,
or an answer against older members could omit a row that changed back.

## Base

A page stands at a base its record keeps; the device holds it in the write that lands the page (one
past while an `ack` is owed; a page whose part another page's write lands holds none in its own,
that write writing it), and re-runs a page answered at another before applying anything, at a cost
of a number on each record, never a walk of the members. Every answer names its base.

## Rerun

A re-run names the base the device holds each page at, and leaves out the bodies of rows whose hash
the page's members hold only when that is the deployment's base; at another, every body goes.

## Steps

An `ack` moves a page on by one from its answer's base and changes nothing at another; an open
writes 0, and a re-run two past the page it replaces.

## Hold

`embedded:page` `hold` registers a read's pages as records no write reaches, so it reads no row a
writer writes.

## Members

The device rebuilds members from the answer, so each member's id and hash goes down once, in the
answer, and up once, in the `hold`; a row a re-run left out is held at the replaced page's hash, the
group refused as closed if that page moved off its base.

## Grant

Before the deployment has a key, a read answers each page closed and its `hold` makes the key.

## Signed

A group its grant does not sign (members the device did not rebuild from the answer) is refused
`EMBEDDED_INVALID_ARGUMENT`, writing nothing, and the others are held, each group carrying its own
grant.

## Withheld

A refused hold or group holds nothing of what was refused: its query reports it once and is asked
again only on a reconnect or a rebase, a re-run's pages dropped and read whole as an open.

## Keyed

An open read before the key opens again on the answer of the hold that made it; a second ungranted
open is withheld.

## Order

One page request is on the wire, and a query's first page goes ahead of the hold's own traffic
(later pages, re-runs, `ack`s, closes, a retired replica's removal), waiting at most one hold round
trip: a scope write is taken up once no request is on the wire, and an entry it adds goes once a
hold round trip has answered since it arrived, counted by answers, or at once when the hold has
nothing to send; the hold sends one request for each batch of first pages that arrived while the one
before was on the wire, so neither waits forever.

## Together

Every first page waiting goes in one `embedded:pull` `open` at one snapshot, read in the order
named, one registration group each, and one `embedded:page` `hold`; the hold's opens and closes
batch alike.

## Cut

A request is cut only at Convex's limits: the deployment reads opens while its transaction holds back
the largest one's spend, the first always, and stops after one that spent a search's one `paginate`;
a later open that crosses a limit goes first in the next request, never on a clock, and only a first
open is refused `limitExceeded`.

## Alone

A refused open or group is refused alone, as Convex fails one query of many.

## Held

A query's pages leave the device only when the app drops it: a scope written this session names it
and a later one does not.

## Resubscribe

A page held at open stays held through the partial scopes the app writes while subscribing again.

## Closing

Closing the client drops no query and a closing watch keeps its retained result, which goes only with
its query's last page once a scope write dropped the query, so a query never subscribed again keeps its
rows until the partition resets.

## Release

A row stays while a held query lists it or the device's write to it is pending, and leaves only by
a release, never because a page dropped it.

## Applied

An applied write's rows are released once every held page has answered at or after its commit, at the
deployment time the run committed at.

## Fielded

A write that touched only collaborative fields, which no answer carries, releases its row the same
way, the row taking the deployment's last answer if one landed while it was pending.

## Answered

A page whose watch's latest answer the device has taken up answers at every later transition, since
Convex sends a result only when it changes.

## Rejected

A refused write is archived as a `rejected` revision, and its rows, nothing committed, go back at
once to the deployment's last answer, a row only the device inserted leaving the device; each is
released at the next release (Quiet) unless a held query lists it then. A row a later local write
stands on stays pending under that write, the refused write kept only in its archived after-image
(`remote_settle_rejected_dirty`, `crates/storage/src/store/remote.rs`).

## Quiet

A release runs only once every held page has landed and nothing is opening, closing or untaken.

## Swap

A released page stops on the deployment at once, but its rows leave the store only once every scope
entry holds a page again, the release staged after the writes of the pages the same scope write
opened, so a query swapped for another never takes a row from under the page that discloses it next.

## Close

A close answered naming none of its pages is a protocol-integrity failure, reported at once.

## Newer

A stored row is replaced only by a version read at a later snapshot: a page's rows carry the snapshot
they were read at, never one the turn reached afterwards, so an older page staged after a settlement
never overwrites the settled row.

## Adopt

A page member with no id mapping on the device is a row to adopt, never a desync: the device
lands the row the page carries under a mapping again.

## CatchUp

A held page not watched (offline, reopened) is caught up by its watch once watched again, and its
fields by their feeds from the stored seq, or a snapshot.

## Cost

A re-run costs what the page returns, within a log factor, and an `ack` what the answers changed: a
change costs its page two runs, and K changes send K bodies, never K².
