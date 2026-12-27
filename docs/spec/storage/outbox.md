# Outbox

The writes a store has not sent, and what only the store holds, kept as its commits write it or
before an emptying (Kept), outside the store's engine in a format of its own (Frozen), since a
replicated write is kept until answered and the store's layout rotates freely. It is the store's
log too: each commit's batch rides in the frame of the calls it committed (Batch).

## Frozen

From the stable release (1.0) the outbox is one of Principle 9's three frozen surfaces, with sealed
data (`docs/spec/fields/sealed.yaml`, Frozen) and the lane-negotiation envelopes
(`docs/spec/sync/upgrade.yaml`, Envelope), all three frozen from 1.0 alike: from then every later
version reads each of its versions, a change to what it holds is a new version, and no layout, engine, wire, pack or contract
change can make it unreadable, sealed at rest as every frame is (Frame). Before 1.0 nothing of it is frozen: a change to its format is a new
format, which rotates as any contract does, and this version reads its own format alone (Version). An
open whose files of calls hold no current file of this version's format but a file of another format
(Version), and none a read of which fails (Left), empties everything: the store, both files of calls and both
kept files, each truncated and synced, and it opens afresh in this version's format, as a store of another
layout does (storage/layout.md, Emptied). So before 1.0 a format change loses a device's unsent
writes and its local-table rows and `rejected` revisions with them: nothing of an outbox of another
format is replayed, restored or read again, whether the other format is earlier or later: a device
whose build goes back to one before the format its store holds loses that store's unsent writes
too. A file of another format beside a current file is read no further and is emptied at its first fence (Key).
One module of the store crate reads and writes the format, and it reads nothing of the store.
A queued call has two forms. The call here is the form
bound for the deployment, frozen once laid (Coded), which an emptying carries and a later version
replays (Reconcile, Replay). The store's queued push is the device's form, which the store keeps
changing until the call settles: its rows by their device ids, each image whole with the names of
its collaborative fields, and a collaborative value folded after the commit shown in its image.
Dispatch, settle and the revision archive read the store's form at a point read, never the call
here, which only an open, a carry or a compaction reads (Index).

## Key

The outbox is sealed under the store's key (storage/cipher.md, Key) with AES-256-GCM (NIST SP
800-38D): each header copy carries a tag over its fields, and each frame, of a file of calls or a
kept file, is one message whose tag is its one integrity check in place of its checksum. A header
copy or frame whose tag does not hold reads as one whose checksum fails: a copy that does not hold
(Current), a torn tail (Tail), a damaged item (Damaged). An outbox sealed under a key the store no
longer holds therefore holds no file: the store beside it is foreign under that key too
(storage/cipher.md, Foreign) and is emptied, and the outbox opens empty, its bytes written over as
it grows. The key never returns, since the slot that lost it is filled before the open reads a
byte, so a store whose key is lost loses its unsent writes with it, as a wiped device does, a loss
of a write by design, as a format change before 1.0 is (Frozen); keeping them sealed would hold bytes no key opens in the four files the
new outbox writes. An open that finds, beside a current file, a file of calls of
another format, one of a higher epoch whose region does not hold, or one that holds bytes but no
header that holds, each read whole (Left), empties it so at its first fence, once the current file
is ordered, and then the kept file the current file's kept index does not name (Shelved). No plaintext
then outlives that fence except the blocks a truncate frees, which the file system holds until it
reuses them, and the files of an outbox none of whose files of calls holds, which it writes over as
it grows. A kept item that does not read is carried (Damaged), so a kept range that does not read
refuses no open.

## Call

Each entry is the plain Convex call: the mutation's id, its identity partition, the function's path,
its arguments, the device ids of rows its run inserted, the plain values it left in
each row it wrote, the envelopes its commit sealed (fields/sealed.yaml, Image), the upload URLs and
scheduled jobs its run allocated (mutations/scheduler.yaml, Allocated), what only its device holds
that its replay needs for its values to open (Seals), and for a call a client awaits the receipt its commit keeps (runtime/tabs.yaml,
Receipt): the client, its mutation id and the value its run returned, so a receipt
lasts as long as the call that keeps it, whatever empties the store. A call its device ran keeps
its claim (Claim). A call the deployment decides is one of no inserts and no images (Forwarded).

## Seals

A call keeps, in its own record, what only its device holds that its replay needs for the values it
sealed to open (`lean/Embedded/Rode.lean`, Kept): for each sender handle its values are sealed
under whose record is unanswered when it commits, whichever run signed it, that record, and where
the root it is signed under is not yet answered filed, that root's own call (sync/keys.yaml, Borne,
Sender). Its values are those its push is withheld on (sync/keys.yaml, Withheld), derived by one
function: its sealed arguments, its sealed after-images and the head of each sealed file it names.
A `reseal` takes them again for what it sealed anew (sync/keys.yaml, Resealed). A call that
inserts this user's membership of an audience also keeps the root signed for that insert, whatever
it seals, from the commit that keeps the signed root, which follows the call's own (sync/keys.yaml,
Borne): a replay puts that root back borne by the call's membership insert. Where the device's keys
are loaded, every push then waits until that root's log is read; a keyed root, while the account's
keys are closed, holds only that insert's push and those queued after it. Where the device's keys
are not loaded, the root rides that insert as the call keeps it, its log unread. A power cut keeps
them exactly when it keeps the call, and a corrupt end keeps them with the outbox, so a replay
carries the root its run signed, never another, whether or not the device's keys are loaded.

A call whose run deleted or moved a membership row keeps each removal it owes for it
(sync/keys.yaml, Removed), from the commit that keeps the owe: the audience's table and row, the
user, whether the audience verifies its members, the membership table and row, and the length of
the audience's log then. The replay puts each back in its store as owed, since a store that no
longer holds the row cannot derive it from the queued delete (sync/sealer.yaml, Owes).

An entry's bytes are, for a root's own call, one call as the device sends it, a value in its
canonical encoding, a root's staged pages first and its own call last, and for a sender record an
object of that encoding holding its generation's id (`key`), its sender key's id (`sender`) and
the record as it is laid out (`record`; sync/keys.yaml, Sender): an object holding `record` is a
sender record and any other a root's call. From 1.0 Frozen therefore covers the keyring call's own
field names too (`entries`, `wraps`, `kind`, `member`, `recipient`, `bytes`). The replay puts back,
in its own commit, what its store does not hold: the root as proposed, so the push that inserts its
carrier carries it again, and the record as unsent, so a push sealed under it waits for its answer
(sync/keys.yaml, Withheld).

## Claim

A call its device ran keeps the record its commit minted for it as the deployment files it: the
replica's root, the writer and the key it derives under (fields/ids.yaml, Owner), the counter, and
the clock and count of the ids it minted, its seed being its mutation id (sync/push.yaml, Sent), so
a store emptied replays it under the writer its ids were minted under; and the time its run read, the host's wall clock in whole milliseconds
(runtime/engine.yaml, Clock), set once by its commit, which every send of the call carries whatever emptied
the store or moved its writer between, so a replay hands its handler the time the device's run read:
with the clock 10 s ahead a call commits at t; the store is emptied and reopens with the clock back
at t − 10 s; its replay sends t. A call with no claim (Forwarded, Parked) has no time until the run
that decides it, the device's when its provider admits it or the deployment's, reads its own.
Its commit lays them in the call, for the record's writer and counter are fixed when it is minted
(sync/reclaim.yaml, Fresh), and a rotation that moves the record to a fresh writer (sync/reclaim.yaml,
Rotate) settles the call and lays it again whole, its images as their values and its claim the
record's new writer and counter and its time the commit's, in the rotation's transaction. So whatever empties the store, its
call names the one record the deployment can have run of it (Reconcile, Twice).

## Forwarded

A replicated mutation the deployment decides waits at its barrier (mutations/online.yaml, Offline)
as a call in the outbox: the transaction that defers it lays its call under a mutation id of its
own, marked forwarded with the replica it waits under, named whole (Named), and its client's receipt key (Coded), and the
store keeps beside it, under that id (storage/layout.md,
PendingKeys), the barrier it waits at. The call and its record are settled and placed again as mutations/online.yaml, Offline
states. Its row goes at the deployment's answer, and only then does the push lane pass its barrier,
though its caller hears the answer once its watches show it (runtime/kernel.yaml, Released).

## Parked

A replicated mutation that waits to run on its device (runtime/kernel.yaml, Loaded) is a call in
the outbox: the transaction that parks it lays its call under a mutation id of its own, marked
waiting with its client's receipt key (Coded), in the order the calls arrived, each sealed
argument a mark (fields/sealed.yaml, Laid). Its run is that
mutation id's: the run names the waiting call it runs, so its commit reads no index of the outbox
to find it, and that commit queues its push under the id and, in the same transaction, settles the
waiting call before it lays any base, then lays the run's call whole under the same id, its
inserts, images and receipt (Call), so an emptying carries the run and never runs it again; a run that throws or is
refused settles the call, and a run its client's receipt answers as committed (runtime/tabs.yaml,
Receipt) settles it in the transaction that reads that receipt, so a replay that waited laid leaves
no call behind it, and one the deployment decides lays it forwarded in the transaction that
settles it. An open puts every waiting call of its partition back, parked and gated alike in the
order the outbox holds them, ahead of the calls made since, to wait as it waited, its receipt key claimed as a running call's (runtime/tabs.yaml, Receipt) so
its client's replay joins it, naming the landing its client named (fields/base.yaml, Landed), which
the store keeps in the call's witness record (Crossed); a close answers its caller and keeps it, and with no caller left its
answer goes where a relaunched forwarded call's does (mutations/online.yaml, Offline). A
mutation its token provider's admission binds (runtime/kernel.yaml, Gated) is laid the same way,
marked gated with the account it is bound to, or none while its provider's token is unread or
names no one, before
it waits; the read that names the account, never renamed after, and the turn the store moves
partition lay it again under the same mutation id in the place it held, the move in the partition
entered, for a call keeps its place among the calls until it first runs (Named), so an open
finds every gated call where the store stands, naming its account. An emptying forgets where the
store stood, and the lay a move makes is a later commit than the move's own, so a turn that puts
calls back first lays every gated call filed elsewhere where the store stands: an emptying puts
each back with its account under the same mutation id. An open ends a gated call `signedOut` only when neither its
account nor its original unread source survives. A surviving source resumes its read; a named
account waits on a provider naming it, and a run, a throw, a refusal or its account's signout
settles it.

## Refused

A call refused as its account was given up (sync/auth/switch.yaml, Refused), whose account a read
named but the store has not stood as since its core opened, has no partition the device can name.
The commit that refuses it files its revision signed out, holding no arguments
(mutations/revisions.yaml, Called), and keeps the call refused in the outbox (Coded), with its
arguments as they were laid (fields/sealed.yaml, Typed), under its sign-in in place of a partition:
the issuer's length in bytes, `|`, the issuer, `|` and the subject, which no partition's key spells
(sync/auth/partitions.yaml, Principal). That copy never runs, no partition lists it and no clear
takes it. The turn that finds the store standing as that issuer and subject, as it puts back a
partition's calls or as its standing partition takes that name, files it there as the refusal it is
and settles it in one commit, so a process ended before that files it at its next open. A sign-in is
a token's issuer and subject, and Convex Auth's subject is its session: a session the deployment
gave up is not accepted again, so what was typed in its call is then never shown and stays until the
store is reset.

## Crossed

An emptying (storage/layout.md, Emptied; sync/reset.md, Epoch) crosses every call the outbox
carries, whatever it waits for. A clear (sync/auth/partitions.yaml, Clear) crosses each call that
waits to run on its device, in its open as in the next, and with nothing queued each forwarded one
too, for it drops their records. A call that names a landing the store let go of
(fields/base.yaml, Restart) is crossed by its lay. Only settling the call ends that; nothing else
crosses one (`lean/Embedded/Crossed.lean`, `emptied_crosses`, `cleared_crosses`, `passed_crosses`,
`uncleared_uncrossed`). A call the emptying's reopen carries in memory (sync/reset.md, Carried) is
crossed the same, for its run, its lay and each send of its forward, one sent before the emptying
among them (`carried_crosses`).

The store witnesses it, in records of its own that only an emptying or a clear loses, never the
outbox's, whose format does not change (Frozen). The first lay of a parked or gated call writes its
witness, riding that commit's frame with its batch (Order), and a lay again keeps it, moving it with
the call to another partition (Parked), or writes it where a clear took it (`cleared_relaid`). A
forwarded call keeps a witness only once crossed, for its barrier record (Forwarded) is lost with
the witness. So an open's carry writes a call it finds neither record of a crossed witness, in the
transaction that places a forwarded one at its barrier again, and otherwise reads the call as they
tell it (`placed_uncrossed`). An emptying loses with the witness the landing its call named
(Parked): a crossed call names none, and its declared write of a held field is refused
(fields/base.yaml, Restart). The transaction that settles the call deletes its witness, a call the
deployment decides keeps it beside its forward, which names it (sync/push.yaml, Forward), and a
crossed call its device runs runs as Crossed (mutations/online.yaml) states.

## Files

It is four files beside the pool, the store's path plus `-outbox-0` and `-outbox-1`, the files of
calls, and `-outbox-kept-0` and `-outbox-kept-1`, the kept files (in a browser, four OPFS files
opened with it); `client.reset` deletes them with the store, and an open emptying an unreadable
store leaves them.

## Version

This version writes and reads format 31 alone (the formats of betas before it are not read: Frozen): big-endian
integers, checksums the low 32 bits of XXH64 seed 0. A file of calls is an 88-byte header at byte 0,
the same header again at byte 16384, zeros between, then frames from byte 16472; a kept file is
frames alone, read through the kept index of a file of calls (Shelved). The copy is what orders the
two files once a header goes bad, since only the header holds the epoch; 16 KiB apart, no page of
the flash or of a 16 KiB kernel's cache holds both.

| Bytes | Header field                                                                                                          |
| ----- | --------------------------------------------------------------------------------------------------------------------- |
| 0–7   | `CEOUTBOX`                                                                                                            |
| 8     | the format, `0x1D`                                                                                                    |
| 9     | `0x01` when the other file of calls is left (Left), `0x00` otherwise                                                  |
| 10    | `0x01` when the outbox was shut (closed with its last sync landed), `0x00` otherwise                                  |
| 11    | zero                                                                                                                  |
| 12–19 | the file's epoch, `u64`                                                                                               |
| 20–27 | the region's length in bytes, `u64`: the frames a compaction wrote                                                    |
| 28–31 | the region's checksum, `u32`, taken over its frames as written                                                        |
| 32–35 | the checksum of bytes 0–31, `u32`                                                                                     |
| 36–51 | the outbox's id, 16 bytes drawn when its first file is written, which every compaction keeps                          |
| 52–63 | the copy's nonce                                                                                                      |
| 64–79 | the copy's tag: AES-256-GCM over no bytes, its additional data the kind 6, the id, 0, then bytes 8–35 and bytes 80–87 |
| 80–87 | the file's length when its outbox was shut, zero otherwise, `u64`                                                     |

Each payload is sealed (Frame), so no two lays of one epoch mix and the region's checksum confirms
no guess of a payload without the key. A header copy is valid when its magic and the checksum of
its bytes 0–31 hold, and holds when it is valid and its byte 8 is `0x1D` and its tag holds. A file
of calls is of another format when a copy of its header is valid and its byte 8 is not `0x1D`,
whatever the other copy holds: copies that disagree on the format are never read as the one either
names, and this version reads none of such a file (Frozen).
This section, Frame, Records and Items are format 31's whole layout: it holds no kept file's name in
a header, no kept index's counts of the items a copy and the moves since it laid and of the
partitions cleared since, and no chunk sealed apart from an item (Kept, Compact).

## Frame

A frame is its payload's length (`u32`, never 0), a 12-byte nonce, the payload sealed, and its
16-byte tag; its additional data is the kind 6, the outbox's id, then 1, the file's epoch (`u64`)
and the frame's offset (`u64`) in a file of calls, or 2, the kept file (one byte) and the frame's
offset (`u64`) in a kept file, or 3, the kept file and the offset for a frame a copy carried there
that does not read (Damaged). A nonce is the open's salt with 2^63 plus the count of the
outbox's draws, its messages and its id, added into its last eight bytes (storage/cipher.md, Nonce:
Counted), so no outbox nonce meets one of the engine's. A copy re-seals each frame whose tag holds
and carries each whose does not, its payload sealed under 3 at its length, and the rest of a run
whose length cannot be trusted in such frames of at most 64 KiB (Damaged), so a copy never makes
damage read and never joins it to the partition's next run. In a file of calls the payload is one or
more records (Records). A record of kind 3 to 6 is in the value codec's primitives (Coded):

| Kind   | Body                                                                                    | Holds                                                                                                               |
| ------ | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `0x03` | a count, then each mutation id as Coded writes one                                      | `settled`: calls never to replay, answered or cut by a migration                                                    |
| `0x04` | the partition, a count, then each rename's two ids                                      | `bound`: renames in that partition, a device id to its insert's hosted id or a recorded insert id to its replay's   |
| `0x05` | the kept file `0` or `1`, a count, then each run's partition, offset and length, `u64`s | `kept`, the kept index (Shelved): the runs of that kept file that hold each partition's kept items                  |
| `0x06` | one mutation id as Coded writes one                                                     | `cut`: a call a migration cut, laid again after its call by a compaction or a rejoin (storage/migration.md, Policy) |

## Records

A payload is one or more records, each its kind (one byte), its body's length (`u32`) and its body,
so a commit's frame holds everything its transaction wrote under one seal.

| Kind   | Body                                                                                                                                               |
| ------ | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0x03` | `settled` (Frame)                                                                                                                                  |
| `0x04` | `bound` (Frame)                                                                                                                                    |
| `0x05` | `kept`, the kept index (Frame)                                                                                                                     |
| `0x07` | a committed write in the value codec (Coded)                                                                                                       |
| `0x08` | a row's base in the value codec (Base)                                                                                                             |
| `0x09` | the kept items a commit carries (Kept), one LZ4 block then its length, `u32`, as a batch's: the partition, then each item (Items)                  |
| `0x80` | the store the batches after it are of: its 16-byte id (Batch)                                                                                      |
| `0x81` | a batch: `u64` sequence, `u64` synced, then the engine's operations as its log frame lays them, as one LZ4 block, then their length, `u32` (Batch) |

A kind from `0x80` is the store's, its body of the store's layout and never frozen: a version that
does not know it passes it over, as it passes the store it cannot read (Recovery). A kind below
`0x80` this version does not hold refuses the open as a frame of another kind does (Incompatible).

## Coded

This version writes each call as a record of kind `0x07`, laid once from the bytes its commit coded
and never as JSON text: in the value codec's primitives (`crates/value`: a count or length an
unsigned LEB128 varint, a float its eight little-endian bytes, a row's id the codec's id, a value its
canonical encoding), the mutation's id, `1` and its 16 bytes for one its device minted (32
lowercase hex digits) or `0` and a length and UTF-8 bytes for any other, then its partition and the
function's path, each a length and UTF-8 bytes; the arguments, a value; the inserts, a count, then each table's name and the row's id;
the images (Images), a count, then each one `0` with its table and row for a delete, `1` with its
table, its row, its creation time as a float and its plain fields as a value, or `2` with its table,
its row, its creation time, the row's key (the id the store holds the row by, as the codec's id),
the fields its write set as a value, and the count and names of the fields its write removed: what
its write changed against the newest base of its partition, table and key laid before it (Base),
or `3` the same without the key, where the key is the row's id, so no image lays one value twice
(principles.Cost);
the sealed after-images (fields/sealed.yaml, Image), a count, then each one's image as its place
among the call's images, a count, its field, and the count of the digests it was computed from and
each one's 32 bytes; its envelope is that image's value at the field and its row that image's, laid
once (principles.Cost), and an image a rotted base loses (Rot) takes its sealed after-images with it,
so a replay hands the deployment the envelopes its device sealed and never the run's own marks
(Reconcile); then what its run allocated (mutations/scheduler.yaml, Allocated), the count of the
upload URLs it minted, then its scheduled jobs, a count, then each one's id, its kind (`0` for a
mutation, `1` for an action), its function's path, its arguments as a value, and its due and creation
times, each a zigzag varint; then what only its device holds that its replay needs (Seals), a count,
then each entry's root's 32 bytes and its bytes, a length and bytes, then the secrets, a count, then
each one's root's 32 bytes, its generation's 16-byte id and the secret sealed to its author's
account key (Seals), a length and bytes, one per audience and generation its values are sealed
under, then the removals owed, a count, then each one's audience table and row and user, each a
length and UTF-8 bytes, one byte `1` where the audience verifies its members and `0` otherwise, the
membership table and row, and the log's length, `u64` (Seals); then its outcome, one tag: `0` for a call its device ran, or `1` for one whose receipt it keeps,
each followed by its claim (Claim), the root's 16 bytes, the writer's 16 bytes, its key as an
option of 32 bytes, the counter, and
the clock, the minted count and the run's time in milliseconds, each a zigzag varint, and
`1` then by the receipt's client, its mutation id and its result as a value (Call), for a call the deployment decides `2` with the 16
bytes of its replica and its key as an option of 32 bytes (Named), or `3` with them and its
receipt's mutation id and client (Forwarded), and
for a call that waits to run on its device `4`, or `5` with its receipt's mutation id and client,
and for one that waits for its provider's admission `6`, or `7` with them, then its account as
an option of the issuer and subject (Parked), and for one refused under its sign-in `8`,
then the refusal's code and its failure as a value (Refused). An
image of a row the call inserts, or of a row the store holds no base of, is whole; any other is
`2` or `3`, so k writes of one d-byte row hold its d bytes once and each write what it changed. A
compaction or a rejoin lays every live call coded; one no rename reaches is copied as it lies.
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

A kept file holds items, each reached only through the kept index: a frame whose payload is its
partition, a length and UTF-8 bytes, then one item, a file's followed by its bytes. A commit's
record of items (Records) is that partition and then each item it carries.
A revision's item is its own kind, never a row of the store's revisions table, so the table's
name and fields stay the store's layout (mutations/revisions.yaml, Kept).

An item is a byte, its kind, with `0x10` set where its row is an id minted of its table, then the
table and the row, a minted one as its 16 bytes and any other a length and UTF-8 bytes, then what
its kind holds:

| Kind   | Holds                                                                                                                                                                                                                                                                                                                                                                      |
| ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0x00` | a kept row (Kept): its creation time, then its fields in the value codec, a length and bytes                                                                                                                                                                                                                                                                               |
| `0x01` | `gone`, a kept row's deletion (Kept): nothing                                                                                                                                                                                                                                                                                                                              |
| `0x02` | a device's own `rejected` or `replaced` revision (Kept), its table empty and its row that of the revisions table: its creation time and fields, as a row's                                                                                                                                                                                                                 |
| `0x03` | `retracted`, a revision moved out of `rejected` and `replaced`, or removed (Kept), its table empty: nothing                                                                                                                                                                                                                                                                |
| `0x04` | a job its device ended (Kept), its table `_scheduled_functions` and its row the job: its kind, path, arguments, due time, state, creation and update times, error and scheduling call, in the value codec, a length and bytes                                                                                                                                              |
| `0x05` | `frame`, one of this device's own room frame records (Kept), its table `_rooms/` then the room and its row the author and the turn in decimal with `:` between: the store's contract id as a value-codec string, then the record as the store's `RoomFrames` lays it (storage/layout.md, RoomKeys), a length and bytes, all a length and bytes                             |
| `0x06` | `unframed`, that record let go: nothing                                                                                                                                                                                                                                                                                                                                    |
| `0x07` | `pushed`, a queued push's room frames (Kept), its table `_pushed` and its row the mutation id: the store's contract id, then the count of its rooms, then each room's id and its frames as the store's `PushFrames` record lays them, each a length and bytes, all a length and bytes                                                                                      |
| `0x08` | `unpushed`, that push settled: nothing                                                                                                                                                                                                                                                                                                                                     |
| `0x09` | a kept pair (Kept), its row a device id of its table: the hosted id its row is filed under, or the id a replay minted again for it, a length and UTF-8 bytes                                                                                                                                                                                                               |
| `0x0A` | a kept file (Kept), its table empty and its row the file: its content type and the deployment URL it was last served at, `sealed` for a sealed file (fields/sealed.yaml, Stated) and `local` for a local one (files/storage.yaml, Local), each `0` or `1` and a length and UTF-8 bytes, its creation time, `i64`, and its size, `u64`, its bytes the chunk frames after it |
| `0x0B` | kept keyring calls (Kept), its table empty and its row the root in hex: a count, then each entry as a call's `Seals` holds it (Seals), a length and bytes, all a length and bytes                                                                                                                                                                                          |

A chunk frame's payload is the file's bytes as they stand, never encoded; the chunks after a file's
item hold its `N` bytes in order, each of any length, so a keep or a restore holds one chunk at a
time, never the file.

## Shelved

The newest kept index a file of calls holds names, by partition, each run of bytes of one kept file
that holds kept items whole: every item lies in one run, read from its start, and a partition's
rows and revisions lie in runs apart from its files and pairs, so a restore's shelving drops these
alone (Restored). An open reads no kept file, and a restore reads only its partition's runs.
A copy of a frame that failed drops what it staged, so it leaves no dead bytes for the next to pass.

## Damaged

A kept item that does not read (its length, checksum or tag fails, its payload is no item of its
partition, or a file's chunks fail or do not make its size) is passed by its length, or with the
rest of its run when its length cannot be trusted, and never stops what reads: every item outside
what is passed restores, every later write lands. A rewrite carries the rest of a run unread, and a
frame inside it may be a row newer than a copy the rewrite moved past it, read by no later open
either; no version scans past damage. A copy carries each frame that does not read, sealed under 3
at its new place, its bytes as they lay, and the rest of a
run whose length cannot be trusted so too, in frames of at most 64 KiB that each read as one damaged
item. A copy lays a kept file's item with all its chunks or not at all: where a chunk does not read,
the item and every chunk of it go as carried frames, so no item names more bytes than follow it and
no chunk is read as the item after it. No reader opens 3, so a carried frame is damage at every later place and holds no plaintext.
A read that fails is never damage: it fails what reads (a restore, a rewrite (Renames) or a copy),
which leaves those runs where they lie and named (Compact), what called it going on, and the next
one reads them again; Its bytes stay named, a compaction and a copy carrying them, and each restore of the
partition reports them on the core's trace, as its `store.restore` span: a report, refusing
nothing, so no code a call answers names it.
A run never joins another, since it may end in bytes whose length cannot be trusted, which never
reach into the next.

## Args

`ARGS` is the arguments, a value in the call's record of kind `0x07` (Coded), an argument already mapped written as its hosted id; `inserts` lists inserted rows
in order; every id is named as `ARGS` names one.

## Images

An image is, for each row written outside the component's tables, its table, its id, its creation
time and its plain fields without `_id`, `_creationTime` or collaborative values, or its table and
id for a delete, laid as Coded states, so a commit reads none of the outbox and digests nothing.

## Base

A base is the whole row an image sets and removes against. It is a record of kind
`0x08`: the row's table and its key, a length and UTF-8 bytes and the codec's id, its plain fields
as a value, each id they name written as `ARGS` names one, then `0` where its partition is that of
the next call in its frame, or `1` and its partition, a length and UTF-8 bytes, so a frame names a
partition once and no record reads one past its own frame (Rot). It rides the
frame of the first call whose commit queued the row since its partition's queue was last empty,
before that call, and the store's queue keeps the same row as its own base, so a commit reads none
of the outbox; a call the outbox already holds, queued again (Reconcile), lays the bases its commit
keeps beside no call. A base lives while a live call stands on it, or while it is its
row's newest and its partition holds a live call, since the store's next write of the row stands on
it until its partition's queue empties, which holds a live call while it holds a push (Invariant):
it outlives every call that stands on it. A compaction lays a call's base before it wherever the base its row last laid is another, and
after the calls lays again each row's newest base as it began, where it did not lay it last, so each call stands where it
lies on the base it stood on and the row's newest stays newest, as a call laid again in its place
(Named) can stand on a newer base than a call after it. A base rot took (Rot) takes the image of each call standing on it, which reads as no image.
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
`rejected` items with its fields read through them and its row as filed (mutations/revisions.yaml,
Denial), and each of its `gone` and `retracted` items as it lies, all in the order they held, after
the move dropped the runs of every partition the region clears, and names those runs instead of
the partition's row and revision runs, its file and pair runs named as they were (Shelved), the
kept file ordered before the region's header (Kept). A partition the rewrite cannot read, or every partition while a restore holds the
runs still (Restored), keeps its runs, and its renames are written again in the region as its
`bound` frame, so the compaction goes on and the next one rewrites it.

## Current

The current file is the file of calls of this version's format (Version) whose header names the other left and whose region holds,
else the file of calls of the higher epoch whose header and region checksums hold; a header holds
when either copy does, and one of which neither does is no file. An open reads both
files' headers and then, a window at a time, only the files from the newest down to the first whose
region holds, so the file a compaction left behind costs no open. One whose newer file's region
does not hold reads the file a compaction left behind as current, the newer abandoned, emptied at
its first fence (Key), and every kept run its index names still whole, since no kept file is
emptied while a file of calls names it (Compact; `lean/Embedded/Shelf.lean`, `truth`). An open writes again a copy of the current file's
header that does not hold, before the first sync covers it, since a crash between the copies or
rot would otherwise leave one for as long as the file stays current. A file of calls whose header
is of another format is never current (Frozen). A read of a header copy that fails at an open is a copy that does not hold; a file of calls neither of whose copies holds, one for a read that failed, or a read of whose region or frames fails, is left or refuses the open (Left), never a file that does not hold or a torn tail.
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
reads again. So does one that finds no current file of this version's format and, beside a file of another
format, one a read of which fails: that file may be of this version's format and hold the store's newest calls,
so the open empties nothing (Frozen).

## Cut

An open zeroes every byte of the current file past the last frame it read, to its end once a read
past that frame fails, unless a read of its frames failed (Left), ordered before any later write, so an append never lands in front of a stale frame a power cut kept, which would read as its
successor. Rot it passed lies before that frame and is not cut (Rot).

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
lies in, a row's or a revision's item while it stands too (Kept), in a run or as a record in a file
of calls; the bytes of a kept file no run names are dead.

## Incompatible

A holding frame of a file of calls of this version's format whose record is of a kind this version does not
hold, or whose body it cannot decode, refuses the open `EMBEDDED_STORE_INCOMPATIBLE`, every byte
left, the store's own too: the store is not emptied (Recovery). A header of another format is no
such refusal: before 1.0 it empties the outbox with the store (Frozen).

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
shares, one before each append once it is due and one each idle wake that finds no other work
called (storage/maintenance.md, Called), never whole inside one: its work (the read below,
when the rows are not held, and the live bytes it copies) is spread over the live bytes appended
while it runs, as a sort's over the memtable's room (storage/segments.md, Sorted), each share at
least one frame; it copies the calls and bases as they stood when it began, a call settled before
its share reached it copied as it stood, and the frames appended to the current file after it
began are copied after the reserves and applied once over that copy, so the region's header, written last, names every frame the current file held when it
was written and the bytes laid are those a whole compaction lays, but for the items of those
frames, which stay records until the next compaction moves them (Kept); a share is the append's work, so
no append pays for the others' dead bytes, and the file grows by at most the live bytes again
while one runs. A change of the kept index while one runs (a keep, a restore's shelving, a clear) drops what it laid, which no header names, and the next due append begins it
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
a smaller row frees more than its own bytes, so the kept index counts items, in counts no version
writes yet (Version): a copy of the kept file
is due once its `moves` exceed its `laid`, or its `clears` names a partition, or, for the bytes no item counts (a
shelved partition's, a large file's chunks), once the kept file's bytes no live run holds match
those runs and a reserve's worth (Reserve). The first compaction
that runs while one is due, no file of calls is left and no restore holds the runs still (Restored)
copies them to the other kept file, each partition's rows and revisions in runs of their own and
its files and pairs in others (Shelved), then moves the region's items past them (Kept), orders
that file before the region's header, and the index it then writes names it, with `laid` the items
the copy laid, the frames it carries (Damaged) among them, `moves` only what that move adds and
`clears` empty; every move adds the items it laid to `moves`, every clear its partition to `clears`
(Kept); every other write of items into the kept file
adds the items it lays to `moves` too: a keep and a rewrite of a partition's renamed items
(Renames). So `moves` passes
`laid` once the kept file's dead items match its live ones, with no count of bytes, and a copy that
cannot run, or fails, stays due. Each copy lays at most the items the last laid and those moved since
(`lean/Embedded/Shelf.lean`, `copy_cost`). A copy due that cannot run makes no compaction due, so
no append begins one that cannot copy; the copy waits for the one that can. A copy overwrites
only a kept file no index a power cut can read may name and neither file of calls names (the
kept file its kept index names, Shelved; one an open did not read whole names both): from an
open until its first fence or barrier that is neither, and after one every kept file an index since
names stays so until the next, since a barrier lands nothing written after it before what it
ordered (storage/durability.md, Barrier); a copy that cannot run, or fails, leaves the runs where
they lie, and what it wrote, or what a compaction that then failed left of its copy, goes at the
next fence or barrier, since no index names it (storage/lifecycle.yaml, Copied). A kept file is
emptied once a fence or a barrier ordered an index naming none of its bytes and the file of calls
that replaced each one naming it, no file of calls is left, neither file of calls names it and no
compaction under way writes its items into it, and an open's first fence or barrier, after the open
synced all its current file holds, header too (Rewritten), empties the one neither names: the kept
file a copy retired stays, named by the file of calls the compaction left behind, until the next
compaction writes over that file, so an open whose newer region does not hold reads the older file
of calls with its kept runs whole (Current). That compaction is due from the copy on (above), so
it begins at the first append once a sync made the copy's region durable (Synced), and the fence
after it empties the retired kept file, what a clear dropped with it, at the cost of one copy's
dead bytes for one more compaction (`lean/Embedded/Shelf.lean`, `copied_clean`, `cleared_gone`;
no step writes over a slot a file of calls on disk names, `spares`). The emptying is
ordered behind what it waited for at a barrier and synced at a fence, so the truncate itself is
durable.
A compaction runs only once a sync has made the current file the one a power cut keeps.

## Withdrawn

An append's write is its last step that can fail, so a failed append takes nothing in: what its
write may have laid is cut (the file back to the bytes it held, zeros past its frames) and synced
before the failure is answered, so a commit whose batch it carried fails whole, nothing of it in
the store or the outbox, answered the outbox's error; a cut that fails ends the instance, and its
commit answers once the reopened store's scan reads its frame or finds it lost (storage/end.md,
Sync). The cut writes only over bytes the file
already holds (the zeros a reserve wrote ahead, storage/maintenance.md, Growth), so a disk that
writes in place (ext4, f2fs, NTFS) takes it when full, and a write a full disk refused answers its
call `EMBEDDED_STORAGE` with the `refusal` `full` (errors/codes.yaml, Storage), the instance serving
on; a copy-on-write disk (APFS) may refuse the cut too, and that call waits for the scan the same
way.

## Synced

A compaction runs only after a sync made the current file durable, whatever is live, since it
overwrites the file a power cut falls back to (`lean/Embedded/Shelf.lean`, `Step.compact`); the file it leaves keeps everything until
the next. One that comes due before then, an append or a retired batch carrying the file's dead
bytes past its due point, asks a fence (storage/durability.md, Asked), an event of the store's own
counts, and the next append after it returns begins it, so the dead bytes of a device that sends
nothing, offline or idle, stay within its live ones and a reserve as a sending one's do. An
open's replay, which runs one whole, syncs first.

## Order

A transaction's records ride in its commit's frame with its batch (a call with its push, a `settled`
with its settlement, a `bound` with the settlement mapping its rows, a framing with the send that
stamps it, an item with the write of its row, a kept index with the clear that lays it), none on rollback, and a transaction that writes the store nothing appends them as a
frame alone; so a power cut keeps a commit's records exactly when it keeps its batch. Every fence (a
flush, a close, a FULL commit) syncs the outbox, the log's one file (storage/durability.md, Fence);
an open that wrote its current file again synced it before it returned (Rewritten), so the first
fence after it syncs nothing it holds. A
failed sync or order of the outbox ends the instance. A kept index that waits (Kept, Restored) is the first record of the next frame, and a write whose
sync fails withdraws it with the rest: a sync empties a kept file only once it returned.

## Rewritten

An open writes every byte of the current file's frames its scan kept back in place, a copy's worth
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
(`lean/Embedded/Shut.lean`, `shut_safe`). Every other open, after a
crash, an end with no close or a close that failed, rewrites, costing one write and one sync of the
current file beside the read of it, the file a compaction keeps near twice its live bytes
(Compact).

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
once; an outbox of another format is emptied with it (Frozen), so the store opens afresh with nothing
to replay.

## Kept

What no page brings back and only the store holds is kept in the outbox, in every partition, so an
emptying loses none of it, whatever empties the store but a format change before 1.0, which
empties the outbox too (Frozen): each row of a local table and each `rejected`
revision (mutations/revisions.yaml, Kept) from the commit that writes it, each job its device ended
while its scheduling call waits (mutations/scheduler.yaml, Ended) from the commit that ends it, and each file stored on
the device that is local (files/storage.yaml, Local), whose upload waits or that no call has named yet (fields/sealed.yaml, Attached), and each pair keyed by a device id (storage/ids.md, Reset)
from a keep before an emptying of a store this build reads.

A commit that writes a local table's row carries the row's item, its values as the commit left
them, one that writes a device's own `rejected` or `replaced` revision (mutations/revisions.yaml,
Own) its `rejected` item, one that deletes such a row its `gone`, one that removes such a revision
its `retracted`, but where a call the commit queues changed or removed such a revision the
settlement lays that item instead
once the deployment applied the call, so an emptying before it leaves the revision as it stood
(mutations/revisions.yaml, Refused), one that cancels,
completes or fails a job whose scheduling call the outbox holds or the commit queues its `job`,
the job as it ended and the call it names, and the settlement of that call the `gone` of each job
it scheduled whose row ended or expired, one that writes or lets go one of this device's own room
frame records (sync/peers.yaml, Forked) its `frame` or `unframed`, one that frames a queued push
(sync/peers.yaml, Headed) its `pushed` and that push's settlement its `unpushed`, each in a record
of the commit's kept items (Records, `0x09`), a key's newest standing, so a power cut keeps an item exactly when it keeps
the commit (Order) and no commit pays a sync of its own. A clear (sync/auth/partitions.yaml, Clear)
carries a kept index naming no run of its partition, and the `gone` or `retracted` of each item of
it that no compaction has moved, so a power cut keeps the clear whole or none of it. A schema change that drops a
table carries none, its rows staying kept as a restore keeps a row the schema no longer declares
(Restored); a cutover carries, in its commit, the `row` item of each row the candidate holds of a
table it declares local that the schema before replicated (storage/migration.md, Policy), since no
commit of the active generation carried one; nor do a migration's copy into its candidate generation and its deletion of the replaced
one (storage/migration.md, Candidate, Replaced), whose rows are otherwise the rows kept, nor a restore's writes,
since what they write is what its items hold. A key's newest item stands and every older one is
dead, as is every item of a partition before its newest clear, of any kind, items ordering as
the kept index names their runs and then as the file of calls lays them. So every header a power cut
or a fallback (Current, Left) can leave reads, from its kept runs and its records, exactly the rows and revisions its commits
wrote, whatever moved or was copied before it, but for what rot took and no re-keep wrote back
(`lean/Embedded/Shelf.lean`, `truth`).

A compaction moves the items of the frames its region covers, read through every rename: it writes
each key's newest item, a `gone` or `retracted` included, to the end of the kept file its index names, orders the
kept file before the region's header, names them in the index it lays and lays none of them as a
record; the frames appended after it began, which it copies past the reserves, keep their items as
records (Compact). A copy of the kept file (Compact) lays each key's newest item but none whose
newest is a `gone` or `retracted`, each live file with its chunks, each live pair and each carried
frame (Damaged). A move and a copy read as what they replace, nothing of a cleared partition reads
from its clear on, and the copy that follows and the fence after the next compaction leave no item
its clear dropped on either kept file (`lean/Embedded/Shelf.lean`, `move_look`, `copy_look`, `cleared_drops`, `cleared_due`,
`copied_clean`, `cleared_gone`). An item stays named while it stands, whatever a restore wrote (Restored).

A compaction whose region drops a frame rot passed (Rot) re-keeps in that region, so the re-keep
lands with the dropping under one header: past the items it moves, for each local row and `rejected`
revision whose newest item disagrees with the store, it writes the store's for each revision and
each row the store holds, whatever its table or validator, since the store holds only rows its
schema takes (Restored); and for one the store lacks it writes a `retracted` for a revision, and a
`gone` for a row only where the store's lack of it is the truth: a row of a table the schema
declares whose newest item's value its validator takes, in a partition that owes no restore, or one
deleted while its partition owed a restore (Restored). It compares the store with
the kept runs and the records it moves, and writes no `gone` for a row the schema refuses, which only
the kept file holds, so rot that took a clear's frame leaves such rows standing, as it does kept files and
pairs: those, and every item rot took from a store this build cannot read, are lost
(`lean/Embedded/Shelf.lean`, `rekeep_loses`). It reads the kept runs and the store's local rows and revisions for that, at this
compaction alone; the store, which replayed every batch it holds, is newer
than any item the rot took. A power cut before the header passes the same rot at the next open,
which re-keeps again from what it then reads, and once a fence made the header durable no open
re-keeps until rot strikes again (`lean/Embedded/Shelf.lean`, `rekeep_holds`, `rekeep_once`). An
open that passed rot runs this compaction whole in its replay (Compact), unless a file of calls is
left, when it waits as every compaction does (Left); commits meanwhile carry their items as ever. A
store the rot emptied (Rot) re-keeps nothing: what the rot took of its rows is lost with the batches
that held them.

Before an emptying of a store this build reads (sync/reset.md, Epoch), the outbox takes, in frames
written outside any transaction and made durable by one fence, each file stored on the device that is
local, whose upload waits or that no call has named yet, with its bytes and which it is, one deleted
meanwhile not kept, each pair
keyed by a device id, read in one walk of the partition's lineage entries, and, for each keyring
root, the calls carrying it that the deployment has not answered and each sender record under it not
yet filed (sync/keys.yaml, Borne): a root's first `Key`, and the records under it, go as this
device's own calls after its carrier's push settled, so no queued call keeps them (Seals). A store
this build cannot
read (another layout's, or bytes a checksum refuses: storage/end.md, Corrupt) is emptied with no
keep, its bytes unreadable: of what only it held, the rows and revisions its commits kept survive
it, and its local and waiting files, pairs and keyring calls do not. An outbox of another format keeps nothing: it is
emptied with its kept files and the store, before 1.0 (Frozen). A keep waits while a file of calls is left (Left), and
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
earlier schema dropped, or one it replicated) writes in its cutover's commit that the store owes a
restore in every partition, as the setup does, so the rows an earlier schema refused are written
back and no re-keep writes a `gone` for a row the store lacks only because that schema refused it
(Kept). A table that stays declared has such a row only where a restore left one unwritten: a
commit keeps only a row its schema takes, and no change stands over a held row it refuses. So a
restore that leaves a kept row unwritten because its local table's validator refuses it records, in
the commit of the rows read beside it, that the store refused one, a fact of the store that every
change owing a restore drops with its own commit, each partition recording it anew; and a change of
a local table's validator owes a restore in every partition only while that fact stands
(`lean/Embedded/Refused.lean`, `no_row_missed`). A restore an install finds underway starts again
from its first item once the install is answered, so no partition's debt ends over a row read under
a schema the store no longer stands on. One that drops a local table or declares it replicated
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

The setup of a store nothing laid out runs a compaction whole before its commit, whichever open
runs it, which moves every item its file of calls holds into the kept file (Kept), so every item a restore reads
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
the store neither files a row under nor holds an entry of is filed as its lineage (storage/ids.md, Reset), in the transaction of the rows read beside
it; a pair of a table the schema no longer replicates stays kept, as such a row does. Each frame record whose newest item is a
`frame` is written back, and each queued push whose newest item is a `pushed` is framed by it again,
as is each call with no queued push and a `rejected` revision, whose rooms the commit that ends the
restore owes a `rejected` of every unit, laying its `unpushed` (sync/peers.yaml, Unsigned); none
where the item's contract id is not the store's; a restore signs nothing. A row the
store holds stands over every item, an earlier restore's write or the application's since, but for a
job it holds pending, over which a `job` item stands, writing it as it ended or, past its retention (mutations/scheduler.yaml, Retention),
deleting it (mutations/scheduler.yaml, Ended). A `rejected` item that holds no `code` keeps an applied
write, and is written `replaced`; one that holds a `code` and no `place` is written with its own
(mutations/revisions.yaml, Origin, Refused). Only
once a fence made those writes durable does a kept index without each file and pair of the
partition the store holds land, synced before any later write: an index a power cut kept ahead of
its write would drop the item, and a write a power cut kept ahead of its index finds it held. A
row's item stays named (Kept). An index the outbox cannot take goes ahead of the next frames it
writes. A row whose table the schema no longer declares, or declares replicated,
or whose validator refuses it, stays kept and unwritten, as Convex holds every stored
document to its schema.

## Reconcile

With the application's functions and a partition, a queued push the outbox lacks is appended, each
live call of the partition a migration cut, by the store's record or the outbox's `cut`, is settled (storage/migration.md, Policy), and
each other live call of the partition the store lacks is queued again in written order: a forwarded
one at the barrier of the pushes queued before it (Forwarded), any other as a push of no device run, under its mutation id, its receipt written in the same commit with the result read
through the ids minted now, whichever way the store came to stand in the partition, the deployment's identity answer included.
A call replays under its claim, always: an identity is minted once, so what replays a call replays
its ids, its record and its seed. The store holds the claim's root, or, holding no replica yet,
takes that root for it; a store already writing under another root holds no claimed call, for a
call laid after an emptying waits for its partition's admission, which the carry precedes, and is
refused `EMBEDDED_INVARIANT`. The call is queued under its claim's writer, counter, clock and
minted count, its field-log rows authored again under that writer from that clock, that writer
retired unsealed through the call's commit unless it is the store's own (sync/reclaim.yaml,
Fresh), and is sent as every record of a retired writer is, marked crossed (fields/base.yaml, Restart), a replay the deployment answers from
its receipt where it filed one of the call's seed, and runs at that counter where it filed none,
across the gap its writer's settled counters leave (mutations/admission.yaml, Resend, Clock, Gap). A replay of its client's then reads that receipt as it
would have read the one the store lost (runtime/tabs.yaml, Suspended); a call the deployment answered
before the store was emptied is not live, and its receipt went with the store.

A carry interrupted between calls is run again from the partition's live calls: each call is queued
exactly once. The test for its queued push, its receipt and its push are
one transaction. A failed transaction leaves none of them; a committed one is skipped by every
later carry, even if a later call or the restore failed. The carry is a sequence of steps, each making one durable write as its last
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

## Named

A replica's id alone does not give its writer, which derives under its device's key
(fields/ids.yaml, Owner), and an emptied store no longer holds the key its calls ran under. So a
call names whole the replica it ran under: a claim its writer's id and key (Claim), and a forward
its replica's id and key, laid by the transaction that defers it. Whatever empties the store, a call
goes again under the name it ran under, asking the deployment nothing, and the deployment answers it
from the receipt it filed under that name (Twice), which it files for a forward whether or not it
ever admitted the replica. A call laid again in the frame that settles it, whose outcome still names
a writer or replica, keeps its place among the calls, in the index an append builds, an open scans
and a compaction copies, so it replays and reaches its barrier before every call made after it
(Reconcile); a waiting call that runs goes after them (Parked).

## Replay

A call whose commit a corrupt end lost answers as its replay settles (storage/end.md, Watches). A
replayed call reads its ids through every rename and goes under its claim (Claim, Reconcile), which
every call the outbox replays carries; each row it inserted keeps its id, the claimed record's own,
under the prefix its root owns (mutations/admission.yaml, Bound), so a peer that holds the row over a
room holds the one the deployment files, and each hosted row an image names takes the id this store
gives it, the one a disclosing page binds. So a keyed audience row a replay inserts keeps the id its
keyring is rooted over, under the root its run signed, which the inserting call carries (Seals), and
the envelopes a later replayed call carries, sealed to that keyring and never sealed again
(fields/sealed.yaml, Call), open under that root as they did before the emptying.
Its record carries the ordinals of what its run allocated (Coded), so the deployment's replay
allocates the same (mutations/scheduler.yaml, Allocated), and its commit writes again, pending, each
of the run's scheduled jobs the store does not hold, for their settlement to map
(mutations/scheduler.yaml, Mapped); a job its device ended is restored as it ended (Kept), over a
pending one the replay wrote (mutations/scheduler.yaml, Ended).

## Validator

Its id paths come from the function's current validator, none when the function is gone; its seed is
its id; its after-images are its images of tables still replicated, writing no row and read only by a
refusal; its inserts are those into tables still replicated, one into any other left to the
deployment's run (Decided).

## Decided

The deployment's run decides what it writes, as for a record of no field (fields/merge.yaml, Head).

## Rejected

A refusal settles it `rejected` with one `rejected` revision per image (mutations/revisions.yaml,
Archive): its `mutationId`, the plain values its run left, the refusal's `code` and `data`, its row
named by the id the store files it under then, since a replay is queued before the kept pairs are
restored (Restored) and so may name it by its hosted id. An image holds no collaborative value
(Images), so the refusal of a call the outbox replayed keeps the call too, its arguments with it, on
one of those revisions, or as a `rejected` revision of the call where it keeps none
(mutations/revisions.yaml, Called), in the transaction that settles it: its caller was told it
returned, and what it typed is nowhere else. The store marks a push a
replay queued, and whether its function declares a sealed argument (fields/sealed.yaml, Quoted), in an
Origin record of kind `PushReplayed`, never in the outbox, whose format does not change (Frozen).

## Hidden

After such an open a replayed write hides the tables it writes until the transition that carries its
commit lands, or its refusal: online a watch that reads one loads, never showing a copy of the
deployment's from before it, its run's error, or a refusal of the query (queries/watches.yaml,
Holds). Before its reply it hides only while the push lane waits on an event already owed, never on
an `unbound` answer, a retry clock, or the keys of a device that cannot sign and has no answer
coming; then, and offline, the store answers without it. It stays hidden across every later open and
hides nothing from another partition.
A schema change keeps a write hidden that its source generation hid, a replayed one or one a clear
kept (sync/auth/partitions.yaml, Clear).

## Twice

A mutation id runs once: a resend of an id the deployment applied answers that run's value and writes
nothing, before or after its receipt retires, and a call the store lost its record of is resent
under its claim, the record the deployment filed it under (Claim, Reconcile), for the id's disposition outlives its receipt
(mutations/admission.yaml, Retired). A call waiting at its barrier runs once (Forwarded): its `forward` names the
mutation id it waits under and the replica its frame names, never the store's current one, which a
store emptied or redrawn meanwhile replaced (sync/reclaim.yaml, Fresh); its run's one component
call, the push's `fields.push`, keeps the value it answered as a receipt of that replica's writer
under that id, found by the writer and the id alone, and records beside it, for its retirement, the
counter after the writer's `readyThrough`: a copy restored after the writer's pushes moved past the call resends it under
the same writer and id (sync/reclaim.yaml, Copies), so a resend's identity never depends on a value
a later push moves. A resend after a close took the answer finds that receipt in
the same call, which unwinds the run's writes and answers the receipt's value. A refusal
commits nothing of the run and is filed as that receipt too, by the same component call once the
run's writes unwound: the message and the `ConvexError` data its caller hears, so a resend is
answered them and runs nothing. A receipt holds a returned value or a refusal, never both, and with
it the application's data. A settle or a collection step deletes it after a later push of the writer
acknowledges that counter, or the writer ends (mutations/admission.yaml, Retired). So a device that
neither pushes again nor opens its store in reach leaves the receipt and its data on the deployment
until `replicas:retire` names its replica (sync/retention.yaml, Silent). Nothing asks for the receipt
once that counter is acknowledged, for its device sends no push past the call before it holds the
answer (runtime/kernel.yaml, Barred): a settle deletes one such receipt and hands any other to the collection pass a sealed
writer's receipts go by, since calls waiting at one barrier share one counter. The writer's
admission row keeps the bound past which every such receipt stands: the one a settle deleted while
another at or below `acked` remains, named by its counter and creation time and never by its
mutation id, so the bound's width is fixed however long the id, or else `acked`, which every later one lies past. A
step starts past the later of its own place and it, and raises it to what the step deleted wherever
that lies above it, never lowering it, a forward kept later lying past it by its creation, so no
settle or step walks what another deleted (principles.yaml, Cost). The value is kept as its JSON text in parts of one document each, written in the run's
own transaction, so no document bound limits it but Convex's, which the run's own writes share:
the 16 MiB `bytesWritten` and 16,000 `documentsWritten` of one transaction
(runtime/limits/transactions.yaml, Declared). A run whose own writes and kept parts together
cross either is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, as the component answers a
Convex limit its run crossed (errors/codes.yaml, Bridged), every write of its run
unwound, so nothing of it is half-written. Where the crossing leaves the transaction no room to file
that refusal, the call throws it and its device files it by a call of its own (mutations/online.yaml,
Barrier), so its caller hears it only once it stands. So is a run under an id that leaves its receipt no room for
one character of the value.

## Late

A frame of a waiting call can arrive after its receipt retired, so each `forward` names the counter
of the first record its writer made after the call: the first queued past the call's barrier, the
writer's next where it is the store's own and queued none, and none where the store retired it with
none queued. The deployment reads the call's receipt first, and with none runs no `forward` naming a
counter the writer acknowledged, or whose writer ended (mutations/admission.yaml, Retired): it
unwinds the run and answers `reclaimed`, and the call ends `EMBEDDED_REPLAY_RECLAIMED`, its client's
receipt (runtime/tabs.yaml, Receipt) or, with no caller left, a `rejected` revision
(mutations/revisions.yaml, Called). A store with one copy whose device was not removed never ends a
call so: it acknowledges that counter, and names the writer sealed (sync/reclaim.yaml, Sealed), only
once a sync holds the call's answer (storage/durability.md, Sent; `lean/Embedded/Overdue.lean`,
`once`, `unrefused`, `ends`).

The call's receipt stands at that first record's counter whether or not a frame names it, for a
`forward` is sent only once every record up to its barrier is answered (runtime/kernel.yaml,
Barred), and none past it is sent before the call's own answer.

A frame sent again need not name the counter the first one did. With a record queued past the call
it does: a reopened store places the call's barrier just before that record, and serves no later
call until it has (runtime/kernel.yaml, Barred, Stored). With none queued, a relaunched store, whose
writer is fresh, names none. The call runs once either way, since the deployment still holds its
receipt: the one copy of the store acknowledges nothing past the call, and seals no writer of it,
until a sync holds its answer.

A removed device ends so each waiting call the deployment holds no receipt of, for its writer is
retired (sync/retention.yaml, Retired), and so does a copy of a store whose other copy wrote on
under the writer (sync/reclaim.yaml, Copies), where its frame names a counter: the deployment cannot
tell either whether the call ran.

A restored copy of a store can run a waiting call twice. A reopen (sync/reclaim.yaml, Fresh) or a
rotation (sync/reclaim.yaml, Rotate) retires the call's writer, and with nothing queued past the call
its frame then names no counter. Once the other copy ran the call and wrote on under that writer, its
receipt is retired and the deployment runs the copy's `forward` as a first one, after those writes,
though the first copy's caller may have heard the call refused. The other way round, a copy's refusal
naming no counter (mutations/online.yaml, Barrier) is filed as a first one, and its caller hears the
call refused though it ran.

## Dropped

Not carried: device-only mutations, collaborative values (a replay's run decides what it writes,
Decided, and a refusal keeps its plain values and the call's arguments, Rejected), read state, and files a run stored (the
replay stores its own, so an uploaded file is kept twice: files/storage.yaml, Replayed); from a store
this build cannot read, nothing but the calls and the rows and revisions its commits kept (Kept);
beside an outbox of another format, nothing (Frozen). A collaborative field's keyed rows ride in its
queued push and its held store, not here, so a change to how a key orders or spells its places
(the writer's tie, docs/spec/sync/peers.yaml, Indexed) rotates the wire and the store and leaves
this file's format as it is.

## Chained

A rename names an id no rename already names, so the chain from an id ends and is no longer than the
renames its partition holds; an id is a string no other value spells, so every string of a value
that a rename names is an id and reads as what the chain ends in (Renames).
