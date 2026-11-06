# Reset

A `wire` rotation resets the deployment's state: nothing a component holds is read across contracts
but each collaborative field's value, which is the application's data and no write loses.

## Stamp

The component stamps the contract its state was written under (`contracts`, one row), and the store's
layout names the `wire` identity, so a release's devices open emptied stores, their outboxes carrying
every unsent write.

## Detected

Under a stamp naming another contract or none, every call reading or writing that state is refused
(Refused), so no device reads the older state and no write lands on state the reset clears.

## Current

A component holding none of that state is current under any stamp; its first mutation stamps it,
and a stamp makes the deployment's secret where none is held (sync/pages.yaml, Sealed).
A page read or hosted read before then finds it current by reading that it holds none, one read a
cleared table, which no read but a write ends.

## Identity

A refused call rolls back and so begins nothing: the identity read (`embedded:pull` `identity`)
answers `resetting` while the state is not current or the deployment holds no secret, whose `reset`
stamps it (sync/pages.yaml, Sealed), and `stalled` once the stamp's slice has failed, been canceled
or gone, rerunning as that job's state moves.

## Begin

On its identity read's first such answer, the first after any that did not say so (a deployment
not yet of its contract, a failure, a state not reset), as a deploy rotating the contract answers a
read that waited on it, and on each `stalled` one after, a device sends
`embedded:push` `reset`, which begins the reset or reschedules its slice, and keeps its identity
read subscribed until it answers otherwise, when the last slice moves the stamp: a `resetting`
answer after a `stalled` one is the slice its own call scheduled running. A `reset` the deployment
refused wrote nothing, so no answer of the read follows from it: its refusal is reported once in the
status, typed, and the device sends it again on the read's next answer, whatever it says, or on its
next connect, whichever comes first.

## Unreached

Convex gives a component no deploy hook, so a deployment no device of the release reaches stays
refused.

## Slices

The reset is metered mutations, each deleting what its meter allows and scheduling the next until no
cleared table holds a row and no value is kept to place but those unplaced, finding the rest by the
same read, with no cursor but a plan one slice hands the next (Planned). One slice runs at a time: the slice
scheduled last is named by its stamp's row and a count (Job), and a slice no longer named, scheduled under a
stamp since written again (an operator's import), ends having done nothing, so no two slices run
together and none waits on another's conflict.

## Cleared

It clears, detached markers first, each with its field's head and the value kept for it, whose row
is gone, then heads, each head's value kept as it goes (Kept) and the rows read to render it deleted
with it, so no later step reads them again, every table a contract shaped: the
detached markers, the sequenced fields' heads, the plans placing kept values (Planned), rendered
values and starts, floors, sweeps, what refused handles left owed, snapshot holds, pins, queue and its names, records, placements, log pages,
versions, standing tracks, fold cursors and spaces, id index, retirement entries and pages; each
writer's admission, receipts and ancestry; uploads;
every pass's marker; and the joins.

## Kept

It keeps each row's lineage (`insertions`, `mints`, `minters`, `rendered`'s lineage rows), the
revisions, the deployment's secret, the epochs begun (`epochs`, Epoch) and the
driver's row; and, in the slice deleting a field's head, the value the head renders (`kept`), as a
hosted read renders it in Convex JSON, read through the release's own reader (Reader), for every field
started whose row's deletion is not collecting it, beside the clock its hosted writer reached: one
started and never written renders each container its kind declares empty, which a field never started
does not, so it is started again.
A field whose kept value a restore was placing when a newer release's reset met it keeps that value,
placed again from its start; one whose value an earlier reset kept unplaced keeps what it holds now,
which its writes since made, in its place.

## Reader

A release keeps its reader: one that changes how texts, ropes or `kept` rows are laid out still reads
the previous release's layout, so the slice keeping a head reads what the release before wrote, and a
restore what an older release kept.

## Frozen

The `kept` rows are the hand-off between releases: a header (`part` 0) naming the field's `fieldRef`,
table, row and name, the value's UTF-8 bytes, its hosted writer's clock, and for a value no write
places the restore that refused it (its contract and reset) with the code and message (Unplaced), then the value's Convex JSON
in parts of at most a quarter of a document's bytes in UTF-16 units, none ending inside a surrogate
pair.

## Declared

Every `reset` call writes on the stamp each collaborative field its release's schema declares, with
its kind and whether a search index names it, and each slice reads them there: a restore plans each
value by the fields declared when its plan is made, never by the kind or search the cleared head held,
so a release landing while the reset runs restores every value it has not planned by its own schema.

## Undeclared

A kept value whose table or field the release does not declare, or whose shape the declared kind does
not hold (a text and a rich text, a set and a count, are each the other's mismatch), is unplaced
`EMBEDDED_INVALID_ARGUMENT` (Unplaced): every member of a value's map a kind does not declare is a
plain member, which it holds as written. Convex refuses a schema the stored documents fail, so a value
its release's schema does not hold is kept, refused, never cast or cut.

## Restored

Once no cleared table holds a row, the slices plan each kept value (Planned) and place its writes in
order by its hosted writer (fields/hosted.yaml, Write), the first starting the field under its
lineage's `fieldRef` at its row, of the kind the release declares and searched where it says so
(Declared), in its own placement: its head, first version and rendered copy written once, at the
write's seq, and no empty version before them (storage/component/versions.md, First). A value its
kind's empty one holds whole plans no write, and its field starts empty at seq 0 as a hosted write
starts a field with no head. Each is deleted once its last write is placed: a value of one write in the
slice placing it, by the rows its plan read, which a slice handing the plan on hands with it. The stamp
names the contract restoring, so a release landing while it does clears and keeps again what an older
one restored.

## Planned

A value's plan is its edits on the field's empty value as its hosted writer authors them, each id
minted on past the clock kept with it in the order a write of the value on an empty field mints them
(fields/ids.yaml, Counter): a text's scalars and then its marks; a list's items in one placement and
then each item's members; a tree's nodes by parent in pre-order and then their members; a set's
members; a map's plain members and then its declared ones. Each edit names the ids it stands on, so a
write reads nothing of the field and costs what it places. The edits are packed in order into writes,
each holding what its log row (runtime/limits/fields.yaml, Logged), `recordCommands` and `arrayItems` (runtime/limits/fields.yaml, Items) hold as it is
spelled and, past its first scalar, item or edit, what its work holds (Work), a text's insert or a
placement split where a write's room ends, so no write is refused; each
write counts beside its edits what its leaves add to its field's pages (each leaf as its page packs it
and its share of the item naming that page; an item placed as an empty one of its kind writes, beside
its plain members) and what it adds to a composite's rendered copy (each item as an empty one of its
kind holding its plain members renders, with its `_id`; a nested cell with its key), and the levels
of the keys its leaves take (a text's leaf at its insert's first scalar and each 256th clock, a mark's
two leaves, a set's member, each item and each member it names or its kind declares, and each
directory entry a placement files: its sibling list's, its run's and each container of each item); the
plan is held (`plans`) until its last write is placed, but for a plan of one write, which the slice
making it places, holding no row. A value is planned once: a slice that cannot hold its plan's
writes, or place its one, hands them to the next slice, which holds them first.

## Unplaced

A value whose shape the release does not hold (Undeclared), that is past `documentBytes` (read from
its header, before its parts are) or another bound of a value (runtime/limits/fields.yaml, Fits),
holding an edit no write holds alone, or whose plan's writes pass what a slice that has written
nothing may write, is refused before any write, so its field holds nothing of it: it stays kept whole, its header naming the
restore (its contract and reset), the code (`EMBEDDED_INVALID_ARGUMENT`, `EMBEDDED_INADMISSIBLE`) and
message, and no slice of that restore places it again. A later reset keeps in its place what the
field then holds, or plans it again under its release's schema when the field holds nothing, and the
field's row's deletion collects it.

## Ids

Each row's `_id` stands, but a list item's or tree node's `_id` is minted again: an id is the writer
and clock of the record that placed it (fields/ids.yaml, Counter), and a restore mints its hosted
writer's ids past every clock that writer reached before the reset, so no restored item takes an
`_id` read before it. A device's write naming an item by an `_id` read before the reset, offline
across it and replayed from its outbox, finds no item in the restored value (fields/kinds.yaml,
Opaque), is refused, and ends a rejected revision with its code kept on its device
(mutations/revisions.yaml, Archive, Origin): never lost, and never placed on another item.

## Cost

Every step of a slice starts only while the slice holds back, past the writes of `Meter.STEP`, the reset's row and the slice's (Job) it reads to end the slice, and what an earlier step owes, and under the line at
which Convex warns of a transaction near any of its limits (`FUNCTION_LIMIT_WARNING_RATIO`, 80% of
each), what a count read before it says it spends, never what a step before it spent, each row
a write deletes, patches or replaces read again as Convex reads it: a delete the row it read, and no byte written (convex-backend `Transaction::delete_inner` reads the document whole); a keep its field's rendered copy, which its head counts (storage/component/heads.md, Head: `shown`, a
rich text's every row), each of its rows again as the keep deletes it, its admission, the header and parts its Convex JSON writes (at most six
bytes for each byte of a text's copy, a composite's copy itself) and the value kept for it before;
a plan the kept value's parts, which its header counts, and its refusal; a drop each kept row,
twice where no slice handed it the rows its plan read; an empty field's start its head, version, rendered
root, empty pages and ids, each at most a page (`BUDGET`) beside the names its header holds, and,
for the slice's first start of a field, empty or by its first write, the secret row as read before it, once, written when none is yet; a plan's writes, once made, the rows that hold them; a write every row its field's version reaches, which its head counts
(`stored`), each read, every bucket of its ids probed at each level, and written again, the rendered
copy it writes read back (its changes once), three times
its changes (its log row, pages and plan's row each carry them), what its leaves add to its pages
past them and what it adds to a composite's rendered copy, as its plan counts them (Planned), a page
every `BUDGET` bytes of that and a row more in each tree and each level of its ids, in each tree a
row for each level the keys its leaves take reach (`Digest.level`) and a row for each level past the
first a key takes, the nodes each of
its splices adds to the rendered copy and reads on its path, and each node it rewrites or takes out
read again, which no count says before the write, so at most the rendered copy its head counts
(`shown`) once more, its admission, floor and ancestry,
its head and version each at most its head and what its leaves add (a field its first write starts reads no row of
its own, no admission, track, mark or version: none stands for a field the reset cleared, and writes its head and rendered root once each, at most a page beside its header's names and what its leaves add), its log row, rendered start, its plan's
row when one holds it, read again as it goes, and its retirement entries, and for a searched text a nested call's load (`Meter.CALL`) with the
version it replaces and the one it writes, each at most the kept value; a searched text's marks, each
a whole document read and deleted, beside their range, and owed until the call retiring their
versions runs: each version a whole document read and deleted, and the call's load once a call,
one call a table for every field the slice takes marks of, which the slice runs before it ends or
when a step it would admit finds the slice short of what is owed. Each step holds back too what is read before the next step's
count is: its loop's next row and the one Convex's stream reads past it, and two rows a count is
read from, each a whole document. A slice's first keep runs whatever it costs,
the deletion of its searched text's versions before it moving the slice only when one was left,
so a merged value past the line (runtime/limits/fields.yaml, Fits) is kept, as is the value of a
head written before its rows were counted; any other step that a slice which has moved nothing
cannot hold back ends that slice failed, and the reset reads `stalled` (Identity): no slice that
moved nothing schedules the next. Every write fits a fresh slice: the largest field a restore writes
and one write stay under the line, which the reset check measures. Each kind of step reports, once
a slice, what its steps were admitted on beside what they spent, which the reset check holds, and no step runs again smaller. A delete step takes, of the rows its table's read reaches, as many as
the slice holds by the metrics its last step read and those rows, so the slice reads its metrics
once a run of rows, never once a row, and deletes every row it read but the one past them: each row it
deletes is read once by the step and once by Convex's delete, and no later slice reads it again.

## Work

A slice's steps take on work counted before each starts, never timed: a keep the bytes of the value
its head counts and each row of it the keep deletes, a plan the bytes of the kept value, an empty field's start, and a write its changes,
what its plan counts its leaves and rendered copy to add, each at a rate of Convex's own execution
the reset check fitted over the check's slices, beside a value's, a start's or a write's own, a write
starting its field at a rate of its own; a nested call, a searched write's or a versions step's,
at a rate of its own, since its run is the slice's execution; and every other step each document it
writes, so no step the slice takes is free. A slice that has moved starts no step past
Convex's warning line on its 1 s execution limit (Cost) over six: the check's slices ran up to three
times their fitted work on a loaded or fresh backend, and a cloud deployment's ran past 1 s on half of
it, so twice again. A plan's write holds no more than that line takes beside a write's own and a
nested call's, but for its first scalar, item or edit no write splits, which the deployment placed in
one mutation when it was written. A slice none has run in runs its first step whatever it takes, a
write of one document as Convex runs one. The `restore` check holds a reset of a note of N blocks and searched
titles and one of 10N to the same slices, documents and execution per block, and no slice past the
line.

## Searched

Of the app's tables it empties only searched texts' copies, through the `retire` handle the device's
`reset` call made and each slice passes on (search/handles.yaml, Passed), never one the cleared state
names, so a release moving or removing the app's search functions still resets; a restored searched
text's version is written through that call's `version` handle by each write placing it, so the
search finds it once the reset ends.

## Moved

A slice whose handle names no function is refused `EMBEDDED_DEFINITION`, writing nothing: the reset
reads `stalled` and the device's next `reset` schedules a slice with its own handles; no slice reruns
itself.

## Unsearched

An app no longer searching a collaborative text hands no handle: slices delete the marks and leave
the versions in `embeddedSearch_<table>`, unread by any index, for the application to delete.

## Job

A row beside the stamp names the scheduled slice (`job`) and its count, telling a stalled reset
apart, so the stamp changes only as the reset begins, starts restoring and ends: a call reading only
the stamp (Refused) runs again at those, never once a slice; an identity read, which reads the job,
reruns as that job's state moves (Identity).

## Refused

Until the reset ends, every component call on that state (a hosted read or write, a page read, a
push, a feed or snapshot, an upload) is refused `EMBEDDED_PROTOCOL_MISMATCH` expecting this contract,
writing nothing; a refused query reads the stamp, so its next run is the reset's end.

## Loading

A held query so refused, the refusal expecting the device's own contract, is no answer: it stays
subscribed, its subscribers keep what they held or load, and its next answer is the reset's end.
A page so refused is read no further: its open stands as its watch, or a watch stands in for its
re-run, which the stamp's move answers, so a reset costs a device opened during it one read of the
page, never one a round trip.

## Held

A page, push or other round trip of the device's own so refused is held and resent under a new
request number once an identity read answers that no reset runs; an application's hosted mutation
is answered the refusal.

## Restamped

Such a refusal while no identity read is outstanding, the last having said no reset runs, means the
stamp moved: the device reads its identity once more for it and any refusals arriving before the
answer.

## Epoch

The state's first stamp begins its first epoch, and each reset begun its next, each named by an id
the deployment draws at random (a row's `_id` in `epochs`), kept apart from what a reset clears, so
no two deployments' states, nor a wiped deployment's state and its state before, share one. An
identity read that says no reset runs names it, or names none (`null`) before the first stamp: an
epoch of its own, apart from a store that never read one. A store holding what one epoch replicated
meets another (a reset ran while it stood open, closed or offline, or the store is opened against
another deployment) as a release's store meets a rotated contract: the core keeps in its outbox what
only the store holds (storage/outbox.md, Kept), ends the instance, empties it, and opens it afresh,
its outbox carrying every write it had not sent and everything it kept (storage/outbox.md, Frozen,
Restored), so no record, page, pin, capability or field seq of the earlier epoch reaches the new one.
A keep that fails empties nothing: replication ends with its failure (sync/replication.yaml,
Terminal).
A store that never read an epoch takes the one named.

## Foreign

A deployment is its name (`ctx.meta.getDeploymentMetadata()`), which the store keeps from each
identity answer it accepts. An identity answer naming another deployment than the store's is
another epoch (Epoch) whatever epochs the two name, since an epoch tells states apart only once one
is named: two deployments before their first stamp both name none, and a store that read none
holds nothing telling which deployment's state it replicated. So no capability, record, page or
counter of one deployment reaches another, whose feeds would refuse each capability foreign and
whose pushes would meet counters it never admitted; the outbox carries every unsent write to it.

## Forgotten

A push answered as if the deployment admitted none of the records it answered before (the first
counter the store holds unsettled past the next it admits) meets state that is not the one the store
replicated, of no epoch the store can tell apart (Adopted): it is met as another epoch, never as a
failure the session connects again for, since every connection would send the same push and read
the same answer. The store it empties replays its outbox under a fresh replica whose first counter
(0) is the next any deployment admits, so it meets this once; an answer admitting through less than
-1 is none a deployment gives, a protocol error (sync/replication.yaml, Terminal).

## Adopted

A store that read the epoch before the first stamp takes the epoch the first stamp began without
emptying: what it replicated before the stamp is what the stamped state holds, so the devices of a
fresh deployment do not empty when their first write stamps it. The identity answer says
whether its epoch is that first one (`first`); one a reset began is met as another epoch, so a
store that read none before a stamp and a reset after it empties. A push naming no epoch is such a
store's, which the first epoch takes and a reset's refuses (Pushed). Such a store keeps its identity read subscribed
until an answer names an epoch, so the stamp its own write makes reaches it as that read's
next answer, and a store opened against another deployment after it meets another epoch.

## Accepted

Only an identity answer naming a contract this build speaks names an epoch of the state it
replicates: one of another contract is the mismatch it reports (sync/replication.yaml, Waiting), and the
store keeps every row, write, revision and file it holds.

## Emptied

The store empties under the one lease its reopen takes, so no other open comes between, and the
engine's manifest goes first, so an emptying cut short leaves a store that opens empty, never one
holding part of the earlier epoch.

## Carried

The reopen ends no call, as a reconnect fails no pending mutation in Convex: every call of the
application's not yet run when the instance began to end, made while it ends, or waiting on a watch
of the core's own runs on the reopened instance, in the order the calls arrived, and every action
and mutation of the deployment's not answered goes on its session, a mutation under the request id
it was numbered with. A replicated mutation the deployment answers keeps its place among the
device's writes: the pushes its device made before it settle before it is sent, and those after it
wait for its answer, as the reopened store's outbox replays them, and it stands before every such
mutation called on the reopened instance. One the store cannot place, its barrier unnamed or
unplaced by a store failure, is refused with that failure before it is sent, and one the reopened
instance installs no pack to place is refused as a call made before the pack was installed: none
waits for the close. A call naming a scheduled job
(`job`) is not run: the emptying took its job's row, and Convex runs no job whose row is gone; it
answers `EMBEDDED_STORE_ENDED`. The ending instance closes in one unit, so no call of the host's
meets it closing. A host's close ends them as it ends every other call, and a reopen that fails ends
them as the instance's end does, `EMBEDDED_STORE_ENDED`, as it refuses every call after.

## Pending

An epoch met while the instance already ends, or while the host closes the store, leaves it, since
an ending store cannot keep: the reopened instance's or the next open's identity read, which names
the moved epoch again, is the event that keeps and empties it.

## Pushed

Each push that writes (a batch, an upload's reservation or binding, a snapshot's open or close)
names the epoch its store replicated, and the deployment refuses one naming another
`EMBEDDED_PROTOCOL_MISMATCH` expecting this contract, writing nothing: each component write the
push makes reads the epoch in its own transaction, before the state's stamp, so a push that writes
nothing reads none. A push the session sends
again on a new connection after a reset, as Convex resends every unanswered mutation, is held
(Held), and its record replays from the reopened store's outbox. A store that has read no epoch
sends none of them: the session's first identity read, whose answer names the epoch, ends the wait.

## Late

This catches a reset begun after the identity read answered, and a refusal sent after the reset's
end, since Convex sends a failed mutation's answer, untimestamped, apart from the transitions.

## Passes

The background passes (batches, floors, sweeps, detached and page passes) wait for the reset's end.

## Ended

At the end the stamp is current, every collaborative field the release declares holds the value it
rendered before the reset under its lineage's `fieldRef`, its log the hosted records placing it, but
one whose value is unplaced, which holds nothing and keeps that value (Unplaced); a field never
started is its kind's empty value at seq 0 with no head (fields/disclosure.yaml); every plain column
is unchanged and every revision kept.

## Replayed

A device reads that state from its emptied store's first pages; a replayed write is a push like any
other, its record's `B` the restored value it read, an item it names by an `_id` read before the reset
found nowhere (Ids), and a record reading a field never started reads its `B` as the empty value on
no version, as for a field no head ever held.
