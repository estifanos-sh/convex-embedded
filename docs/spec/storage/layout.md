# Layout

A store's physical layout is no contract: the store derives its identity at runtime and empties a
store of another.

## Identity

The layout identity digests the keyspaces' manifests (each table's name and tag, key and record
encodings, and the `wire` identity) and the bytes the record codecs write.

## Samples

The product's own writers sample every record kind, enum variant, optional branch and bootstrap
state a codec writes differently, from fixed values, so a new one does not compile unsampled.

## Pinned

`tools/generate.ts` writes the samples to `crates/storage/src/keyspace/records.txt`, digested at
compile time, so a codec change moves the identity and `--check` refuses a stale file.

## Emptied

A store of another layout or another key (storage/cipher.md, Foreign), bytes holding no store, or
bytes a tag refuses (storage/end.md, Corrupt), a manifest, contract or generation the
store lacks, or a record no codec decodes,
is emptied at open; its outbox carries every
unsent write (storage/outbox.md) and each local-table row, `rejected` revision and ended job its
commits kept,
and nothing else survives: a waiting upload and a pair of ids are kept only from a store this build
reads (storage/outbox.md, Kept). A store whose outbox is of another format is emptied too, its
outbox with it, so before 1.0 nothing of it survives (storage/outbox.md, Frozen).

## Beside

The files a store keeps beside its path, on every host: the one declaration of them.
`tools/generate.ts` evaluates `FILES_DECLARATION`, folds it into the storage contract ID, and generates
`STORE_FILES` (`src/lib/files.ts`) and `storage::files::Files` (`crates/storage/src/files.rs`) from
it, so the browser worker that opens them and the core that names them hold no copy of their own
(storage/outbox.md, Files).

## Pool

`pool`: The engine's pool: the path itself and `pool - 1` files `path-1`, `path-2`, … beside it,
made once and reused. It holds the manifest, both logs, a fold's segment, and the segments and
merge outputs the engine's file bound admits (storage/lsm.yaml, Bounded); the browser worker opens a
sync access handle for each, well under the about 250 WebKit grants.

## Outbox

`outbox`: The outbox's four files, each `path-<suffix>`, outside the pool so nothing the engine
writes reaches them: the two files of calls, then the two kept files (storage/outbox.md, Files).
Frozen from 1.0 (storage/outbox.md, Frozen).

## Chunks

A growing byte string held in chunks that are never moved: a full chunk is kept and a new one
opened as large as what is written next or every chunk before it together, so the chunks hold
at most about twice what they are given and growing copies nothing. Writing it out joins the
chunks once, in the buffer that needs them contiguous.

## Clock

Monotonic storage clock. `next()` never goes backward and is unique within a wall-clock
millisecond; `observe()` applies a remote floor and recovers the high-water mark on open.

## Data

A document's data as the store keeps it: its fields in the binary value encoding, as a row
under its table's `Shape`, without `_id` and `_creationTime`, which its key holds. Nothing on
the device path parses JSON: a read decodes the row once into the document `Value`.

## Json

The one codec between the binary `Value` the store keeps and Convex JSON, whose tagged objects
carry what JSON cannot (`$integer`, `$float`, `$bytes`, `$commitTs`), and the one JSON reader
and writer: only the Convex sync protocol's frames speak JSON by contract. A value is read
from its text and written to it directly, never through a JSON tree, and written exactly as
JavaScript's `JSON.stringify(convexToJson(value))` writes it, byte for byte.

## Assets

Stored files, pending uploads and pending downloads, each `[table][identity][storage id]` → its
metadata and state, a file whose creation time the device was told also under
`[FilesByCreated][identity][created time][storage id]` → empty; and the hosted files each
part of a retained result was answered with (Results), `[FileHolders][identity][key][position]
[hosted storage id]` → what the answer disclosed of it, with
`[FileHoldersByFile][identity][hosted storage id][class][key][position]` → empty, written and
deleted in the commits that write and delete the part, `class` ordering those that disclosed its
URL, its creation time, both or neither, so the strongest is one seek
(docs/spec/files/hosted.yaml, Leaves).

## Book

The address book: the deployment's directory members and where each was last found
(docs/spec/sync/peers.yaml, Book, Members).

- addresses: `[Book][0][key]` → the local addresses, each its IPv6 address (an IPv4 one mapped)
  and its port, 18 bytes;
- members: `[Book][1][principal][key]` → the member's home relay, when it has one, and its
  author index, under the partition key of the principal whose directory names it;
- relays: `[Book][2]` → the relay URLs the deployment's directory answer named, in its order;
- homes: `[Book][3][root][key]` → the home relay, when it has one, of a room co-member's device,
  under the audience keyring root whose member asked it (docs/spec/sync/peers.yaml, Homes).

## Contents

What names a file's bytes, which lie in the arenas (`crate::arena`), in frozen tables
outside every generation:

- contents: `[FileContents][sha256]` → the content id its bytes lie under, their size, and
  how many holds name it;
- bodies: `[FileBodies][content]` → the arena its records lie in, its size, and the runs of
  records it spans;
- holds: `[FileHolds][generation][identity][storage id]` → the sha256 of the bytes a file of
  that generation and partition keeps;
- the bootstrap key `next_content` → the next content id, never reused;
- the bootstrap key `arenas` → the active arena and the live bytes each arena's bodies span.

A content entry's holder count is exactly the holds naming it, a body exists exactly while
its content entry does, and an arena's live bytes are exactly what its bodies span.

## Fronts

Queues: entries under one prefix, read from their front. A key deleted leaves the engine a
deletion that a scan steps over until a merge reaching the oldest segment drops it, so a queue
popped from its front and read from its prefix would cost every pop since then. A queue keeps
its front instead, `[Fronts][prefix]` → the first key it holds, or its prefix's end when it is
empty, moved in the transaction that writes or deletes an entry, and every read starts there
(the low watermark `RocksDB` keeps for a queue). No entry of the queue lies below its front:
an entry written below it lowers it, and one deleted at it moves it to the next entry, so a
read and a pop each cost a seek. With no front kept, a queue's front is its prefix.

## HostedIds

A deployment's document id (convex-backend `crates/value/src/id_v6.rs`): base32 text of its
table number's varint, its sixteen-byte internal id and their Fletcher-16 checksum. The store
keeps it as its number and its sixteen bytes, and spells the text again for whatever reads it:
the checksum and the base32 are the text's, which only the Convex edge carries.

## Kept

Keys a commit reads again and again and rarely writes: a queue's front, a count, a table's
deployment number, the deployment's epoch (Principle 7: a commit reads what it needs once).
Each is read through `Keys::kept`, which answers the store's committed value from memory
once it read it, so a key the store never wrote costs one read in the store's life rather than
one in each commit.

What a locked transaction reads, and what it writes to a key held here, is staged in the key's
slot until it commits, into a buffer the commit swaps with the committed one, so a commit
writing a held key allocates nothing; a rollback takes it back with the transaction, and a
savepoint's takes back what an undo entry recorded at the first write of each key since the
savepoint (docs/spec/storage/durability.md, Savepoint), one a key for each open savepoint,
so memory never answers a value no commit left. Every write and deletion goes through
`Keys`, which stages each one of a key held here; a range deleted stages each held key it
covers as absent; a snapshot's keyspaces stage nothing, since no commit takes what they wrote.
A key never read through `Keys::kept` is not held. A snapshot read answers from memory, and
holds what it read, only while no locked transaction began since before its pin, and while it
staged nothing: a locked transaction that began may have committed a value later than the
version the snapshot pinned, or written the key without memory knowing it, and what a snapshot
staged it reads back as its own, though no commit takes it.

## Keys

Order-preserving keys, as in `FoundationDB`'s tuple layer: a key is a run of fields, and two keys
compare bytewise as their fields compare in turn. A byte string escapes `00` as `00 FF` and
ends with `00`, so no field is a prefix of a longer one; a small unsigned integer is one byte, or
a length byte and its big-endian bytes.

## Ledger

The ledger tables, each keyed by identity first:

- meta: `[identity][key]` → the value's text;
- mutations: `[selector][owner][mutation id]` → status, result, error: the receipt of the answer
  a call got, under the store's selector as a client outlives its partition
  (docs/spec/runtime/tabs.yaml, Receipt).

## Lineages

Row lineage (docs/spec/fields/lineage.yaml, Pair): a hosted id paired with the id another replica
minted for its row offline, whether or not the store holds the row yet, and an uploaded file's
hosted id with its minted one (storage/ids.md, Files): `[Lineages][identity][table][id]` → the
other id of the pair, keyed once by the hosted id and once by the minted id, each as a document key
holds it (`super::documents::id_field`), so the two never share a key.

## Mappings

Id mappings between local and hosted ids, each under the id it is found by,
`[IdMappings][identity][table][id]`, the id as a document key holds it (`id_field`):

- a row's or file's mapping, under its local id: its state (an own insert's pair and a placed
  row's are apart, storage/ids.md, Settled), the hosted id it maps to and its
  times (its update time as the time since its creation), and the head of the row the store adopted from the deployment under it when it holds
  one (its projection), which says whether this device's insert holds the row and is unreleased
  still (sync/pages.yaml, Release, Applied), every hosted id held packed (`hosted`). A row's head lives in its
  mapping, as it is found by hosted id and names the hosted id the mapping holds; a mapping
  deleted takes its head with it. A row the store files under its hosted id is its own
  mapping, whose state says so and which holds no second copy of the id.
- under a hosted id a live mapping of another local id holds, the local id that holds it, so
  every hosted id finds its live mapping by one key. At most one live mapping names a hosted id:
  writing another replaces it, the row's own mapping too.

A deleted mapping's hosted id, other than a row's own, is indexed under
`[IdMappingsDeletedByConvex][identity][table][hosted id][creation time][local id]`, where
several may name one, the one created last ending its range.

A landed row whose unit names, as a cell's source, a room frame the device does not hold is
indexed `[Sourced][identity][frame digest][table][hosted id]` → empty: the landing writes it,
and the frame's arrival reads it, lands the row again and deletes it in the commit that takes the
frame (docs/spec/sync/pages.yaml, Echo).

## Marks

Per-identity high marks the store raises on commit, each `[MARKS][mark][identity]` → a
varint, the identity by its ordinal: a one-field commit carries its mark in a few bytes rather
than a text bootstrap row.

## Memberships

Which rows each subscription holds: `[Memberships][identity][page][table][hosted id]` → whether
the row was rewritten since its page's last answer (docs/spec/sync/pages.yaml, Rewritten) and
the 8-byte fingerprint that answer gave it (docs/spec/sync/pages.yaml, Fingerprint), so a held
row always has its print, and a change writes only the rows whose print it changes; and
`[MembershipsByRow][identity][table][hosted id][page]` → empty, so a row finds the subscriptions
holding it, and a rewrite the prints it marks. A hosted id is a packed field (`Key::packed`);
`page` is the subscription's ordinal, which the subscription's page record (`super::remote`)
holds while the subscription holds a row, one past the highest held, and
`[Subscriptions][identity][page]` → the subscription, packed, names back: a subscription is a
32-byte digest, which every membership would otherwise repeat. A schema change carries the names
back and not the page records, so the candidate writes a record holding the ordinal alone for
each (`Keys::subscription_carried`). A page's part of its query's result holds no copy of these:
its members are its page's membership. A row a page read and does not return is held nowhere,
for no answer names it (docs/spec/sync/pages.yaml, Unreturned).

A row a subscription holds has an id mapping for as long as it is held: a page's write refuses one
without (docs/spec/sync/pages.yaml, Adopt), and no write deletes a hosted id's mapping without
filing another for it. So no subscription holds a row with no mapping, and a page landing such a
row asks for no print to mark.

## Keyspaces

The store's typed keyspaces over the log-structured engine: each subsystem keeps its records
under keys it builds field by field (`key`), and reads and writes them through `Keys`, one
engine transaction.

## Names

Names that prefix keys (identity partitions, tables, fields, indexes) as ordinals the store
assigns once and never reuses, one name table a store: `[NAMES][kind][FORWARD][name]` → the
ordinal as a varint, and `[NAMES][kind][REVERSE][ordinal]` → the name. A key then carries a
byte or two where it carried the name's text.

The ordinals a store has read or assigned are held in memory; they name its identities, its
tables, their fields and indexes, so they are as many as its schema and partitions. One a
transaction assigns is staged until it commits, so a rollback cannot leave a key naming an
ordinal the store never recorded, and is written into the transaction once the work that
assigned it ends (`Keys::names_flush`), so a key builder assigns it through a shared borrow.
They are locked apart from the transaction, for each lookup alone, so a snapshot read names
keys while a store job runs; a staged ordinal it sees names nothing its snapshot holds, and a
name it does not find it reads as `ABSENT`, which no key holds.

## OriginLog

The origin log, which outlives every generation: what the device alone holds that no table
of a generation keeps (a queued push's envelope, the accepted row a pending write stands on),
which a migration carries from its source generation's records.

- a queued push's records: `[Origin][generation][identity][push][mutation id][kind]` → flags and
  payload, among them the rooms the push framed;
- a queued push's frames in one room: `[Origin][generation][identity][frames][room][mutation id]`
  → flags and that room's frames;
- every other record: `[Origin][generation][identity][kind][record key]` → flags and payload;

A push's records follow its mutation id in the key, so a queue walk reads all of one push's records
as one range, and the frames of each room they name by a point read; a push's frames follow their
room, so a room's restore reads only its own frames as one range; every other record's kind follows
its identity, so the records of one such kind are one range per identity. A room a push's records
name holds that push's frames of the room, one at least; a room named with none, or a frame of
another room under it, is bytes the store wrote that its structure refuses (storage/end.md,
Corrupt).

## RefsKeys

What holds an id a later write renames: one this device minted for a file whose upload has not
completed (docs/spec/storage/ids.md, Files), or a row's hosted id no mapping names yet
(docs/spec/storage/ids.md, Unnamed): `[Refs][identity][table][id][holder table][holder id]` →
empty, each id as a document key holds it (`super::documents::id_field`). A write keeps
one for each such id its row holds, so the upload that answers the file's hosted id, or the landing
of the row, rewrites exactly the rows that name it, never scanning a table; a minted row id is never
recorded (docs/spec/storage/ids.md, First). A queued push names its ids as its
mutation ran and is read through their lineage, so it keeps none. A row's plain
fields name their ids again (docs/spec/storage/ids.md, Unnamed).

## Replicas

Each identity's replica: `[Replicas][identity]` → its id's bytes, its root's, its marker's
byte, its key, then each retired writer's id, the commit sequence of its last queued record,
whether a call naming it sealed was answered, the draw its frames went under, the frame its record
0 took less one and its key.

## Restores

What each partition owes a restore (docs/spec/storage/outbox.md, Restored): `[Restores][identity]`
→ empty while it owes one, and `[Restores][identity][table][id]` → empty for each row deleted since,
which the restore writes no more. A write of the row drops its key; the restore's end and a clear
drop the partition's keys. `[Restores]` alone → empty once a restore left a row its local table's
validator refused, which a commit owing a restore drops.

## Results

The retained query results, per identity: `[Results][identity][key][position]` → a part of a
result, with `[ResultsByMember][identity][table][hosted id][part]` → empty for each row a part
discloses that its page's membership does not hold, the part its key (a packed field,
`Key::packed`) and its position. The rows a part keeps after its page let go of them, until
its next write replaces or drops it, are listed under it in `[ResultsKept][identity][key]
[position][table][hosted id]` → empty, and indexed under it as well. Each part whose page's
watch holds it is listed in `[ResultsLive][identity][key][position]` → empty, which alone says
the part is live: its digest's stamp keeps only the time it was known valid at.

## Revisions

A row's local history, per identity:

- revs: `[Revs][identity][table][row][rev]` → the snapshot, frontier, lifecycle and times;
- dirty heads: `[DirtyHeads][identity][table][row]` → the pending change, with
  `[DirtyHeadsByCommit][identity][committed at][table][row]` a queue of those a settled write
  keeps, by the deployment time each waits for, and
  `[DirtyRevisionsBySeq][identity][updated sequence][table][row]` the revisions' alone, by the
  commit that last wrote them: a push writes a revision through the embedded component, so no
  image of its own names it, and its settlement finds it here.

## RoomKeys

What a device's rooms hold (docs/spec/sync/peers.yaml, Room, Checked, Forked, Ranked, Marked,
Landed, Committed; docs/spec/storage/durability.md, Marker), each room under the partition's identity
ordinal, as every partition's table is, so a clear lets go of exactly the partition's rooms
(docs/spec/sync/auth/partitions.yaml, Clear), then the ordinal of the room's id, its audience
row's:

- frames: `[RoomFrames][identity][room][author][turn]` → its flags (whether the record holds a
  frame, and of this device's own frame whether its record's answer has not come or left units whose
  verdict is not yet signed, one or neither: the push's settle and then the verdict's commit
  move it on, sync/peers.yaml, Unsigned), then the frame's wire form (its signed header's bytes, its signature, and its writes by name where it
  holds its body) and the list of verdicts that name it (each the op indexes of the units it withdraws, then its
  signature, sync/peers.yaml, Listed, Union), then the op indexes of the units not yet signed, each where held. A frame decided is rewritten as its header or dropped in place, and its verdicts
  outlive their frame until they retire, so the key goes once it holds neither. An author's last
  key is its turn in the room's vector, and the own author's names the turn, chain and fence
  this end resumes at (Forked keeps an author's last header), so no head is kept beside them; a
  reopen reads what the room holds undecided and the headers its chains still need, never its
  history.
- facts: `[RoomFacts][identity][room][kind][key]` → one signed fact the room holds, overwritten in place
  and dropped as the fact goes: a membership delete by its statement's digest and an author's
  proof of least cut by the author.
- switched: `[RoomSwitched][identity][room][table][row]` → nothing, each row whose Origin
  `RemoteProjection` standing is switched, filed under each room it landed in or was
  first shown in while a page that answered held it. Going offline reads
  them in one scan, re-renders each held room's own rows, clears every filed row's switch, and drops
  them all (docs/spec/sync/peers.yaml, Switched).
- rowed: `[RoomRowed][identity][0][table][row][room]` → nothing, each room holding a cell on the
  row, whose render left it standing, or which landed a unit of it while the row holds a unit
  (Ranked), and `[RoomRowed][identity][1][room][table][row]` → nothing, the same link filed by its
  room, the two put and dropped together: each render of the row in the room puts or drops it as
  that holds, a landing of a unit puts it, and the room's unseat reads its own links by room and
  drops them all, with each `[RoomRowed][identity][2][table][row][room]` → nothing, the rows of
  them whose last render showed a cell the deployment has not answered (docs/spec/sync/peers.yaml,
  Released) or left a write standing at a collaborative field, which alone tell a run that its tables hold a
  co-member's unreleased write (docs/spec/queries/watches.yaml, Rebuilt), then lets go of the units and print of each row the room held a cell on that no
  other room's link still names, so another room's hold of a row is the link alone, and a landing reads the rooms a row stands in by the row, its document or none,
  and a row no room claims and none stands on lands in no room (docs/spec/sync/peers.yaml,
  Switched).

How a room's render left each row is the row's Origin `RemoteProjection` record
(`crate::types::Standing`), beside its landed copy (docs/spec/sync/peers.yaml, Overlaid).

## ScheduleKeys

Scheduled jobs: `[schedules][identity][job]` → the job and the mutation id of the replicated call
that scheduled it (storage/outbox.md, Kept), `[by created][identity][created time]
[job]` → empty, and `[by state][identity][state][due time][job]` → empty, so the earliest
pending due time is the first entry of its state. A job of a device-only function is also
indexed under `[local by state]`, so a device that replicates finds the jobs it runs without
passing the deployment's. A finished job is in no state index: `[by expiry][identity][expiry
time][job]` → empty holds it until Convex's retention ends
(docs/spec/mutations/scheduler.yaml, Retention).

## Objects

The documents a read hands to a handler, as the value encoding writes them: the form the
handler's answer carries them in, so a row goes from the bytes its table stores to that answer
without a document being built between them.

## FileStore

A file's bytes: streamed into a stage as arena records (`crate::arena`), named by one
small commit that publishes them, held per generation and partition until the last hold lets
go of them, and copied out of a sealed arena by cleaning's bounded steps.

## Plan

The device's query executor: one call walks a plan's index range, lays the open run's staged
rows over the store's, counts each row as the index yields it (`maximumRowsRead`, `maximumBytesRead`
and the transaction's read limits, before any filter, as convex-backend's `index_range.rs`
`start_next` counts), evaluates Convex's filter expression on it, and hands on only the rows
every filter passes. A rejected row never leaves the store.

## Refs

A row this device inserted offline is filed under the id it minted for the store's life, its
settlement filing the pair in its id mapping (docs/spec/storage/ids.md, First, Settled). A file
it stored is filed under the id it minted until its upload completes, then under the hosted id
the deployment answered, its minted id kept as its lineage (docs/spec/storage/ids.md, Files).
The rows that name the file's minted id meanwhile are recorded as they are written (`[Refs]`),
so the upload rewrites exactly those, in its own transaction; a queued push keeps the ids its
mutation ran with and is read through their lineage. A row naming an id another replica minted names
the id that row is filed under, so nothing records or rewrites it; one naming a hosted id no mapping
names is recorded alike and rewritten as that row lands (docs/spec/storage/ids.md, Unnamed).

## Snapshot

The row-revision snapshot.

A rev's state is a _derived_ projection of the materialized row, not a merge site. Every write
rebuilds it from the row's current value and replaces the previous state wholesale; no code path
imports one rev's state into another, forks a rev, or reconciles two writers. So the snapshot is
the canonical encoding of a Convex value and the frontier is its content hash — there is no causal history here to
encode, and `RevState::log` has no producer.

Collaborative values live only in the field store (`crate::fields`). The row snapshot retains
ordinary fields; read/restore overlays collaborative values at its boundary.

## Walk

Where a table's document validator types `v.id`, compiled once per table: the subtrees a row's
references sit in, so localizing a row walks only them. A union's members fold into one shape
(`docs/spec/fields/lineage.yaml, Row`). The TypeScript walk (`schema/id.ts` `Walk`) is the same
compile.

## Mirror

Data shapes mirroring the TS `storage/types.ts`. Field names, affinities, and bound encodings
must stay byte-parity with the TypeScript source of truth.

## OriginPayloads

The payload of each originated record, in the store's record codec: one fixed column order per
kind. A migration reads them back to rebuild a generation, so a decoder refuses anything but the
exact bytes its encoder writes.

## Revs

Rev types and the local rev id formats.

`main` is the live local projection. `archive:<hash>` identifies a losing local CAS edit retained
for conflict recovery. Hosted savepoints and their public ids live in the Convex component.

## SchemaMeta

The schema a generation was laid out for, as its meta keeps it: the store's record codec, with
each declared validator kept as the `ValidatorJSON` the application gave: a merge field's as a
value, a table's document as its text, which nests as deep as JSON admits.

## SortKey

convex-backend's sort key (`value/src/sorting.rs`), as `sequence::Key` writes it: the bytes
an index orders a value by, so `memcmp` over two keys is Convex's order over the values. A
column keys bytes, an array or an object as this key (`super::ColValue::Compound`), whose
tags sort above every scalar column tag, as those types sort above every scalar.

## Documents

A table's documents, per generation and identity, are three keyspaces under one prefix
`[DOCUMENTS][generation][table][identity]`, the table and identity by the ordinals the store
assigns them (Names):

- rows, by id: `[ROWS][id]` → the creation time's `f64` bits, then, in a table a search or vector
  index reads, the row's number as a varint (the number its index keys name it by, taken at insert
  beside the table's row count), then the document's data (Data), so a point read is one read;
- the default order: `[ORDER][creation time][id]` → empty, so reading a table in creation order is
  one scan of the entries and a read of each row;
- index entries: `[INDEX][index][column…]` → empty, the columns the index's physical ones, which
  end with the creation time and id, so an entry names its row.

A creation time is its real's eight order-key bytes. An id the runtime minted for the table is its
sixteen bytes after a tag, a deployment's id its table number and sixteen bytes after another, and
any other id its text after a third. A declared column is its value's order key (SortKey) as a byte
field, so keys order as the values do; in a column the schema types as ids of one table, an id
that table's runtime minted is its sixteen bytes there too, and any other text sorts among them as
its text does. The row keeps no copy of its index keys or search terms: an update or delete
derives the old ones from the stored data, so an entry the write leaves unchanged is not
rewritten, and a write of the bytes the row holds, as a collaborative field's edit is, changes no
entry. An insert names an id the runtime minted in this transaction, which no row holds, so it
reads nothing. A partition's rows are one range in id order, and a scan of them skips its order
and index entries with one seek past the partition.

A document is stored under a hosted id only while that id has a mapping: a page's or a push
answer's landing files the mapping before the row, every other write rewrites a stored row or
stores one under a minted id, and no write deletes a hosted id's mapping without filing another for
it. So a page landing a row with no mapping writes its held fields without reading for a value they
replace (docs/spec/fields/base.yaml, Unwritten).

## Vectors

A vector index keeps its codes packed by group under its table's documents prefix, beside the
search keys: one all-rows group, and one group for each value each filter field holds, so a
search reads the groups its filter names, or the all-rows group when it names none. A group is a
dense run of slots `0..count`, stored sixteen to a chunk (a restart run, storage/lsm.yaml,
Format), and each row holds one record naming its slots:

- the row: `[VECTORS][index][0][number]` → its id, then its slot in each group it stands in, the
  all-rows group first and then each filter field's in declared order;
- a group's count: `[VECTORS][index][1][group][0]` → the slots it holds;
- a chunk: `[VECTORS][index][1][group][1][chunk]` → its slots' entries in slot order, each the
  row's number (8 bytes), its scale and largest error as `f32`, its code's 1-norm as a `u32` and
  the two `f32` ends of its `m · (v − m)`, then its `int8` code of `v − m` (search/vector.yaml,
  Bound). A row whose normalized vector holds a non-finite element is stored with an infinite
  largest error, a zero scale, zero ends and a zero code, so a search finds it unbounded from its
  slot alone, never multiplying a code by its scale, and reads its document to score it;
- the centre: `[VECTORS][index][2]` → `dimensions` `f32`s (search/vector.yaml, Centre), written
  as the all-rows group takes its first slot and deleted as it gives up its last.

`group` is `0` for all rows and `1 + field` then the value's order key (Tagged) for a filter
field's. A row entering a group takes slot `count`, writing the group's last chunk and its count
plus one; one leaving it moves the group's last slot into its hole, writing at most two chunks, the
moved row's record and the count less one, and deleting the count and the emptied last chunk when
none is left, so the slots stay dense with no free list. The row's record is written as it enters
or changes its groups and deleted as it leaves the index. A rewrite whose vector and filter values
stand writes nothing here; one changing only its vector overwrites its entry in each of its slots
in place; one changing a filter field's value leaves that field's old group and enters its new one.
Every move is in the row's commit, so a crash leaves the index as the last commit left it.

A searched group's chunks are held end to end in memory apart from the block cache
(search/vector.yaml, Resident), so memory holds the groups searches use, never every group of every
field.

## Unstaged

A transaction holds each chunk it writes in memory, read from the store the first time it writes
it, and stages its held chunks (an emptied one as a delete) as it commits, before a savepoint it
takes, before a range it deletes and before a search scans a group, so a commit stages each chunk
it moves once however many of its rows move it. A rollback to a savepoint drops the chunks held
since, which the savepoint staged before it was taken.

## Tagged

A column's key is a tag byte, the Convex type's ordinal (undefined, null, int64, float64, boolean,
string), then an order-preserving payload; bytes, an array or an object is Convex's own sort key
(SortKey), whose tags sort above those. `undefined` is distinct from `null`, since Convex orders a
missing field before an explicit null. A float is the IEEE-754 big-endian total-order transform:
exact for every finite value, `±0` (`-0` strictly below `+0`), `±Infinity` and every NaN a JS
program can produce, all of which share one bit pattern that sorts after every non-NaN number, as
in Convex. The one divergence is the relative order of distinct same-sign NaN payloads, which
Convex tie-breaks by little-endian bits and no program reaches without hand-built typed arrays.

## Accepted

A row's server base is the hash of the last projection the store adopted from the deployment, absent
until an answer confirms a row created locally, which keeps that row from a deletion. The documents
hold the row the deployment last accepted; while a pending local write stands on the row, the
row's Origin `RemoteProjection` record holds it instead, and a rejection restores from there;
a revision row only its device holds has no head there, only the row (mutations/revisions.yaml,
Refused). A
pending write that stood over the row when its base moved leaves the documents' base unset, so a
later delivery of that base is adopted.

## Parts

A paginated query's retained result (Results) is held a part per page, under the page's position
among its query's pages, so a page that lands writes its own part and nothing else; the part
holds a skeleton of the result with each row it splices in left `null`, and its digest covers the
rows and values it splices in, so a change to them alone writes. The rows its page holds are the
page's membership (Memberships), which a part holds no copy of but only whether it holds them; it
lists the rows its page lets go of apart. A result reads whole by joining its parts in position
order: a paginated result's `page` arrays joined, each row path moved past the items of the parts
before it, and `isDone` and `continueCursor` the last part's; any other result is the first
part's. A part that holds no page beside others is a page the deployment has not answered yet, so
the parts are not the deployment's copy and there is none to join. A page write commits its
projections, membership and retained result together or not at all, and carries the parts of every
page of its query a turn answered, so a reader never joins one page's new part beside another's
old one.

## Member

A row a page holds is named by the digest of the object `{lineage, merge, plainHash, refs, rowId,
table, units}`: its table and id, `merge` empty, and its `lineage`, `refs` and room `units` only when
its change carries them, written as that object's encoding is, its fields in ascending order of
names (docs/spec/sync/pages.yaml, Fingerprint).

## Tables

The store's own tables are each a keyspace `[TABLES][generation][table]` of records under their
primary key's fields holding the other columns. A secondary index is a table of its own whose keys
end with the row's primary key and hold no record; the subsystem that writes a table keeps its
indexes. The bootstrap and origin tables outlive every generation, so they sit under generation 0.

## Cleared

A clear of a prefix that holds no entry deletes nothing: a range deletion left there would be
painted into the memtable's ranges, and every later scan of its log would merge past it.

## Pages

A held subscription's page is one record, `[page]` under its subscription: its lead, then its held
page's columns. The lead holds the ordinal its subscription's rows are filed under (Memberships)
while it holds any, the page applied last (its receipt) and the page staged over it (its attempt),
so each is read in place without the held page's columns. A held page's scope entry key that is a
digest in lowercase hex is kept as its thirty-two bytes, as a packed key field keeps one, and any
other is its text. A record that holds nothing is deleted.

## Queue

A queued push is `[queue][identity][commit sequence]` → its header (the mutation, the wall time it
was queued at and its record's counter), so the queue's front answers the counter without its
envelope. Each commit queues at most one push. The queue's last push keeps the commit sequence it
took in place of the identity's mark, so the mark takes it once the push leaves.

## Landings

A field's rows are filed in arrival order, each under its landing, and a row rewritten stays at the
landing it was filed at, so the landings stay in the order of the rows.

## Held

The device's held fields (docs/spec/storage/fields/cost.md, Resident), each under
`[identity][table][row][field]`:

- head: `[FieldHeld]…` → the writer's index and counters;
- docs: `[FieldHeldDocs]…[container][doc][number]` → each container's router, index and directory,
  and its chunks, maps, id index chunks and keyed chunks, each in the codec as the deployment sent
  it, and under container 0 each retired owner, and each spent writer's tie and index, by the order
  it retired in, which the key alone holds;
- records: `[FieldHeldRecords]…[place][counter]` → a pending record as its row holds it, by its
  dot: place 0 this device's own, `1 + m` session member `m`'s;
- replaced: `[FieldReplaced]…[landing]` → a value a page replaced at that landing in a field the
  device holds no state of, and the pages that name it (docs/spec/fields/base.yaml, Unwritten).

## Numbers

A count a subsystem keeps beside the rows it counts, so reading one is a single key:
`[Counts][identity][name]` → the count, written in the transaction that adds or removes a counted
row and living in the generation that holds those rows. A table's documents count in
`[DocumentCounts][identity][table]`, beside the number its last inserted row took, a table no
candidate carries, so a candidate's materialization recounts them as it writes the rows. A number
never starts again, even once the table holds no row, so no number a search key held names a later
row.

## FieldKeys

The device's field logs (`crate::fields`), each under `[identity][table][row][field]`:

- meta: `[FieldMeta]…` → a followed field's meta;
- rows: `[FieldRows]…[ordinal]` → the landing it was filed at and one row, in arrival order;
- held: `[FieldPending]…[writer][counter]` → the ordinal of a row the log has not answered;
- grant: `[FieldCaps]…` → the capability and bound a page's row carried;
- kept: `[FieldKept]…` → a grant a page handed over a pending row, with the base it came with;
- owed: `[FieldOwed]…[writer]` → a row the deployment may not show yet (docs/spec/fields/log.yaml, Owed);
- window: `[FieldWindow]…[page][index]` → whether the deployment refused it and one row of a page
  the field took while its row waits, kept unfiled until the row renders (docs/spec/fields/log.yaml, Unrendered);

and per identity, the replica, `[FieldReplica]`.

## KeyringKeys

The keyrings a device holds, each as the deployment answered it and the device verified it
(docs/spec/sync/keys.yaml, Held), under the partition key of the principal they were read for:

- entries: `[Keyrings][0][principal][root][at]` → the entry's bytes, then each recipient a
  `Key` entry's wraps went to: its kind, member and X25519 recipient;
- wraps: `[Keyrings][1][principal][root][key][member]` → the recipient and the wrap's bytes;
- senders: `[Keyrings][2][principal][root][key][sender]` → the sender record's bytes;
- owed: `[Keyrings][3][principal][removed][table][row][user][members][member][push]` → whether
  the membership is `verified`, the audience log's length when it was owed, and whether it is
  settled: a membership this device's own commit inserted into or deleted from the membership
  table `members` as its row `member`, in the queued push of commit sequence `push`, owed until
  its `Add` or `Remove` is ordered, then kept settled while that push is queued
  (docs/spec/sync/keys.yaml, Added, Ordered);
- unsent: `[Keyrings][4][principal][handle][root][key][sender]` → one byte: `0`, this device's own
  sender record the deployment has not answered, sent again at each open, or `1`, one it refused,
  whose key seals nothing more; under the hex digits of its sender handle first, so a push finds
  the records its sealed values name by their envelopes' handles (docs/spec/sync/keys.yaml,
  Unfiled, Declined, Withheld);
- pins: `[Keyrings][5][principal][user]` → the account root this device first took for
  another user, never moved (docs/spec/sync/keys.yaml, Appended, Trusted).
- deleted: `[Keyrings][6][principal][table][row][user]` → the membership row delivered deleted
  and the audience log's length when it was, none while no log was held: nothing is sealed to
  that audience until its log removes the user past that length (docs/spec/sync/keys.yaml,
  Owed);
- members: `[Keyrings][7][principal][members][member]` → the audience row and user the membership
  row `member` of the membership table `members` named as this device last held it, so a delete
  delivered after a restart still names its user;
- proposed: `[Keyrings][8][principal][root]` → this device's append to the audience log `root`
  the deployment has not answered, as it sent it, each of its entries' recipients, the owes it
  settles, and each page staging its generation ahead of it: sent again, pages first, at the
  next open, so a restart signs nothing else on that tip (docs/spec/sync/keys.yaml, Succeeded
  and Paged);
- joins: `[Keyrings][9][principal][token]` → the invite's text and whether the deployment kept
  it: a join this device filed, held until its `Invited` is ordered or it ends
  (docs/spec/sync/keys.yaml, Invited);
- links: `[Keyrings][10][principal][invite]` → the audience row, the inviter root an invite
  text this device unlocked pinned for that `Invite` alone and the join's token, kept from the
  join's filing until its `Joined` is ordered or the join ends unadmitted (docs/spec/sync/keys.yaml,
  Trusted);
- anchors: `[Keyrings][11][principal][table][row]` → nothing: a keyless audience a removal of a
  device of this account owes an `Anchor{}` (docs/spec/sync/keys.yaml, Anchored);
- device: `[Keyrings][12][principal]` → the public key of the device the partition's keys were
  last held under, so a store a new device opens names its predecessor
  (docs/spec/sync/keys.yaml, Slot);
- confirmed: `[Keyrings][13][principal]` → the account root whose recovery code this device
  showed and the user typed back: none is shown for it again, its slot kept
  (docs/spec/sync/keys.yaml, Recovery);
- heals: `[Keyrings][14][principal][table][row]` → the root this account's own add used there
  and the root a direct pin names, until the pinned root's `Add` is ordered
  (docs/spec/sync/keys.yaml, Added);
- predecessors: `[Keyrings][15][principal][device]` → the newest commit sequence the queue
  held at the open that found the restore's predecessor `device`, one for each device the
  keys were held under whose `Remove` is not yet ordered, so a second restore before the
  first's `Remove` lands removes both (docs/spec/sync/keys.yaml, Slot);
- mints: `[Keyrings][16][principal][token]` → the audience row, the url and the seed of an
  invite whose link this device shared, kept from before the share until its `Invite` is
  ordered or its refusal answered, so a restart registers that link and no other
  (docs/spec/sync/keys.yaml, Invited). Like a join's text, the seed is held unwrapped until then.
- stops: `[Keyrings][17][principal][root]` → the suite the stop of the log `root` names, kept
  until a version declaring that suite opens the store (docs/spec/sync/keys.yaml, Split,
  Condition);
- splits: `[Keyrings][18][principal][root]` → nothing: the log `root` is split, and under it
  `[Keyrings][18][principal][root][device]` → nothing for each device its entries are held
  against; a root holds a stop or a split, never both (docs/spec/sync/keys.yaml, Split,
  Condition);
- attempt: `[Keyrings][19][principal]` → the token of the invite this device starts its user over
  by and the account root that start-over replaces, kept from the user's start-over until its
  join ends or a refusal of its root's append names that root, a later start-over replacing it
  (docs/spec/sync/keys.yaml, Unlock).

No key a wrap or a sender record holds is kept opened: the device unwraps them under its own
key at each open, so a store copied without its slot opens nothing.

## RemoteKeys

The remote replication state, per identity:

- the queue: `[RemoteEnvelopes][identity][commit sequence]` → the mutation id of the push
  that commit queued (whose envelope its origin record holds), the wall time it was queued and
  its record's counter;
- pages: `[RemoteHeldPages][identity][subscription]` → one record a subscription, its name a
  packed field ([`Key::packed`]): the ordinal its rows are filed under while it holds any
  (`super::memberships`), the page applied last (its receipt), the page staged over it (its
  attempt: the page, the page before it, and the store instance that staged it, none while it
  waits for a repull), each page id as its 32 bytes, then, while the subscription is a held
  page, the scope entry it was opened for, its query and arguments, its position among the
  entry's pages, its own retained result and its copy's journal (queries/pagination.yaml,
  Journal);
- settled rows: `[RemoteSettled][identity][at][table][hosted id]` → nothing: a row an applied
  settlement wrote at the deployment's `at` (microseconds), until a held query lists it or
  every held page has answered at or after `at` without it;
- settled rows by row: `[RemoteSettledRows][identity][table][hosted id]` → the newest `at` the
  row waits under in `RemoteSettled`, so the device's own write is found by its row;
- settled rows by table: `[RemoteSettledTables][identity][table][at][hosted id]` → nothing.
