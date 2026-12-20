# Ids

A device has one id system, Convex's.

## Filed

A disclosed row is filed under its hosted id, and every id it holds lands as written, naming the row
filed under it or a missing row.

## First

A store files a row under the first id it met the row by and reads its `_id` as that id for the
store's life, so no device's `_id` for a row ever changes (`lean/Embedded/First.lean`,
`run_stable`, `settled_both`; a refile at the insert's settlement changed it, `refiled_changes`).
For the device that inserted the row that is the id it minted (`inserted_minted`); for every other
device the id that reached it first: its author's minted id where a room frame brought the row
before any page (docs/spec/sync/peers.yaml, Placed; `placed_minted`), else the hosted id the page
brought (`landed_hosted`), and the pair refiles neither (`first_kept`). A device a frame brought
the row to before any page files the pair as the row's id mapping, and the page lands on the
placed row through it as the author's settlement does (Settled), and learns the hosted id's table
number from the pair (Tables); the pair ends a retained answer's wait on the hosted id
(docs/spec/runtime/dispatch.yaml, Localized). A device a page and a frame both
brought the row to before its pair holds it twice, once under each id, until the pair folds the
placed copy into the landed row: in the pair's commit the placed copy's document and standing go,
the frame's writes render onto the landed row as its cells, and the minted id reaches the landed
row as a lineage pair (docs/spec/fields/lineage.yaml, Pair). The pair is filed by the insert's
settlement, a resolve's answer, a feed's pair, or the page's unit landing that names the frame
which placed the row as a cell's source (docs/spec/sync/pages.yaml, Echo), whichever of the
landing and the frame reaches the device last: a frame arriving after a landing that names it
files the pair in the commit that takes it, so the row is never held twice for it. Either id
reaches the row from anywhere (Reached, `paired_reaches`), and the wire names the row by its hosted id: a push
binds its ids at dispatch (Bound), and a landing row is localized once. A held field's chunks name
each row as the write that placed it did (docs/spec/fields/lineage.yaml, Held), so its view may
name a row this store files under its minted id by the hosted one; the store spells the view as
it files each row where the view becomes the row's document or a read's value, and judges whether
the document shows the view in that spelling, so the field's document and every read of it name
the row as the page of its rows does.

## Minted

A row this device inserts is filed under its minted id for the store's life (First): `<table>|<36 hex>`,
16 bytes and a Fletcher-16 of the table's UTF-8 and them, so no other text or table's id reads as one;
a hosted id naming it lands as the minted id, so indexes, filters and pages match. Its
table is not empty and holds no `|`, and the check is summed over the UTF-8 `TextEncoder` writes
(a lone surrogate as U+FFFD), its low sum in the low byte.

## Settled

The settlement answering the hosted id files the pair, the row's id mapping from its minted id to
its hosted one, and writes nothing else for the id (First): the row keeps its document, index,
order and search entries, head, pending change, revisions, fields and accepted base under its
minted id, and no row naming it changes. It still adopts the deployment's row, its
`_creationTime` with it (docs/spec/mutations/commit/timestamps.yaml, Creation). The row's held
fields keep their names, and the driver names them on the wire by the hosted id the row maps to
(docs/spec/fields/lineage.yaml, FieldRef), as it names any row a page landed under a minted id
(docs/spec/sync/pages.yaml, Echo).

## Files

A stored file is minted alike (`_storage|…`) and keeps its minted id until the transaction completing
its upload refiles it under the hosted id, keeps the minted one as lineage, and rewrites the rows
naming it at any depth; reads answer either id and the deployment sees only its own. A file not yet
held lands as an alias, its hosted id's mapping, which the file adopts on arrival.

## Queued

A queued push keeps its mutation's ids and bases, another replica's minted ids read through their
lineage, so a settlement rewrites no push and a keystroke records nothing; each id goes on the wire
as its hosted id (Bound). A row's kept accepted base keeps the ids the applied write it advanced to
named (docs/spec/sync/pages.yaml, Rejected) and is read alike, so a rollback, a page or a watch
reading it names each row it names where the store files that row.

## Reached

A write stores the id the store files the row it names under: another replica's minted id whose
row the store files under its hosted id as the hosted id, this device's minted id as written. Any
call handed either id of a row (`get`, `normalizeId`, a write, any argument) reaches it, through
the row's id mapping or its lineage. A room's render is such a write (docs/spec/sync/peers.yaml,
Released): a frame names each row, and each row its values name, by the hosted id its author holds
the pair of, else as its author's run wrote it, and keeps that name on every link a member sends it
over after, whichever id that member files the row under, since the name is under the author's
signature (sync/peers.yaml, Signed), so the row it renders names each another replica
minted, or this device minted, by the id the store files it under, and records each not yet paired in
`[Refs]`, as a batch's write does, and an index on the field finds the row by the id its reads
hold.

## Carried

A frame's value may name a minted id of a row the frame does not insert, one its author's earlier
or same run inserted and the member never places (a row outside the room's audience among them),
so no page's unit landing and no resolve of the member's own ever names its pair (sync/pages.yaml,
Echo). The member holds the value as the author's run wrote it (Reached), its row recorded as
naming the id (Unnamed), and the pair travels with the room: in the turn the author's own
deployment accepts the record, the author's device sends, signed by its device key as a `rejected`
is (sync/peers.yaml, Released), the pair of each such id its frame's values name, read from the
mapping its settlement filed (Settled), and no pair of a row the frame inserts, which Echo files. A
member takes the pairs only under that signature and files each as a lineage pair (Named), which
rewrites in the same commit exactly the rows recorded as naming the id and their index entries
(Unnamed); until the pairs arrive a read by the hosted id misses the row, the device's offline
answer, and never a stand-in.

## Renamed

A row a carried call inserts again under an id minted now (storage/outbox.md, Replay) keeps the id
its first run minted, which the application may hold from that run's answer, as reaching the id
minted now, unless the store already files a row under it or holds its pair: one entry keyed by the
earlier id, as a lineage pair's is (fields/lineage.yaml, Pair), each id a call is handed reaching
the row through every such rename and then as Reached says, and no other read of a pair taking it
for one. So a write naming the row by the id its insert answered before a reset lands on that row,
never on none (sync/reset.md, Ids: each row's `_id` stands).

## Reset

A pair this device holds, its own insert's (Settled) or another replica's lineage
(fields/lineage.yaml, Pair), and each rename (Renamed), is a fact a reset leaves true, since each
row's `_id` stands (sync/reset.md, Ids): before an emptying the outbox keeps each one
(storage/outbox.md, Kept), an own insert's as its hosted id and then its minted one, and the
restore files it again, an own insert's as the row's id mapping, so a page landing the row after
the reset lands it under the id its device minted (First), and an id the application holds from
before a reset reaches its row after it, online or offline, as before. Keeping costs one walk of
the partition's lineage entries and of its mappings under minted ids, and one kept item a pair;
restoring, one write each way a pair, one a rename. A store this build cannot read keeps none, as
it keeps no row, and reads hosted ids afterward.

## Replayed

A replayed mutation's answer, kept as its worker's receipt, names each row under the id the store
files it under: an insert's minted id answers as itself for the store's life (First).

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
it is, and a row stored naming it is recorded through its `[Refs]` entry; filing its pair, from a feed answer, a snapshot or a settlement (a page names no lineage),
rewrites in the same transaction exactly the rows recorded as naming it, each changing for every
read of it, and runs again exactly the queries that recorded it, whether they answered or are kept.
A read records one key per such id, a stored row one per id it names, and a pair raises one change:
no scan. A row's entries are reclaimed when it is deleted, found by one seek of its
`[RefsByHolder]` prefix; a rewrite leaves them, and the pair that finds a row no longer naming the
id renames nothing and reruns nothing. An id only a collaborative value names keeps its entry. A
row's plain fields name their ids again as
`[RefsByHolder][identity][holder table][holder id][table][id]`. This device's own minted ids are
never recorded: the store files their rows under them (First), so no pair renames them.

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
