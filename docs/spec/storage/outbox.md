# Outbox

The writes a store has not sent, and what only the store holds, kept as its commits write it or
before an emptying (Kept), outside the store's engine in a format frozen for good, since a replicated write is kept until
answered and the store's layout rotates freely. It is the store's log too: each commit's batch
rides in the frame of the calls it committed (Batch).

## Frozen

The outbox is one of Principle 9's three frozen surfaces, with sealed data (`docs/spec/fields/sealed.yaml`, Frozen) and the lane-negotiation envelopes (`docs/spec/sync/upgrade.yaml`, Envelope): every later version reads each of its versions, a change
to what it holds is a new version, and no layout, engine, wire, pack or contract change can make it
unreadable.
One module of the store crate reads and writes the format, and it reads nothing of the store.
A queued call has two forms. The call here is the form
bound for the deployment, frozen once laid (Coded), which an emptying carries and a later version
replays (Reconcile, Replay). The store's queued push is the device's form, which the store keeps
changing until the call settles: its rows by their device ids, each image whole with the names of
its collaborative fields, and a collaborative value folded after the commit shown in its image.
Dispatch, settle and the revision archive read the store's form at a point read, never the call
here, which only an open, a carry or a compaction reads (Index).

A keep of format 6, 7, 8, 9 or 10 kept each `rejected` revision as the store's revisions table then
held it, a `row` item of table `__e_revisions` (Items), the same name in every one of those
formats, and those bytes are the outbox's own, frozen as written: the upgrade to 11 reads them
(Key), and nothing else of the outbox names that table. In each of those formats its `VALUE` holds
`revId`, `mutationId`, `table` and `rowId`, strings; `origin`, `"rejected"` in every one kept,
since a keep kept no other; `status`, a string; `createdAt`, a float; `code`, a string, and `data`,
a value, each absent where the refusal named none; `deleted`, a boolean; `value`, absent where no
image held the fields the write left; and `_creationTime`. `value` is Convex JSON bytes (`$bytes`)
holding those fields in the value codec's canonical encoding (`crates/value`), but in a file of
format 6 that a build before that encoding wrote, where it is the fields themselves as a Convex
JSON object; the upgrade reads either, by its JSON. It writes each as
`{"rejected":[table,rowId,revId],"identity":KEY,"mutation":mutationId,"created":createdAt,"code":code,"data":data,"value":VALUE}`,
`code` and `data` `null` where absent, `VALUE` `null` where `deleted` is true, else the fields as
Convex JSON, absent where `value` is; it reads no other field.

## Key

Formats 8, 9, 10 and 11 are sealed under the store's key (storage/cipher.md, Key) with AES-256-GCM (NIST SP
800-38D): each header copy carries a tag over its fields, and each frame, of a file of calls or a
kept file, is one message whose tag is its one integrity check in place of its checksum. A header
copy or frame whose tag does not hold reads as one whose checksum fails: a copy that does not hold
(Current), a torn tail (Tail), a damaged item (Damaged). An outbox sealed under a key the store no
longer holds therefore holds no file: the store beside it is foreign under that key too
(storage/cipher.md, Foreign) and is emptied, and the outbox opens empty, its bytes written over as
it grows. The key never returns, since the slot that lost it is filled before the open reads a
byte, so a store whose key is lost loses its unsent writes with it, as a wiped device does; keeping them sealed would hold bytes no key opens in the four files the
new outbox writes. A file of format 6, 7, 8, 9 or 10 an open finds current is only read: the open
writes no byte of it, neither its frames nor its header (Current, Cut, Rewritten), nor of any file
of those formats, and appends nothing to it. Its store is of an earlier layout, emptied (Recovery),
so every call it holds live replays (Twice). Before the open returns or answers any call, the file
is written again as format 11 by a compaction whose kept index is written fresh, into the other
file of calls under the next epoch, its region and then its header synced, which replaces the
earlier file's rewrite: every byte the open read, a cache's only included, then lies on disk in
format 11. The compaction's kept index is written fresh: before its region it copies every item its index names, a partition's runs
`left` in the other kept file (Shelved) before its runs in the kept file the index names, to the end of the other kept file,
each partition's rows and revisions in the order they held and then its files and pairs, in runs
of their own (Shelved), each frame sealed under format 11's additional data (Frame) and each `row`
item of table `__e_revisions` written as the `rejected` item it stands for (Frozen), and
orders that file before the region's header, since a kept file is read in the format of the index
naming it. So no index of format 11 names a run of an earlier format or a run `left`. The index it
writes names the copy alone and no `clears`: `laid` the items copied and `moves` 0 when that kept
file held no bytes. When it held bytes, no copy laid that file from its start, so the index's
`laid` is 0 and its `moves` the items copied past those bytes, and that makes a copy due by a
trigger of its own, whatever the upgrade copied, none included (Compact).
Until the format-11 header and the region it names are synced, the earlier file stays current and
whole: a power cut before then leaves a newer file whose header or region does not hold, which is
no file or abandoned (Current), and a copy no index names (Compact), so the next open reads the
earlier file again as it lies, writes none of it, and runs the upgrade again, its compaction
writing over that other file of calls and its copy laid past those bytes. One of 6 or 7 is written under a newly drawn id, and one of 8, 9 or 10 keeps its id. Once a sync
makes that durable, the earlier file of calls and then the kept file the current file does not
name (Version, byte 11) are emptied and synced, and an open that finds, beside a current file of
format 11, a file of calls of an earlier format, one of a higher epoch whose region does not hold,
or one that holds bytes but no header that holds, each read whole (Left), empties it so at its
first fence, once the current file is ordered, and then that kept file. No plaintext then outlives
that fence except the blocks a truncate frees, which the file system holds until it reuses them,
the files of an outbox none of whose files of calls holds, which it writes over as it grows, and
the bytes of format 6 or 7 a copy was laid past, which the copy due at once and the fence after the
compaction after it empty (Compact). An upgrade that fails refuses the open `EMBEDDED_STORAGE`,
whatever failed, a read of a kept run among them. The earlier file of calls and the kept files its
index names are left whole; only bytes no file of calls reads are emptied (the older file of calls,
a kept file no index names). The next open reads it as it lies and runs the upgrade again. A kept item that does not read is
carried (Damaged), so a kept range that does not read refuses no open.

## Call

Each entry is the plain Convex call: the mutation's id, its identity partition, the function's path,
its arguments, the device ids of rows its run inserted, the plain values it left in
each row it wrote, and for a call a client awaits the receipt its commit keeps (runtime/tabs.yaml,
Receipt): the client, its mutation id and the value its run returned, so a receipt
lasts as long as the call that keeps it, whatever empties the store. A call the deployment decides
is one of no inserts and no images (Forwarded).

## Forwarded

A replicated mutation the deployment decides waits at its barrier (mutations/online.yaml, Offline)
as a call in the outbox: the transaction that defers it lays its call under a mutation id of its
own, and the store keeps beside it, in an Origin record of kind `PushForwarded` under that id, the
barrier it waits at and its client's receipt key. Any answer but the store's close settles both in
one transaction. A carry queues it again (Reconcile) only once the store lost that record: while
the store keeps it, the core places it again at that barrier, and a reset's carry, whose core still
holds it, places it among the pushes it replays and keeps its record again
(runtime/kernel.yaml, Barred).

## Files

It is four files beside the pool, the store's path plus `-outbox-0` and `-outbox-1`, the files of
calls, and `-outbox-kept-0` and `-outbox-kept-1`, the kept files (in a browser, four OPFS files
opened with it); `client.reset` deletes them with the store, and an open emptying an unreadable
store leaves them.

## Version

This version writes format 11 alone and reads 6, 7, 8, 9, 10 and 11 (1 to 5 were never released),
6 being 7 with no call naming a receipt: big-endian integers,
checksums the low 32 bits of XXH64 seed 0; a file of calls is a 36-byte header at byte 0, the same
header again at byte 16384, zeros between, then frames from byte 16420; a kept file is frames alone,
read in the format of the file of calls whose kept index names them. The copy is what orders the two
files once a header goes bad, since only the header holds the epoch; 16 KiB apart, no page of the
flash or of a 16 KiB kernel's cache holds both.

| Bytes | Header field                                                                                                                              |
| ----- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| 0–7   | `CEOUTBOX`                                                                                                                                |
| 8     | the version, `0x07` (`0x08` in format 8, `0x09` in 9, `0x0A` in 10, `0x0B` in 11)                                                         |
| 9–11  | zero; from format 8 byte 9 names the other file of calls left, and in format 11 byte 10 the outbox shut and byte 11 its kept file (below) |
| 12–19 | the file's epoch, `u64`                                                                                                                   |
| 20–27 | the region's length in bytes, `u64`: the frames a compaction wrote                                                                        |
| 28–31 | the region's checksum, `u32`                                                                                                              |
| 32–35 | the checksum of bytes 0–31, `u32`                                                                                                         |

Format 8 is 7 with byte 8 `0x08`, byte 9 `0x01` when the other file of calls is left (Left) and
`0x00` otherwise, and bytes 10–11 zero, each header copy 80 bytes, frames from byte
16464, the region's checksum taken over its frames as written, each payload sealed, so no two lays of one
epoch mix and it confirms no guess of a payload without the key, and every frame sealed:

| Bytes | Header field                                                                                                                        |
| ----- | ----------------------------------------------------------------------------------------------------------------------------------- |
| 36–51 | the outbox's id, 16 bytes drawn when its first file is written, which every compaction keeps                                        |
| 52–63 | the copy's nonce                                                                                                                    |
| 64–79 | the copy's tag: AES-256-GCM over no bytes, its additional data the kind 6, the id, 0, then bytes 8–35, and in format 11 bytes 80–87 |
| 80–87 | format 11 alone: the file's length when its outbox was shut, zero otherwise, `u64`                                                  |

Bytes 0–35 keep format 7's layout and checksum, so a build that reads 7 finds a holding header of
another version and refuses it, every byte left (Incompatible). Format 9 is 8 with byte 8 `0x09`
and each payload its records (Records); its header, frame envelope, nonces and additional data are
8's, so a build that reads 8 refuses 9 by its header, every byte left. Format 10 is 9 with byte 8
`0x0A`, whose kept files may hold pairs (Items); a build that reads 9 refuses 10 by its header,
every byte left.

Format 11 is 10 with byte 8 `0x0B`, byte 10 `0x01` when its outbox was shut (closed with its last
sync landed) and `0x00` otherwise, byte 11 the kept file every kept index of the file of calls
names, `0x00` for `-outbox-kept-0` and `0x01` for `-outbox-kept-1`, and each header copy 88 bytes,
bytes 80–87 the file's length when it was shut and zero otherwise, which the copy's tag covers
after bytes 8–35, and its frames from byte 16472. Byte 11 is the kept file the compaction that
wrote the region copied into, else the one the file of calls it compacted names, and `0x00` in an
outbox's first file; only a compaction copies, and a keep or a restore's shelving appends its index
naming the same kept file, so the byte holds for every index the file of calls holds and an open
knows which kept file each file of calls names from the headers it reads (Current, Compact). Its
files of calls may hold items beside their calls (Records), its kept files may hold a row's
deletion, a `rejected` revision and its retraction beside rows and pairs (Items), its kept index
counts the items a copy and the moves since it laid, names each partition a `cleared` named since
(Compact) and names no run `left` (Shelved), and a chunk of a kept file's bytes is sealed under
additional data of its own (Frame), so no chunk reads as an item. A file of 6 to 10 an open finds
current is written again as 11 by the upgrade (Key, Frozen); a build that reads 10 refuses 11 by
its header, every byte left.
This one paragraph and the table rows above are format 11's whole layout: the version that first
writes 11 writes all of it.

## Frame

A frame is its payload's length (`u32`, never 0), the payload's checksum (`u32`), and its payload.
In formats 8 to 11 a frame is its payload's length (`u32`, never 0), a 12-byte nonce, the payload sealed,
and its 16-byte tag; its additional data is the kind 6, the outbox's id, then 1, the file's epoch
(`u64`) and the frame's offset (`u64`) in a file of calls, or 2, the kept file (one byte) and the
frame's offset (`u64`) in a kept file, or 3, the kept file and the offset for a frame a copy carried there
that does not read (Damaged), or, from format 11, 4, the kept file and the offset for a chunk of a
kept file's bytes (Items), so no chunk reads as an item. A nonce is the open's salt with 2^63
plus the count of the outbox's draws, its messages and its id, added into its last eight bytes
(storage/cipher.md, Nonce: Counted), so no outbox nonce meets one of the engine's. A copy re-seals
each frame whose checksum or tag holds and carries each whose does not, its payload sealed under 3 at its length, and
the rest of a run whose length cannot be trusted in such frames of at most 64 KiB (Damaged), so a
copy never makes damage read and never joins it to the partition's next run. In a file of calls of
format 6, 7 or 8 the payload is one UTF-8 JSON object of one kind, and in formats 9 to 11 each record of
kind 1 to 5 holds one (Records):

| Payload                                                                                                                           | Holds                                                                                                                                                                                                                                                                                                                                                                              |
| --------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `{"call":ID,"identity":KEY,"path":PATH,"args":ARGS,"inserts":[[TABLE,ID],...],"images":[...],"receipt":[CLIENT,MUTATION,RESULT]}` | a committed write, `receipt` only for a call a client awaits                                                                                                                                                                                                                                                                                                                       |
| `{"base":[TABLE,ID,VALUE],"identity":KEY}`                                                                                        | a row's base, `VALUE` its plain fields                                                                                                                                                                                                                                                                                                                                             |
| `{"settled":[ID,...]}`                                                                                                            | calls never to replay: answered or cut by a migration                                                                                                                                                                                                                                                                                                                              |
| `{"bound":[[FROM,TO],...],"identity":KEY}`                                                                                        | renames in `KEY`'s partition: a device id to its insert's hosted id, or a recorded insert id to its replay's                                                                                                                                                                                                                                                                       |
| `{"kept":[[KEY,AT,LENGTH],...],"in":F,"left":[[KEY,AT,LENGTH],...],"laid":N,"moves":M,"clears":[KEY,...]}`                        | the kept index (Shelved): the runs of kept file `F` that hold each partition's kept items, and, `left` only when it names any, the runs of the other kept file still of format 6 or 7, which no index of format 11 names; from format 11, `F` the header's byte 11, the items the last copy laid, the items moves laid since, and each partition a `cleared` named since (Compact) |

## Records

A payload of format 9, 10 or 11 is one or more records, each its kind (one byte), its body's length (`u32`)
and its body, so a commit's frame holds everything its transaction wrote under one seal. A payload
whose first byte is `{` is one record of the table above, as every frame of formats 6 to 8 is.

| Kind   | Body                                                                                                                                                |
| ------ | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0x01` | `{"call":...}`, a committed write (Call)                                                                                                            |
| `0x02` | `{"base":...}`, a row's base (Base)                                                                                                                 |
| `0x03` | `{"settled":...}`                                                                                                                                   |
| `0x04` | `{"bound":...}`                                                                                                                                     |
| `0x05` | `{"kept":...}`, the kept index                                                                                                                      |
| `0x06` | `{"row":...}`, `{"gone":...}`, `{"rejected":...}`, `{"retracted":...}` or `{"cleared":...}`, an item its commit carries (Items, Kept), format 11 on |
| `0x07` | a committed write in the value codec (Coded)                                                                                                        |
| `0x08` | a row's base in the value codec (Base)                                                                                                              |
| `0x80` | the store the batches after it are of: its 16-byte id (Batch)                                                                                       |
| `0x81` | a batch: `u64` sequence, `u64` synced, then the engine's operations as its log frame lays them, as one LZ4 block, then their length, `u32` (Batch)  |

A kind from `0x80` is the store's, its body of the store's layout and never frozen: a version that
does not know it passes it over, as it passes the store it cannot read (Recovery). A kind below
`0x80` no version holds refuses the open as a frame of another kind does (Incompatible).

## Coded

This version writes each call as a record of kind `0x07`, laid once from the bytes its commit coded
and never as JSON text: in the value codec's primitives (`crates/value`: a count or length an
unsigned LEB128 varint, a float its eight little-endian bytes, a row's id the codec's id, a value its
canonical encoding), the mutation's id, its partition and the function's path, each a length and
UTF-8 bytes; the arguments, a value; the inserts, a count, then each table's name and the row's id;
the images (Images), a count, then each one `0` with its table and row for a delete, `1` with its
table, its row, its creation time as a float and its plain fields as a value, or `2` with its table,
its row, its creation time, the row's key (the id the store holds the row by, as the codec's id),
the fields its write set as a value, and the count and names of the fields its write removed: what
its write changed against the newest base of its partition, table and key laid before it (Base);
then `0`, or `1` with the receipt's client, its mutation id and its result as a value (Call). An
image of a row the call inserts, or of a row the store holds no base of, is whole; any other is
`2`, so k writes of one d-byte row hold its d bytes once and each write what it changed. A
compaction or a rejoin lays every live call coded, one of an earlier kind read whole first, its
images rebuilt from the bases it stood on; a coded call no rename reaches is copied as it lies.
A coded call holds what its commit sent and nothing the store learns after: the hosted id of each
row its commit had one mapped for, plain fields without collaborative values, and kind `2` images
against their bases; the device's form of the same call is the store's (Frozen).

## Batch

Each commit of the store writes its engine batch (storage/durability.md, Atomicity) as a record of
the one frame that holds what its transaction wrote to the outbox: its calls, `settled`, `bound`,
item and framing records, then a store record when the file's last names another store, then the batch. The
outbox is the engine's log: one write and one seal a commit, and no file of its own beside it, its
batch packed and its frame laid through two buffers, beside the lists of the frame's pieces and
records, all four kept by the outbox from one append to the next as the engine keeps its staged
writes (storage/segments.md, Staged). A
batch states its sequence, one past the store's last, and the first sequence no sync had covered
when it was laid. The store's open replays its batches from the first log frame its manifest names
(its frozen log's while a fold is under way) on; one out of sequence, or a store needing a batch the
outbox no longer holds, is the store's bytes lost (storage/end.md, Torn), since the outbox was
ordered before every manifest naming the batches after it (Recycled). An open whose current
file's frames end at a read that failed, or that finds a file of calls a read of which fails whose
header does not hold or names a later epoch than the current's, refuses the store's open
`EMBEDDED_STORAGE`, every byte left and no header written, whatever the store replays or an emptied
store does not, since the batches and items past it may be the store's; the next open reads again
(Left), so no store serves while a file of calls that may be newer than its current one does not
read: its open refuses.
A batch's operations are packed behind themselves with their size after them, the size the count the
packer appended and never the one it declared, so the frame names the bytes it packs whatever the
two say.

## Recycled

A batch is dead once the store no longer replays it: each below the first log frame its manifest
names (its frozen log's while a fold is under way), retired by the publish that names the segment
it folded into, every batch once a clear empties the log, and every batch of a store other than the
file's last store record. A freeze orders the outbox before the manifest naming the next log
(storage/durability.md, Order), so no manifest names a first batch a power cut can take from the
outbox. Dead batches and store records count as dead bytes, which a compaction reclaims (Compact;
storage/maintenance.md, Recycle).

## Items

A kept file holds items, each reached only through the kept index: a frame whose payload is one
UTF-8 JSON object of one kind, a file's followed by its bytes. A file of calls of format 11 holds a
`row`, `gone`, `rejected`, `retracted` or `cleared` item too, as a record of kind `0x06` whose body
is the same object, in the frame of the commit that wrote it (Kept); a kept file holds no `cleared`.
A revision's item is its own kind, never a row of the store's revisions table, so the table's
name and fields stay the store's layout (mutations/revisions.yaml, Kept).

| Payload                                                                                                          | Holds                                                                                                                                                                                                                                                                          |
| ---------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `{"row":[TABLE,ID,VALUE],"identity":KEY}`                                                                        | a kept row (Kept), `VALUE` its fields and `_creationTime` as Convex JSON                                                                                                                                                                                                       |
| `{"file":ID,"identity":KEY,"meta":[TYPE,SOURCE,CREATED],"size":N}`                                               | a kept file (Kept): its content type and source or `null`, `sealed` for a sealed file (fields/sealed.yaml, Stated), its creation time, and its `N` bytes as the chunk frames after it                                                                                          |
| `{"pair":[TABLE,FROM,TO],"identity":KEY}`                                                                        | a kept pair (Kept), format 10 on: a device id `FROM` of `TABLE` and the hosted id its row is filed under, or the id a replay minted again for it                                                                                                                               |
| `{"gone":[TABLE,ID],"identity":KEY}`                                                                             | a local table's row deleted (Kept), format 11 on                                                                                                                                                                                                                               |
| `{"rejected":[TABLE,ROW,REV],"identity":KEY,"mutation":ID,"created":TIME,"code":CODE,"data":DATA,"value":VALUE}` | a `rejected` revision (Kept), format 11 on: revision `REV` of row `ROW` of `TABLE`, the mutation that wrote it, its creation time, the refusal's code and data or `null`, and the fields its write left as Convex JSON, `null` for a delete and absent where no base held them |
| `{"retracted":[TABLE,ROW,REV],"identity":KEY}`                                                                   | a revision no longer `rejected` (Kept), format 11 on: it left `rejected` or was removed                                                                                                                                                                                        |
| `{"cleared":true,"identity":KEY}`                                                                                | a partition cleared (Kept), format 11 on: no item of `KEY` before it stands, of any kind                                                                                                                                                                                       |

A chunk frame's payload is the file's bytes as they stand, never encoded, sealed under 4 from
format 11 (Frame); the chunks after a file's
item hold its `N` bytes in order, each of any length, so a keep or a restore holds one chunk at a
time, never the file.

## Shelved

The newest kept index a file of calls holds names, by partition, each run of bytes of one kept file
that holds kept items whole: every item lies in one run, read from its start, and a partition's
rows and revisions lie in runs apart from its files and pairs, so a restore's shelving drops these
alone (Restored). An open reads no kept file, and a restore reads only its partition's runs. An
index of format 8 to 10 may also name, left, a partition's runs of the other kept file still of
format 6 or 7: the whole partition, once the upgrade to 8 could not read one of its runs, so its
items keep their order. The upgrade to 11 copies them before the partition's other runs (Key), so
no index of format 11 names a run left.
A copy of a frame that failed drops what it staged, so it leaves no dead bytes for the next to pass.

## Damaged

A kept item that does not read (its length, checksum or tag fails, its payload is no item of its
partition, or a file's chunks fail or do not make its size) is passed by its length, or with the rest of its run when its length cannot be trusted, and never stops what reads:
every other item restores, every later write lands. A rewrite carries the rest of a run unread, and a
frame inside it may be a row newer than a copy the rewrite moved past it, read by no later open
either; no version scans past damage. A copy carries each frame that does not read, sealed under 3
at its new place, its bytes as they lay, and the rest of a
run whose length cannot be trusted so too, in frames of at most 64 KiB that each read as one damaged
item. A copy lays a kept file's item with all its chunks or not at all: where a chunk does not read,
the item and every chunk of it go as carried frames, so no item names more bytes than follow it and
no chunk is read as the item after it. No reader opens 3, so a carried frame is damage at every later place and holds no plaintext.
A read that fails is never damage: it fails what reads (a restore, a rewrite (Renames) or a copy),
which leaves those runs where they lie and named (Compact), what called it going on, and the next
one reads them again; one in the upgrade's copy refuses the open (Key). Its bytes stay named, a compaction and a copy carrying them, and each restore of the
partition reports them on the core's trace, as its `store.restore` span: a report, refusing
nothing, so no code a call answers names it.
A run never joins another, since it may end in bytes whose length cannot be trusted, which never
reach into the next.

## Args

`ARGS` is `convexToJson` of the arguments in a record of kind `0x01` (the value itself in one of
`0x07`, Coded), an argument already mapped written as its hosted id; `inserts` lists inserted rows
in order; every id is named as `ARGS` names one.

## Images

An image is `[TABLE,ID,CREATION,VALUE]` for each row written outside the component's tables, or
`[TABLE,ID]` for a delete, `VALUE` the row's plain fields as Convex JSON without `_id`,
`_creationTime` or collaborative values, so a commit reads none of the outbox and digests nothing.
An image of format 8 or before may be `[TABLE,ID,CREATION,SET,UNSET]`: the newest earlier `base` of
its `KEY`, `TABLE` and `ID` less each `UNSET` name and with each `SET` field.

## Base

A base is the whole row an image sets and removes against. Formats 9 to 11 write it as a record of kind
`0x08`: its partition, the row's table and its key, each a length and UTF-8 bytes or the codec's
id, and its plain fields as a value, each id they name written as `ARGS` names one. It rides the
frame of the first call whose commit queued the row since its partition's queue was last empty,
before that call, and the store's queue keeps the same row as its own base, so a commit reads none
of the outbox; a call the outbox already holds, queued again (Reconcile), lays the bases its commit
keeps beside no call. A base of format 9 to 11 lives while a live call stands on it, or while it is its
row's newest and its partition holds a live call, since the store's next write of the row stands on
it until its partition's queue empties, which holds a live call while it holds a push (Invariant):
it outlives every call that stands on it. A compaction lays each base before the first live call
standing on it and every other live one after the calls, so each call stands where it lies on the
base it stood on; one of a format before 9 it lays none of, since it lays each call of that format
whole. A base rot took (Rot) takes the image of each call standing on it, which reads as no image.
A partition that holds no live call holds no queued push, so the store keeps none of its bases and
no later call stands on one. The revisions table's images reach no call, so neither do their bases.

## Index

Memory holds no per-row state of the outbox but, while an open rejoins a left file (Left), the calls
the current file names and what the left one holds: its byte counts, its renames, its kept index and
where each live batch lies stand alone, and each live call, base and framing is read from the current
file when something asks for them. An
open's reading stays for the carry after it, a carry holds what it reads until its end (Reconcile)
and a compaction reads what it lays, holding the rows while it runs, so unsynced rows hold nothing resident and only an open, a
carry or a compaction costs what the file holds.

## Renames

An id reads through every rename chaining from it. A rename is bound in the partition whose write
minted the device id it renames, and a row of another partition that holds its spelling names no row
there, as its store's own references leave it; a compaction writes each kept row of a partition that
bound renames since the region again at the end of its kept file, read through them, each of its
`rejected` items with its `VALUE` read through them and its `ROW` as filed (mutations/revisions.yaml,
Denial), and each of its `gone` and `retracted` items as it lies, all in the order they held, after
the move dropped the runs of every partition the region clears, and names those runs instead of
the partition's row and revision runs, its file and pair runs named as they were (Shelved), the
kept file ordered before the region's header (Kept). A partition the rewrite cannot read, or every partition while a restore holds the
runs still (Restored), keeps its runs, and its renames are written again in the region as its
`bound` frame, so the compaction goes on and the next one rewrites it.

## Current

The current file is the file of calls whose header names the other left and whose region holds,
else the file of calls of the higher epoch whose header and region checksums hold; a header holds
when either copy does, and one of which neither does is no file. An open reads both
files' headers and then, a window at a time, only the files from the newest down to the first whose
region holds, so the file a compaction left behind costs no open. One whose newer file's region
does not hold reads the file a compaction left behind as current, the newer abandoned, emptied at
its first fence (Key), and every kept run its index names still whole, since no kept file is
emptied while a file of calls names it (Compact; `lean/Embedded/Shelf.lean`, `truth`). Where the
current file is of format 11 it writes again a copy of its header that does not hold, before the
first sync covers it, since a crash between the copies or rot would otherwise leave one for as long
as the file stays current; a current file of format 6 to 10 stays current only until its upgrade's
header is synced (Key), so the open writes neither of its copies, and one that does not hold stays
as it lies, the other read in its place. A read of a header copy that fails at an open is a copy that does not hold; a file of calls neither of whose copies holds, one for a read that failed, or a read of whose region or frames fails, is left or refuses the open (Left), never a file that does not hold or a torn tail.
Once a read of a window of frames has failed at an open, each read takes only what the next frame
needs, so the frames end at the one the failure lies in.

## Tail

Frames are read from the header on, through the region and the appends after it, until the first
whose length or checksum fails and is not rot (Rot): a torn tail. A read that fails ends no tail:
the file is left, or the open refuses (Left).

## Rot

Past the region, a frame whose checksum or tag fails, whose length lies within the file and the
frame right after which holds, is rot, never a torn tail: appends are written in order and an open
cuts past the last frame it read (Cut), so nothing that holds lies past a torn tail. The open passes
it by its length, its bytes dead, and reads on: every frame before and after it that holds is kept,
the calls they hold live and replayed once their store is emptied. What it held is lost, whichever
records: a call, a `settled`, `bound` or kept index, a framing, a store record, a batch. A replay of
the store the file names last reads on only when every batch it replays lies past the last rot
passed since a record named that store, so the rot held none of them; any other replay while such
rot lies in the file refuses corrupt (storage/end.md, Torn), the store emptied once and its open
replaying nothing (Recovery), since a store record the rot took may have named the store the batches
after it are of. A record naming another store ends what rot before it can take, every batch before
it being dead (Recycled). A frame of the region that does not hold fails the region (Current). Rot
of a frame's length, or of the file's last frame, is a torn tail by the framing and is cut as one
(Cut); a write the platform landed past a frame a power cut tore reads as rot, its store emptied and
every call it kept replayed. A store whole past rot sends its queued pushes as ever, one whose call
the rot took then kept by the store alone, and re-keeps its rows and revisions in the compaction that drops the rotted frame, since the rot
may have taken a newest item (Kept). A compaction lays no rotted frame, and until one runs
each read of the file passes the frames its open passed.

## Left

A file of calls a read of which fails is never emptied, cut or written over, so no write is lost to a
read that fails. An open that finds one whose header does not hold, or that names a later epoch
than the current's, or whose current file's frames end at a read that failed, writes no header and
refuses the store's open (Batch), every byte left: the file may hold batches and items the current
one lacks, and a header naming it left would make the older file current at every open after it
(Current). Such an open reads the file a compaction left behind as current until it refuses, and
the next open reads both again (`lean/Embedded/Shelf.lean`, `Step.fallback`, `Step.rejoin`).

One of the earlier epoch, whose header holds and a read of whose region or frames fails, is left:
the open leaves it whole and writes the current file's header again, both copies, naming it left
(Version), synced before any later frame, and the store serves from the current file. While it is
left nothing compacts, no copy runs, no restore reads a kept run, no kept file is emptied, and no
keep runs nor is a store this build reads emptied, since a keep runs a due compaction first and an
emptying waits on its re-keep and fence (Kept, Restored): the current file grows by each append. Each open reads the left file again, and once it reads whole,
each live call it holds that no frame of the current file names, as a call or `settled`, is
appended to the current file coded (Coded), read through every rename, after the bases it stands
on, or whole once the current file holds a base of a row it stands on, its receipt with it, its
framing, and the renames it bound that the current file lacks, but no item and no batch: the
compaction that made the current file laid every live batch and moved every item of the frames it
read, and kept those of the frames appended after it began as records (Kept). The current file is
then synced, the left file emptied and synced, and the header written again naming none, so a power
cut between them rejoins nothing twice (`Step.leave`, `Step.join`). While any file is left, no step
reads a kept run or changes a kept file but by appending to it (`left_reads`).

An open that finds both files left refuses `EMBEDDED_STORAGE`, every byte left, and the next open
reads again. So does one whose current file is of format 6 to 10 beside a file of calls a read of
which fails, writing no header: the upgrade's compaction writes its region over that file (Key),
and the store opens only once the upgrade ran. Once that file reads whole, the open reads the files
again: it picks the current file over both headers (Current) and upgrades from that file alone,
appending nothing to either. A file of the earlier epoch holds no live call the current one lacks,
since the compaction that made the current file laid every live call, and one of the later epoch
that reads whole holds the newest region that holds, so it is the current file; either way the
upgrade's compaction writes over a file holding no call the current one lacks, and this version
writes no frame of format 6 to 10.

## Cut

An open zeroes every byte of a current file of format 11 past the last frame it read, to its end once a read
past that frame fails, unless a read of its frames failed (Left), ordered before any later write, so an append never lands in front of a stale frame a power cut kept, which would read as its
successor. Rot it passed lies before that frame and is not cut (Rot). A current file of format 6 to
10 is not cut: no append lands in it, the upgrade's region in the other file being the next write
(Key).

## Reserve

The current file holds zeros past its last frame, at least 64 KiB ahead, so an append grows no file
(storage/maintenance.md, Growth): the store's maintenance step writes 64 KiB once fewer lie ahead,
and a header or a region 128 KiB, so the first append after it calls for no step; a zero length ends
the reading (Tail).
The reserve is one WebAssembly page, 64 KiB, which bounds what an open reads past the frames and the
dead bytes a compaction waits for. Zeros never read as a frame, so writing them needs no sync.

## Live

A call is live from its frame until a `settled` names it, a second frame for it is dead, a base
lives as Base states and a framing while its call lives, and a batch is live until
it is dead (Recycled). A kept file or pair is live while the newest kept index names the run it
lies in and no `cleared` of its partition stands after it, a row's or a revision's item while it
stands too (Kept), in a run or as a record in a file of calls, and a `cleared` while its record
lies in the current file of calls;
the bytes of a kept file no run names are dead.

## Incompatible

A holding header of another version, or a holding frame of another kind, refuses the open
`EMBEDDED_STORE_INCOMPATIBLE`, every byte left, the store's own too: the store is not emptied
(Recovery).

## Append

A commit appends one frame forward, its records and its batch, O(1) a call, never rewriting the
file: k writes of one d-byte row hold its base once and each write what it changed until the calls
settle, each reading none of the outbox and taking no digest (Images, Coded). Every argument is copied from where it lies through one buffer of at most a piece
(64 KiB), written whenever full, and a frame's checksum is taken over it there, so an append holds no
copy of it and a commit shorter than a piece is one write; a write torn across pieces fails its
frame's checksum (Tail).

## Compact

Once dead bytes of the current file of calls (settled calls, unused bases, older kept indexes,
`settled` and `bound` records, items, dead batches and store records) match live ones, the kept rows it
must write again (Renames) and a reserve's worth, or once a copy of the kept file is due and can run
(no file of calls is left, no restore holds the runs still, every index landed since the last fence
or barrier names one kept file (storage/lifecycle.yaml, Copied) and neither file of calls names the
other: below), or once the file of calls a compaction left behind names a kept file the current
one does not (below), the next append, or a restore once its index lands, first writes the store record and its live batches in sequence, then the live calls, each
coded (Coded), after the bases it stands on (Base) and before its framing, renames applied, the
other live bases, and the kept index, as the other file's region under the next
epoch, past every epoch a header read names, a piece at a time, header last (its two copies in one write), then its own frames after them: at most about twice the live
calls and the reserve, each byte copied a constant number of times. A compaction runs in
shares, one before each append once it is due, never whole inside one: its work (the read below,
when the rows are not held, and the live bytes it copies) is spread over the live bytes appended
while it runs, as a sort's over the memtable's room (storage/segments.md, Sorted), each share at
least one frame, and the frames appended to the current file after it began are copied after the
reserves, so the region's header, written last, names every frame the current file held when it
was written and the bytes laid are those a whole compaction lays, but for the items of those
frames, which stay records until the next compaction moves them (Kept); a share is the append's work, so
no append pays for the others' dead bytes, and the file grows by at most the live bytes again
while one runs. A change of the kept index while one runs (a keep, a restore's shelving) drops what it laid, which no header names, and the next due append begins it
again. An append that lays a kept index takes no share, so the index lies in the current
file before any region that names the current file's frames ends. A close drops one under way, which no header names either; the open's replay, which has
read every frame and retired the batches below the store's floor, runs a due compaction whole,
since its cost lies within the bytes the open read, so a device reopened more often than a
compaction's shares take still compacts, and the appends after it pay none. Without the rows (Index) a
settled call counts as its share of the live calls' bytes, each call a mean's worth, the live batches
and the kept index counted apart, which a retired batch or a new index takes out, and the first shares
of a compaction read the file for the exact bytes; one that finds none due waits until the file grew
by what it found live, so a count that reads wrong costs no more than the bytes written since. A compaction that fails leaves
the other file empty, synced, since a write that failed may have landed whole. No compaction runs while a file of calls is left (Left). Items a newer one stands over and the
runs a move dropped are dead bytes of the kept file that no count of bytes knows, since a `gone` or
a smaller row frees more than its own bytes, so the kept index counts items: a copy of the kept file
is due once its `moves` exceed its `laid`, or its `clears` names a partition, or once its `laid` is
0 while the kept file holds bytes: no copy laid that file from its start, which the upgrade leaves
when it copied into a kept file that already held bytes (Key), whatever it copied, and which every
other index leaves only with its `moves` past its `laid`; or, for the bytes no item counts (a
shelved partition's, a large file's chunks), once the kept file's bytes no live run holds match
those runs and a reserve's worth (Reserve). The first compaction
that runs while one is due, no file of calls is left and no restore holds the runs still (Restored)
copies them to the other kept file, each partition's rows and revisions in runs of their own and
its files and pairs in others (Shelved), then moves the region's items past them (Kept), orders
that file before the region's header, and the index it then writes names it, with `laid` the items
the copy laid, the frames it carries (Damaged) among them, and `moves` and `clears` only what that
move adds; every move adds the items it laid to `moves`, and every partition a frame of its region
clears to `clears`, dropping the partition's runs; every other write of items into the kept file
adds the items it lays to `moves` too: a keep and a rewrite of a partition's renamed items
(Renames). So `moves` passes
`laid` once the kept file's dead items match its live ones, with no count of bytes, and a copy that
cannot run, or fails, stays due. Each copy lays at most the items the last laid and those moved since
(`lean/Embedded/Shelf.lean`, `copy_cost`). A copy due that cannot run makes no compaction due, so
no append begins one that cannot copy; the copy waits for the one that can. A copy overwrites
only a kept file no index a power cut can read may name and neither file of calls names (its
header's byte 11, Version): from an
open until its first fence or barrier that is neither, and after one every kept file an index since
names stays so until the next, since a barrier lands nothing written after it before what it
ordered (storage/durability.md, Barrier); a copy that cannot run, or fails, leaves the runs where
they lie, and what it wrote, or what a compaction that then failed left of its copy, goes at the
next fence or barrier, since no index names it (storage/lifecycle.yaml, Copied). A kept file is
emptied once a fence or a barrier ordered an index naming none of its bytes and the file of calls
that replaced each one naming it, no file of calls is left and neither file of calls names it, and an open's first fence or barrier, after the open
synced all its current file holds, header too (Rewritten), empties the one neither names: the kept
file a copy retired stays, named by the file of calls the compaction left behind, until the next
compaction writes over that file, so an open whose newer region does not hold reads the older file
of calls with its kept runs whole (Current). That compaction is due from the copy on (above), so
it begins at the first append once a sync made the copy's region durable (Synced), and the fence
after it empties the retired kept file, what a `cleared` dropped with it, at the cost of one copy's
dead bytes for one more compaction (`lean/Embedded/Shelf.lean`, `copied_clean`, `cleared_gone`;
no step writes over a slot a file of calls on disk names, `spares`). The emptying is
ordered behind what it waited for at a barrier and synced at a fence, so the truncate itself is
durable.
A compaction runs only once a sync has made the current file the one a power cut keeps.

## Withdrawn

An append's write is its last step that can fail, so a failed append takes nothing in: what its
write may have laid is cut (the file back to the bytes it held, zeros past its frames) and synced
before the failure is answered, so a commit whose batch it carried fails whole, nothing of it in
the store or the outbox, answered the outbox's error; a cut that fails answers
`EMBEDDED_COMMIT_INDETERMINATE` and ends the instance. The cut writes only over bytes the file
already holds (the zeros a reserve wrote ahead, storage/maintenance.md, Growth), so a disk that
writes in place (ext4, f2fs, NTFS) takes it when full, and a write a full disk refused answers its
call `EMBEDDED_STORAGE` with the `refusal` `full` (errors/codes.yaml, Storage), the instance serving
on; a copy-on-write disk (APFS) may refuse the cut too, and that call answers
`EMBEDDED_COMMIT_INDETERMINATE`.

## Synced

A compaction runs only after a sync made the current file durable, whatever is live, since it
overwrites the file a power cut falls back to (`lean/Embedded/Shelf.lean`, `Step.compact`); the file it leaves keeps everything until
the next. An append that finds one due before then begins none, and none asks a fence for it: it
waits for the next fence that syncs the current file (a fence asked, storage/durability.md, Asked;
a flush; a close), after which the next append begins it, so the file grows by no more than the
appends since the last fence. An open's replay, which runs one whole, syncs first.

## Order

A transaction's records ride in its commit's frame with its batch (a call with its push, a `settled`
with its settlement, a `bound` with the settlement mapping its rows, a framing with the send that
stamps it, an item with the write of its row, a `cleared` item with its clear), none on rollback, and a transaction that writes the store nothing appends them as a
frame alone; so a power cut keeps a commit's records exactly when it keeps its batch. Every fence (a
flush, a close, a FULL commit) syncs the outbox, the log's one file (storage/durability.md, Fence);
an open that wrote its current file again synced it before it returned (Rewritten), so the first
fence after it syncs nothing it holds. A
failed sync or order of the outbox ends the instance. A kept index written ahead of those frames
stays: its sync may already have emptied the kept file the one before it named.

## Rewritten

An open of a current file of format 11 writes every byte of its frames its scan kept back in place, a copy's worth
at a time, then its header from the bytes it decoded, and syncs the file before it returns: a sync
that failed may have left those bytes only in the platform's cache, marked written though no disk
holds them, and a later sync on the reopened file reports nothing of that (Linux clears the error
once one descriptor saw it). Written again, they are dirty once more, so the open's sync makes them
durable or fails and refuses the open, and no commit a reopen answers as landed rests on bytes only
a cache holds. A frame ending before the file's end it scanned is a read that failed. The copy of
the header that held is written last: where the first held, the frames, the second, an order and
the first; where only the second held, the first and an order before anything else, then the
frames and the second. So no write reaches a copy that held, or a sector it lies in (the second's
is the first frame's), before the other is written and ordered, and a power cut leaves one holding
(Current) even on a disk whose write in flight fails every sector it touches; a frame written again
over the bytes it held reads as it did on a disk that writes a sector whole. A clean close is the
one event that tells an open the last sync held: once its last sync landed, the close writes the
header shut at the file's length, the copies ordered apart, and syncs it, and the first write after
an open that read it shut writes it open first, ordered before that write (storage/lifecycle.yaml,
Shut). An open that reads it shut in both copies at the file's length, nothing past its last frame
to cut, writes and syncs nothing: no byte the file holds then rests on a sync that failed
(`lean/Embedded/Shut.lean`, `shut_safe`). Every other open of a format-11 current file, after a
crash, an end with no close or a close that failed, rewrites, costing one write and one sync of the
current file beside the read of it, the file a compaction keeps near twice its live bytes
(Compact). An open of a current file of format 6 to 10 rewrites none of it: its upgrade lays what
the open read as a format-11 region and syncs it before the open returns (Key), so no call the
open answers rests on bytes only a cache holds, and a power cut before that sync leaves the earlier
file as the disk held it, read again by the next open.

## Invariant

After any power cut every queued push is live in the outbox, and a live call the store holds no
push of is one whose store was emptied or one waiting at its barrier (Forwarded): the store is the replay of the batches the outbox kept, so it holds a
commit exactly when the outbox holds its records, and a caller answered a failure never sees its
write replayed.

## Stale

The store records no position of the outbox: one file holds both, so no open reads the outbox
behind the store, and a frame rot takes is passed, a store whose batch it may have held emptied
(Rot). A call the store answered is settled in the commit that drops its push, by the
`settled` record riding its batch; an answer to a call that is not live (Live) finds no push to
drop, appends nothing and is answered absent. A clear, whose partition's live calls the store then
holds none of but those its queue keeps (sync/auth/partitions.yaml, Clear), fences first and leaves
them live in the outbox until its carry replays them (Reconcile).

## Recovery

The outbox is read before the store, and a store this layout cannot read is emptied and opened afresh,
once.

## Kept

What no page brings back and only the store holds is kept in the outbox, in every partition, so an
emptying loses none of it, whatever empties the store: each row of a local table and each `rejected`
revision (mutations/revisions.yaml, Kept) from the commit that writes it, and each file stored on
the device whose upload waits and each pair and rename keyed by a device id (storage/ids.md, Reset)
from a keep before an emptying of a store this build reads.

A commit that writes a local table's row carries the row's item, its values as the commit left
them, one that leaves a revision `rejected` its `rejected` item, one that deletes such a row its
`gone`, and one that moves a revision out of `rejected` or removes it its `retracted`, each a record
of kind `0x06` in the commit's frame (Records), so a power cut keeps an item exactly when it keeps
the commit (Order) and no commit pays a sync of its own. A clear (sync/auth/partitions.yaml, Clear)
carries one `cleared` item of its partition instead of an item a row. A schema change that drops a
table carries none, its rows staying kept as a restore keeps a row the schema no longer declares
(Restored); a cutover carries, in its commit, the `row` item of each row the candidate holds of a
table it declares local that the schema before replicated, and the `rejected` item of each
revision its queue policy left `rejected` (storage/migration.md, Policy), since no commit of the
active generation carried one; nor do a migration's copy into its candidate generation and its deletion of the replaced
one (storage/migration.md, Candidate, Replaced), whose rows are otherwise the rows kept, nor a restore's writes,
since what they write is what its items hold. A key's newest item stands and every older one is
dead, as is every item of a partition before its newest `cleared`, of any kind, items ordering as
the kept index names their runs and then as the file of calls lays them. So every header a power cut
or a fallback (Current, Left) can leave reads, from its kept runs and its records, exactly the rows and revisions its commits
wrote, whatever moved or was copied before it, but for what rot took and no re-keep wrote back
(`lean/Embedded/Shelf.lean`, `truth`).

A compaction moves the items of the frames its region covers, read through every rename: for each
partition one of those frames clears, it drops the partition's runs from the index, every item of
it before its newest `cleared` going with them, and names the partition in the index's `clears`
(Compact); then it writes each key's newest item after its partition's newest `cleared`, a `gone`
or `retracted` included and no `cleared`, to the end of the kept file its index names, orders the
kept file before the region's header, names them in the index it lays and lays none of them as a
record; the frames appended after it began, which it copies past the reserves, keep their items as
records (Compact). A copy of the kept file (Compact) lays each key's newest item but none whose
newest is a `gone` or `retracted`, each live file with its chunks, each live pair and each carried
frame (Damaged), and no `cleared`, since nothing it lays stands before one. A move and a copy read
as what they replace, a move lays nothing of a cleared partition written before its `cleared`, and
the copy that follows and the fence after the next compaction leave no such item on either kept
file (`lean/Embedded/Shelf.lean`, `move_look`, `copy_look`, `cleared_drops`, `cleared_due`,
`copied_clean`, `cleared_gone`). An item stays named while it stands, whatever a restore wrote (Restored).

A compaction whose region drops a frame rot passed (Rot) re-keeps in that region, so the re-keep
lands with the dropping under one header: past the items it moves, for each local row and `rejected`
revision whose newest item disagrees with the store, it writes the store's, or a `gone` or
`retracted` for one the store lacks, wherever the store is the truth of it: a revision, or a row of a table the schema declares
whose newest item's value its validator takes, in a partition that owes no restore, one the store
holds, or one deleted while its partition owed a restore (Restored). It compares the store with
the kept runs and the records it moves, and writes no `gone` for a row the schema refuses, which only
the kept file holds, so rot that took a `cleared` leaves such rows standing, as it does kept files and
pairs: those, and every item rot took from a store this build cannot read, are lost
(`lean/Embedded/Shelf.lean`, `rekeep_loses`). It reads the kept runs and the store's local rows and revisions for that, at this
compaction alone, and writes no `cleared`; the store, which replayed every batch it holds, is newer
than any item the rot took. A power cut before the header passes the same rot at the next open,
which re-keeps again from what it then reads, and once a fence made the header durable no open
re-keeps until rot strikes again (`lean/Embedded/Shelf.lean`, `rekeep_holds`, `rekeep_once`). An
open that passed rot runs this compaction whole in its replay (Compact), unless a file of calls is
left, when it waits as every compaction does (Left); commits meanwhile carry their items as ever. A
store the rot emptied (Rot) re-keeps nothing: what the rot took of its rows is lost with the batches
that held them.

Before an emptying of a store this build reads (sync/reset.md, Epoch), the outbox takes, in frames
written outside any transaction and made durable by one fence, each file stored on the device whose
upload waits, with its bytes, one deleted while its upload waits not kept, and each pair and rename
keyed by a device id, read in one walk of the partition's lineage entries. A store this build cannot
read (another layout's, or bytes a checksum refuses: storage/end.md, Corrupt) is emptied with no
keep, its bytes unreadable: of what only it held, the rows and revisions its commits kept survive
it, and its waiting files and pairs do not. A keep waits while a file of calls is left (Left), and
first lands any kept index waiting and runs any compaction due, so what it then appends moves nothing; it writes its items at the end of the kept
file, orders them, then appends the kept index naming them with every run before; a keep that fails
empties nothing, so its items are dead and an index it appended is written over, synced, by the one
before it. Once a sync made a keep's index durable, nothing writes the one before it again.

## Restored

A restore runs only in a partition its store owes one. The setup of every store nothing laid out
(storage/migration.md, Setup), which an emptying leaves, writes in its commit that the store owes a
restore in every partition, a fact of the store no schema change ends; a clear ends what it owes
in its partition, and a partition's restore ends it in a commit of its own once the index shelving what it restored has landed, synced, or at once when it shelves nothing. A crash before that commit restores again at the next open, which finds what
it wrote held and writes nothing, and an open of a store that owes no restore reads no kept run.

The store holds only the schema it stands on, so it cannot tell a table declared again from a new
one. A schema change that declares a local table the schema before did not (a new one, one an
earlier schema dropped, or one it replicated) or changes a local table's validator writes in its
cutover's commit that the store owes a restore in every partition, as the setup does, so the rows
an earlier schema refused are written back and no re-keep writes a `gone` for a row the store lacks
only because that schema refused it (Kept). One that drops a local table or declares it replicated
owes none: its rows leave the store and stay kept, unwritten, until a later schema declares the
table local again. A changed validator that a row the store holds fails refuses the change
`EMBEDDED_DEFINITION` (storage/migration.md, Failure), so no change leaves the store a row its schema
refuses; a kept row the store does not hold that the validator refuses stays kept and unwritten.
Before a cutover commits any schema change (storage/migration.md, Candidate), the store syncs and
runs a compaction whole, so every item lies in a kept run and every rot passed is re-kept when the
schema switches: what a restore reads lies in the kept runs, and no record of a row the new schema
refuses stays outside them (`lean/Embedded/Shelf.lean`, `Step.declare`). A
compaction that fails, or a file of calls left (Left), which no compaction runs past, refuses the
cutover `EMBEDDED_STORAGE`, the active schema kept, and the next install runs it again.

An open that empties a store runs a compaction whole in its replay before the setup's commit, which
moves every item its file of calls holds into the kept file (Kept), so every item a restore reads
lies in a kept run, and no restore runs while a file of calls is left (Left). A compaction that
fails, or a file of calls left, refuses the open, the store emptied and no setup committed, so the
next open empties it again, as one does after a power cut anywhere before that commit (`lean/Embedded/Shelf.lean`,
`empties_again`). An emptying of a store this build reads waits while a file of calls is left
(Left), its keep and compaction waiting, and until no header a power cut can leave passed rot: the re-keep and the fence after it land first, since an emptied store re-keeps
nothing. It fences the current file of calls before it empties the store, even when no rot was
passed and its keep writes nothing, so the store goes only once every commit before the emptying,
and each item it carried, is durable. A restore keeps
nothing: a row it still writes is one no commit since touched, since a commit writes or deletes
only a row the store holds, inserts a row under a new id, or clears the partition, which ends what
it owes. A delete in a partition that owes a restore records the row's id in the store, in its
commit, and the restore writes no row so recorded (`skipped_gone`); a write of the row again, a
revision refused again under its id among them, drops its id, and the end of the partition's debt
drops them all, so they hold at most the partition's rows, one write a delete. A schema change ends
neither what a partition owes nor the ids its deletes recorded: its candidate carries both
(storage/migration.md, Carried), and a change that owes a restore again keeps the ids already
recorded (`lean/Embedded/Shelf.lean`, `Debt.owe`). So
every row a restore writes is the one its commits wrote (`lean/Embedded/Shelf.lean`,
`restore_holds`). Once the store stands in a partition it owes, after the calls it carries are
queued again (Reconcile) and any kept index waiting is written, the restore holds the kept runs
still from before it reads them until the index shelving what it wrote lands: a compaction prepared
with runs copied is dropped, and one that runs meanwhile, on the restore's own commits too, appends
its items past them and copies and rewrites none (Renames, Compact), so nothing moves the runs under it. Each row's newest item is read
first for where it lies, so only that item is ever written, none for a key whose newest is a `gone` or a `retracted`,
whatever a failure stops between them. Then
each row whose newest item stands, and each live kept file, of the partition the store does not
hold is written under its id, a row's values read through every rename and a file awaiting its
upload as when it was stored, streamed a chunk at a time, and each live kept pair whose device id
the store neither files a row under nor holds an entry of is filed as its lineage, a rename where
its other id is a device id too (storage/ids.md, Reset), in the transaction of the rows read beside
it; a pair of a table the schema no longer replicates stays kept, as such a row does. A row the
store holds stands over every item, an earlier restore's write or the application's since. Only
once a fence made those writes durable does a kept index without each file and pair of the
partition the store holds land, synced before any later write: an index a power cut kept ahead of
its write would drop the item, and a write a power cut kept ahead of its index finds it held. A
row's item stays named (Kept). An index the outbox cannot take goes ahead of the next frames it
writes. A row whose table the schema no longer declares, or declares replicated,
or whose validator refuses it, stays kept and unwritten, as Convex holds every stored
document to its schema.

## Reconcile

With the application's functions and a partition, a queued push the outbox lacks is appended, each
live call of the partition whose push a migration cut is settled (storage/migration.md, Policy), and
each other live call of the partition the store lacks, but one waiting at a barrier the store keeps
(Forwarded), is queued again in written order as a push of
no device run, under its mutation id, its receipt written in the same commit with the result read
through the ids minted now, whichever way the store came to stand in the partition, the deployment's identity answer included. A replay of its client's then reads that receipt as it
would have read the one the store lost (runtime/tabs.yaml, Suspended); a call the deployment answered
before the store was emptied is not live, and its receipt went with the store.

A carry interrupted between calls is run again from the partition's live calls: each call is queued
exactly once. The test for its queued push, its new ids and renames, its receipt and its push are
one transaction. A failed transaction leaves none of them; a committed one is skipped by every
later carry, even if a later call or the restore failed. Fresh ids drawn by an attempt that did not
commit name no row. The carry is a sequence of steps, each making one durable write as its last
fallible act: the carry's own transaction, one call's replay, the pin and the reads under it (no write),
one batch of rows or one file of the restore, the fence and the shelf index, the commit ending what
the partition owes, and the barriers' placement. Each step's landing records what the next
reads and owes replication where it wrote, so no prefix that landed is lost to a later failure; a
failed step is owed once with the same input, and a restore step reads through a reader opened
where the last landing left it, so no item is skipped and no file resumes after chunks whose stage
was discarded (runtime/kernel.yaml, Broken). The pin lives as long as what the restore read, and a
carry the partition moved under is dropped with it. The outbox's tidy after the shelf index is its
own, run at its next append, so a failed tidy costs no landed step.
The driver keeps its frames until then, so no prefix is sent or settled before the barriers are
placed against the complete queue.

## Replay

A call whose commit a corrupt end lost answers as its replay settles (storage/end.md, Watches). A
replayed call reads its ids through every rename; each row it inserted gets a newly minted id,
recorded as a rename, which the store keeps as the earlier id reaching it (storage/ids.md, Renamed), and each hosted row an image names takes the id this store gives it, the one a disclosing page binds.

## Validator

Its id paths come from the function's current validator, none when the function is gone; its seed is
its id; its after-images are its images of tables still replicated, writing no row and read only by a
refusal; its inserts are those into tables still replicated, one into any other left to the
deployment's run (Decided).

## Decided

The deployment's run decides what it writes, as for a record of no field (fields/merge.yaml, Head).

## Rejected

A refusal settles it `rejected` with one `rejected` revision per image (mutations/revisions.yaml,
Archive): its `mutationId`, the plain values its run left, the refusal's `code` and `data`.

## Hidden

Offline after such an open, no replayed write shows until the deployment answers it.

## Twice

A write sent before the change and answered after may run twice: the deployment does not deduplicate
a replay by mutation id. A call waiting at its barrier runs once (Forwarded): its `forward` names the
mutation id it waits under, and its run's one component call, the push's `fields.push`, keeps the
value it answered as a receipt of its writer under that id and the writer's `readyThrough`, which no
push moves while the call is unanswered. A resend after a close took the answer finds that receipt in
the same call, which unwinds the run's writes and answers the receipt's value. A refusal commits
nothing and files no receipt, so its resend runs again. The receipt retires once the writer's
acknowledgement passes that `readyThrough` (mutations/admission.yaml, Retired), for its device sends
no push past the call before it holds the answer (runtime/kernel.yaml, Barred); a value too large for
one receipt document is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`.

## Dropped

Not carried: device-only mutations, collaborative values (a replay's run decides what it writes,
Decided, and a refusal keeps its plain values, Rejected), read state, and files a run stored (the
replay stores its own, so an uploaded file is kept twice: files/storage.yaml, Replayed); from a store
this build cannot read, nothing but the calls and the rows and revisions its commits kept (Kept). A collaborative field's keyed rows ride in its
queued push and its held store, not here, so a change to how a key orders or spells its places
(the writer's tie, docs/spec/sync/peers.yaml, Indexed) rotates the wire and the store and leaves
every format of this file as it is.

## Chained

A rename names an id no rename already names, so the chain from an id ends and is no longer than the
renames its partition holds; an id is a string no other value spells, so every string of a value
that a rename names is an id and reads as what the chain ends in (Renames).
