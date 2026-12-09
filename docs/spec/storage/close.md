# Close

`flush` and `close`: the store's calls that fence durability and end it.

## Flush

`client.flush()` fences local durability only, resolving once every write committed before it is
synced, in the browser by the leader for every tab.

## Inputs

`flush`, the leader's fence, `reset` and `close` are core inputs, each answered by a `Settle`; a fence's
sync runs in a `Core::exchange` unit, and the `flush` or `close` it serves settles only after it
returns.

## Shared

One sync answers every `flush` among a call's inputs.

## Terminal

`close` is idempotent and terminal: it stops issuing work, the replication client stopped, the run in
flight and every write already asked finishing in arrival order, and any later call is
`EMBEDDED_CLOSED`.

## Target

A store's close captures its target, the log's end as it begins, refusing later commits
`EMBEDDED_CLOSED` (storage/lifecycle.yaml, Engine).

## Steps

It fences up to the target in its first unit, folds the log to the target, never past, and finishes
the merges under way, one `lsm::STEP` per unit, holding the core no longer than a maintenance step.
The fold freezes no log, since no commit follows: the memtable goes straight to a segment, and one
manifest names it and moves the log's first sequence past the log's frames, so the sync of the fence,
the segment's barrier and the manifest's are all a close makes and the next open replays nothing. A
power cut before that manifest replays the log; after it, whatever the log still holds is frames no
open reads, cut by the open that finds them. A turn between its units fails nothing by the store's
`EMBEDDED_CLOSED` refusal of work it reaches: that refusal is the close itself, which its `Settle`
answers.

## Settled

Its `Settle` answers once closed and rejects rather than drops a failure; a later `flush`, fence or
`reset` answers `EMBEDDED_CLOSED`, a second `close` as the first (storage/lifecycle.yaml, Handle, Host).

## Drained

The core settles every call asked before the close ahead of its `Settle`, so a host fails none itself;
a host call after the store has gone answers `EMBEDDED_CLOSED`, and the host frees the core only after.
A settlement or publication held for a watch's run leaves at the close, as at a reopen that failed:
no watch runs again (queries/watches.yaml, Landed).

## Ended

`EMBEDDED_STORE_ENDED` names only an instance that ended under the core.
