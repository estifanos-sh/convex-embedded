---
title: Guarantees
description: What an acknowledged write means for commit, sync, remote settlement, and recovery, per fault class and field kind.
---

# Guarantees

This page is normative. Each unsupported outcome is named explicitly. A CAS publication or a
converged replica is not evidence of zero loss.

## Lifecycle of an acknowledged write

A mutation, and the field groups its push envelope carries, move through one lifecycle.
`storage::Disposition` (`crates/storage/src/types/mutation.rs`) decodes that lifecycle from the
durable rows after any restart.

| State       | Durable facts                                                                 | Meaning after restart                                                                                   |
| ----------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `Absent`    | no receipt, no push envelope                                                  | Never acknowledged (acceptance is memory-only), or settled and its receipt, if it had one, acknowledged |
| `Failed`    | receipt `failed` with its error                                               | The handler failed. Nothing it wrote committed. A replay of the id answers the error and never commits. |
| `Queued`    | push envelope at its `commit_seq`, and a receipt `committed` when one is kept | Committed locally, not yet settled. The driver replays the same envelope bytes under `replay_id`.       |
| `Committed` | receipt `committed` with its result, no envelope                              | Committed locally and settled applied, or never replicated. A replay of the id answers the result.      |
| `Rejected`  | receipt `rejected` with its closed code and its `ConvexError` data            | Committed locally, then settled without being applied. A replay of the id fails with that code.         |

The edges are: accept (memory only), commit (one transaction holds the rows, the receipt, the
field groups, and the envelope), replay rotation, applied settlement, rejecting settlement,
failure, and acknowledgement. A receipt is kept only for a call a worker may replay under its id:
a browser follower's call, which crosses its pair to the leader, or a call a worker replays to the
leader of a later term, whether the mutation is replicated or device-placement (which commits with
no envelope, so its receipt alone answers a replay). It holds the answer the call got (its status and result, or its error),
never the call, and goes when that worker acknowledges the answer, which it does once the answer
is on its way to its page, or when the worker ends; a leader watches every worker the store keeps
receipts for when it takes its term, so the receipts of a worker that ended unanswered go too. A
caller that never replays (a Node or mobile client, or a leader's own page) keeps no receipt, and
its answer is the call's alone. A rejecting settlement records its closed code
(`EMBEDDED_REJECTED` or `EMBEDDED_INADMISSIBLE`) on the receipt, with the data of the
`ConvexError` an `EMBEDDED_REJECTED` handler threw (any other error is redacted, as Convex
redacts it, and carries none), in the same transaction that re-roots the lost rows and marks the
field groups `Rejected`; a replay then fails with an `EmbeddedError` (`MutationRejectedError`)
whose `code` is that code and whose `data` is that data, as a Convex client reads
`ConvexError.data`. If an envelope
disagrees with its record, the read fails `EMBEDDED_STORAGE` instead of guessing.

## Plain writes and revisions

Plain fields are plain Convex; collaborative fields merge and never conflict. A device runs a
mutation optimistically on what it holds, and its replay re-runs the same handler on what the
deployment holds, which is the truth:

| The deployment's run                        | Settlement              | The device                                                                                                        |
| ------------------------------------------- | ----------------------- | ----------------------------------------------------------------------------------------------------------------- |
| throws                                      | `EMBEDDED_REJECTED`     | keeps its write as a `rejected` revision on its device alone; the deployment stores nothing it denied             |
| authors a group a field refuses             | `EMBEDDED_INADMISSIBLE` | keeps its write as a `rejected` revision on its device alone; the deployment stores nothing it denied             |
| returns, over whatever the deployment holds | applied                 | writes every row its run wrote, and every row the deployment's run wrote that it holds, as the deployment left it |

No plain read is witnessed. For plain fields the later sync wins unless the handler reads and
decides: an increment counts from the deployment's value, a handler that refuses a locked row
refuses on the deployment's row, and a handler that reads a range the device never fully held runs
over the deployment's whole range. The device archives its version of every row a refused mutation
wrote, from that mutation's own after-image when a later local write still stands on the row, and
every collaborative group the mutation authored stays held as `Rejected` with its bytes. An
optimistic write stands on its device until its own settlement replaces it: a page that arrives
while it is queued moves only the row's base. This holds for any verdict, any interleaving of plain
and collaborative writes, any replay order, and any subsets of the rows the devices hold, and no
optimistic row outlives an applied settlement.

Each such revision holds the row's after-image, collaborative values included, as the device
rendered it after the write. The device lists its copy in the transaction that settles the write, so
the `list` and `get` helpers of `revisions(table)`, called from the application's own replicated
queries after its access check, read it offline and reactively. No revision is reached any other
way: `revisions(table)` registers no function, and each helper runs inside the application's
query or mutation. A revision is named by its content: the hash of its row and values with the row
and every id in them named by lineage id, so one state of a row is one revision with one `revId`
on every replica; the deployment derives it from what its run holds, and a device copy the run did not make leaves the device when the write settles. A refused write's
revision is named by the write and the row instead (it lives on its device alone), and a revision
stays until the application `remove`s it. A revision
the deployment holds replicates like any row: a page of the application's query that reads a row's
revisions discloses each one it returns, and any revision of the row written, restored or removed
re-runs that page, so every replica that reads the row's history pulls it and holds one row per
`revId`. `restore` of any revision is an ordinary replicated mutation's write: it marks
the revision `active` on the device and wherever the deployment keeps it, and writes the revision's
value over the row with `ctx.db.patch`, first keeping the row it overwrites as a `displaced`
revision when the two differ, so a restore is itself undoable: plain fields it leaves out
are cleared, and each collaborative value is diffed against the field as it stands and lands as the
field's one fresh group, so what other writers changed since stays wherever the value does not touch
it. A savepoint holds its row's values, collaborative ones as a read renders them, and restores
exactly as a refused write does: it adds to the field's history, and a concurrent edit merges with
the restore, and every device converges. A field the savepoint holds empty, or one never written,
is written back empty, and edits after it. A restore of a refused write carries the
restored revision as a restore checkpoint, so the deployment replays the restore of a rejection it
never held; an id the table types in the value names the restoring replica's row on the device and
is mapped to the hosted row when the push is dispatched: a rejection restored online or offline
leaves the deployment and every device on one row, the revision `active` on the device that held
it. The refused bytes are never offered again. A refused write is listed among its row's revisions
in the transaction that settles it, reactively and offline.

## Per-call contract

| Call                              | Commit                                                                                                    | Sync                                                                                                                       | Remote                                                | Recovery after a kill                                                                                                                                                                                          |
| --------------------------------- | --------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| mutation resolves                 | rows, record, each edited field's group, and envelope in one transaction                                  | queued; there is no sync fence on resolve                                                                                  | not yet settled                                       | `Queued` with byte-identical envelope, or `Committed`                                                                                                                                                          |
| mutation rejects locally          | nothing                                                                                                   | nothing                                                                                                                    | nothing                                               | `Failed`, or `Absent` if the kill came before the failure was recorded                                                                                                                                         |
| `client.flush()`                  | fences local durability only                                                                              | syncs every commit acknowledged before it; nothing when none was appended since the last sync, or the store runs in memory | none                                                  | every write acknowledged before `flush` was called survives a power cut; a failed sync rejects `EMBEDDED_COMMIT_INDETERMINATE` and ends the store instance, and a closed client rejects `EMBEDDED_STORE_ENDED` |
| `close`                           | idempotent and terminal; fences every deferred commit and runs the shutdown checkpoint before it resolves | fenced                                                                                                                     | none                                                  | every acknowledged write survives; a failed sync or checkpoint rejects `close` with its error (`EMBEDDED_STORAGE`)                                                                                             |
| `settled` applied                 | durable append; envelope deleted with the settlement's effects                                            | done                                                                                                                       | authoritative                                         | `Committed`                                                                                                                                                                                                    |
| `settled` `EMBEDDED_INADMISSIBLE` | refusal with its typed `refusal`; envelope deleted                                                        | done                                                                                                                       | the field refused the append                          | `Rejected`; the group is `Rejected` and its writer moves to a fresh actor                                                                                                                                      |
| `settled` `EMBEDDED_REJECTED`     | application domain decision; lost rows re-rooted to an archived revision                                  | done                                                                                                                       | refused by the application                            | `Rejected`, plus the archived revision                                                                                                                                                                         |
| `EMBEDDED_COMMIT_INDETERMINATE`   | unknown until reopen                                                                                      | fenced                                                                                                                     | page attempt marker decides `Applied` or `NotApplied` | the runtime reopens; the attempt resolves before any pull or replay continues                                                                                                                                  |

## Matrix by field kind and event

Legend: **Y** = guaranteed. **U** = unsupported; the claim is not made. **—** = does not apply.

| Event                                                    | cell | count | set | map | sequence | text | tree |
| -------------------------------------------------------- | ---- | ----- | --- | --- | -------- | ---- | ---- |
| clean close and reopen keeps accepted bytes              | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| OPFS reopen keeps field bytes                            | U    | U     | U   | U   | U        | U    | U    |
| process kill with a pending, accepted, or rejected group | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| process kill with the kind's own operations in flight    | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| offline edit, later join                                 | U    | U     | U   | Y   | U        | Y    | U    |
| a multi-group update is atomic                           | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| hosted apply keeps the group set                         | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| device-side compaction of field history                  | U    | U     | U   | U   | U        | U    | U    |
| conflicts converge                                       | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| inadmissible group lands nothing                         | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| rejected group state after a restart                     | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| inert operations render nothing and block nothing        | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| tree cycle keeps a real placement                        | —    | —     | —   | —   | —        | —    | Y    |
| historical and superseded anchors resolve                | —    | —     | —   | —   | Y        | Y    | —    |
| inert, anchor, or cycle state across reopen              | Y    | Y     | Y   | Y   | Y        | Y    | Y    |
| actor id and group counter across restart                | Y    | Y     | Y   | Y   | Y        | Y    | Y    |

A process kill at any lifecycle edge keeps every row with its acknowledged disposition, and a kill
or power cut after any file operation reopens to a whole prefix of committed transactions. A kill
with a group in flight keeps its bytes and its writer, and each kind's own operations (a
`cellAssign`, `countAdd`, `setAdd`, `mapAssign`, `sequenceInsert`, `textInsert` and `treeInsert`)
render after the reopen. An update holding one inadmissible group lands none of its groups, and the
field reads and reopens as before. Every push leaves the hosted checkpoint equal to the canonical
replay of the log in any delivery order, and both engines derive the same context roots. Conflicts
converge under any two delivery orders, and the TypeScript and Rust engines agree. A rejected
group stays `Rejected` after a restart, renders nothing, and the field stays authorable. The device
lists exactly the operations the component renders inert. Every rendered tree node stands at a
placement its parent lists. A clean or unclosed reopen reads a field's value, observation and inert
list as before, including an edit left inert by a concurrent retirement and a concurrent tree
cycle. After a restart the next group keeps the actor and spends a fresh counter; after a
rejection it starts a fresh actor; a refused plan, or a mutation that never commits, spends no
counter. The device never folds field history, by design. Offline edits that join later are
claimed for a document's map and text alone.

## References and container lifecycle

- A container created but never published is refused at authoring, and as `ownerNotUnique` on every ingest path. An operation whose container address names an operation that creates no container is refused `referenceKindMismatch` on every ingest path.
- A container published twice, or republished in a later group, is refused.
- A container published under the wrong kind, or a position used in a container of another kind, is refused at authoring.
- An edit into a retired (replaced or retracted) container is refused when its author saw the retirement, and held inert as `targetNotLive` when it was concurrent.
- A dangling target is inert with its reason, and a retracted element still anchors its neighbours on every delivery order.
- `move` keeps identity. Concurrent moves converge, and cycles break by `treeCycle`.
- An identity or group token from another field rejects at authoring; a position, element, node or scalar token from another field is refused `scopeMismatch` and lands nothing.
- A group authored for one field is refused by any other field as `foreignField` on every ingest path: a device commit of its own writer's group, a forward of another device's group, a pull import, a checkpoint or hydration, and the hosted component. Every frame names its field's canonical lineage key, and a path refuses a frame naming another before anything lands, so a group delivered to the wrong field before its own is refused there too; each path also binds an actor to the first field it lands in, durably across reopen.
- A group reaching a deleted row's field is refused `targetNotLive` everywhere and lands nowhere; authoring into a row the device deleted is refused before a counter is reserved; the deleted row's field is detached with its history retained, never pulled, folded, or resurrected, and every read of it — like a read of a field whose row the device does not hold — is refused `targetNotLive`; a device reclaims it in bounded, resumable slices once no unsettled group holds it.
- A field's canonical lineage is the provisional key of its row's insertion when a replica inserted the row, even when the field is first written after the insert push, and otherwise its final key. Every pull discloses it, including for a field with no history, and a pulling replica adopts it, durably across reopen. A field neither created nor pulled refuses authoring, commits and restores as `EMBEDDED_LINEAGE_PENDING`; no group names the unscoped key.
- An identity or group token answers by scope: one from another lineage gives `scopeMismatch`, another identity kind `wrongIdentityKind`, a forged key `unknownIdentity` (`unknownGroup` for a group token, which only the deployment spends), and one minted in the field is accepted; a position token answers the same by its container. Each refusal is `EMBEDDED_INVALID_ARGUMENT` carrying its code as `refusal`, on the device and the deployment.
- **Unsupported:** shared references across two staged fields.

## Rows, outbox, identity, and journal

- A kill after accept and before commit leaves `Absent`. The same id then commits once.
- A kill after commit leaves `Queued`, with the row present and the envelope byte-identical.
- A kill after replay rotation leaves `Queued` under the rotated `replay_id`.
- A kill after an applied settlement leaves nothing to replay; a kept receipt answers a replay with the result.
- A kill after a rejecting settlement leaves `Rejected` while its receipt is kept. A replay answers the rejection and never commits.
- A kill after failure leaves `Failed` while its receipt is kept, and the id never commits.
- The replica identity persists before any write is acknowledged.
- A commit sequence is never reissued across reopen.
- A page receipt commits atomically with its effects. A reopened driver resolves an attempt before it pulls.
- An indeterminate page commit reopens the same store and keeps local work.
- A hosted replay is recognized by `replayId` and answered with its settlement, never re-applied.
- A restarted replica's retry on a new request token is recognized by its `replayId`.
- A replay of a mutation that replica progress reclaimed is refused (`EMBEDDED_REPLAY_RECLAIMED`), never re-applied.
- A token reused for other bytes before its mutation is consumed, however long after, or other bytes under the same `replayId` on another request, is refused.
- A restored replica refused as `EMBEDDED_REPLAY_RECLAIMED` settles what the deployment consumed, takes a fresh `replicaId`, and pushes the rest of its queue. It never retries into the refusal.
- A later page opens after the held page its cursor continues, or, when none is held, alone: from its hosted cursor, or past its local cursor's boundary row, which the deployment resolves by reading its query up to that row. A boundary row the deployment no longer holds at the values the cursor read stands before every row holding them, so its page may repeat a row and never skips one.
- A page watch reads as Convex's server reads a paginated query it holds. Its first complete answer pins the page's end: a page not done at its `continueCursor`, a done page at the end of the range, where it grows with every row written past its start. Every later run reads from the page's start to that end, so pages chained by `continueCursor` hold every row once. An answer is complete unless it is a done answer given before the deployment's copy of the page reached the device, which pins nothing.
- Every cursor an application sees is the device's. A page answered from the deployment's copy ends at the device cursor of its end, and is served only when that end is where the watch pinned its read; otherwise the device's own run answers. The device sends its pin with the page, and the deployment's page ends there too: past the pinned row, or at the end of the range. A pin that moves reopens the page's pages in place, and no row leaves the store while they reopen.
- No run of a page's query asks for more rows than the device asked for: a page is pinned, counted and tiled in runs of at most its own `numItems`.
- A page reads as Convex's `paginate` does on the device and the deployment alike: `maximumRowsRead` and `maximumBytesRead` count the rows read before any filter and stop the page after at least one, which then answers `pageStatus` `"SplitRequired"` (`"SplitRecommended"` past three quarters of a limit) and a `splitCursor`. A page pinned at an end cursor, and a search, read whole.
- A file stored on a device answers its id at once, online or offline. Its bytes are written a chunk at a time under a stage no file names, and one commit publishes its metadata, its pending upload and the content its bytes hashed to, so a crash keeps the file whole or not at all, and the next open collects any stage it left.
- An upload sends the bytes the file's digest names, verified when the store published them and by the deployment before it binds them: a binding whose recorded sha256 or size differs is refused and the device uploads again on a later turn. `store(blob, { sha256 })` refuses a blob whose digest differs.
- A file a held page's rows name is downloaded a piece at a time into a stage, checked by size and sha256 when it is published, and installed whole under the id the row names; online a read of it loads until it lands. It leaves the device, bytes and all, once no held page names it, and a delete on the deployment removes it from every device. A failed download discards its stage and is retried on a later turn, never dropped.
- A row the device holds for a page stays in its store while the page is held, and a dropped query's page stays held until the deployment has released it: no row leaves the device while it is offline.
- A replay the deployment refuses on every run settles rejected on its first answer, with its code, and the queue behind it drains; one naming a row no earlier replay inserted on the deployment settles `EMBEDDED_REJECTED` without being sent. A settlement the store fails to write is written again from the answer the device holds, never asked of the deployment again.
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

This holds for rows across a cut after every file operation, natively and on OPFS. A field group
commits in the same transaction as its rows and envelope, and its bytes are guaranteed across a
native kill; reopening them from OPFS is not claimed, and the matrix marks it unsupported.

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

| Code                                                                               | Meaning                                                                                                                                                                          |
| ---------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `EMBEDDED_INVALID_ARGUMENT`                                                        | input the caller passed is not accepted; the message keeps Convex's text where Convex documents an error for that input                                                          |
| `EMBEDDED_INVARIANT`                                                               | an engine or binding assumption broke; unreachable by callers, a bug to report                                                                                                   |
| `EMBEDDED_DEFINITION`                                                              | a schema or function definition is invalid, or the application cannot be bundled                                                                                                 |
| `EMBEDDED_RUNTIME`, `EMBEDDED_REPLICATION`, `EMBEDDED_STORAGE`, `EMBEDDED_OFFLINE` | the host, the remote channel, local storage, or the missing deployment failed                                                                                                    |
| `EMBEDDED_STORE_INCOMPATIBLE`                                                      | the path holds a store another layout wrote, or bytes no engine store holds; open refuses it, leaves every byte, and opens only after a reset                                    |
| `EMBEDDED_HOSTED_INDETERMINATE`                                                    | a hosted mutation or action returned no definitive result before the hosted timeout; the deployment may have committed it. A hosted query in the same case is `EMBEDDED_OFFLINE` |

An append the field refuses, at authoring on the device or at admission on the deployment, is
`EMBEDDED_INADMISSIBLE` with a `refusal` from the one vocabulary both engines share
(`AdmissionCode`): `error.refusal` on the device and `data.refusal` on the deployment name the same
law for the same write, and a same-id retry of a write settled that way answers the same refusal.
The authoring limits and the refusal each one answers are listed under
[Collaborative fields](/features/collaborative-fields#limits).

## Explicit non-guarantees

- **A stale replay's collaborative content.** A replayed mutation's carried group is proven to be
  exactly what its handler writes whenever the deployment still reaches the cut its context names:
  the root it published there, or the log past an older kept root, however many groups raced it.
  A group authored from a cut collection has taken (its context names a group below the collected
  floor, after a device stayed offline past the retained history) is stale: it is admitted on the
  admission laws alone and merges as any group does, and the handler's reads of that field answer
  it as it stands. Its operations are not checked against what the handler writes. A replay's cut
  is stale only once collection took every root inside its context.
- **Outcome of a reclaimed replay.** A replica restored from an older copy of its store cannot
  learn whether its reclaimed mutations were applied. It settles them as rejected
  `EMBEDDED_REPLAY_RECLAIMED`, keeps their local after-images as revisions, and takes the
  authoritative rows from the next pull. Locally, a kept receipt of a reclaimed mutation answers a
  replay of its id with that rejection.
- **Acceptance.** An accepted call that has not committed is not durable. The caller was never
  acknowledged, and a kill forgets it.
- **Kill with merge state.** A kill with a group in flight is claimed for a group that creates and
  publishes containers and carries assignments, additions and inserts; moves and retractions in
  flight are not claimed. A kill between file operations is claimed for rows only; for field
  groups the claim covers kills between store calls.
- **Uncommitted writers.** A writer whose group was authored but never committed is bound only in
  memory, so a restart forgets it.
- **Savepoint values across replicas.** A savepoint is taken on each side by its own run of the
  mutation: the deployment's copy holds the values as its replay read them, and a replica keeps
  whichever copy of the `revId` reached it first.
- **Offline join, restore, and rejected-state recovery** are guaranteed only for the kinds marked
  Y above.
- **Fresh-store receipt comparison.** A fresh store has no receipt. It re-pulls from zero, and
  nothing compares against a prior store's receipts.
