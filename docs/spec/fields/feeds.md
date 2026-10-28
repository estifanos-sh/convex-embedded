# Feeds

How pages disclose collaborative fields and the device follows them.

## References

A result holds a collaborative value by reference (place, field, seq S), never its bytes; the device
reads it at exactly S without pending records, loading until the field reaches S.

## Batch

A page reads its fields' heads, and the lineage id of a row a replica inserted offline, in one call
per read batch: reads made while a call is in flight (`Promise.all` over `ctx.db.get`) go together in
the next, which that call's answer sends, never a wait for more.

## Stream

A stream (`for await`) costs a call a row and reads none ahead, as Convex's read set covers only
yielded rows.

## Moves

These reads are the run's, so its watch reruns when a field it read moves or another field of its
rows starts.

## Disclose

A page discloses exactly, for each row it carries, its lineage and each field's kind and `fieldRef`
with `{seq, cap}`, or a lazy manifest for a field no run read; opening a page reads its rows and their
membership whatever their fields hold.

## Feed

A device follows each disclosed field through its feed (`embedded:pull` `feed`): entries past its
seq, a page at a time, under the newest capability it holds, each answer handing the next.

## CapabilityRefused

A feed or snapshot read under no capability, another caller's or field's, one below the log's floor,
or of a collected field is refused `EMBEDDED_INVALID_ARGUMENT` (`capabilityMissing`,
`capabilityForeign`, `capabilityStale`).

## Unrevoked

The device reports such a refusal, keeps the snapshot owed until a page discloses the field under
another capability, and stays online, the deployment being reachable; any other feed or snapshot
failure is the session's.

## Snapshot

A field installs a snapshot when its feed cannot continue its seq: never held, collected past it,
held at 0 under a later disclosure, or with no entry past it under a later capability.

## Install

`embedded:push` `open` pins the head's version under a hold (its seq, root and tops, and which of
the device's pending records it already holds) and answers its first page, `embedded:pull`
`snapshot` pages it, each answer reading only the pages it returns and the path above the first,
never the tree again, and `close` releases it; an order page carries only the opener's own writers'
overrides and marks. Each page is `key ‖ page` in the engine's page codec: a text's order, view and
mark view pages, another kind's directory pages and the pages of each container with rows of its
own, the rest travelling in its directory's entries (`Kinds.snapshot`).

## LetGo

A field let go while its snapshot installs (no held page discloses it, no record of the device is
pending in it) stages none of its pages: the install closes its hold and ends, the field a manifest
the device holds nothing of, installed again only once a page discloses it.

## Many

Fields owing snapshots install at once, each apart, each step of every install in one request as
Convex's argument limits allow and each field answered or refused in it apart, so many fields cost one
install's round trips and one function per step.

## Installed

The field answers from the snapshot once its last page is staged, before the close answers, then
follows its feed from the hold's seq.

## HeldFields

A field is held, and followed, exactly while a held page discloses it or a device record is pending
in it; then it leaves as a manifest, keeping its refused writes' after-images.

## Durable

Each disclosure is stored with its row in the page's write, a write changing it only for the rows
it carries or lets go of, so a crash before the `ack` loses none
and a reopened or moved store follows every disclosed field again and releases the rest.

## Arrives

A field a disclosure leaves the device reading at once (seq 0, or one it holds page-less) names its
row changed in the turn that holds it, as an installed snapshot and a feed that moves it do, so a
run that read it as a manifest runs again: a page that discloses a field ends in its arrival or,
offline, its refusal (fields/disclosure.md, Manifest), never in a wait.

## Taken

A disclosure is held only once its page's rows land, and a feed answer is taken up only once its
entries are applied in one transaction; an answer that does not continue the held seq installs a
snapshot, and the feed follows on from the seq it installed.
