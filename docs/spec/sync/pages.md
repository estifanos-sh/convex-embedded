# Pages

How a device holds, updates and releases its queries' pages.

## Transport

The deployment runs a page through the query's generated transport (`embeddedTransport/<module>`),
the same handler with the reserved `embeddedTransport` argument, answering with the rows and reads
the run captured.

## Metadata

In a transport run `ctx.meta.getFunctionMetadata()` answers the query's own name and visibility, so
the query registers exactly what it declares.

## Nested

A replicated query a run calls runs through its own transport; one already on the stack is refused
`EMBEDDED_DEFINITION`.

## Watch

Each held page's watch (`embedded:pull` `watch`) answers whole the rows whose member hash differs
and the rows it no longer returns, or `split`.

## Landed

A watch's answer lands in the page's own write, so the page appears whole.

## ResultDigest

An answer carries a page's result part only when its digest, which covers no row body, differs from
the one the device last took up.

## Hash

A row's member hash covers its body, its fields' manifests (`fieldRef`, kind, `{seq, cap}` or lazy)
and its files; an answer carries manifests and files exactly with their row.

## Ack

Once the store holds an answer carrying a body, a dropped row or a part, the device sends
`embedded:page` `ack` with what changed, writing what the watch read.

## Owed

One `ack` names every page owed one, as Convex's limits allow: the first always, the rest next.

## Await

The device takes up no later answer of a page until its `ack` is answered and the watch ran again,
or an answer against older members could omit a row that changed back.

## Base

A page stands at a base its record keeps; the device holds it in the write that lands the page (one
past while an `ack` is owed), and re-runs a page answered at another.

## Steps

An `ack` moves a page on by one from its answer's base and changes nothing at another; an open
writes 0, and a re-run two past the page it replaces.

## Hold

`embedded:page` `hold` registers a read's pages as records no write reaches, so it reads no row a
writer writes.

## Members

The device rebuilds members from the answer; a row a re-run left out is held at the replaced page's
hash, the group refused as closed if that page moved off its base.

## Grant

Before the deployment has a key, a read answers each page closed and its `hold` makes the key.

## Signed

A group its grant does not sign is refused `EMBEDDED_INVALID_ARGUMENT`, writing nothing, and the
others are held.

## Withheld

A refused hold or group holds nothing of what was refused: its query reports it once and is asked
again only on a reconnect or a rebase.

## Keyed

An open read before the key opens again on the answer of the hold that made it; a second ungranted
open is withheld.

## Order

One page request is on the wire, and a query's first page goes ahead of the hold's own traffic
(later pages, re-runs, `ack`s, closes), waiting at most one hold round trip.

## Together

Every first page waiting goes in one `embedded:pull` `open` at one snapshot and one `embedded:page`
`hold`; the hold's opens and closes batch alike.

## Cut

A request is cut only at Convex's limits: a later open that crosses one goes first in the next, and
only a first open is refused `limitExceeded`.

## Alone

A refused open or group is refused alone, as Convex fails one query of many.

## Held

A query's pages leave the device only when the app drops it: a scope written this session names it
and a later one does not.

## Resubscribe

A page held at open stays held through the partial scopes the app writes while subscribing again.

## Closing

Closing the client drops no query and a closing watch keeps its retained result, so a query never
subscribed again keeps its rows until the partition resets.

## Release

A row stays while a held query lists it or the device's write to it is pending, and leaves only by
a release, never because a page dropped it.

## Applied

An applied write's rows are released once every held page has answered at or after its commit.

## Rejected

A refused write's rows are released at once, back at the deployment's last answer, and the write is
archived as a `rejected` revision.

## Quiet

A release runs only once every held page has landed and nothing is opening, closing or untaken.

## Swap

A released page stops on the deployment at once, but its rows leave the store only once every scope
entry holds a page again.

## Close

A close answered naming none of its pages is a protocol-integrity failure, reported at once.

## Newer

A stored row is replaced only by a version read at a later snapshot.

## Adopt

A page member with no id mapping on the device is a row to adopt, never a desync.

## CatchUp

A held page not watched (offline, reopened) is caught up by its watch once watched again, and its
fields by their feeds from the stored seq, or a snapshot.

## Cost

A re-run costs what the page returns, within a log factor, and an `ack` what the answers changed: a
change costs its page two runs, and K changes send K bodies, never K².
