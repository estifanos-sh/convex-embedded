# Merge

Model A: how the deployment's run of a device's record decides what it writes
(`component/sequenced/compile.ts`).

## Record

A record carries its counter, first clock and `since` (its replica's oldest record unresolved when
authored), and per field its `fieldRef`, base seq S and edits; its batch runs its mutation once, which
decides it.

## Resolved

Edits are in resolved-identity form (`v2/ops.rs`, `v2/ops.ts`) on their authoring view: an insert names
its left origin and mints its ids; a list or tree placement names its left origin by placement key, a
move minting its key in the same walk; a delete, mark or retraction is a framed range, two end ids
however fragmented between.

## Rooted

An id names one place on every state, so a record carries no view root and equal bytes on another `B`
are the same write.

## Reads

The run reads a field at the seq the device read it: the record's `B` if written, the push's if only
read, the head if unnamed; plain reads answer the deployment's state.

## Frame

A text's `B` carries a sealed frame (`frame.ts`): version, fold space (its fold cursor's, or none),
order top, the order pages `B` changed or read there, overrides, own-delete marks and aliases; the
compile reads other order pages by key, unframed ids through `ids` at the version.

## Merged

When the run's compile of every written field against its `B`, under the record's writer and clock,
equals the record's edits byte for byte and the run writes no other field, the edits become canonical
as authored on the writer's branch, merged with every entry since S.

## Foreign

A record that stood on a state the deployment lacks (an own record Head'ed, one dropped as doomed)
resolves to other ids and Heads.

## Keyed

Keyed edits (an assignment, a member, a count difference, a cell) mean the same on any `B`, so those
kinds merge across bases.

## Head

Otherwise the run's writes stand: each field's compile, minted under the record's Head writer (`0x02
‖ H(author, lp("head") ‖ lp(writer) ‖ u64be(counter))`) from clock 0, never renamed, is placed on
the writer's branch as that writer's own, an entry carrying `headOf` (writer, counter), one per
written field (empty where `B` stands), and the device archives what it showed as a `rejected`
revision once the entry lands.

## None

A run writing nothing new is `none`: its plain writes apply, archived the same way.

## Refused

A throwing handler settles `rejected`, a run past a Convex limit or record bound
`EMBEDDED_INADMISSIBLE` `limitExceeded`: either writes only the receipt, spends the record's counter
(its writer's admission row `readyThrough` moves to it, so later records are admitted), and is
archived.

## Unplaceable

A record whose placement alone crosses a Convex limit at the head, or whose batch of one fails
(fields/sequencer.md, Alone), is placed whole as a Head writing nothing (`place.ts`,
`composite.ts`): its plain writes stand, its version archived, and its counter stays spent from its
admission.

## Failure

That entry carries the failure (`Failure`, both ports): `EMBEDDED_REJECTED` with the thrown
`ConvexError` data or none, or `EMBEDDED_INADMISSIBLE` `limitExceeded` past a limit; data past
Convex's document size in the log page is refused `limitExceeded` without it, so no data keeps a
record queued.
