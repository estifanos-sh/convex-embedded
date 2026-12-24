---
title: Guarantees
description: What an acknowledged write means for commit, sync, remote settlement, and recovery, per fault class and field kind.
---

This page summarises the normative specification in `docs/spec`. Each unsupported outcome is named
explicitly. A converged replica is not evidence of zero loss: a write is accounted for only when it
merged, or its version is archived.

## Lifecycle of an acknowledged write

A mutation, and the record its push carries for the collaborative fields it wrote, move through
one lifecycle, which the durable rows hold after any restart.

| State       | Durable facts                                                                                                  | Meaning after restart                                                                                                                                                  |
| ----------- | -------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Absent`    | no receipt, no queued call                                                                                     | Never committed (a call accepted and not yet committed, or a device run that threw), or settled and its receipt, if it had one, acknowledged                           |
| `Failed`    | receipt `failed` with the deployment's error                                                                   | The deployment answered the call with an error (a device run that throws online is sent there). Nothing committed on the device. A replay of the id answers the error. |
| `Queued`    | the call in the outbox, its record queued, and a receipt `committed` when one is kept                          | Committed locally, not yet settled. The driver pushes its record as the commit authored it.                                                                            |
| `Committed` | receipt `committed` with its result, nothing queued                                                            | Committed locally and settled applied, or never replicated. A replay of the id answers the result.                                                                     |
| `Rejected`  | a `rejected` revision with its closed code and its `ConvexError` data; the receipt, if kept, stays `committed` | Committed locally, then settled without being applied. A replay of the id answers the result the call got; the refusal is the revision, and its code the logged error. |

The edges are: accept, commit (one transaction holds the rows, the receipt, the record and the
outbox's call), applied settlement, rejecting settlement, failure, and acknowledgement. A mutation
whose device run returns resolves at its commit and waits on no verdict. One whose device run throws
commits nothing: the call is sent to the deployment, whose answer it takes, waiting in memory for
a session while the deployment is out of reach (`docs/spec/mutations/online.yaml, Deployment` and
`docs/spec/mutations/online.yaml, Offline`). When a write resolves, every
subscribed query it changed has already answered at or after it.

A receipt is kept for every mutation a browser page calls, whichever tab's worker leads, written in
the commit's own transaction and in its outbox call, so a replay of its id after a worker ends, the
leader moves or the store is emptied answers from it (`docs/spec/runtime/tabs.yaml, Receipt`). It
holds the answer the call got, never the call, and goes only by an event: the page acknowledges it
with its next frame to its worker, or the next leader's attach drops every receipt the page no
longer awaits. A device run that threw keeps no answer, so a replay runs it again, as Convex does. A
Node, Bun or native client never replays: it keeps no receipt, and its answer is the call's alone.

A browser page also stages each mutation it calls in the origin's `localStorage`, in the call's own
task, until an answer decides it (`docs/spec/storage/stage.yaml, Staged`). A page closed, reloaded,
crashed or quit with calls unanswered loses none: the next page holding that client's lock carries
them, each judged under the client's receipt, so none runs twice. What the browser had not yet
written to disk when the device lost power or the browser was killed outright is lost, as an
unsynced commit is. A call the origin's quota cannot stage is refused in the call,
`EMBEDDED_INADMISSIBLE` `limitExceeded` naming `stageBytes`, and writes nothing. On Node and native
hosts an accepted call is held in memory until it commits.

A rejecting settlement leaves the receipt as the call kept it: the call resolved at its local
commit, so a replay answers that result. The closed code (`EMBEDDED_REJECTED`,
`EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED`) and the data of the `ConvexError` an
`EMBEDDED_REJECTED` handler threw (any other error is redacted, as Convex redacts it, and carries
none; data too large for a receipt settles `limitExceeded` instead) are kept on the write's
`rejected` revision, in the transaction that archives the write; the client's `logger` logs it as
Convex logs a failed mutation.

## Plain writes and revisions

Plain fields are plain Convex. A device runs a mutation optimistically on what it holds, and its
push runs the same handler once on the deployment, on what the deployment holds, which is the
truth:

| The deployment's run                                                                                    | Settlement                              | The device                                                                                                                                                                                        |
| ------------------------------------------------------------------------------------------------------- | --------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| throws, or is refused unrun (a function the deployment lacks, or a run Convex's own limits rolled back) | `EMBEDDED_REJECTED`                     | keeps its write as a `rejected` revision on its device alone; the deployment stores nothing it denied                                                                                             |
| crosses a Convex limit, or a record crosses a bound                                                     | `EMBEDDED_INADMISSIBLE` `limitExceeded` | keeps its write as a `rejected` revision on its device alone; the deployment stores nothing it denied                                                                                             |
| returns, over whatever the deployment holds                                                             | applied (`merge`, `head` or `none`)     | takes the rows the run inserted, deleted or replaced whole as the deployment left them; every other row it wrote keeps the device's write until released, then takes the deployment's last answer |

A device holds its run of a replicated mutation to [Convex's
limits](https://docs.convex.dev/production/state/limits) with a prediction of what the deployment's
run will add, so a write that would cross a limit there throws `EMBEDDED_INADMISSIBLE`
`limitExceeded` at once on the device and writes nothing; the deployment refuses only what the
device could not see, such as rows it did not hold. A local function never reaches Convex, and no
Convex limit on a transaction, a result or a run's time binds it.

No plain read is witnessed. For plain fields the later sync wins unless the handler reads and
decides: an increment counts from the deployment's value, a handler that refuses a locked row
refuses on the deployment's row, and a handler that reads a range the device never fully held runs
over the deployment's whole range. An optimistic write stands on its device until its own
settlement replaces it: a page that arrives while it is queued moves only the row's base. A refused
write's rows go back at once to the deployment's last answer, and a row only the device inserted
leaves. This holds for any verdict, any interleaving of plain and collaborative writes, any order of
pushes, and any subsets of the rows the devices hold.

A refused write, and an applied one whose collaborative write did not merge (a `head` or `none`,
below), keeps on its device one revision per row it wrote, with origin `rejected`,
or `replaced` for an applied one, and its `mutationId` the write's: the row's whole after-image, its plain values and each collaborative
value the write changed as the write's own view rendered it, and every other collaborative value as
the device holds it when the write is archived. A refused write's revision also says why: `code` is
its closed code and `data` the `ConvexError` data the deployment's handler threw, or
`{ refusal: "limitExceeded" }` for an inadmissible write; both are absent on every other revision. A
write the outbox carried past a store this build could not read, replayed with no device run and
refused, is listed the same way, its value the plain values its run left in each row it wrote; the
collaborative values its old store held are not carried. The device lists it in the transaction
that settles the write (a Head'ed write once the deployment's write for it lands), so the `list`
and `get` helpers of `revisions(table)`, called from the application's own replicated queries after
its access check, read it offline and reactively. `revisions(table)` registers no function: each
helper runs inside the application's query or mutation.

A refused write's revision is never stored on the deployment: it is named by the write and the row,
lives on its device alone, and survives an emptying of a store its build reads (another epoch),
which the outbox carries it across. Any other revision is named by its content, the hash of its table, row and values, so one
state of a row is one revision with one `revId` on every replica. The deployment's run makes its own
revisions; a device copy the run did not make leaves when the write settles, and the deployment's
arrives by pages. A savepoint or displaced revision a device's mutation retained names that
mutation's `mutationId` on every replica. A revision the deployment holds replicates like a row: a
page that returns it holds it, and any change to the row's revisions re-runs that page. A revision
stays until the application `remove`s it; the active one is never removed, and a deleted row's are
kept.

`restore` of any revision is an ordinary replicated mutation's write: it marks the revision
`active`, and the one active before it `retained`, and patches the revision's value over the row,
first keeping the row it overwrites as a `displaced` revision when the two differ, so a restore is
itself undoable. Plain fields it leaves out are cleared, a collaborative field it does not hold is
left as it stands, and each collaborative value it holds is the record's write, so it lands as one
record and merges with what landed since. A list item or tree node dropped since comes back as a
new item under a fresh `_id`. A required collaborative field the savepoint holds empty, or one never
written, is written back empty; an absent optional one is left out. Restoring onto a deleted row is
`EMBEDDED_INVALID_ARGUMENT`, its revisions staying readable. A restore of a refused write carries
the restored revision, so the deployment replays the restore of a rejection it never held; an id in
the value names the restoring replica's row on the device and the hosted row on replay. The refused
bytes are never offered again.

## Writes outside the replicated functions

A plain or internal mutation, a scheduled function, the dashboard and `convex import` write a
replicated table's row as plain Convex, and every device that holds the row receives it. A
collaborative field's value is in the row too, so they may set it: the next push or settle on that
field adopts the value as a write at head, whatever its size, and devices' edits merge with it from
there. A row deleted without a replicated function keeps its fields until a device's write to it is
refused; that write is kept as a `rejected` revision, and the fields are then collected whole.

The devtools' row editor changes device tables only: its edit of a replicated row is refused
`EMBEDDED_UNSUPPORTED` and writes and queues nothing. A replicated row changes through the
application's mutations, and the deployment's copy through Convex's dashboard.

A restore of the deployment to an earlier state (`convex import --replace-all` of an earlier export)
is met by every device that read or wrote what the restore took as another epoch: it keeps what
only its store holds, empties, and replays its outbox, each write decided by the deployment's run
(`docs/spec/sync/drift.yaml, Diverged`). A write the deployment answered and the restore took is gone
with that history, as in Convex.

## Collaborative writes: model A

A collaborative field is sequenced: the deployment orders every write of it into one log of
insert-only rows, and a device follows that log. A mutation that writes collaborative fields
authors one record under its replica's writer, counter and clock, naming for each field it writes
the field (its `fieldRef`), the seq `S` the device's run read it at, and the edits: the diff of the
value the mutation wrote against the field as the mutation found it. An edit names the ids it
expects (an insert its left origin, a delete or mark its two ends), never a position, so the same
bytes are the same write on any state (`docs/spec/fields/merge.yaml, Rooted`).

The run on the deployment decides the record. It reads each field at `B`, the record's authored
base: what the device read, with the writer's own earlier records folded on as they settled, which
is Convex's in-order mutation semantics. Then:

| Outcome         | When                                                                                                                                            | The deployment                                                                                                                                                       | The device                                                                                            |
| --------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| `merge`         | the record's edits, folded on `B`, render the value the run wrote there, whatever ops spell it, and the run writes no other collaborative field | places the edits as authored, merged with every other writer's row since `S`                                                                                         | keeps what it showed: the record becomes canonical once its row arrives                               |
| `head`          | the run writes a collaborative field otherwise, or the record stood on a state the deployment lacks (an own earlier record Head'ed)             | places the run's own compile against `B` as a row naming the record (`headOf`), merged with every concurrent edit since `S`; it never writes the value over the head | shows the record until that row lands, then shows the deployment's write and archives its own version |
| `none`          | the run writes nothing a field does not already hold                                                                                            | applies the run's plain writes                                                                                                                                       | archives its version                                                                                  |
| `rejected`      | the handler threw, or the deployment refused to run it                                                                                          | writes nothing but the receipt                                                                                                                                       | archives its version; `EMBEDDED_REJECTED`                                                             |
| `limitExceeded` | the run crossed a Convex limit, or the record a bound, or its fold could                                                                        | writes nothing but the receipt                                                                                                                                       | archives its version; `EMBEDDED_INADMISSIBLE` `limitExceeded`                                         |

Most kinds are held as chunks rather than a log (`docs/spec/fields/merge.yaml, Holds`): a text, a
set, a count, an object of those, and a list or tree of plain values or flat objects. Such a record
is answered applied, refused, or `replaced` with the correction its handler wrote at head, which the device
shows once it lands, archiving what it showed as for a Head; a replaced record does not end its
call, and the records after it run at head behind it (`docs/spec/fields/merge.yaml, Turn`).

Every outcome spends the record's counter, so the records behind it are admitted, and moves the
replica's clock past every id it minted, so no id is minted twice. A record is merged, and its
`(writer, counter)` canonical, only if its edits entered the log as authored; every other outcome
leaves the run's write standing, and the device's version is never lost.

Where a collaborative value differs from a plain column, it says so:

- A handler that takes the field as its declared argument (`e.text()`, `e.list()`) and rewrites a
  stretch of it, run by several writers together, leaves each writer's edits side by side where a
  plain column would keep the last. Taken as an undeclared argument (`v.string()`), the value is
  written whole, and a later-landing write replaces the record (`docs/spec/fields/merge.yaml, Both`).
- A rule a handler checks over a whole value (a length, a count, a required shape) holds for the
  value that handler wrote, not across writers: concurrent records each pass their own check, and
  their merge can break it. Keep such a value in a plain column (`docs/spec/fields/merge.yaml, Rules`).
- Concurrent moves of one list item or tree node, and concurrent sets of one key, resolve by commit
  order: the last committed stands (`docs/spec/fields/merge.yaml, Last`).
- A record's rows are in the row once its settle folds them: until then a hosted reader of the row
  can see the record's plain effects without its collaborative value, and the device that pushed it
  reads `queued` and shows its own write (`docs/spec/fields/sequencer.yaml, Lag`).

A device pushes its records over one session, one call at a time carrying every record then waiting,
oldest first, each as its mutation authored it at commit. The deployment admits a replica's records only in its counter's
order: one past the next is answered `out-of-order` and sent again; one minting below the replica's
clock is answered `clock` and authored again past it. A resend of a settled counter with the same
seed is answered its receipt, never applied twice. A record pushed under another identity than the
one its replica was first admitted under is answered `unbound`: it settles nothing and stays queued
until a session of its own identity pushes it. A call whose answer the network lost goes again as it
was. A call that fails untyped, or whose socket Convex closes with an internal error, blames no
record yet: calls carry half as many, down to the oldest unanswered record alone, and only a record that fails alone is
refused `EMBEDDED_REJECTED` unrun and archived. A call with no record to blame waits on the
reconnect clock and goes again however often it fails (`docs/spec/sync/push.yaml, Resent, Untyped`). A mutation no device ran (internal, scheduled, cron, a
client's direct call) writes each field as a row of the field's hosted writer at head, in the
mutation's own transaction, so every later mutation reads its write, and every query once its settle
folds it.

## Disclosure, capabilities and retention

A query discloses exactly what its handler returns. A page returning a row whole discloses, for
each collaborative field of it, a capability: the deployment's keyed seal of the caller's identity,
the field and the page run's snapshot. A field's feed and snapshot answer only a caller showing a
capability minted for it, and answer only rows at or below that snapshot, so losing access stops
what a device can read at the last page it was given. A row the run read and did not return whole is
withheld: nothing of it goes down, not even its table or id, and the answer carries only a digest
of the set of such rows. An optional field no write has
started is absent, as Convex holds an optional field no write set: no page discloses it, and every
read, online or offline, answers the row without it. A query whose result withheld rows runs on the device, its
own writes included, while the rows its own run read and did not return have the same digest, and
otherwise shows the deployment's answer, online and offline. A write of the device's
that turns a query to rows it did not read before, such as the pages of another space, does not
show there until the deployment answers: the device cannot tell which rows it lacks, so the query
keeps the answer it last showed while a write in it waits, and otherwise shows the deployment's.
Under a page or space made on the device nothing is missing, so what is written there shows at once.
Two cases differ from Convex. Where one write in a kept answer is refused, its caller hears at once,
but what it showed leaves the screen only with the other writes in that answer. Where the push of a
page made here ran and its reply was lost, a count under that page leaves out what other clients
wrote there until the reply comes. A query that read by id a row the device does not hold,
or a field it holds only as a manifest, loads while connected and is refused `EMBEDDED_UNHELD` offline. A mutation writing a row
the device does not hold commits nothing on the device: the deployment runs it, once it is reached
where the device is offline. One reading a field not yet landed commits nothing
and runs again once it lands while connected; offline it waits for the deployment the same way.

The deployment keeps a field's log above its floor, the frontier every writer's latest row covers.
A deleted character, item or node below the floor is dead: its text goes, and its position stays so
the origins naming it hold. A writer that never returns holds the floor where it left it until a
reset, since no event says a device is gone and elapsed time decides nothing
(`docs/spec/fields/log.yaml, Dead`): an offline replica costs the deployment the deleted content
written since it left, never a write.

A held page not watched (offline, reopened, or left by every client that held it) is caught up by
its watch once watched again, and its fields by their feeds from the stored seq, or a snapshot; the
device's pending records stay held over it and settle as any record does.

## Peer sessions

Devices of one principal can share a session (`docs/spec/sync/peers.yaml, Effects`). A session
shares effects, never calls: the author runs its mutation once and sends its members the rows and
field rows its run wrote; no member runs a handler or checks authorization. A placed write is
advisory until the deployment answers its record, whose run decides it as any record's, and closing
a session drops every write other members placed, leaving the store as the deployment last answered
it and the member's own records untouched.

Each record reaches the deployment once. Its author pushes it, or, while the author's connection to
the deployment is down or once it has left the session, a linked member pushes it as a carried
batch, which runs as the author's identity and spends the author's counters; the author then asks
that record's answer by counter and seed rather than push it again
(`docs/spec/mutations/admission.yaml, Asked`). A record with files, uploads or held fields travels
only with its author. A sealed field crosses a link as its envelope and opens only on a member
holding its key. A link or directory row refused is `EMBEDDED_PEER_REFUSED` with its `reason`; the
link closes and every device keeps its records.

## Sealed fields

A [sealed field](./sealed-fields.md) changes when a call commits, not what happens after. A
call whose sealed argument needs a key, keyring log or sender key the device does not hold yet
commits nothing and is never handed to the deployment, which would carry its plaintext. While the
deployment is reachable it waits in memory and runs again at each event that can deliver what it
needs; it is refused `EMBEDDED_UNHELD` once the device is unreachable, or once the deployment has
answered for good that the key will not come (`docs/spec/fields/sealed.yaml, Unkeyed`). A read of a
sealed value whose key the device lacks loads, and refuses `EMBEDDED_UNHELD` once the deployment
answered so; a value that does not open is `EMBEDDED_SEALED` (`forged`, `shape` or `unsuited`), and
nothing stands in for it. A write stopped at a keyring entry of a suite this version does not read
is refused `EMBEDDED_SEALED` `unsuited` and commits nothing. Envelopes, wraps, sender records and
keyring entries are layouts frozen from the stable release (1.0), which every later version then
reads; before 1.0 a change to one rotates like any contract (`docs/spec/fields/sealed.yaml`, Frozen).

## Per-call contract

| Call                                | Commit                                                                                               | Sync                                                                                  | Remote                     | Recovery after a kill                                                                                                                                                                                     |
| ----------------------------------- | ---------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | -------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| mutation resolves                   | rows, receipt, record and outbox call in one transaction                                             | written to the log, synced by the next fence                                          | not yet settled            | `Queued` with the same record, or `Committed`                                                                                                                                                             |
| device run throws                   | nothing                                                                                              | nothing                                                                               | online, the call is sent   | `Absent`, or `Failed` once the deployment's error was kept; a browser page's call staged and unanswered runs again                                                                                        |
| `client.flush()`                    | fences local durability only                                                                         | syncs every commit acknowledged before it, in the browser by the leader for every tab | none                       | every write acknowledged before `flush` was called survives a power cut; a failed sync rejects `EMBEDDED_COMMIT_INDETERMINATE` and ends the store instance, and a closed client rejects `EMBEDDED_CLOSED` |
| `close`                             | idempotent and terminal; finishes every write already asked, fences and folds the log                | fenced                                                                                | none                       | every acknowledged write survives; a failed sync rejects `close` with `EMBEDDED_COMMIT_INDETERMINATE` and ends the instance; any other failure rejects it, never dropped                                  |
| settled `merge`                     | the record's call settled with the settlement's rows; the record stays pending until its row arrives | done                                                                                  | authoritative              | `Committed`                                                                                                                                                                                               |
| settled `head` or `none`            | settled with the settlement's rows; the write archived (a Head once its row lands)                   | done                                                                                  | the run's write stands     | `Committed`, plus the archived revision                                                                                                                                                                   |
| settled `EMBEDDED_INADMISSIBLE`     | refusal with its `refusal`; the write archived                                                       | done                                                                                  | a bound refused the record | `Rejected`, plus the archived revision; the counter is spent and the replica's writer unchanged                                                                                                           |
| settled `EMBEDDED_REJECTED`         | the application's decision; the write archived                                                       | done                                                                                  | refused by the application | `Rejected`, plus the archived revision; the counter is spent and the replica's writer unchanged                                                                                                           |
| settled `EMBEDDED_REPLAY_RECLAIMED` | the write archived                                                                                   | done                                                                                  | removed device, or a copy  | `Rejected`, plus the archived revision; the replica moves its unresolved records to a fresh writer                                                                                                        |
| `EMBEDDED_COMMIT_INDETERMINATE`     | unknown until reopen                                                                                 | fenced                                                                                | none                       | the core reopens the same store, which decides                                                                                                                                                            |

## Matrix by field kind and event

Legend: **Y** = guaranteed. **U** = unsupported; the claim is not made. **—** = does not apply.

| Event                                                    | count | set | object | list | text | rich | tree |
| -------------------------------------------------------- | ----- | --- | ------ | ---- | ---- | ---- | ---- |
| clean close and reopen keeps accepted bytes              | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| OPFS reopen keeps field bytes                            | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| process kill with a pending, settled or archived record  | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| offline edit, later join: merged or archived, never lost | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| an edit on a base others have since passed still merges  | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| a record of several fields settles once for all of them  | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| a hosted write is placed as a device's merged record is  | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| every replica converges on the deployment's value        | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| a record past a bound lands nothing                      | Y     | Y   | Y      | Y    | Y    | Y    | Y    |
| a count sums every difference exactly, in any order      | Y     | —   | —      | —    | —    | —    | —    |
| a key or member renders the last write placed on it      | —     | Y   | Y      | —    | —    | —    | —    |
| a deleted character, item or node never renders again    | —     | —   | —      | Y    | Y    | Y    | Y    |
| a deleted character, item or node still anchors          | —     | —   | —      | Y    | Y    | Y    | Y    |
| concurrent moves of one item: the last committed stands  | —     | —   | —      | Y    | —    | —    | Y    |
| a tree move that closes a cycle goes back                | —     | —   | —      | —    | —    | —    | Y    |
| replica counter and clock across restart                 | Y     | Y   | Y      | Y    | Y    | Y    | Y    |

A record commits in the same store transaction as its rows and outbox call, so every crash law of
the store ("Acknowledged writes are durable", below) holds for it as for a row, natively and on
[OPFS](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system).
A process kill at any lifecycle edge keeps every row with its acknowledged disposition and every
record with its counter, clock and pending state; a kill or power cut after any file operation
reopens to a whole prefix of committed transactions. A record whose push the device lost the
answer to goes again byte for byte under its counter and is answered from its receipt. After a
restart the replica keeps its writer and its next record spends the next counter, unless the store
was sending when it ended: it then writes under a fresh writer from its open
(below). A refusal, a Head or a `none` spends its record's counter and leaves the writer as it was;
a mutation that never commits spends no counter. Every replica that holds a field converges on the
deployment's value of it: a device folds each row only once every row it names has arrived, and a
feed page whose ids do not hold writes nothing and installs a snapshot of the field.

## Field identity and references

- A field is named for its life by its `fieldRef`, derived from its table, its row's hosted id and
  the field. Only the replica that inserted the row names its fields by the id it minted, until the
  insert settles; any other holds a field only once a page discloses it, under the name the page
  gives. There are no aliases.
- A record names every field it writes; a feed or snapshot answers one field, and the device applies
  a row only to the field whose feed delivered it.
- An `open` naming a field under no capability, or another caller's or field's, is refused
  `capabilityMissing` or `capabilityForeign`: each `EMBEDDED_INVALID_ARGUMENT` carrying its code as
  `refusal` (`CapabilityCode`), and none lands anything. The device drops that capability until a
  page discloses the field under another, and stays online.
- A list item's or tree node's `_id` is opaque: an application reads it and writes it back, never
  builds it. An `_id` a write names that the field does not hold is `EMBEDDED_INVALID_ARGUMENT`.
- An id inside a collaborative value is written into the record as the row's lineage id; each side
  renders it through its own ids, so a device's record and the deployment's compile agree.
- A push admits only records of the writer its replica id derives; another is
  `EMBEDDED_INVALID_ARGUMENT`. A replay claiming an id under another owner's prefix, or another
  row's lineage or counter, is `EMBEDDED_INVALID_ARGUMENT`.

## Rows, outbox, identity, and journal

- A kill after accept and before commit leaves `Absent`. The same id then commits once.
- A kill after commit leaves `Queued`, with the row present and its record unchanged.
- A kill after an applied settlement leaves nothing to push; a kept receipt answers a replay with
  the result.
- A kill after a rejecting settlement leaves `Rejected` (the revision). A kept receipt still answers
  a replay with the call's result, and the id never commits again.
- The replica identity persists before any write is acknowledged, and a commit sequence is never
  reissued across reopen.
- A settled record is recognized by its replica's counter and its seed, a random id its device drew
  for it: a resend with the same seed is answered its receipt, never applied again, whatever else
  its device rewrote in it since.
- A replica restored from an older copy of its store, whose counters the copy pushed, is answered
  each such record's receipt where the copy pushed the same record, its true outcome;
  `EMBEDDED_REPLAY_RECLAIMED`, settled rejected and archived, where the
  receipt retired; and `taken` where the deployment holds another record at that counter. Then it
  moves every unresolved record to a fresh writer and pushes the rest. It never retries into the
  refusal, and none of its records runs twice (`docs/spec/sync/reclaim.yaml, Settled`).
- A push names no writer its store retired, so the deployment takes its `replayed` mark as stated,
  and a false mark gains nothing: it only answers a counter its writer already filed, from that
  counter's own receipt and under the seed that receipt holds. It never runs a record, never
  answers another call's receipt, and never reaches past the writer the push is bound to
  (`docs/spec/mutations/admission.yaml, Bound`).
- A write is sent only once a fence covers it, so a power cut never takes back a write the
  deployment may have run, and none runs twice (`docs/spec/storage/durability.md`, Sent). The write
  itself returns at its commit and never waits for that fence. A store that was sending when it
  ended writes under a fresh writer from its next open (`docs/spec/sync/reclaim.yaml, Fresh`).
- An identity's unpushed writes stay in its partition when the client signs out or switches, and
  land once under their own principal; a later session of the same user lands them.
  `client.clear()` empties the partition the store stands in but keeps what its queue is sent and
  settled from, so its unsent writes still land.
- A schema change that refuses a queued mutation cuts it, with what depends on it, from the queue:
  each cut call stays a `rejected` revision.
- Pages chained by `continueCursor` hold every row once: a page's first complete answer pins its
  end, every later run reads from its start to that end, and the device sends its pin so the
  deployment's page ends there too. A page whose boundary row the deployment no longer holds may
  repeat a row, never skip one. Every cursor an application sees is the device's.
- A page is one run of its query at the count the device asked, or to its pinned end. A page whose
  rows exceed one transaction's reads or one return ends at the last row it took and opens in
  pieces, never refused or answered partial.
- A file stored on a device answers its id at once, online or offline. Its bytes publish with its
  metadata in one commit, so a crash keeps the file whole or not at all, and a throwing mutation
  stores nothing.
- An upload sends the bytes the file's digest names. A binding the deployment refuses for its form
  is cured by a new reservation; one whose sha256 or size differs is rejected and no retry cures it.
  A rejected binding drops the upload, and each write naming the file settles `EMBEDDED_REJECTED`
  and is archived. `store(blob, { sha256 })` refuses a blob whose digest differs.
- A file a held page's rows name is downloaded into a stage, checked by size and sha256, and
  installed whole under the id the row names; online a read of it loads until it lands, and offline
  it is refused `EMBEDDED_UNHELD`. A failed or mismatched download is discarded and read again at
  the next connection event, never dropped. It leaves the device once no held page's row names it,
  and is deleted once a page answers it `null`, as Convex's `getUrl` does.
- A row stays in the store while a held query lists it or a device write to it is pending, and
  leaves only by a release. An applied write's rows are released once every held page the app
  subscribes has answered at or after its commit. A query the app unsubscribes stays on the
  device, dormant, with its rows, until its answer after a later subscribe supersedes its pages or
  the partition resets; subscribed again offline, it reads what the store holds. A query the app
  swaps for another in one scope write keeps the rows the new one discloses in the store
  throughout.
- A replicated query the deployment refuses, one whose page size no query can ask, and a later page
  whose cursor names nothing it could start from are refused on that query's own watchers, as
  `EMBEDDED_REPLICATION`, until it answers again. Replication stays `online`: only a transport or
  protocol failure moves it to `error`.
- A page that freezes or hides ends its store worker without a close and keeps every acknowledged
  write: each commit's frame is in its OPFS file before the write resolves, and the page fences as
  it hides and its leader as it leaves. A follower tab runs no worker and holds no store files.

## Acknowledged writes are durable

A commit returns once its frame is written to the store's log, and syncs nothing. A fence syncs the
log once however many commits it covers (`docs/spec/storage/durability.md`). Fences run at `flush`,
`close`, a migration's cutover, before a write is sent, one fence covering every write queued by
then, and at each lifecycle edge after which the host
may freeze or end the process: a browser page turning hidden and its leader's worker departing, iOS
entering the background or terminating (the store letting its lease go), Android's UI hidden, React
Native's `AppState` `background`. Node and Bun have no such edge: an open client's thread holds its
process, which ends by its close, a fence, or a kill. So an acknowledged write survives anything that
leaves the operating system running, and survives a power cut once a fence covers it:

- In the browser, a commit returns once its log frame is written through the OPFS sync access
  handle, which sets the file's bytes outside the worker. An acknowledged write survives a crashed
  tab, a closed tab, a terminated worker and a frozen or hidden page (bfcache), whose worker ends
  without a close. A fence calls the handle's `flush()`, in the tab whose worker leads the store,
  for every tab's writes.
- Natively (the Node addon and the iOS and Android libraries), a commit returns once its frame is
  written to the log file with `pwrite`, into the operating system's cache. An acknowledged write
  survives a killed or crashed process. A fence calls `fdatasync` ([`F_FULLFSYNC` on Apple
  platforms](https://developer.apple.com/documentation/xcode/reducing-disk-writes), as Rust's
  `File::sync_data` does there), and a new file's directory entry is ordered before the file's
  first write (a barrier, `F_BARRIERFSYNC` on Apple platforms).

A power cut before a fence may drop any acknowledged write since the previous one, so one made in
the foreground and never followed by a fence or a trip to the background, which was therefore never
sent, is the only write a cut can drop. Reopening the store, after any of these, finds a whole prefix of committed transactions,
never part of one. This holds for rows and records alike across a cut after every file operation,
natively and on OPFS: a record commits in the same transaction as its rows and outbox call.

Every unit the store lays down is sealed under a key its host keeps in its secret slot
(`docs/spec/storage/cipher.md`). A store whose key is lost (its slot gone, or its files moved where
the wrapping key is not) opens emptied, and its unsent writes are lost with it, as a wiped device's
are: the one loss of a write by design.

## A failed durable sync ends the store instance

When storage reports that a durable sync failed, the runtime does not retry the sync. The
operating system may already have dropped the pages it could not write, so a retry could report
success for data that is gone. Instead the store instance ends and the core reopens the same
storage, on every host, with the pack, replication and watches the old instance had. Nothing is
deleted.

Two error codes describe the failure:

| Code                            | Raised by                                                                         | Meaning                                                                                            |
| ------------------------------- | --------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| `EMBEDDED_COMMIT_INDETERMINATE` | The commit whose sync failed, and a mutation the outbox keeps when the store ends | The commit may or may not have landed. The reopened store decides, and sends a kept one later.     |
| `EMBEDDED_STORE_ENDED`          | Every later call on the ended instance: reads, mutations, fences                  | The call did nothing and the store kept nothing of it. Issue it again once the store has reopened. |

A call answered `EMBEDDED_STORE_ENDED` did nothing, the store kept nothing of it, and it can be issued
again once the store has reopened. A mutation the outbox keeps never answers `EMBEDDED_STORE_ENDED`:
the store sends it later, so an end answers it `EMBEDDED_COMMIT_INDETERMINATE`, or
`EMBEDDED_HOSTED_INDETERMINATE` where the deployment decides it, and a deferred mutation a corrupt
end carries waits for the deployment's answer. One answered `EMBEDDED_COMMIT_INDETERMINATE` may have
committed or may yet: read what it wrote from the reopened store before issuing it again. Any end that leaves a mutation unanswered (a panic of
the host's thread, a trapped browser module) answers it `EMBEDDED_COMMIT_INDETERMINATE`, never a code
a retry reads as nothing done.

Bytes a seal or structure check refuses end the instance too: that call answers
`EMBEDDED_STORE_ENDED`, and the reopen empties the store, keeping its outbox, whose unsent writes
replay (`docs/spec/storage/end.md`). A read the platform fails is no damage: that call fails
`EMBEDDED_STORAGE`, nothing is emptied, and the next call reads the bytes again. A store an update
cannot read is emptied the same way and its outbox replayed: offline, no replayed write shows until
the deployment answers it, and a write sent before the update and answered after may run twice. Before
1.0 an outbox of another format is emptied with the store, its unsent writes lost
(`docs/spec/storage/outbox.md`, Frozen); an outbox of the current format whose frames the build
cannot decode refuses the open `EMBEDDED_STORE_INCOMPATIBLE`, every byte left, until the
application calls `reset()`.

```ts
import { EmbeddedError } from "@estifanos-sh/convex-embedded/browser";

try {
  await client.mutation(api.documents.write, args);
} catch (error) {
  if (error instanceof EmbeddedError && error.data.code === "EMBEDDED_STORE_ENDED") {
    // The store is reopening; this call did not run and nothing kept it, so it can be issued again.
  }
}
```

## Errors are typed

Every error a caller can see carries a code in one shape, on the device and the deployment alike:
a `ConvexError` whose `data.code` names it. A caller branches on the code; the
message is diagnostic text. The one exception is an application's own error, which is rethrown
as the handler threw it. [Errors](../reference/errors.md) lists every code.

A write past a bound, on the device or the deployment, is `EMBEDDED_INADMISSIBLE` with a `refusal`
from the one vocabulary both sides share (`AdmissionCode`, `limitExceeded`): `data.refusal` names
the same bound for the same write on either side. A capability
refusal is `EMBEDDED_INVALID_ARGUMENT` with its `refusal` from `CapabilityCode`
(`capabilityMissing`, `capabilityForeign`). The authoring limits and the refusal each one answers
are listed under [Collaborative fields](./collaborative-fields.md#limits).

A failure of the replication driver's own, or an answer of the deployment's the device cannot take,
ends replication and reaches the application through Convex's connection state:
`EMBEDDED_INVARIANT` for a fault of the driver's own, `EMBEDDED_REPLICATION` for the rest. Local
reads and writes go on, and committed writes stay in the outbox, counted in flight.

A function's `ctx.meta` answers as Convex's does, with one difference: the device learns
`getDeploymentMetadata()` from its deployment when it connects, so until it has connected once the
call refuses `EMBEDDED_OFFLINE`. An application that reads it on a path that can run before then,
such as a query a device answers offline, handles that code.

## Explicit non-guarantees

- **Which concurrent records merge.** Every record either merges or is archived, never lost; which
  one it is depends on what the deployment placed before it ran. A record that stood on its own
  writer's Head'ed record Heads too, and is archived.
- **Rules across writers of a collaborative value.** A check a handler makes over a whole
  collaborative value holds only for the value it wrote; concurrent records can merge past it.
- **Acceptance on Node and native hosts.** An accepted call that has not committed is not durable
  there: the caller was never acknowledged, and a kill forgets it. A browser page stages it, and
  only a power cut or an outright kill before the browser wrote it to disk loses it.
- **A power cut before a fence.** It may drop any acknowledged write since the previous fence.
- **A lost store key.** The store opens emptied, and its unsent writes go with it.
- **Retention behind an offline replica.** A replica holds a field's floor until it returns or a
  reset; nothing releases it by time, so the deployment keeps the deleted content written past it
  meanwhile.
- **A store the build cannot read.** An update whose store layout this build cannot read, or a
  damaged store, empties it keeping only the outbox's calls: local tables, `rejected` revisions and
  files awaiting upload are not carried.
- **A deployment restored to an earlier state.** A write the deployment answered and the restore
  took is gone with that history, as in Convex.
- **Fresh-store receipt comparison.** A fresh store has no receipt. It re-pulls from zero, and
  nothing compares against a prior store's receipts.
