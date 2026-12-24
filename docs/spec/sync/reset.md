# Reset

A `wire` rotation resets the deployment's state: nothing a component holds is read across contracts
but each collaborative field's value, which is the application's data and no write loses, and the
writes answered into it its settle has not yet rendered (Folded).

## Stamp

The component stamps the contract its state was written under (`contracts`, one row), and the store's
layout names the `wire` identity, so a release's devices open emptied stores, their outboxes carrying
every unsent write.

## Detected

Under a stamp naming another contract or none, or naming this one and no epoch, which no stamp
writes and an operator's import of the row does (Epoch), every device's call reading or writing that
state is refused (Refused), so no device reads the older state and no record lands on state the reset
clears.

## Current

A component holding none of that state is current under any stamp, unless a stamp stands and it
holds a keyring, which another contract filed until a reset files it again (Kept); its first
mutation stamps it, and a stamp makes the deployment's secret, on its `contracts` row, where that
row holds none (sync/pages.yaml, Sealed; sync/drift.yaml, Rotated). No keyring call is answered while the component is not current.
A page read before then finds it current by reading that it holds none, one read a cleared table,
which no read but a write ends.

## Identity

A refused call rolls back and so begins nothing: the identity read (`embedded:pull` `identity`)
answers `reset` while the state is not current or the deployment holds no secret, whose `reset`
stamps it (sync/pages.yaml, Sealed), and `stalled` once the job named beside the stamp (Job), a
slice, a step, or the settle a waiting slice scheduled (Folded), has failed, been canceled, ended
or gone, rerunning as that job's state moves. A device keeps the read
subscribed whatever it answers, so each reset's begin and end reach it as the read's next answers,
idle or reconnecting, never by a write of its own: the read reads the stamp, the epoch and the
writers' denials (Denied), the asking writer's admission only below the counter it names and
its ancestry row, which no push changes (sync/drift.yaml, Diverged), so no push it admits runs it
again and an idle device learns a restore that moved its admission back or took it.

## Begin

On its identity read's first such answer, the first after any that did not say so (a deployment
not yet of its contract, a failure, a state not reset), as a deploy rotating the contract answers a
read that waited on it, and on each `stalled` one after, a device sends
`embedded:push` `reset`, which begins the reset or reschedules its slice, and keeps its identity
read subscribed until it answers otherwise, when the last slice moves the stamp: a `reset`
answer after a `stalled` one is the slice its own call scheduled running. A `reset` the deployment
refused wrote nothing, so no answer of the read follows from it: its refusal is reported once in the
status, typed, and the device sends it again on the read's next answer, whatever it says, or on its
next connect, whichever comes first.

## Unreached

Convex gives a component no deploy hook, so a deployment no device of the release reaches keeps its
stamp, and nothing waits on it: a hosted read answers from the rows and a hosted write begins the
reset itself (Hosted), so the state a device of the release first reaches may be reset already.

## Hosted

A hosted read of a replicated query answers from the rows, which stand (Kept): it reads no stamp and
no state of the component, and spends what a plain Convex query of those rows spends, whatever the
stamp says, as a plain client or a server function expects of Convex. A hosted write is the same
write: an insert writes no state of the component (fields/log.yaml, Hosted), save the start of a
log-kind field whose items take their `_id`s at its commit (fields/merge.yaml, Assigned), a delete starts a pass
that runs until the reset's clearing begins and that the reset clears with the rest (Passes), and any other write
reaches that state through the stamp alone. Finding the state of another contract it begins the
reset in its own transaction, as a device's `reset` does, for a mutation may write; finding it empty
it stamps it (Current). While a reset runs, its own or another's, it writes its rows and no state of
the component: no log row, and no settle is woken. A field holds nothing once
the reset ends and reads the value in its row (Kept), so that value is what the field starts from, as
for a field no write started (fields/log.yaml, Hosted), and no push stands across the reset (Pushed). It reads the slice and its job (Job) and revives a stalled one, as a
device's `reset` does (Minted), so a reset no device reaches still ends: it conflicts with a slice
that ends meanwhile and with the reset's end, where Convex runs it again on the current state.

## Slices

The reset is metered mutations, each reading the log (Folded) or deleting what its meter allows and
scheduling the next until no cleared table holds a row. Each slice resumes where the one before it
stopped: the slice's row names the cleared table it was deleting and the creation time of the last
row it deleted there, and
the next reads that table's `by_creation_time` index from that time on, so no slice walks again
the rows an earlier one deleted, which Convex's index keeps as tombstones until its retention passes
them (convex-backend `crates/common/src/knobs.rs`, `INDEX_RETENTION_DELAY`). One slice runs at a
time: the slice scheduled last is named by its stamp's row and a count (Job), and a slice no longer
named, scheduled under a stamp since written again (an operator's import), ends having done nothing,
so no two slices run together and none waits on another's conflict.

## Folded

A write a push answered applied stands in its field's log until a settle folds it into its row
(fields/log.yaml, Settled, Hold), and the log is state the reset clears, so the reset clears
nothing while a row of a field's sequenced log lies past its field's
cursor: its first slices read the sequenced log by
creation time from where the one before stopped (Slices), and a slice meeting such a row ends naming that row and its field
and schedules that field's settle itself, through the application's handle (Minted), named beside
the stamp as the job the reset runs next (Job), never trusting that a settle scheduled before it
still runs: one may have failed, been canceled, or ended before the slice read the row. The
settle's fold of that field, its narrowing or its wedge, or a step of the pass collecting the
field's row, schedules the next slice, which reads that row again, so the wait ends on that commit,
never on elapsed time, and the reset reads each row once and once more a wake. A settle so
scheduled that ends with no such commit, because a live job of the field's will fold the row, or a
slice that met such a row with no handle held, leaves the reset stalled (Identity) until that job's
commit wakes it or a call handing the handles revives the slice, which reads the row again.
Only rows logged before the reset began are waited on, since no push logs one while it runs
(Refused) and no hosted write does (Hosted), and each has a settle that ends in a fold, a wedge or
a collection (fields/log.yaml, Settled, Wedged, Collected): so a settle, and a pass collecting a
deleted row's fields, runs under any stamp until the reset's clearing begins, and does nothing
after. A row of a field no control holds is not waited on: nothing folds it, and a collection
deletes the control after the field's log, its write going with the row (fields/log.yaml,
Collected). A field held as chunks logs no row, so nothing of one is waited on. A wedged field's rows are not waited on: its fold met a failure no record ends, a bug
reported on its control (fields/log.yaml, Wedged), and only a write, which the reset refuses, wakes
its settle; so the reset clears them unfolded, each answered record in them denied first (Denied).
Every settle ends in one of those commits: a throw in a settle's folds or in its one write of the
row (the application's validator refusing the folded value) rolls back that call alone, and the
settle narrows each field it folded in its own transaction, keeping its next link, so the field
folds a narrower slice, flips the record no slice passes, or wedges (fields/log.yaml, Settled,
Wedged), and a settle exits only where a live job of the field's will fold what it would. A reset
waiting on the settle it scheduled is not stalled while that settle's job is live (Identity).

## Denied

Before it clears the logs, the reset records each answered record whose outcome no device was told
and the clearing would end: one of a wedged field past its cursor, with the wedge's code
(`EMBEDDED_INVARIANT`), and a refused row, one a fold flipped before the reset or while it waited
among them, which its device reads only from that log, with `EMBEDDED_REJECTED` (fields/log.yaml,
Flipped). Each is recorded by writer, field and
counter, with its code, no content (mutations/revisions.yaml, Denial), beside the epoch, where no
reset clears it, once however often a slice reads its row again. An identity read naming the epoch
answers the asking writers' records (`denied`), each with its writer. A device names its writer in
every identity read, its replica's before it authored any, for the deployment answers that
subscription again across a reset without its arguments moving, beside the newest counter it holds
an answer of, `0` for none, the counter the deployment reads for a writer it holds no row of, so
naming none never reads as diverged (sync/drift.yaml, Diverged), and each writer a rotation or a
fresh writer at an open retired while a field holds a record of it (`retired`, sync/reclaim.yaml,
Rotate, Fresh, Owners): a `taken` answer, or a crash, after the push that answered a record
rotates the writer, and the record stands under the retired one. The standing read is subscribed
again as these move: at once when the writer rotates (sync/reclaim.yaml, Taken), or a read
outstanding then once it stands, so the records answered under the fresh writer are the ones its
denials name, and the counter at each connect, whose query set goes whole. Its device, meeting
another epoch, refuses each
it still holds unsettled with that code, a held field's record as its held state holds it and a
sequenced log's as its deferred row, each found by the field's reference over the rows the store
holds, never by a read the driver holds open, so a store reopened before the answer refuses them
alike, each under the writer it was pushed under; each is kept as a `rejected` revision before its
store empties, so the keep carries it
(storage/outbox.md, Kept): an answered write the reset cleared untold is refused, typed, on its
device, never vanished (principles.NoLoss).

## Cleared

It clears every table a contract shaped: the fields' control documents, rendered digests,
roots, list and key indexes, seeds and their marks, id ranges, nodes, pages and logs; each chunked
field's heads, bodies, maps, names, hosted counters, adoption logs and applied states; each writer's renders of each field it
wrote; uploads; and every pass's marker. Rows of the application stand with the values
rendered in them (fields/log.yaml, Rendered).

## Kept

It keeps each row's lineage, every keyring's log, which it files again (a row's keyring under its
root's lineage and its one `Named` noted on its head, sync/keys.yaml, Hosted; a reaped head, whose
log the reaper took, as it stands) before the next contract reads it, the revisions, the `contracts` row, whose epoch
its end moves (Epoch) and which keeps the deployment's secret and the application's step (Minted), the index the latest reset
minted under (Ids), each field's kept clock (Ids), the writes it denied (Denied) and the driver's row. It keeps what the deployment ran: each
writer's admission, its counters, clock, identity and root, and its ancestry (mutations/admission.yaml,
Counter, Bound), and each receipt's answers (mutations/admission.yaml, Resend), taking from them only
what names state it clears, an admission's log and deployed positions and a receipt entry's field
verdicts. So a record the device replays from its emptied store under its claim (storage/outbox.md,
Reconcile) is answered from its receipt where the deployment ran it, its answer lost, and runs at
its counter where it did not, never met as Forgotten. A field holds nothing after the reset: the row's rendered value is what
it reads, and the field's next read at a push or a settle compiles a row from the empty value to it
(fields/log.yaml, Adopted).

## Validated

A reset runs under the component's deployed schema, and Convex checks every document a component
table holds against a schema pushed to it, refusing the push where one fails. So a change to the
component's schema that the rows it holds do not satisfy (a field made required, removed or
narrowed) is one no reset carries: no slice runs under a schema the deployment refused, and none
rewrites a table whole. Nor does a reset carry a new table filled only as rows it keeps are written
(Kept): Convex accepts that push, the rows kept from before it have no entry there, and a read
through it answers as if they did not exist. Either change ships with no migration
(principles.NoCompat) onto a deployment whose component tables, every table of the component's
schema, are cleared before the push. A component holding none of that state is current under any
stamp (Current): its first mutation stamps it and begins an epoch (Epoch), the application's rows
stand with the values rendered in them, each field's next read compiling a row from the empty value
to it (fields/log.yaml, Adopted), and each device meets the new epoch as it meets a reset's, its
outbox carrying every write it had not sent. What Kept keeps is cleared with the rest, so this is a
step for a deployment holding test data alone, before release.

## Ids

Each row's `_id` stands: on every device it is the row's lineage (storage/ids.md, First), which the
row carries beside its fields (fields/lineage.yaml, Inline) and the reset leaves standing with
them. A store emptied for another contract files every row again under its lineage, so a row an
earlier contract filed under its hosted id on a device that met it by a page reads its lineage from
then on, the hosted id still reaching it (storage/ids.md, Reached). But a list item's or tree node's
`_id` is minted again before the reset ends (owner, 2026-10-28). The last slice leaves the state cleared, having read, of each field's
control it deleted, the size of its dictionary, past every index an `_id` the field held since the
reset before names; the reset mints under the greater of the greatest and one past the index the
reset before it minted under, which a row of its own keeps (`minted`) and no reset clears, apart
from the `contracts` row an operator's import of the stamp replaces whole, so the index only grows,
an import between two resets or not, and the application's rows are then minted again (Minted): each item of a
row's list or tree held as chunks that names an `_id` takes the deployment's writer at that index,
its counter the next of the field's from 0 in the row's order, and each tree node naming its parent
by `_id` names the parent's new one. Every field's dictionary then gives the writers it indexes,
after its first state's adoption, indexes past that one, whatever its row names, and from 0 while no `minted` row stands, while its first
state stays the pure function of its value Born names. So no item takes an `_id` read before any
reset, and the field's first start after it, keeping each `_id` the row names and indexing its
writers past them and past the index (fields/merge.yaml, Born), mints none read before it either,
its row emptied before the reset or not (`lean/Embedded/ResetIds.lean`, `remint_fresh`,
`after_fresh`, `resets_fresh`, `imported_fresh`; kept, an `_id` read before stood and a writer the restarted
dictionary indexed met a retracted item's, `kept_applies`, `kept_reused`; under the greatest
dictionary alone, a reset after one whose fields held fewer writers minted the index of a reset
before it again, `restarted_reused`; kept on the stamp, a reset after an import of it, reading no
field's state, minted an index an era before it held, `imported_reused`). A field the sequenced log holds names its items by writer and clock, and its first
start compiles the empty value to its row's (fields/log.yaml, Adopted), which holds no `_id` that
start does not mint: so its row's items are left naming none, a tree node naming its parent by its
index among the nodes, as an insert's write names them (fields/merge.yaml, Assigned), and the
deployment's greatest clock in the field, read off its root as the slice deletes it, is kept beside
the field's reference (`fieldClocks`), which its next start takes and mints past, so no item takes
an `_id` read before the reset (`unnamed_fresh`, `unnamed_refused`); the pass that collects the
field's row deletes it (fields/log.yaml, Collected), so a kept clock stands only while its row may
start the field again. A field of a row inserted after the reset keeps none, and its
first state stays the pure function of the value Assigned names. A device's write naming an item
by an `_id` read before the reset, offline across it and replayed from its outbox, finds no item in
the value (fields/kinds.yaml, Opaque), is refused `EMBEDDED_INVALID_ARGUMENT`, and ends a rejected
revision with its code kept on its device (mutations/revisions.yaml, Archive, Origin): never lost,
and never placed on another item (`stale_refused`).

## Minted

The component holds no row of the application and calls none of its functions, so it is handed one:
each call that may begin a reset, a device's `reset` (Begin) and a hosted write (Hosted), hands the
application's step that mints its rows, and its settles of a field the sequenced log holds and of a
row's fields held as chunks (Folded), as function handles (`createFunctionHandle`), kept on the
`contracts` row. The slice that leaves the state cleared schedules that step itself, as it schedules
its next slice (Job), so a reset ends with no device connected. A step mints a meter's worth of
rows, by table and creation time, the line Cost holds, and where the meter runs short tells the
component the table, the creation time and the `_id` of the row it reached, which schedules the
next step past that row: the rows created at one time stand in the index by `_id`, so the next
passes those up to it and mints on from the one after, and a group of rows created at one time
larger than a step's meter is minted across steps (where that row was deleted since, the next mints
every row of its time again: a row's `_id`s are a function of its order and the index, and a row
already minted is unchanged). The last step ends the reset (Ended). Each step is named by its
slice, so a step no longer named mints nothing, and every call that hands the step, a device's
`reset` (Begin) and a hosted write (Hosted), only revives a stalled one: the rows are minted once.
A step is a job of the component's, which scheduled it, as Convex records a job in the namespace of
the component whose scheduler was called whatever function a handle names (convex-backend
`crates/isolate/src/environment/udf/async_syscall.rs`, `schedule`, at da91c8a8), so the slice's
`job` names it and a step that failed, was canceled, or that a reset begun with no handle could not
schedule is stalled as a slice is (Job), and runs again at the next call that hands the step,
handed again after a deploy moved it. A hosted write while the
rows are minted writes its row as Hosted says, its items minted as the walk mints them: held as
chunks, an item naming an `_id` not of the index past the greatest, minted under it past the
greatest counter of the value, an item of it kept; held by the sequenced log, naming none. So a
row the walk passed holds no `_id` read before the reset either.

## Cost

Every step of a slice starts only while the slice holds back, past the writes of `Meter.STEP`, the
reset's row and the slice's (Job) it reads to end the slice, under the line at which Convex warns of a
transaction near any of its limits (`FUNCTION_LIMIT_WARNING_RATIO`, 80% of each), each row a delete
takes read again as Convex reads it (convex-backend `Transaction::delete_inner` reads the document
whole). So a slice's cost is what it reads and deletes, and a reset's is the state it clears, its
log read once more beside each field's control (Folded) and one settle scheduled at each row it waits on, and the rows of each table holding a list
or tree whose items name `_id`s, each read once and written where it names one (Minted), the rows
of a creation time a step stopped in read once more by the next, and one write of a field's kept
clock (Ids) beside the root it deletes, and each admission and receipt read once and written where
it names cleared state (Kept). A hosted write while a reset runs reads its slice and job
besides, and a dictionary giving a writer its index reads the `minted` row once (Ids).

## Job

A row beside the stamp names the scheduled slice (`job`) and its count, the field whose settle
the last slice waits on and the job then the settle it scheduled (Folded), and once the state is
cleared where the rows are minted from, the job then the application's step it scheduled (Minted),
telling a stalled reset apart, so the stamp changes
only as the reset begins, starts restoring and ends: a call reading only the stamp (Refused, Hosted) runs again
at those, never once a slice; an identity read, which reads the job, reruns as that job's state
moves (Identity). A slice named under a stamp since written again (an operator's import) is no
slice of the reset that stamp runs: the call reviving it begins it, its state cleared before its
rows are minted, never resuming where that slice stopped.

## Refused

Until the reset ends, every device's call on that state (a page read that calls the component, a
push, a feed or snapshot, an upload) is refused `EMBEDDED_PROTOCOL_MISMATCH` expecting this
contract, writing nothing; a refused query reads the stamp, so its next run is the reset's end. A
pull reads the stamp (its contract is the connection's, sync/contracts.yaml, Said): an open or its
re-run reads it in the call that reads the keys its answer is sealed under, past its run, where its
answer needs them (sync/pages.yaml, Sealed); a feed or a tail reads it in its own call. A device
needs the reset done: what it holds names state the reset clears. A plain page (sync/pages.yaml,
Sealed) is no call on that state and answers through a reset: a reset writes the application's rows
only where it mints a collaborative field's items (Minted), that field alone, and where it settles
one (Folded), with the version and room units a settle always writes beside it, never a row's
lineage or its pairs, each row in one write. So a row a plain page returns is whole as it stood on
one side of that write. No answer names an epoch: the standing identity read alone does, in the
transition that answers the pages (Identity), and a store it finds of another epoch empties with
every page it took, plain or not (Epoch; `lean/Embedded/Plain.lean`, `stood`). No hosted call is
refused (Hosted), and a forwarded one is told to go again by an answer of its own, never by an error
(Pushed), so an error of a query or mutation the application called, whatever its data spells, is
the application's (errors/codes.yaml, Forged).

## Unanswered

A held query so refused, the refusal expecting the device's own contract, is no answer: it stays
subscribed, its subscribers keep what they held or load, and its next answer is the reset's end. So
a page that grows past one chunk while a reset runs shows what it showed until the reset ends, and
no error. A page so refused is read no further: its open stands as its watch, or a watch stands in
for its re-run, which the stamp's move answers, so a reset costs a device opened during it one read
of the page, never one a round trip.

## Held

A page, push or other round trip of the device's own so refused is held and resent under a new
request number once an identity read answers that no reset runs.

## Restamped

Such a refusal while no identity read is outstanding, the last having said no reset runs, means the
stamp moved: the device reads its identity once more for it and any refusals arriving before the
answer. The read kept subscribed after that answer (Identity) is not outstanding: it answers again
only once its answer moves, which a refusal sent apart from and after it never does.

## Epoch

The state's first stamp begins its first epoch, and the end of each reset begins its next, whatever
began the reset (a device's `reset`, a hosted write, an operator's import of the stamp naming no
epoch or the one before): no reset's begin draws one. Each is named by an id the deployment draws at
random (16 random bytes in hex on the one `contracts` row, beside the stamp
and whether it is the first, so a push reads both as one row), kept apart from what a reset clears, so
no two deployments' states, nor a wiped deployment's state and its state before, share one. An
identity read that says no reset runs names it, or names none (`null`) before the first stamp: an
epoch of its own, apart from a store that never read one. A store holding what one epoch replicated
meets another (a reset ran while it stood open, closed or offline, or the store is opened against
another deployment) as a release's store meets a rotated contract: the core keeps in its outbox what
only the store holds (storage/outbox.md, Kept), ends the instance, empties it, and opens it afresh,
its outbox carrying every write it had not sent and everything it kept (storage/outbox.md, Kept,
Restored), so no record, page, capability or field seq of the earlier epoch reaches the new one,
save, on the same deployment (Foreign), the journal each page still watched is subscribed again
with (queries/pagination.yaml, Journal);
the pairs of ids it kept come back, since each row's `_id` stands (Ids; storage/ids.md, Reset).
A keep that fails empties nothing: replication ends with its failure (sync/replication.yaml,
Terminal).
A store that never read an epoch takes the one named.

## Foreign

A deployment is its name (`ctx.meta.getDeploymentMetadata()`), which the store keeps from each
identity answer it accepts. An identity answer naming another deployment than the store's is
another epoch (Epoch) whatever epochs the two name, since an epoch tells states apart only once one
is named: two deployments before their first stamp both name none, and a store that read none
holds nothing telling which deployment's state it replicated. So no capability, record, page,
journal, digest or counter of one deployment reaches another, whose feeds would refuse each
capability foreign and whose pushes would meet counters it never admitted; the outbox carries every unsent write to it.

## Forgotten

No reset moves an admission back (Kept), so a push of the store's own writer answered as if the
deployment admitted none of the records it answered before (the first counter the store holds
unsettled past the next it admits) meets state that is not the one the store replicated, moved
back by a restore or an edit, of no epoch the store can tell apart (Adopted): it is met as another
epoch, never as a failure the session connects again for, since every connection would send the
same push and read the same answer. The store it empties replays its outbox under the claims it
kept (storage/outbox.md, Reconcile), each record of a retired writer at its own counter, which the
deployment admits across the gap its writer's settled counters leave (mutations/admission.yaml,
Gap), so it meets this once; an answer admitting through less than -1 is none a deployment gives,
a protocol error (sync/replication.yaml, Terminal).

## Adopted

A store that read the epoch before the first stamp takes the epoch the first stamp began without
emptying: what it replicated before the stamp is what the stamped state holds, so the devices of a
fresh deployment do not empty when their first write stamps it. The identity answer says
whether its epoch is that first one (`first`); one a reset began is met as another epoch, so a
store that read none before a stamp and a reset after it empties. A push naming no epoch is such a
store's, a forward among them, which the first epoch takes and a reset's refuses (Pushed). Its identity read, subscribed
as every store's is (Identity), answers the stamp its own write makes as its next answer, and a
store opened against another deployment after it meets another epoch.

## Accepted

Only an identity answer naming a contract this build speaks names an epoch of the state it
replicates: one of another contract is the mismatch it reports (sync/replication.yaml, Unaccepted), and the
store keeps every row, write, revision and file it holds.

## Emptied

The store empties under the one lease its reopen (storage/end.md, Reopen) takes, so no other open comes between, and the
engine's manifest goes first, so an emptying cut short leaves a store that opens empty, never one
holding part of the earlier epoch: what the outbox kept, pairs of ids among it, comes back by the
restore alone (storage/outbox.md, Restored).

## Carried

The reopen ends no call, as a reconnect fails no pending mutation in Convex: every call of the
application's not yet run when the instance began to end, made while it ends, or waiting on a watch
of the core's own runs on the reopened instance, in the order the calls arrived, and every action
and mutation of the deployment's not answered goes on its session, a mutation under the request id
it was numbered with. A replicated mutation the deployment answers, and a mutation of the
deployment's waiting at its barrier (mutations/online.yaml, Barrier), keeps its place among the
device's writes: the pushes its device made before it settle before it is sent, and those after it
wait for its answer, as the reopened store's outbox replays them, and it stands before every such
mutation called on the reopened instance. A forwarded call, sent already or not, is placed again only by
the carry of its own partition (storage/outbox.md, Forwarded, Reconcile), for an emptied store opens
signed out until its identity read names the account. A carry interrupted by a failed read runs again, each
carried call queued exactly once by its mutation id (storage/outbox.md, Reconcile). Naming the
barriers holds the ending instance open until every name is read; placing them waits for the whole
carry and restore. Either read's failure keeps every call and barrier for the next turn, and only a
failure that ends the store refuses them unsent (runtime/kernel.yaml, Broken). One the reopened
instance installs no pack to place, its store replaying none of its writes, is refused as a call
made before the pack was installed when it was forwarded; a plain one, which needs no pack, stands
past every push the store then holds, as one called on the reopened instance does: none waits for
the close. A call naming a scheduled job
(`job`) is not run: the emptying took its job's row, and Convex runs no job whose row is gone; it
answers `EMBEDDED_STORE_ENDED`. The ending instance closes in one unit, so no call of the host's
meets it closing. A host's close ends them as it ends every other call, and a reopen that fails ends
them as the instance's end does (storage/end.md, Corrupt): `EMBEDDED_STORE_ENDED` for a call nothing
kept, as it refuses every call after, and an indeterminate code for one the outbox keeps
(errors/codes.yaml, Store).

## Left

An epoch met while the instance already ends, or while the host closes the store, leaves it, since
an ending store cannot keep: the reopened instance's or the next open's identity read, which names
the moved epoch again, is the event that keeps and empties it.

## Pushed

Each push that writes (a record's call, an upload's reservation or binding, a snapshot's open or
close) names the epoch its store replicated, and the deployment refuses one naming another
`EMBEDDED_PROTOCOL_MISMATCH` expecting this contract, writing nothing: the push reads the epoch with
the state's stamp before its handler, where fields/log.yaml Snapshot places that read, and an epoch
that moved past it rolls the call back whole (fields/log.yaml, Snapshot), so a push that writes nothing reads
none. A push the session sends
again on a new connection after a reset, as Convex resends every unanswered mutation, is held
(Held), and its record replays from the reopened store's outbox. A store that has read no epoch
sends none of them: the session's first identity read, whose answer names the epoch, ends the wait.

A forward's arguments name items by the `_id`s its device read, which a reset replaces (Ids), so it
names the epoch its store replicated too, though the deployment runs it. The one component call that
files or finds its receipt (storage/outbox.md, Twice) judges it, and runs whatever its handler came
to, so the epoch costs a forward no call more. The receipt answers first: a call the deployment ran
is answered as it ran. Any other forward that meets state not current, a reset running among it, or
state of another epoch than it names is answered `moved`, its run unwound and nothing filed. What is
current here is what the identity read finds current (Current), read of the same row, so a forward
sent again on that read's answer is not answered `moved` for the state it read. The unwound run
begins and revives no reset, whatever its handler wrote (Hosted): the `reset` a device sends on its
identity read's answer does (Begin), and it goes while a forward waits at its barrier. No epoch and
the first stamp's are one here, as for a push (Adopted), so a store that names none sends no forward
until its session's identity read has answered: another deployment in its first epoch, whose name
that answer tells apart (Foreign), would take a call made of the state of the one before. The limit:
a store that names none cannot tell the deployment it read from one wiped and stamped again under the
same name. `moved` is a value of the answer
beside `unbound` and `reclaimed`, never an error, since a handler may throw an error of any data
(errors/codes.yaml, Forged). A forward whose run crosses one of Convex's limits never reaches that
call and is answered the limit, whatever its epoch (sync/push.yaml, Forward).

`moved` is no answer of the call and empties nothing: an identity answer alone empties a store
(Epoch), having named the denials to file first (Denied). The device holds the forward, as it holds
a refused round trip (Held, Restamped), and sends it again under its mutation id, naming the epoch
its store then holds. Where the store already left the epoch that send named, no event is awaited
and it goes again at once. An emptying crossed the call meanwhile (storage/outbox.md, Crossed), so
none made before a reset is taken after it as though its `_id`s were current (`took_current`), none
made in the epoch its store holds is refused as crossed (`crossed_left`), and none is decided twice
(`decided_once`), all proved of `lean/Embedded/Moved.lean`. Emptying on `moved` instead would lose a
write the reset denied (`vanishes`), cross a current call (`late_moved`) and empty a fresh
deployment's device (`fresh`).

## Late

This catches a reset begun after the identity read answered, and a refusal sent after the reset's
end, since Convex sends a failed mutation's answer, untimestamped, apart from the transitions.

## Passes

The background passes (batches, floors, sweeps, detached and page passes) wait for the reset's end,
save the pass collecting a deleted row's fields, which runs until the clearing begins, as a settle
does, the reset waiting for it (Folded).

## Ended

At the end the stamp is current under the state's next epoch (Epoch), every collaborative field reads the value rendered in its row, its
log empty until its next write (Kept); every plain column is as the last write left it and every
revision kept.

## Namespaced

A job of the reset is read in the component's own namespace, the application's step and settle
included, whatever function a handle names: Convex records a job in the namespace of the component
that schedules it (convex-backend `crates/isolate/src/environment/udf/async_syscall.rs` `schedule`,
`VirtualSchedulerModel::new(tx, scheduling_component.into())`, and
`crates/application/src/scheduled_jobs/mod.rs`, the job's state moved in the namespace of its id's
table, at da91c8a8), so a query reading `stalled` runs again when that job's state moves (Job).
