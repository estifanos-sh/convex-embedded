# Lineage

A row's lineage id is the id the replica that inserted it offline minted, else its hosted id.

## FieldRef

A field is named for life by `H(field-lineage-key, 0x00 ‖ lp(lp(table) ‖ lp(lineage) ‖ lp(field)))`,
with no aliases (a reclaim's writer aliases live in its state); an inserting replica names its row's
fields in the inserting commit, any other only as a page discloses it.

## Row

An id in a collaborative value (a `v.id` in a cell, list, set, nested object or node's `children`)
is written into the record's bytes as its row's lineage id, and bytes never change.

## Carried

A replay carries each insert's minted id, recorded beside the hosted row and disclosed by every pull.

## Rendered

Each side renders through its own ids: the deployment maps lineage ids to hosted before a handler
reads and back before it compiles or authors, so a replay's compile matches the device's bytes.

## Pair

For a pulled row whose lineage another replica minted, the device keeps the pair, one entry each
way, rendering the lineage as the hosted id and authoring it back; a lineage this device minted names
the row it holds under it.

## Uninserted

A lineage no replay has inserted stays as it is in the deployment's render, never refused: the replay
inserting it runs first.
