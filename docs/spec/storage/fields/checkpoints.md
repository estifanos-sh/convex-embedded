# Checkpoints

The device's one lineage per collaborative field (`crates/storage/src/fields`).

## Lineage

A lineage is the canonical version (the feed's shared tree with the replica's unexpired overrides and
marks, verified per answer page by expected ids, then root) and the pending records folded on as the
overlay (storage/fields/overlay.md).

## Stored

Every kind is stored as a checkpoint of its canonical version (pages and tops under the field's
generation, `paged.rs`) and the steps past it (`[FieldSteps]`, `fields/steps.rs`), which an open
replays.

## Step

A step is an answer page's entries as they changed the canonical version (others' ops by id, an own
record or Head with its placing and mint) and the pin its expiry and purge ran at.

## Weight

A checkpoint is written once the steps since weigh what the last wrote, so an answer stores what it
changed, and an open replays at most one checkpoint's weight.

## Install

A snapshot installs page by page under the next generation and swaps in once its root checks: pending
records the open holds leave, the rest fold on as authored at their floors; a switch or reclaim writes
a checkpoint.

## AfterImage

A pending after-image renders only for an archive, from its version's checkpoint and steps, one replay
per version; those stay while a record names them.

## Pinned

Before a step a lazy after-image cannot cross (a record leaving, a reclaim renaming ids, a snapshot),
every unresolved pending record keeps the after-image shown, or none (its fold gone), so no record
names a reclaimed checkpoint.
