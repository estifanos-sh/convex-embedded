# Ids

A device has one id system, Convex's.

## First

Every store files a row under its lineage, the id the replica that inserted it minted, else its
hosted id (docs/spec/fields/lineage.yaml), and reads its `_id` as that id for the store's life, so
no device's `_id` for a row ever changes and every device reads one `_id` for it, whatever brought
the row and in whatever order (`lean/Embedded/First.lean`, `run_stable`, `agree`;
`inserted_lineage`, `landed_lineage`, `placed_lineage`). A row carries its lineage, and the lineage
of each row its plain `v.id` fields name, beside its fields (docs/spec/fields/lineage.yaml,
Inline), so a page lands it under its lineage and names each reference by the lineage beside it,
and a room frame names rows by lineage alike: no row is held twice, and no pair is waited for to
agree on one (a store filing each row under the first id it met it by filed one row under two ids
across stores, `first_disagrees`; a refile at the insert's settlement changed the inserting
device's, `refiled_changes`). A row a page lands stating a lineage under which the store holds a row
of another hosted id is filed under its own hosted id, so neither takes the other's mapping. A
landed row's hosted id is its id mapping, filed by the landing in its own commit, and an own
insert's by its settlement (Settled); either id reaches the row from anywhere (Reached,
`paired_reaches`), and a deployment's wire names the row by its hosted id: a push binds its ids at
dispatch (Bound). A held field's chunks name each row as the write that placed it did
(docs/spec/fields/lineage.yaml, Held), so its view may name a row this store files under its lineage
by the hosted one; the store spells the view as it files each row where the view becomes the row's
document or a read's value, and judges whether the document shows the view in that spelling, so the
field's document and every read of it name the row as the page of its rows does.
Storage keys a row by a hosted id other than its lineage only in its mapping, the lineage pair, the
indexes of protocol state that storage/layout.md spells with one and a reference no mapping names
yet, none of them a second name for it.

## Minted

A row this device inserts is filed under its minted id for the store's life (First): `<table>|<36 hex>`,
16 bytes and a Fletcher-16 of the table's UTF-8 and them, so no other text or table's id reads as one;
a hosted id naming it lands as the minted id, so indexes, filters and pages match. Its
table is not empty and holds no `|`, and the check is summed over the UTF-8 `TextEncoder` writes
(a lone surrogate as U+FFFD), its low sum in the low byte.

## Settled

The settlement answering the hosted id files the pair, the row's id mapping from its minted id to
its hosted one, and writes nothing else of the row's for the id (First): the row keeps its document,
index, order and search entries, head, pending change, revisions, fields and accepted base under its
minted id. No row naming it by its minted id changes; one naming it by its hosted id is rewritten to
the minted one (Unnamed). It still adopts the deployment's row, its `_creationTime` with it
(docs/spec/mutations/commit/timestamps.yaml, Creation). The row's held fields keep their names, and
the driver names them on the wire by the hosted id the row maps to (docs/spec/fields/lineage.yaml,
FieldRef), as it names any row a page landed under its lineage (First). A pair filed for another
replica's minted id, its row placed here by a room frame before its hosted row landed
(docs/spec/sync/peers.yaml, Placed), is placed, never this store's own, and stays so as the row
lands, so only an own insert's pair names a row this store inserted (docs/spec/fields/log.yaml,
Newborn).

## Files

A stored file is minted alike (`_storage|…`) and keeps its minted id until the transaction completing
its upload refiles it under the hosted id, keeps the minted one as lineage, and rewrites the rows
naming it at any depth; reads answer either id and the deployment sees only its own. A file not yet
held lands as an alias, its hosted id's mapping, which the file adopts on arrival.

## Queued

A queued push keeps its mutation's ids and bases as the store files each row, by its lineage
(First), so a settlement or a pair rewrites no push and a keystroke records nothing; each id goes on
the wire as its hosted id (Bound). A row's kept accepted base keeps the ids the applied write it advanced to
named (docs/spec/sync/pages.yaml, Rejected) and is read alike, so a rollback, a page or a watch
reading it names each row it names where the store files that row.

## Reached

A write stores each id as the lineage of the row it names, which is the id the store files that row
under (First): a hosted id whose row's mapping the store holds as that row's lineage, every other id
as written. Any call handed either id of a row (`get`, `normalizeId`, a write, any argument)
reaches it, through the row's id mapping or its lineage. A room's render is such a write
(docs/spec/sync/peers.yaml, Released): a frame names each row, and each row its values name, by its
lineage, under its author's signature (sync/peers.yaml, Signed), so the row it renders names each
by the id every member files it under, and an index on the field finds the row by the id its reads
hold. A hosted id that reaches the device out of band, from a hosted answer or an argument, whose
row the store holds under no mapping, is kept as written and reaches the row once a landing files
its mapping (Unnamed).

## Reset

A pair this device holds, its own insert's (Settled) or another replica's lineage
(fields/lineage.yaml, Pair), is a fact a reset leaves true, since each row's `_id` stands (sync/reset.md, Ids): before an emptying the outbox keeps each one
(storage/outbox.md, Kept), an own insert's as its hosted id and then its minted one, and the
restore files it again, an own insert's as the row's id mapping, so a page landing the row after
the reset lands it under the id its device minted (First), and an id the application holds from
before a reset reaches its row after it, online or offline, as before. Keeping costs one walk of
the partition's lineage entries and of its mappings under minted ids, and one kept item a pair;
restoring, one write each way a pair. A store this build cannot read keeps none, its
lineage unreadable, and reads hosted ids afterward.

## Replayed

A replayed mutation's answer, kept as its worker's receipt, names each row under the id the store
files it under: an insert's minted id answers as itself for the store's life (First).

## Unlanded

Another replica's minted id whose row has not landed reads `null`, the query waiting on that id
until a page or a frame files the row under it. A hosted id no mapping names is a row the device
does not hold: a query reading it records one key on that id, no scan, and answers the deployment's
copy, refused `EMBEDDED_UNHELD` offline when it has none (docs/spec/queries/watches.yaml, Named),
until a row is filed whose mapping names it, whatever its table; a mutation reading it runs
nothing on the device (docs/spec/mutations/online.yaml, Unheld).

## Normalize

`normalizeId` answers a minted spelling of a replicated table as written, or as the id its row is
filed under, whether or not the row exists, for a minted spelling is a lineage every store files its
row under (First); a minted spelling of `_storage` or `_scheduled_functions` only if this run
minted it, else `null`; and a hosted id, as the id its row is filed under (First), unless its table
number, or the table another number names, says another table. Existence is never checked. An id
asked of a table the run may not reach is refused as a read of it is
(docs/spec/mutations/replay.yaml, Deployment; docs/spec/runtime/dispatch.yaml, Reached).

## Spelled

On the deployment a hosted id holds a `v.id` as Convex's schema judges one (convex-backend
`DeveloperDocumentId::decode` in `crates/value/src/id_v6.rs`, `Validator::Id` in
`crates/common/src/schemas/validator.rs`): its text decodes, in its one canonical spelling, to a
table number's varint, sixteen bytes and their Fletcher-16 footer, and the number is the table's.
A run learns a table's number from the first id `normalizeId` takes for it (`_storage` and
`_scheduled_functions` through `db.system`), or, holding none, from the one it answers for sixteen
bytes in the spelling that carried no number, `null` where the deployment lacks the table, and asks
no other id of it once known, for on Convex each call is an operation of its own. An id of another table, a malformed one, one of a table the
deployment does not hold and an older spelling only `normalizeId` still reads are refused.

## Decoded

An id is decoded once on entering the store (`value::RowId`); every lookup by id goes through
`store.ids().resolve`.

## Tables

The device keeps the number of each table a page or settlement carried a row of, so an id given
without its table finds it; a `v.id` of an unlearned table holds any hosted id, for the replay to
judge.

## Bound

A push's arguments, after-images and read rows are bound to hosted ids at dispatch.

## Behind

A push's call names each row of an answered insert by its hosted id (docs/spec/sync/push.yaml,
Chained), so before the function's argument validator runs, the deployment maps each minted id left
in the arguments of a record or a forwarded call (docs/spec/sync/push.yaml, Forward), as an
application holds one past a store it lost, to the row a replay inserted for it, which it asks the
component, and each other one to an id of its table naming no row, spelled by a digest of the minted
one, so none spelled with a row's own bytes reaches that row. A write built on a refused insert so
reads it missing, no other store open minting its id (docs/spec/fields/ids.yaml, Prefix). A page's read (docs/spec/sync/pages.yaml, Transport) maps each one the arguments name to
the row a replay inserted for it, and each other one so. Dispatching a record resolves each id it names once, however many of its writes, reads,
images, checkpoints and held entries name it and whichever of its binding, keys check or mints
asks, and a held turn resolves each row its placements name once, however many of the row's
fields it places (docs/spec/principles.yaml, Cost).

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
an open of a field that writes a rendered value, every kind but a text, finds it at the head's seq. A page carries no pair beside its rows: each row
carries its own lineage and its references' (docs/spec/fields/lineage.yaml, Inline), and its
landing files the row's mapping in its own commit.

## Unnamed

A run's render, and the deployment's copy a watch reads back over the store, name each id as the
store files its row: a hosted id by the lineage its row's mapping names. A hosted id left as it is,
no mapping naming it yet, is recorded among what the query read, as a `get` that misses it is, and
filing its mapping, from a landing, a feed answer, a snapshot or a settlement, runs again exactly
the queries that recorded it, whether they answered or are kept: a read records one key per such id,
and a mapping raises one change, no scan. A stored row's `v.id` field may hold such a hosted id too,
where a row the deployment's own code wrote, which carries no pairs, lands before the store files
the hosted id of the row it names: the transaction that first files its mapping, whether a landing,
the settlement of the insert that made the row, a pair of a row this device inserted or a room
placed (Settled) or a restore of one (Reset), rewrites each field naming it, a listed revision's `rowId` and `place` among them, and the index entry on
it, to the id it is filed under, in that transaction, so once a mapping names the row an index asked
by its `_id` finds every row naming it, whichever landed first (`lean/Embedded/Late.lean`,
`named_filed`, `found`). A pair of a row the store holds nothing of (fields/lineage.yaml, Pair)
files no mapping and rewrites nothing: until that row lands, a field landed with the pair names it
by its lineage and one landed without by its hosted id, and an index finds each by its own spelling
alone. `[Refs]` records what a stored row names that a
later write renames, the minted file ids (Files) and the hosted ids no mapping names, one entry per
id as `[Refs]` and as `[RefsByHolder][identity][holder table][holder id][table][id]`, written by
every write of a row whoever made it (a landing, a run, a room's render, a refused write put back),
so a transaction reads one entry a table it files hosted ids in, and where one stands the range of
each row it files first, and rewrites the rows listed, scanning no table (`noted`); an entry is
reclaimed as its id is renamed or its row deleted, by one seek of the row's `[RefsByHolder]` prefix.
A minted row id is never recorded: every store files its row under it (First), so no mapping renames
it.

## Cost

Localizing costs the references a write holds, never a table's size: a write, or a landing over all
its rows and their pairs, looks each hosted id up once, a miss included, and notes the ones no
mapping names (Unnamed) from that answer.

## Kept

A delete never erases its row's hosted id: a mapping settled while the delete runs is kept, so a
later replay naming the row still binds, and a row landing while the delete is pending names the
deleted one by the id it is filed under. So a refused delete puts its mapping back over no row that
names it by its hosted id, and renames none (Unnamed).
