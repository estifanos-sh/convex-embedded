# Floor

The versions a field keeps, and collection below its floor.

## Version

Each batch writes its field's version once: changed pages as new rows of their positions at its seq,
one `versions` row, one log page, the head row, a `placements` row per record, and a retirement entry
per 8,192 rows naming the page (and text `ids`) rows it replaced.

## Append

Nothing written changes again, so a push reads its `B` from documents a batch only adds to past its
head.

## Places

A text's batch places on its order and view (`place.ts`), another kind's on its whole v2 `Field`
(`composite.ts`, `Kinds.write`), a hosted write the same in its own transaction.

## Stands

The floor stands on the newest version at or below the lowest of the field's pins, open snapshots,
queued records' `needs` (the oldest seq a placement reads) and head, and never moves down.

## Settle

Moving it deletes the versions below as the meter allows (`Retention.settle`), the floor on the oldest
left; a `B` below it reads the floor's state, and every seq from the floor up is built.

## Pass

The floor (`floors`) is written only by a batch and the floor pass (`sequencer.floor`), which runs on
an event that may move it without a batch (a pin released, a hold closed, a hosted write) and writes
nothing while a record is queued, so no hosted write or push meets it.

## Below

A batch reads the queue only below where pins and holds let its floor go, so a pinned replica's push
meets no floor read.

## Sweep

Collection below the floor runs in metered slices (`sequencer.collect`, `sweeps.ts`), one sweep per
field: a floor move starts one unless its `sweeps` row (from its scheduling through its last slice)
stands, and the last slice carries on below a floor moved since.

## Slice

A slice reads no head, pin or queue: the rows retirement entries at or below the floor's version name,
those entries, older versions, log pages and `placements` through it, replaced fold cursors' spaces
(`foldSpaces`, with pages), and fold cursors below it.

## Retained

No version from the one that replaced a row reads it, so collection never takes a row a kept version
reads.
