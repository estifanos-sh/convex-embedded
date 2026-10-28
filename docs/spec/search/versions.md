# Versions

The deployment keeps a searched collaborative text as versions: its text changes only by placements
and its filters only by application writes, so one document per row would make each source conflict
with the other.

## Table

For each table a `searchIndex` names a collaborative text of, the bundler adds `embeddedSearch_<table>`
of versions `{ row, ts, <text field>, <filter fields> }`, written whole, never patched, each such index
declared again on it (storage/component/searched.md, Declared); `ts` is the commit timestamp (`v.commitTs()`).

## Mark

Each version has a mark (`searchMarks`, by field and `ts`): `snap`, its writer's snapshot
(`getSnapshotTs()`), and the version's id. Rules read marks, never another version's text.

## Exported

`convex/embedded.ts` exports from `defineEmbedded` `embedded:version`, which writes one, and
`embedded:retire`, which deletes, reached by handle (`search/handles.md`).

## Author

A placement moving the text (a batch, a hosted write's, a push's starting the field) writes a
version of the text and the filters its transaction reads (`Search.place`), only while the row
exists: one finding the row gone writes none and settles nothing.

## Filter

A replicated run, hosted or a record, changing a filter of a row whose text has a head writes a
version of the head and filters (`sequencer.version`), unless a placement in the transaction did, and
owes a settlement (`searchDuties`), its `retire` job.

## Gaps

No gap `(snap, ts)` holds a mark, so versions form a chain whose held sets only grow (`search-hosted`
check, `bench/runner/machine.ts`, `gaps`).

## Validated

Every writer reads head and row, validated: a batch (`Batch.place`) or starting push (`Batch.start`)
reads (`Writes.row`) and patches (`Place.persist`) the head and reads the row (`embedded:version`'s
`get`); a hosted placement (`Batch.hosted`) likewise; a filter write reads the heads (`Fields.named`,
`Hosted.read`) and the row it wrote.

## Conflicts

Of two writers inside each other's window the later conflicts and reruns over the earlier's mark: a
placement inside a filter write's on the head, the reverse on the row, two placements on the head,
two filter writes on the row. No other conflict is added (fields/hosted.yaml, Concurrency), and no
writer writes the app row.

## One

At most one version, mark and settlement per field a transaction, a push's records sharing one: a
writer first looks for a mark at `db.vars.commitTs` (the greatest int64 until commit,
docs/spec/mutations/commit/timestamps.yaml, Written).

## Replace

A later write in the transaction rewrites that version (`replace`), mark and settlement standing; a
row delete deletes all three and owes `gone`, unless an author wrote the version.

## Settle

A version settles once, an author's in its transaction, a filter write's by `retire`, deleting the
version nearest below; `gone` deletes the one nearest below the delete unless the transaction's
placement settled it.

## Successor

A version's one deleter is its successor, taking its mark too, so settlements delete disjoint
documents, read marks below their snapshot and conflict with nothing; no mark's presence decides
another's standing, and no floor or sweep keeps marks.

## Below

A walk below a point passes no deleted mark but its own settlement's; a `retire` finding its mark
gone settles the version below its own. A deleted row's marks go with its fields (`Detached`).

## Stale

A stale view may read an older snapshot (`meta.ts`, `getSnapshotTs`), so `retire` on one ends
unsettled, to be adopted, and a writer's optional work there (a hosted mark's deletion, adoption) is
skipped.

## Adoption

A `retire` ended unsettled (failed, cancelled, stale) never reruns; the row's next filter write
adopts it.

## Collect

A deleted row's pass (`Search.collect`) begins once its `retire` ended, waits for any settlement job
still able to run, woken by that job's end, adopts the ended ones, then deletes every version and
mark the field's marks name before its first slice deletes the head. Adopters serialize on the head
or the pass's marker.

## Rest

At rest each live row whose text has a head holds one version equal to its rendered head and filters;
a deleted row holds none and nothing is owed.
