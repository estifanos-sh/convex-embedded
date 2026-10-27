# Drops

Collection inside a text, list or tree, a causal event (`drops.ts`, `sequence/v2/collect.ts`).

## Expire

A batch moving the floor expires every writer's overrides, marks and own runs (`Order::own`,
fields/conflicts.md, Descent, Expiry) at or below it.

## Drop

A tombstone whose delete and `named` watermark the floor passed is dropped by a deployment-writer
entry, out of every view from its ordinal on every replica, as many runs as the log page holds, the
rest later.

## Ordinal

A drop carries the ordinal of the commit it rides with, applied after that commit's records, so a
replica holding an ordinal holds every entry at it.

## Named

In a text no queued record may name the tombstone (`queueNames`: an insert's left origin, a range's
ends, rows beside the queue row and gone with it); in a list or tree its delete or retraction stands
at or below the queue's oldest `needs`.

## Passed

A record standing past a drop reads the run absent.

## Purge

A dropped run's bytes are purged once the floor reaches its drop's ordinal and passes its `named`
watermark (the newest seq a placement made it readable at, as origin or as a tombstone in an insertion
gap), and, at a text's head, once its drop is at or below the lowest standing override's floor, unless
an override carries or names it.

## Reparent

A purged run's items take its place under its parent; no origin naming it is rewritten.

## DroppedAt

A head keeps the least seq a run stands dropped at (`heads.droppedAt`), set by drops and recomputed by
each finished purge walk; a batch whose floor is below it walks for no purge.

## Rewalk

A floor that moves again walks the tombstones again, the order's summaries skipping what is not due; a
position cannot stand in, since inserts shift it.

## Device

A device applies drops from its feed and purges on its own events once no own pending record stands
below; which side purges when changes no result.
