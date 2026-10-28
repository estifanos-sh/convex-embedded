# Reset

A `wire` rotation resets the deployment's state: nothing a component holds is read across contracts.

## Stamp

The component stamps the contract its state was written under (`contracts`, one row), and the store's
layout names the `wire` identity, so a release's devices open emptied stores, their outboxes carrying
every unsent write.

## Detected

Under a stamp naming another contract or none, every call reading or writing that state is refused
(Refused), so no device reads the older state and no write lands on state the reset clears.

## Current

A component holding none of that state is current under any stamp; its first mutation stamps it.

## Identity

A refused call rolls back and so begins nothing: the identity read (`embedded:pull` `identity`)
answers `resetting` while the state is not current, and `stalled` once the stamp's slice has failed,
been canceled or gone, rerunning as that job's state moves.

## Begin

On each such answer a device sends `embedded:push` `reset`, which begins the reset or reschedules its
slice, and keeps its identity read subscribed until it answers otherwise, when the last slice moves
the stamp.

## Unreached

Convex gives a component no deploy hook, so a deployment no device of the release reaches stays
refused.

## Slices

The reset is metered mutations, each deleting what its meter allows and scheduling the next until no
cleared table holds a row, finding the rest by the same read, with no cursor.

## Cleared

It clears, heads first, every table a contract shaped: the sequenced fields' heads, rendered values
and starts, floors, sweeps, detached markers, what refused handles left owed, snapshot holds, pins,
queue and its names, records, placements, log pages, versions, standing tracks, fold cursors and
spaces, id index, retirement entries and pages; each writer's admission, receipts and ancestry; every
replica's pages, members and redemptions; uploads; every pass's marker; and the joins.

## Kept

It keeps each row's lineage (`insertions`, `mints`, `minters`, `rendered`'s lineage rows), the
revisions, the deployment's secret, the row-sync epoch, the driver's row, and the resets begun
(`resets`), the latest of which names the state's epoch (Epoch).

## Searched

Of the app's tables it empties only searched texts' copies, through the `retire` handle the device's
`reset` call made and each slice passes on (search/handles.yaml, Passed), never one the cleared state
names, so a release moving or removing the app's search functions still resets.

## Moved

A slice whose handle names no function is refused `EMBEDDED_DEFINITION`, writing nothing: the reset
reads `stalled` and the device's next `reset` schedules a slice with its own handles; no slice reruns
itself.

## Unsearched

An app no longer searching a collaborative text hands no handle: slices delete the marks and leave
the versions in `embeddedSearch_<table>`, unread by any index, for the application to delete.

## Job

The stamp names the scheduled slice (`job`), telling a stalled reset apart.

## Refused

Until the reset ends, every component call on that state (a hosted read or write, a page, a hold, a
push, a feed or snapshot, an upload) is refused `EMBEDDED_PROTOCOL_MISMATCH` expecting this contract,
writing nothing; a refused query reads the stamp, so its next run is the reset's end.

## Loading

A held query so refused, the refusal expecting the device's own contract, is no answer: it stays
subscribed, its subscribers keep what they held or load, and its next answer is the reset's end.

## Held

A page, push or other round trip of the device's own so refused is held and resent under a new
request number once an identity read answers that no reset runs; an application's hosted mutation
is answered the refusal.

## Restamped

Such a refusal while no identity read is outstanding, the last having said no reset runs, means the
stamp moved: the device reads its identity once more for it and any refusals arriving before the
answer.

## Epoch

Each reset begun is the state's next epoch, kept apart from what a reset clears, and an identity
read that says no reset runs names it, or names none before any reset: an epoch of its own, apart
from a store that never read one. A store holding what one epoch replicated meets another (the
reset ran while it stood open, closed or offline) as a release's store meets a rotated contract:
the core ends the instance, empties it, and opens it afresh, its outbox carrying every write it had
not sent (storage/outbox.md, Frozen), so no record, page, pin or field seq of the earlier epoch
reaches the new one. A store that never read an epoch takes the one named.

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
wait for its answer, as the reopened store's outbox replays them. A call naming a scheduled job
(`job`) is not run: the emptying took its job's row, and Convex runs no job whose row is gone; it
answers `EMBEDDED_STORE_ENDED`. The ending instance closes in one unit, so no call of the host's
meets it closing. A host's close ends them as it ends every other call, and a reopen that fails ends
them as the instance's end does, `EMBEDDED_STORE_ENDED`, as it refuses every call after.

## Pending

An epoch met while the instance already ends empties the path its reopen opens; one met while the
host closes the store leaves it, and the next open's identity read, which names the moved epoch
again, is the event that empties it.

## Pushed

Each push that writes (a batch, an upload's reservation or binding, a snapshot's open or close)
names the epoch its store replicated, and the deployment refuses one naming another
`EMBEDDED_PROTOCOL_MISMATCH` expecting this contract, writing nothing: a push the session sends
again on a new connection after a reset, as Convex resends every unanswered mutation, is held
(Held), and its record replays from the reopened store's outbox. A store that has read no epoch
sends none of them: the session's first identity read, whose answer names the epoch, ends the wait.

## Late

This catches a reset begun after the identity read answered, and a refusal sent after the reset's
end, since Convex sends a failed mutation's answer, untimestamped, apart from the transitions.

## Passes

The background passes (batches, floors, sweeps, detached and page passes) wait for the reset's end.

## Ended

At the end the stamp is current, every collaborative field is its kind's empty value at seq 0 under
its lineage's `fieldRef` with no head (fields/disclosure.yaml), every plain column unchanged, and
every revision kept.

## Replayed

A device reads that state from its emptied store's first pages; a replayed write is a push like any
other, starting a collaborative field it writes from that value, and a record reading such a field at
seq 0 reads its `B` as the empty value on no version, as for a field no head ever held.
