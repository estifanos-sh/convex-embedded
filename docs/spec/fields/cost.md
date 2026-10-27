# Cost

What a write of a collaborative field costs.

## Linear

The compile scans base and value once, and engine work (ops, ids, bytes) is bounded by what changed: a
keystroke in a large plain text is one scan and one hunk.

## Immutable

A text's `B` reads only documents no batch writes: one `versions` row; its view pages (and mark view
pages) whole, a level at a time; its order lazily (`Descent`), each resolved position costing its path,
by key or through `ids`; at most one log page; and `O` from its `records` rows or the fold cursor.

## Reserve

A push reserves each record's reads before running it (`Tops.reserve`): the version's view pages plus
`(commands + 1) × (h + LEVELS)`, `h` the order's height and `LEVELS` the `ids` levels; another kind's,
the version's pages.

## Cursor

A call its meter cut hands its fold on as the writer's fold cursor (`folds`, `sequencer.fold`), a root
over the pages it changed in the writer's own space, so a drain folds each record once.

## Partial

Another kind opens in part (`Field.lazy`, `Reach`, `Composite.read`): view pages a level at a time,
orders only where steps reach.

## Packed

Small containers pack into its directory's rows (storage/component/trees.md, Inline), so it costs about its stored
bytes over the page budget in documents.
