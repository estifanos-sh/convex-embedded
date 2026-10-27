# Base

`B`, the field as the mutation found it, read or not, which its write is diffed against: a blind
`patch` compiles against the same `B` as a read-then-write.

## Device

On the device `B` is the overlay: canonical(S) with the replica's pending records folded on in counter
order (storage/fields/overlay.md).

## Text

On the deployment a text's `B` is `C_w(S) ⊕ fold(O)` (`branch.ts`, `base.ts`): `C_w(S)` the newest
version at or below S plus its batch's entries through S (the writer's own as placed, others applied)
under the writer's overrides; `O` the writer's records since `since` that canonical(S) lacks, folded
once each in counter order at its own floor: merged as authored, Head'ed as its Head entry (queued or
placed), `none` or rejected not at all.

## Flat

Nothing recurses: no record is replayed at its own base.

## Raised

`B` stands at least on the newest base of what it folds (`folds.ts`): an earlier record that read a
field at a later seq (unheld, at the head) raises the later record's `B` to it.

## Floored

A base the floor passed (authored before its pin landed or after release) stands on the floor's
version and folds what that lacks.

## Composite

Another kind's `B` is the same law on its v2 `Field` (`composite.ts`, `kinds.ts`): the version read
whole, the log through S stepped on, `O` folded.

## Sealed

`B` reaches the compile sealed by the deployment's secret, exactly as the handler read it: a text's
folded view, another kind's frame of the pages its folds changed, and the rendered value.

## Once

A mutation writing a field repeatedly authors one record, from `B` to the last value, and reads its
writes; one leaving `B` equal authors nothing.

## Manifest

A manifest-only field has no `B` on the device: online the deployment runs the call, offline it is
`EMBEDDED_FIELD_PENDING` (fields/disclosure.md, Manifest).

## Landing

A disclosed field not yet landed is waited for while the deployment is reachable, `EMBEDDED_FIELD_PENDING`
offline.

## Replace

A `replace` must name every collaborative field (`EMBEDDED_INVALID_ARGUMENT`).

## Seeded

An insert starts each named field empty at seq 0 under the row's lineage, its value the first write,
placed in the starting transaction (`sequencer.write` hosted, `Batch.start` in a push), so no
committed write stands unplaced at 0; a write finding no head starts its field the same way.

## Batched

A batch names the replica's pending records once (a record's are those and the batch's records
before it); each `B` folds only the batch-mates since the record
before it read the field.
