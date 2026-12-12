# Ids

A device has one id system, Convex's.

## Filed

A disclosed row is filed under its hosted id, and every id it holds lands as written, naming the row
filed under it or a missing row.

## Minted

A row this device inserts is filed under its minted id until the insert settles: `<table>|<36 hex>`,
16 bytes and a Fletcher-16 of the table's UTF-8 and them, so no other text or table's id reads as one;
a hosted id naming it lands meanwhile as the minted id, so indexes, filters and pages match. Its
table is not empty and holds no `|`, and the check is summed over the UTF-8 `TextEncoder` writes
(a lone surrogate as U+FFFD), its low sum in the low byte.

## Settled

The settlement answering the hosted id refiles the row in one transaction (document, index, order and
search entries, mapping, head, pending change, revisions, fields, accepted base), each held field with
its records under the name the hosted id gives it, so a write before the settlement and one after
are records of one field, keeps the minted id
as lineage, and rewrites the rows naming it, in a plain or a collaborative value, through their
`[Refs]` entries, never a scan: each such row changes for every read of it, its collaborative values
now rendering the hosted id by lineage. The replica's feed and snapshot install of each field the
settlement refiled take the hosted id as it lands, before the next answer settles, and the driver's
held state and its reads' wire references take it before the answer of the call that carried the
settlement is taken up, so a let-go, pin or answer of the field, a record of that same call refused,
replaced or left unrun among them, names where the store files it and never ends the driver. A
waiting frame's gate (`docs/spec/sync/peers.yaml`, Stamp) names each held field it waits on where
the store files it when the gate is read, under the hosted id once refiled, so the chunk read the
driver lands or refuses under that name opens it.

## Files

A stored file is minted alike (`_storage|…`) and refiled by the transaction completing its upload; a
file not yet held lands as an alias, its hosted id's mapping, which the file adopts on arrival.

## Queued

A queued push keeps its mutation's ids and bases, read through their lineage, so a settlement
rewrites no push and a keystroke records nothing; a held row it carries is read alike, naming the
field the settlement refiled, whose chunks the device asks under that name. A row's kept accepted base keeps the ids the
applied write it advanced to named (docs/spec/sync/pages.yaml, Rejected) and is read alike, so a rollback, a
page or a watch reading it names each row it names where the store files that row now.

## Reached

A write naming a minted id now filed under its hosted id stores the hosted id, and any call handed one
(`get`, `normalizeId`, a write, any argument) reaches it by lineage. A room's render is such a write
(docs/spec/sync/peers.yaml, Released): a frame keeps the ids its author's run wrote, so the row it
renders names each settled one by its hosted id and records each still minted in `[Refs]`, as a
batch's write does, and an index on the field finds the row by the id its reads hold.

## Renamed

A row a carried call inserts again under an id minted now (storage/outbox.md, Replay) keeps the id
its first run minted, which the application may hold from that run's answer, as reaching the id
minted now, unless the store already files a row under it or holds its pair: one entry keyed by the
earlier id, as a lineage pair's is (fields/lineage.yaml, Pair), each id a call is handed reaching
the row through every such rename and then as Reached says, and no other read of a pair taking it
for one. So a write naming the row by the id its insert answered before a reset lands on that row,
never on none (sync/reset.md, Ids: each row's `_id` stands).

## Reset

A pair this device holds keyed by a device id, its own insert's lineage or another replica's
(fields/lineage.yaml, Pair), and each rename (Renamed), is a fact a reset leaves true, since each
row's `_id` stands (sync/reset.md, Ids): before an emptying the outbox keeps each one
(storage/outbox.md, Kept) and the restore files it again, so an id the application holds from
before a reset reaches its row after it, online or offline, as before. Keeping costs one walk of
the partition's lineage entries and one kept item a pair; restoring, one write each way a pair, one
a rename. A store this build cannot read keeps none, as it keeps no row.

## Replayed

A replayed mutation's answer, kept as its worker's receipt, names each row under the id the store
files it under now: an insert's minted id answers as its hosted id once its settlement refiled the row.

## Staged

A `get` of an unmapped minted id reads the row filed under it, staged by the run or committed here.

## Unlanded

Another replica's minted id whose row has not landed reads `null`, the query waiting on that id
until the pull files the row or its pair is named (Unnamed). A hosted id whose table number the
device has not learned reads `null` alike, recording one key on that id, no scan, and the query
waits on it until a row is filed under it, whatever its table.

## Normalize

`normalizeId` answers a minted spelling of a replicated table as written, or as the id its row is
filed under, and one this device never minted as the `Behind` id the deployment answers (the hosted
spelling of its bytes; while the number is unlearned the spelling answers as written, and a query
reruns once it is learned), whether or not the row exists; a minted
spelling of `_storage` or `_scheduled_functions` only if this run minted it, else `null`; and a
hosted id unless its table number, or the table another number names, says another table. Existence
is never checked.

## Spelled

On the deployment a hosted id holds a `v.id` as Convex's schema judges one (convex-backend
`DeveloperDocumentId::decode` in `crates/value/src/id_v6.rs`, `Validator::Id` in
`crates/common/src/schemas/validator.rs`): its text decodes, in its one canonical spelling, to a
table number's varint, sixteen bytes and their Fletcher-16 footer, and the number is the table's.
A run learns a table's number from the first id `normalizeId` takes for it (`_storage` and
`_scheduled_functions` through `db.system`) and asks no other id of it once known, for on Convex
each call is an operation of its own. An id of another table, a malformed one, one of a table the
deployment does not hold and an older spelling only `normalizeId` still reads are refused.

## Decoded

An id is decoded once on entering the store (`value::RowId`); every lookup by id goes through
`store.id().resolve`.

## Dropped

An insert leaving the device unsettled drops its records; one never settled nor dropped keeps them
while the outbox holds its write.

## Resident

Fields a snapshot is installing stay resident between pages; a settlement drops only the settling
row's, which the deployment cannot install.

## Tables

The device keeps the number of each table a page or settlement carried a row of, so an id given
without its table finds it; a `v.id` of an unlearned table holds any hosted id, for the replay to
judge.

## Bound

A push's arguments, after-images and read rows are bound to hosted ids at dispatch.

## Behind

An unsettled row's id goes as minted only behind the record inserting it, in the same batch or a
later one, so a chain of writes each naming the row the last inserted goes as one batch; before the
function's argument validator runs, the deployment maps each minted argument id to the row a replay
inserted for it, an earlier batch-mate's included, and each other one to an id of its table naming
no row, so a write built on a refused insert reads it missing.

## Absent

An argument naming a hosted id the device holds no row of reads as missing; online, a refusal that
follows is the deployment's.

## Named

A feed answer and an opened snapshot carry, beside their bytes, the hosted id of each row their
values name under a lineage another replica minted (docs/spec/fields/lineage.yaml, Row): a feed the
ids its entries place, assign, add or mark, a snapshot every id its value holds, each kept where the
field's validator types `v.id` and looked up as a replay inserted it. A pair thus crosses once, with
what introduced its id, costing the entry's ids, never the field's. The device files each pair
before the entries or snapshot land, so a value renders the hosted id whether or not the device
holds the row; a lineage it minted names the row it holds under it, and one no replay inserted names
a missing row. Values hold lineage ids, so a value written before its rows settled resolves alike.
A pair is a fact that never changes, kept until its partition's generation ends: one per id the
device received in a row, an entry or a snapshot. The deployment looks pairs up only for a field whose
validator types `v.id`, so an open or a feed of any other reads no rendered value and no filing; a
feed's lookups are metered with its pages, which end where the transaction holds no more room, and
an open of a field that writes a rendered value, every kind but a text, finds it at the head's seq.

## Unnamed

A run's render, and the deployment's copy a watch reads back over the store, name each id in a
collaborative value alike: one another replica minted by the hosted id its pair names (Named). One
left as it is, no pair naming it yet, is recorded among what the query read, as a `get` that misses
it is, and a row stored naming it is recorded through its `[Refs]` entry, as an unsettled minted id
is (Settled); filing its pair, from a feed answer, a snapshot or a settlement (a page names no lineage),
rewrites in the same transaction exactly the rows recorded as naming it, each changing for every
read of it, and runs again exactly the queries that recorded it, whether they answered or are kept.
A read records one key per such id, a stored row one per id it names, and a pair raises one change:
no scan. A row's entries are reclaimed when it is deleted, found by one seek of its
`[RefsByHolder]` prefix, and a row filed under its hosted id takes with it those it still names; a
rewrite leaves them, and the pair that finds a row no longer naming the id renames nothing and
reruns nothing. An id only
a collaborative value names keeps its entry. A row's plain fields name their ids again as
`[RefsByHolder][identity][holder table][holder id][table][id]`; filing a row under its hosted id
moves its `[Refs]` and `[RefsByHolder]` entries in the transaction that moves its mapping, so no
store holds the row under one id and its references under the other.

## Cost

Localizing a row costs the references it holds, never a table's size.

## Held

A row the device wrote is held until it settles, then until every held page answered at or after
the deployment committed it (docs/spec/sync/pages.yaml, Applied), then only while a held query lists
it, so a settled row no held query lists leaves at once and a later run naming it reads it missing
(Missing); a row another device deletes before this device's pages list it still leaves.

## Kept

A delete never erases its row's hosted id: a mapping settled while the delete runs is kept, so a
later replay naming the row still binds.
