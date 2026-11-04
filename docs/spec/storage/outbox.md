# Outbox

The writes a store has not sent, and what only the store holds while an emptying carries it, kept
outside the store in a format frozen for good, since a replicated write is kept until answered and
the store's layout rotates freely.

## Frozen

The outbox is Principle 9's one exception: every later version reads each of its versions, a change
to what it holds is a new version, and no layout, engine, wire, pack or contract change can make it
unreadable.

## Call

Each entry is the plain Convex call: the mutation's id, its identity partition, the function's path,
its arguments as Convex JSON, the device ids of rows its run inserted, and the plain values it left
in each row it wrote.

## Files

It is two files, the store's path plus `-outbox-0` and `-outbox-1`, beside the pool (in a browser,
two OPFS files opened with it); `client.reset` deletes them with the store, and an open emptying an
unreadable store leaves them.

## Version

This version reads and writes format 4 alone (1 to 3 were never released): big-endian integers,
checksums the low 32 bits of XXH64 seed 0, a 36-byte header, then frames.

| Bytes | Header field                                                       |
| ----- | ------------------------------------------------------------------ |
| 0–7   | `CEOUTBOX`                                                         |
| 8     | the version, `0x04`                                                |
| 9–11  | zero                                                               |
| 12–19 | the file's epoch, `u64`                                            |
| 20–27 | the region's length in bytes, `u64`: the frames a compaction wrote |
| 28–31 | the region's checksum, `u32`                                       |
| 32–35 | the checksum of bytes 0–31, `u32`                                  |

## Frame

A frame is its payload's length (`u32`, never 0), the payload's checksum (`u32`), and one UTF-8 JSON
object of one kind:

| Payload                                                                                        | Holds                                                                                    |
| ---------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| `{"call":ID,"identity":KEY,"path":PATH,"args":ARGS,"inserts":[[TABLE,ID],...],"images":[...]}` | a committed write                                                                        |
| `{"base":[TABLE,ID,VALUE],"identity":KEY}`                                                     | a row's base, `VALUE` its plain fields                                                   |
| `{"settled":[ID,...]}`                                                                         | calls never to replay: answered, cut by a migration, or found settled by an open (Stale) |
| `{"bound":[[FROM,TO],...]}`                                                                    | renames: a device id to its insert's hosted id, or a recorded insert id to its replay's  |
| `{"kept":[TABLE,ID,VALUE],"identity":KEY}`                                                     | a kept row (Kept), `VALUE` its fields and `_creationTime` as Convex JSON                 |
| `{"file":ID,"identity":KEY,"meta":[TYPE,SOURCE,CREATED],"bytes":BASE64}`                       | a kept file (Kept): its content type and source or `null`, its creation time, its bytes  |
| `{"restored":[[KEY,ID],...]}`                                                                  | kept rows and files the store holds again                                                |

## Args

`ARGS` is `convexToJson` of the arguments, an argument already mapped written as its hosted id;
`inserts` lists inserted rows in order; every id is named as `ARGS` names one.

## Images

An image is `[TABLE,ID,CREATION,SET,UNSET]` for each row written outside the component's tables, or
`[TABLE,ID]` for a delete: the newest earlier `base` of its `KEY`, `TABLE` and `ID` less each `UNSET`
name and with each `SET` field, plain fields as Convex JSON without `_id`, `_creationTime` or
collaborative values.

## Base

An image of a row with no base in its partition is first written whole as the base, then sets and
removes nothing, so a write costs what it changed.

## Renames

An id reads through every rename chaining from it.

## Current

The current file is the higher epoch whose header and region checksums hold; a header that does not
hold is no file. An open reads both headers and then whole only the files from the newest down to the
first whose region holds, so the file a compaction left behind costs no open.

## Tail

Frames are read from the header on, through the region and the appends after it, until the first
whose length or checksum fails: a torn tail.

## Cut

An open zeroes every byte of the current file past the last frame it read, ordered before any later
write, so an append never lands in front of a stale frame a power cut kept, which would read as its
successor.

## Reserve

The current file holds zeros past its last frame, 64 KiB ahead, written by the store's maintenance
step and with each header and region, so an append grows no file (storage/maintenance.md, Growth); a zero
length ends the reading (Tail).

## Live

A call is live from its frame until a `settled` names it, a second frame for it is dead, and a base
lives while a live call stands on it. A kept row or file is live from its frame until a `restored`
names it, and of two frames for one its newer is.

## Incompatible

A holding header of another version, or a holding frame of another kind, refuses the open
`EMBEDDED_STORE_INCOMPATIBLE`, every byte left, the store's own too: the store is not emptied
(Recovery).

## Append

A commit appends its frames in one write, O(1) a call, never rewriting the file, so k writes of one
d-byte row hold k·Δ + d.

## Compact

Once dead bytes (settled calls, unused bases, restored kept items, `settled`, `bound` and `restored`
frames) match live ones and a reserve's worth, the next append, or a restore once its names land,
first writes the live calls, each after its bases, renames applied,
as the other file's region under the next epoch, header last, then its own frames after them: at
most about twice the live calls and the reserve, each byte copied a constant number of times. A
compaction that fails leaves the other file empty, synced, since a write that failed may have
landed whole.

## Withdrawn

An append's write is its last step that can fail, so a failed append takes nothing in: what its
write may have laid is cut (the file back to the bytes it held, zeros past its frames) and synced
before the failure is answered, as the log cuts a failed frame; a cut that fails answers
`EMBEDDED_COMMIT_INDETERMINATE` and ends the instance.

## Synced

With a call live, a compaction runs only after a sync made the current file durable, since it
overwrites the file a power cut falls back to; the file it leaves keeps everything until the next.

## Order

A transaction's frames are written just before its commit (a call with its push, a `settled` with
its settlement, a `bound` with the settlement mapping its rows), none on rollback, and every fence (a
flush, a close, a FULL commit) orders the outbox before the log's sync, which makes both durable;
an open treats frames already there as unsynced, so the first fence after it syncs them. A commit
whose log write fails after its frames were written zeroes them, synced, and ends the instance,
answered `EMBEDDED_COMMIT_INDETERMINATE`: a reopen reads the outcome the log kept; a failed sync or
order of the outbox ends it too.

## Invariant

After any power cut every queued push is live in the outbox, and a live call the store lacks is one
whose commit never reached the store (its caller answered anything but a failure) or whose store was
emptied: a caller answered a failure never sees its write replayed.

## Stale

Each fence records in the store, after ordering the outbox and before the log's sync, the outbox's
position: its current file's epoch and the end of its frames; so does each commit that writes a
`settled` frame, in the commit itself, at the end of its frames, since a NORMAL commit's log can
outlive the outbox frames written before it. An open that reads the outbox behind
that position (an older file, the newer one's header or region damaged, or frames ending before
the recorded end, one damaged in the middle) settles each live call whose push the store does not
hold (a push a migration cut is not held), since the sync that made the position durable made that call's commit or settlement durable
too; a store emptied (Recovery) records none, so a store emptied while its outbox reads behind
replays what the older file holds live (Twice). A clear, whose partition's live calls the store then
holds none of until its carry replays them, fences first, so no recorded position lies past what
the outbox holds durably while they wait (sync/auth/partitions.yaml, Partition).

## Recovery

The outbox is read before the store, and a store this layout cannot read is emptied and opened afresh,
once.

## Kept

Before an emptying of a store this build reads (sync/reset.md, Epoch), the outbox takes, in frames
written outside any transaction and made durable by one fence, what no page brings back and only the
store holds, in every partition: each row of a local table, each `rejected` revision
(mutations/revisions.yaml, Kept), and each file stored on the device whose upload waits, with its
bytes; one deleted while its upload waits is not kept. A store this build cannot read (another
layout's, or bytes a checksum refuses: storage/end.md, Corrupt) is emptied with nothing kept: its
own bytes cannot be read, and only what the outbox already holds survives it. A keep that fails empties
nothing, so it names `restored` everything it took, which the store still holds (Restored).

## Restored

Once the store stands in a partition, after the calls it carries are queued again (Reconcile), each
live kept row or file of the partition the store does not hold is written under its id, a row's
values read through every rename and a file awaiting its upload as when it was stored. Only once a
fence made those writes durable is each live one of the partition the store holds named
`restored`, synced before any later write: a name a power cut kept ahead of its write would drop
the item, and a write a power cut kept ahead of its name finds it held. A name the outbox cannot
take goes ahead of the next frames it writes. A row whose table the schema no longer declares, or
declares replicated (the revisions table aside), or whose validator refuses it, stays kept, as
Convex holds every stored document to its schema.

## Reconcile

With the application's functions and a partition, a queued push the outbox lacks is appended, each
live call of the partition whose push a migration cut is settled (storage/migration.md, Policy), and
each other live call of the partition the store lacks is queued again in written order as a push of
no device run.

## Replay

A replayed call reads its ids through every rename; each row it inserted gets a newly minted id,
recorded as a rename, and each hosted row an image names takes the id this store gives it, the one a disclosing page binds.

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
by mutation id.

## Dropped

Not carried: device-only mutations, collaborative values (a replay's run decides what it writes,
Decided, and a refusal keeps its plain values, Rejected), read state, and files a run stored (the
replay stores its own, so an uploaded file is kept twice: files/storage.yaml, Replayed); from a store
this build cannot read, nothing but the calls (Kept).
