---
title: Guarantees
description: What an acknowledged write means for commit, sync, remote settlement, and recovery, per fault class and field kind.
---

# Guarantees

This page is normative. Each unsupported outcome is named explicitly. A converged replica is not
evidence of zero loss: a write is accounted for only when it merged, or its version is archived.

## Lifecycle of an acknowledged write

A mutation, and the record its push carries for the collaborative fields it wrote, move through
one lifecycle. `storage::Disposition` (`crates/storage/src/types/mutation.rs`) decodes that
lifecycle from the durable rows after any restart.

| State       | Durable facts                                                                 | Meaning after restart                                                                                   |
| ----------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `Absent`    | no receipt, no push envelope                                                  | Never acknowledged (acceptance is memory-only), or settled and its receipt, if it had one, acknowledged |
| `Failed`    | receipt `failed` with its error                                               | The handler failed. Nothing it wrote committed. A replay of the id answers the error and never commits. |
| `Queued`    | push envelope at its `commit_seq`, and a receipt `committed` when one is kept | Committed locally, not yet settled. The driver pushes its record as the commit authored it.             |
| `Committed` | receipt `committed` with its result, no envelope                              | Committed locally and settled applied, or never replicated. A replay of the id answers the result.      |
| `Rejected`  | receipt `rejected` with its closed code and its `ConvexError` data            | Committed locally, then settled without being applied. A replay of the id fails with that code.         |

The edges are: accept (memory only), commit (one transaction holds the rows, the receipt, the
record and the envelope), applied settlement, rejecting settlement, failure, and acknowledgement.
A receipt is kept only for a call a worker may replay under its id: a browser follower's call,
which crosses its pair to the leader, or a call a worker replays to the leader of a later term,
whether the mutation is replicated or device-placement (which commits with no envelope, so its
receipt alone answers a replay). It holds the answer the call got (its status and result, or its
error), never the call, and goes when that worker acknowledges the answer, which it does once the
answer is on its way to its page, or when the worker ends; a leader watches every worker the store
keeps receipts for when it takes its term, so the receipts of a worker that ended unanswered go
too. A caller that never replays (a Node or mobile client, or a leader's own page) keeps no
receipt, and its answer is the call's alone. A rejecting settlement records its closed code
(`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED`) on the receipt, with
the data of the `ConvexError` an `EMBEDDED_REJECTED` handler threw (any other error is redacted, as
Convex redacts it, and carries none), in the same transaction that archives the write and takes
its record out of each field's pending set; a replay then fails with an `EmbeddedError`
(`MutationRejectedError`) whose `code` is that code and whose `data` is that data, as a Convex
client reads `ConvexError.data`. If an envelope disagrees with its record, the read fails
`EMBEDDED_STORAGE` instead of guessing.

## Plain writes and revisions

Plain fields are plain Convex. A device runs a mutation optimistically on what it holds, and its
push runs the same handler once on the deployment, on what the deployment holds, which is the
truth:

| The deployment's run                                | Settlement                              | The device                                                                                                        |
| --------------------------------------------------- | --------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| throws                                              | `EMBEDDED_REJECTED`                     | keeps its write as a `rejected` revision on its device alone; the deployment stores nothing it denied             |
| crosses a Convex limit, or a record crosses a bound | `EMBEDDED_INADMISSIBLE` `limitExceeded` | keeps its write as a `rejected` revision on its device alone; the deployment stores nothing it denied             |
| returns, over whatever the deployment holds         | applied (`merge`, `head` or `none`)     | writes every row its run wrote, and every row the deployment's run wrote that it holds, as the deployment left it |

A device holds its run of a replicated mutation to Convex's limits with what the deployment's run
of it will add (its record, the rows it files for inserts, the rows it reads again), so a write
that would cross a limit there throws `EMBEDDED_INADMISSIBLE` `limitExceeded` at once on the device
and writes nothing; the deployment refuses only what the device could not see, such as rows it did
not hold. A local function never reaches Convex, and no Convex limit on a transaction, a result or
a run's time binds it.

No plain read is witnessed. For plain fields the later sync wins unless the handler reads and
decides: an increment counts from the deployment's value, a handler that refuses a locked row
refuses on the deployment's row, and a handler that reads a range the device never fully held runs
over the deployment's whole range. An optimistic write stands on its device until its own
settlement replaces it: a page that arrives while it is queued moves only the row's base. This
holds for any verdict, any interleaving of plain and collaborative writes, any order of pushes, and
any subsets of the rows the devices hold, and no optimistic row outlives an applied settlement.

A refused write, and an applied one whose collaborative write did not merge (a `head` or `none`,
below), keeps on its device one revision per row it wrote, with origin `rejected` and its
`mutationId` the write's: the row's whole after-image, its plain values and each collaborative
value the write changed as the device rendered them after the write, and every other collaborative
value as the device holds it when the write is archived. A refused write's revision also says why:
`code` is its closed code (`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE` or
`EMBEDDED_REPLAY_RECLAIMED`) and `data` the `ConvexError` data the deployment's handler threw, or
`{ refusal: "limitExceeded" }` for an inadmissible write; both are absent on every other revision.
A write the outbox carried past a store an update could not read, replayed with no device run and
refused, is listed the same way, its value the plain values its run left in each row it wrote; the
collaborative values its old store held are not carried. The device lists it in the transaction
that settles the write (a Head'ed write once the deployment's write for it lands), so the `list`
and `get` helpers of `revisions(table)`, called from the application's own replicated queries after
its access check, read it offline and reactively. No revision is reached any other way:
`revisions(table)` registers no function, and each helper runs inside the application's query or
mutation. A revision is named by its content: the hash of its row and values with the row and
every id in them named by lineage id, so one state of a row is one revision with one `revId` on
every replica; the deployment derives it from what its run holds, and a device copy the run did
not make leaves the device when the write settles. A refused write's revision is named by the write
and the row instead (it lives on its device alone), and a revision stays until the application
`remove`s it. A savepoint or displaced revision a device's mutation retained names that mutation's
`mutationId` on every replica. A revision the deployment holds replicates like any row: a page of
the application's query that reads a row's revisions discloses each one it returns, and any
revision of the row written, restored or removed re-runs that page, so every replica that reads the
row's history pulls it and holds one row per `revId`.

`restore` of any revision is an ordinary replicated mutation's write: it marks the revision
`active`, and the one active before it `retained`, and writes the revision's value over the row with
`ctx.db.patch`, first keeping the row it overwrites as a `displaced` revision when the two differ,
so a restore is itself undoable. Plain fields it leaves out are cleared, a collaborative field it
does not hold is left as it stands, and each collaborative value it holds is the record's write, so
it lands as one record and merges with what landed since wherever the value does not touch it. A
savepoint holds its row's values, collaborative ones as a read renders them, and restores exactly
as a refused write does. A field the savepoint holds empty, or one never written, is written back
empty. A restore of a refused write carries the restored revision, so the deployment replays the
restore of a rejection it never held; an id the table types in the value names the restoring
replica's row on the device and is mapped to the hosted row when the push is dispatched. The
refused bytes are never offered again.

## Collaborative writes: model A

A collaborative field is sequenced: the deployment orders every write of it into one log, and a
device follows that log through the field's feed. A mutation that writes collaborative fields
authors one record, under its replica's one writer, counter and clock, naming for each field it
writes the field (its `fieldRef`), the seq `S` the device's run read it at, the root of the view the
device authored its edits on, and the edits: the diff of the value the mutation wrote against the
field as the mutation found it.

The run on the deployment decides the record. It reads each field at `B`, the record's authored
base: canonical(`S`), with the writer's own earlier records past `S` folded on as they settled (a
merged record as authored, a Head'ed one as the deployment wrote it, a `none` or refused one not at
all), which is Convex's in-order mutation semantics. Then:

| Outcome         | When                                                                                                                                                                                         | The deployment                                                                                                                                                          | The device                                                                                              |
| --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `merge`         | the run's compile against `B` is the record's edits byte for byte, every field it writes with a positional edit has a `B` whose root is the record's view root, and it writes no other field | places the record's edits as authored, merged with every other writer's entry since `S`                                                                                 | keeps what it showed: the record becomes canonical once its entries arrive                              |
| `head`          | the run writes a collaborative field otherwise                                                                                                                                               | places the run's own compile against `B` as an entry naming the record (`headOf`), merged with every concurrent edit since `S`; it never writes the value over the head | shows the record until that entry lands, then shows the deployment's write and archives its own version |
| `none`          | the run writes nothing a field does not already hold                                                                                                                                         | applies the run's plain writes                                                                                                                                          | archives its version                                                                                    |
| `rejected`      | the handler threw                                                                                                                                                                            | writes nothing but the receipt                                                                                                                                          | archives its version; `EMBEDDED_REJECTED`                                                               |
| `limitExceeded` | the run crossed a Convex limit, or the record a declared bound                                                                                                                               | writes nothing but the receipt                                                                                                                                          | archives its version; `EMBEDDED_INADMISSIBLE` `limitExceeded`                                           |

Every outcome spends the record's counter, so the records behind it are admitted, and moves the
replica's clock past every id it minted, so no id is minted twice. A record is merged, and its
`(writer, counter)` canonical, only if its edits entered the log as authored; every other outcome
leaves the run's write standing, and the device's version is never lost.

The view root is what makes a positional edit (an insertion, deletion, mark, placement, retraction
or move) safe to merge: it is a place in the view the device authored it on, so the same bytes on
another state are another write. A plain text's view root names the view as pieces of
canonical(`S`) and runs of the ids its pending records minted, under canonical(`S`)'s visible root;
any other kind's is its visible root. A keyed edit (an assignment, a set member, a count's
difference, a cell's value) means the same on any `B`, so key-addressed kinds merge across bases.
Records pipelined behind a record of their own writer that Heads stood on its prediction, so in a
positional kind they Head too: a Head cascades within the batch it came in.

A device pushes its records in batches over one session, one call at a time, oldest first, each
as its mutation authored it at commit, on the view the mutation ran on. The deployment admits a replica's records only in its counter's
order: one past the next is answered `out-of-order` and sent again; one minting below the replica's
clock is answered `clock` and authored again past it. A resend of a settled counter with the same
claim is answered its receipt, never applied twice. A mutation no device ran (internal, scheduled,
cron, a client's direct call) writes the same way: each field it writes is compiled against the
head and placed as a record of the field's hosted writer in the mutation's own transaction, so
every query after it reads its write.

## Disclosure, capabilities, pins and retention

A query discloses exactly what its handler reads. A page discloses, for each collaborative field
its run reads, the field's seq and a capability, the deployment's keyed seal of the caller's
identity, the field and that seq; a field's feed and snapshot answer only a caller showing a
capability minted for it at or past the field's floor. A field at seq 0, one no write has started
included, holds its kind's empty value, which discloses nothing the schema does not, so every page
holding its row discloses it at seq 0, read or not, with no capability while the deployment holds
no secret. Once the field starts, a page whose run does not read it discloses it lazily again,
and the device drops the empty value it held, so it is never read as that value. A field no held page discloses is held only as its manifest, never as its empty value:
a read of it loads while connected and is refused `EMBEDDED_FIELD_PENDING` offline, and a mutation
reading or writing it is refused `EMBEDDED_FIELD_PENDING` with nothing committed.

The deployment keeps a field's log from its floor up, with the bases that rebuild canonical state
at every seq past it; it collects below the floor as its meter leaves room. The floor never passes
a queued record's base, an open snapshot, or the lowest pin a replica holds of the field. A replica
pins each field it holds at the lowest base among its unresolved records of it, or the seq it holds
the field at when it has none, so no record it may still push, offline or behind a slow push,
stands below the floor. A pin moves only up, and only by an event, never by time: its device
raises it once the feed reports the floor passed it, a field leaving the device releases it, and a
replica that will never push again (reclaimed, or retired by a cleared store) releases all of its
pins. A first pin shows the capability a page or feed handed the device, so a replica pins only
what was disclosed to it. So an offline replica holds the floor where it left it: the field keeps
the log written past its pin until it returns, at a cost to the deployment's storage that grows
with the other writers' edits in the meantime.

A device behind the floor installs a snapshot of the field page by page, checks its root, and
carries its pending records over: each the snapshot holds leaves, and each other is authored again
on the snapshot and settles as any record does.

## Per-call contract

| Call                            | Commit                                                                                                    | Sync                                                                                                                       | Remote                     | Recovery after a kill                                                                                                                                                                                          |
| ------------------------------- | --------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| mutation resolves               | rows, receipt, record and envelope in one transaction                                                     | queued; there is no sync fence on resolve                                                                                  | not yet settled            | `Queued` with the same record, or `Committed`                                                                                                                                                                  |
| mutation rejects locally        | nothing                                                                                                   | nothing                                                                                                                    | nothing                    | `Failed`, or `Absent` if the kill came before the failure was recorded                                                                                                                                         |
| `client.flush()`                | fences local durability only                                                                              | syncs every commit acknowledged before it; nothing when none was appended since the last sync, or the store runs in memory | none                       | every write acknowledged before `flush` was called survives a power cut; a failed sync rejects `EMBEDDED_COMMIT_INDETERMINATE` and ends the store instance, and a closed client rejects `EMBEDDED_STORE_ENDED` |
| `close`                         | idempotent and terminal; fences every deferred commit and runs the shutdown checkpoint before it resolves | fenced                                                                                                                     | none                       | every acknowledged write survives; a failed sync or checkpoint rejects `close` with its error (`EMBEDDED_STORAGE`)                                                                                             |
| settled `merge`                 | envelope deleted with the settlement's rows; the record stays pending until its entries arrive            | done                                                                                                                       | authoritative              | `Committed`                                                                                                                                                                                                    |
| settled `head` or `none`        | envelope deleted with the settlement's rows; the write archived (a Head once its entry lands)             | done                                                                                                                       | the run's write stands     | `Committed`, plus the archived revision                                                                                                                                                                        |
| settled `EMBEDDED_INADMISSIBLE` | refusal with its `refusal`; envelope deleted; the write archived                                          | done                                                                                                                       | a bound refused the record | `Rejected`, plus the archived revision; the counter is spent and the replica's writer unchanged                                                                                                                |
| settled `EMBEDDED_REJECTED`     | the application's decision; the write archived                                                            | done                                                                                                                       | refused by the application | `Rejected`, plus the archived revision; the counter is spent and the replica's writer unchanged                                                                                                                |
| `EMBEDDED_COMMIT_INDETERMINATE` | unknown until reopen                                                                                      | fenced                                                                                                                     | none                       | the runtime reopens the same store, which decides                                                                                                                                                              |

## Matrix by field kind and event

Legend: **Y** = guaranteed. **U** = unsupported; the claim is not made. **—** = does not apply.

| Event                                                    | cell | count | set | map | sequence | text | tree |
| -------------------------------------------------------- | ---- | ----- | --- | --- | -------- | ---- | ---- |
| clean close and reopen keeps accepted bytes              | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| OPFS reopen keeps field bytes                            | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| process kill with a pending, settled or archived record  | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| offline edit, later join: merged or archived, never lost | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| a keyed edit authored on another base still merges       | Y    | Y     | Y   | Y   | —        | —    | —    |
| a record of several fields settles once for all of them  | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| a hosted write is placed as a device's merged record is  | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| every replica converges on the deployment's value        | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| a record past a bound lands nothing                      | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| a retracted item never renders again                     | —    | —     | —   | —   | Y        | Y    | Y    |
| a retracted item still anchors its neighbours            | —    | —     | —   | —   | Y        | Y    | Y    |
| a tree move the cycle law refuses goes back              | —    | —     | —   | —   | —        | —    | Y    |
| replica writer, counter and clock across restart         | Y    | Y     | Y   | Y   | Y        | Y    | Y    |

A record commits in the same store transaction as its rows and envelope, so every crash law of the
store ("Acknowledged writes are durable", below) holds for it as for a row, natively and on OPFS. A
process kill at any lifecycle edge keeps every row with its acknowledged disposition and every
record with its counter, clock and pending state; a kill or power cut after any file operation
reopens to a whole prefix of committed transactions. A record whose push the device lost the
answer to goes again byte for byte under its counter and is answered from its receipt. After a
restart the replica keeps its writer, and its next record spends the next counter; a refusal, a
Head or a `none` spends its record's counter and leaves the writer as it was; a mutation that never
commits spends no counter. Every replica that holds a field converges on the deployment's value of
it: a device checks each feed page's expected ids and the field's root after it, and installs a
snapshot of a field whose page does not check.

## Field identity and references

- A field is named for its life by its `fieldRef`, derived from its table, its row's lineage (the
  id the replica that inserted the row offline minted for it, else its hosted id) and the field. A
  replica that inserts a row names its fields itself, in the commit that inserts it; any other field
  it holds only once a page discloses it, under the name the page gives. There are no aliases.
- A record names every field it writes; a feed or snapshot answers one field, and the device applies
  an entry only to the field whose feed delivered it.
- A feed or snapshot read, or a first pin, whose capability the deployment did not mint for the
  caller and field is refused `capabilityMissing` or `capabilityForeign`, and one minted at a seq
  the field's log no longer keeps `capabilityStale`: each `EMBEDDED_INVALID_ARGUMENT` carrying its
  code as `refusal` (`CapabilityCode`), and none lands anything.
- A list item's or tree node's `_id` is opaque: an application reads it and writes it back, never
  builds it. An `_id` a write names that the field does not hold is `EMBEDDED_INVALID_ARGUMENT`.
- An id inside a collaborative value is written into the record as the row's lineage id; each side
  renders it through its own ids, so a device's record and the deployment's compile agree.
- A push admits only records of the writer its replica id derives; another is
  `EMBEDDED_INVALID_ARGUMENT`. A replay claiming an id under another owner's prefix, or a lineage
  another row holds, is `EMBEDDED_INVALID_ARGUMENT`.

## Rows, outbox, identity, and journal

- A kill after accept and before commit leaves `Absent`. The same id then commits once.
- A kill after commit leaves `Queued`, with the row present and its record unchanged.
- A kill after an applied settlement leaves nothing to push; a kept receipt answers a replay with the result.
- A kill after a rejecting settlement leaves `Rejected` while its receipt is kept. A replay answers the rejection and never commits.
- A kill after failure leaves `Failed` while its receipt is kept, and the id never commits.
- The replica identity persists before any write is acknowledged.
- A commit sequence is never reissued across reopen.
- A settled record is recognized by its replica's counter and its claim: a resend with the same claim is answered its receipt, never applied again.
- A resend of a settled counter with another claim, or one at or below the counter its device acknowledged, is answered `EMBEDDED_REPLAY_RECLAIMED`: it names a copy of the store that pushed under the same replica.
- A restored replica answered `EMBEDDED_REPLAY_RECLAIMED` settles each record the deployment settled through as rejected and archives it, takes a fresh `replicaId` and writer, moves every unresolved record to it, and pushes the rest. It never retries into the refusal.
- A later page opens after the held page its cursor continues, or, when none is held, alone: from its hosted cursor, or past its local cursor's boundary row, which the deployment resolves by reading its query up to that row. A boundary row the deployment no longer holds at the values the cursor read stands before every row holding them, so its page may repeat a row and never skips one.
- A page watch reads as Convex's server reads a paginated query it holds. Its first complete answer pins the page's end: a page not done at its `continueCursor`, a done page at the end of the range, where it grows with every row written past its start. Every later run reads from the page's start to that end, so pages chained by `continueCursor` hold every row once. An answer is complete unless it is a done answer given before the deployment's copy of the page reached the device, which pins nothing.
- Every cursor an application sees is the device's. A page answered from the deployment's copy ends at the device cursor of its end, and is served only when that end is where the watch pinned its read; otherwise the device's own run answers. The device sends its pin with the page, and the deployment's page ends there too: past the pinned row, or at the end of the range. A pin that moves reopens the page's pages in place, and no row leaves the store while they reopen.
- No run of a page's query asks for more rows than the device asked for: a page is pinned, counted and tiled in runs of at most its own `numItems`.
- A page reads as Convex's `paginate` does on the device and the deployment alike: `maximumRowsRead` and `maximumBytesRead` count the rows read before any filter and stop the page after at least one, which then answers `pageStatus` `"SplitRequired"` (`"SplitRecommended"` past three quarters of a limit) and a `splitCursor`. A page pinned at an end cursor, and a search, read whole.
- A file stored on a device answers its id at once, online or offline. Its bytes are appended a chunk at a time, each a checksummed record, to a file arena beside the store's engine, and one commit publishes its metadata, its pending upload and the content its bytes hashed to, ordered after its records, so a crash keeps the file whole or not at all; the records of a stage no commit published are dead bytes the arena's cleaning reclaims.
- An upload sends the bytes the file's digest names, verified when the store published them and by the deployment before it binds them: a binding whose recorded sha256 or size differs is refused and the device uploads again on a later turn. `store(blob, { sha256 })` refuses a blob whose digest differs.
- A file a held page's rows name is downloaded a piece at a time into a stage, checked by size and sha256 when it is published, and installed whole under the id the row names; online a read of it loads until it lands. It leaves the device, bytes and all, once no held page names it, and a delete on the deployment removes it from every device. A failed download discards its stage and is retried on a later turn, never dropped.
- A row the device holds for a page stays in its store while the page is held, and a dropped query's page stays held until the deployment has released it: no row leaves the device while it is offline.
- A row the device's own pending write stands on stays in its store whatever page stops listing it, until the write settles; then, applied, until every held page has answered after the deployment committed it, or, refused and archived as a `rejected` revision, until the next release, and from then only while a held query lists it. A query the app swaps for another in one scope write (a list for its detail) keeps the rows the new one discloses in the store throughout.
- A replicated query the deployment refuses, one whose page size no query can ask, and a later page whose cursor names nothing it could start from are refused on that query's own watchers, as `EMBEDDED_REPLICATION`, until it answers again. Replication stays `online`: only a transport or protocol failure moves it to `error`.
- Store close fences deferred commits and reports a failed sync or shutdown checkpoint.
- Fenced row writes survive OPFS worker termination and every OPFS crash image.
- A page that freezes or hides ends its store worker without a close and keeps every acknowledged write: each commit's frame is in its OPFS file before the write resolves, and only a power cut before the next `flush` or `close` can drop it.

## Acknowledged writes are durable

A local write is written to the store's files before the runtime acknowledges it, but it is
synced only by `flush`, `close`, or a migration's cutover commit; every other commit runs without
a sync. So an acknowledged write survives anything that leaves the operating system running, and
survives a power cut only once a later `flush` or `close` has returned:

- In the browser, a commit returns once its log frame is written through the OPFS sync access
  handle, which sets the file's bytes outside the worker. An acknowledged write survives a crashed
  tab, a closed tab, a terminated worker and a frozen or hidden page (bfcache), whose worker ends
  without a close. `flush` and `close` call the handle's `flush()`, in the tab whose worker leads
  the store, for every tab's writes.
- Natively (the Node addon and the iOS and Android libraries), a commit returns once its frame is
  written to the log file with `pwrite`, into the operating system's cache. An acknowledged write
  survives a killed or crashed process. `flush` and `close` call `fdatasync` (`F_FULLFSYNC` on
  Apple platforms, as Rust's `File::sync_data` does there), and a new file's directory is synced
  when the file is created.

A power cut before that fence may drop any acknowledged write since the previous one. Reopening
the store, after any of these, finds a whole prefix of committed transactions, never part of one.

This holds for rows and records alike across a cut after every file operation, natively and on
OPFS: a record commits in the same transaction as its rows and envelope.

## A failed durable sync ends the store instance

When storage reports that a durable sync failed, the runtime does not retry the sync. The
operating system may already have dropped the pages it could not write, so a retry could report
success for data that is gone. Instead the store instance ends and the runtime reopens the same
storage. Nothing is deleted.

Two error codes describe the failure:

| Code                            | Raised by                                                                     | Meaning                                                            |
| ------------------------------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------------ |
| `EMBEDDED_COMMIT_INDETERMINATE` | The commit whose sync failed                                                  | The commit may or may not have landed. The reopened store decides. |
| `EMBEDDED_STORE_ENDED`          | Every later call on the ended instance: reads, mutations, fences, checkpoints | The call did nothing. Issue it again once the store has reopened.  |

A mutation that failed with either code can be retried under the same mutation id. The reopened
store's mutation ledger runs it at most once.

```ts
import { EmbeddedError } from "@estifanos-sh/convex-embedded/browser";

try {
  await client.mutation(api.documents.write, args);
} catch (error) {
  if (error instanceof EmbeddedError && error.code === "EMBEDDED_STORE_ENDED") {
    // The store is reopening; this call did not run.
  }
}
```

## Errors are typed

Every error a caller can see carries a code: an `EmbeddedError` with its `code` on the device, and
a `ConvexError` whose `data.code` names it on the deployment. A caller branches on the code; the
message is diagnostic text. The one exception is an application's own error, which is rethrown
as the handler threw it.

| Code                                                                               | Meaning                                                                                                                                                                                                                                                    |
| ---------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `EMBEDDED_INVALID_ARGUMENT`                                                        | input the caller passed is not accepted (a value its kind or validator refuses, a set member outside its validator, an `_id` the field does not hold, a capability, below); the message keeps Convex's text where Convex documents an error for that input |
| `EMBEDDED_INVARIANT`                                                               | an engine or binding assumption broke; unreachable by callers, a bug to report                                                                                                                                                                             |
| `EMBEDDED_DEFINITION`                                                              | a schema or function definition is invalid, or the application cannot be bundled                                                                                                                                                                           |
| `EMBEDDED_FIELD_PENDING`                                                           | a collaborative field the device holds only as its manifest: a query reading it offline, or a mutation reading or writing it                                                                                                                               |
| `EMBEDDED_REJECTED`                                                                | the application's handler threw on the deployment; a same-id retry answers it, with the `ConvexError` data the handler threw                                                                                                                               |
| `EMBEDDED_INADMISSIBLE`                                                            | a write crossed a bound, which its `refusal` names                                                                                                                                                                                                         |
| `EMBEDDED_REPLAY_RECLAIMED`                                                        | the deployment already settled the write under a copy of this store; it was archived, not applied here                                                                                                                                                     |
| `EMBEDDED_RUNTIME`, `EMBEDDED_REPLICATION`, `EMBEDDED_STORAGE`, `EMBEDDED_OFFLINE` | the host, the remote channel, local storage, or the missing deployment failed                                                                                                                                                                              |
| `EMBEDDED_STORE_INCOMPATIBLE`                                                      | the path holds an outbox of unsent writes this version cannot read; open refuses it, leaves every byte, and opens only after a reset. A store another layout wrote is emptied at open instead, its unsent writes replayed                                  |
| `EMBEDDED_HOSTED_INDETERMINATE`                                                    | a hosted mutation or action returned no definitive result before the client closed; the deployment may have committed it. A hosted query in the same case is `EMBEDDED_CLOSED`                                                                             |

A write past a bound, on the device or the deployment, is `EMBEDDED_INADMISSIBLE` with a `refusal`
from the one vocabulary both sides share (`AdmissionCode`, `limitExceeded`): `error.refusal` on the
device and `data.refusal` on the deployment name the same bound for the same write, and a same-id
retry of a write settled that way answers the same refusal. A capability refusal is
`EMBEDDED_INVALID_ARGUMENT` with its `refusal` from `CapabilityCode` (`capabilityMissing`,
`capabilityForeign`, `capabilityStale`). The authoring limits and the refusal each one answers are
listed under [Collaborative fields](/features/collaborative-fields#limits).

A function's `ctx.meta` answers as Convex's does, with one difference: the device learns
`getDeploymentMetadata()` from its deployment when it connects, so until it has connected once the
call refuses `EMBEDDED_OFFLINE`. An application that reads it on a path that can run before then,
such as a query a device answers offline, handles that code.

## Explicit non-guarantees

- **Which concurrent records merge.** Every record either merges or is archived, never lost; which
  one it is depends on what the deployment placed before it ran. A record pipelined behind its own
  writer's Head'ed record in a positional kind Heads too, and is archived.
- **Outcome of a reclaimed replay.** A replica restored from an older copy of its store cannot
  learn whether its reclaimed mutations were applied. It settles them as rejected
  `EMBEDDED_REPLAY_RECLAIMED`, keeps their local after-images as revisions, and takes the
  authoritative rows from the next pull. Locally, a kept receipt of a reclaimed mutation answers a
  replay of its id with that rejection.
- **Acceptance.** An accepted call that has not committed is not durable. The caller was never
  acknowledged, and a kill forgets it.
- **Retention behind an offline replica.** A replica's pins hold a field's floor until it returns
  or is reclaimed or retired; nothing releases them by time, so the deployment keeps the log
  written past them meanwhile.
- **A deleted row's field.** What the deployment keeps of the history of a field whose row was
  deleted is not claimed. A record that reaches the row runs its handler as any write does.
- **Savepoint values across replicas.** A savepoint is taken on each side by its own run of the
  mutation: the deployment's copy holds the values as its push read them, and a replica keeps
  whichever copy of the `revId` reached it first.
- **Fresh-store receipt comparison.** A fresh store has no receipt. It re-pulls from zero, and
  nothing compares against a prior store's receipts.
