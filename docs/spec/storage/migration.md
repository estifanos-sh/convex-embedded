# Migration

A schema change migrates the store in the core, alike on every host (`crates/kernel/src/setup.rs`).

## Install

`install` reads its pack's schema and answers once the store stands on it. An instance that ends
before it answers leaves the answer to the reopened instance (storage/end.md, Reopen).

## Setup

A store nothing laid out is written only by the setup of its first install, whose commit also
records that the store owes a restore in every partition (storage/outbox.md, Restored). Before
that setup commits, keyspace work reads it as empty and assigns no name an ordinal, and any other write is
refused `EMBEDDED_INVARIANT`, writing nothing.

## Widened

A schema that keeps every table of the active one, with its placement, columns, field kinds,
indexes and scope, and whose tables' validators each admit every value the active one admits and
read the stored rows as it does, stands without a candidate: preparation writes its schema and
contract over the active ones in a FULL commit. A row is encoded against its validator's top-level
field names (storage/layout.md, Data), an index or filter key by the table its `v.id` field names
(storage/layout.md, Tagged), and a row's references are those its validator types
(storage/layout.md, Walk), so a change of any takes a candidate, a top-level field added among
them; a type made `any` within a field, a union with a member more, a field made optional or a
nested optional field added does not, where the validator types the same ids. Every row the store holds passes the new schema already, no
queued write can newly be refused (Policy) and nothing is owed a restore (storage/outbox.md,
Restored), so the upgrade costs no row, whatever the tables hold. A store holding that a restore
refused a row takes a candidate for a change of a local table's validator, its cutover owing the
restore that writes the row back.

## Candidate

Preparation finds the schema active, stands it in place (Widened) or prepares a candidate generation; units copy the active one
in, run the queue policy, finalize, bind and hydrate it (dropped tables keeping no rows), check
every row against the document validator whole, and cut over in a FULL commit, once the store
synced and compacted its outbox whole (storage/outbox.md, Restored). The copy carries a
held page's memberships and not its record (sync/pages.yaml, Attempt): the candidate keeps of each
record only the ordinal its memberships are filed under, so the page opened again on the cut-over
store finds the rows it held.

## Policy

Each identity's queue is cut at the first mutation the schema refuses (by placement, and after-images
against the validator with collaborative fields optional), with what depends on it. A cut call keeps
its place in the queue beside the store's record of it, with no row written, and the cutover's commit
lays its `cut` in the outbox, one record a cut call, so that commit grows with the cut (Units). A call
the deployment applied whose answer was lost is cut like any other. Each cut call, marked by the
store or the outbox, is settled by the first reconcile of its partition after the cutover
(storage/outbox.md, Reconcile), whose commit writes its receipt and keeps it as a refusal would (storage/outbox.md,
Rejected): a `rejected` revision of each row it wrote in a table the target replicates, and the
call with its arguments; its room frames owe a `rejected` of every unit (sync/peers.yaml,
Unsigned). Where an emptying took the store's record, the commit keeps the call and its arguments
alone, and the partition's restore owes its rooms that `rejected` (storage/outbox.md, Restored).
That commit undoes its revision writes and takes its held records out of
each field the target still holds as chunks, the row's revision holding what the write showed
there, so no such row shows its write (one the cut placed on the device
keeps it, the device's own row). The copy carries no held state of a field the target holds no
more as chunks, so no record a call sent waits on a field nobody holds; its row keeps the
view it showed. A migration that fails leaves every call live.

## Units

Each unit but the cutover (Policy) is one bounded transaction behind the maintenance its commits owe, where its stage stands
committed with it; a crash or an instance's end resumes from the candidate where the last unit left
it, each stage before that one run once more to find it done. Between its units the store takes no
other write of a row, a call or an identity: what would make one waits for the install's answer
(runtime/kernel.yaml, Dispatched).

## Abandoned

A candidate holds what its source held as it was copied, so a store that opens on its active schema,
refuses an install (Failure) or is reset gives up any candidate no later than its next commit, and
deletes it as a replaced generation (Replaced): the next upgrade copies anew. A build from before
this rule leaves the candidate, and an upgrade after one resumes the stale copy.

## Failure

Any failure keeps the active generation and gives up the candidate (Abandoned) before the install is
answered, a give-up the store fails owed as any step is (runtime/kernel.yaml, Broken); a cutover whose compaction
fails, or that finds a file of calls left, is `EMBEDDED_STORAGE` (storage/outbox.md, Restored); a
row the target schema refuses is `EMBEDDED_DEFINITION`, naming generation, table, row and remedy: as Convex refuses a
schema push its documents do not match, no retry of the same definition clears it.

## Replaced

Replaced generations are deleted after `install` answers, a unit at a time; a failed deletion is traced
and named again by the next preparation. With none replaced the setup ends with the answer, and the
turn after the last deletion takes the maintenance's step (storage/maintenance.md, Unit).

## Carried

A candidate copies from its source generation, entry for entry, the tables whose keys name every
partition, table, row and field by ordinals every generation shares, so only the generation in front
changes: each partition's replica, the field store, the id mappings with the synced rows' heads they hold and the rows'
lineages, scheduled jobs, uploads, stored files, page memberships and retained results, the address
book, which no browse rebuilds on a schema change, the keyrings a device verified, and a session's
state, whose cells stand on the rows the copy carries; and of the counts and the meta, only the
upload count, the identity state and its results' confirmation, whether a restore refused a row,
and of each partition the restore it owes and the ids of the rows its deletes recorded meanwhile
(storage/outbox.md, Restored), the queued and unreleased writes with their rows' effects, copies,
bases, pending writes and inserts no page carried yet, and how many are unsettled. A row whose
writes no cut touched shows what it showed, save one holding only applied writes, which takes its
copy advanced by them; an applied, unreleased insert has no copy and keeps what it shows. A row a
cut write stands on takes what the last write before the cut left, or its advanced copy where no
queued write is left. An entry of a table the target does not replicate is not copied.
Nothing else of a generation outlives a schema change.
