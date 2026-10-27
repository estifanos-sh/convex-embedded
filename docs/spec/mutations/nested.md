# Nested

A replicated mutation's `ctx.runMutation`, run in its caller's transaction as Convex's subtransaction
(convex-backend `isolate/src/environment/udf/async_syscall.rs`).

## Staged

On the device it stages into the caller's run (`handlers/nest.rs`): the caller's record holds its
collaborative writes, its inserts, schedules, upload URLs and revision checkpoints follow the caller's
in run order, and its writes count toward the caller's limits and 256 commands.

## Join

On the deployment the nested `runMutation` joins the replay's run (`server/run.ts`) through the
component's join (`component/joins.ts`): rows only the run's transaction holds, opened at its first
nested call with what nested calls read of the replay (writer and clock, bases by `fieldRef`, untaken
checkpoints), a row each.

## Ended

The join ends before the run commits, so no outside call joins it, and a `sweep` pass deletes its rows
after.

## Ledger

The run's ledger (rows written and inserted, each collaborative value's last write, scheduled
functions, upload URLs, checkpointed revisions) lives in the join: the run flushes what it wrote before
each nested call, and the call reads only what it reads, by point lookup, and flushes its writes as it
returns.

## Thin

A nested call carries only the join's id and its generator's state, and answers only how far the
join's counters went.

## Flushes

A joined value names the flush that last wrote it; a run rereads a value only once another flush wrote
it.

## Cost

So a nested call costs what it reads and writes; the run takes the whole ledger back once, as its
handler returns, to settle every write as the caller's, nested rows answered with the rest.

## Rollback

A nested call that throws rolls back on both sides (the device rewinds to the call's mark: staged
rows, edits, effects, checkpoints; Convex drops the subtransaction, join rows included), so a catching
caller goes on as if it never wrote.

## Returned

A nested call whose return value its validator refuses has returned: its writes and join rows stay.

## Metered

The join's work counts in the replay's transaction, as `B`'s reads and the enqueue do, and the device's
meter predicts it, refusing on the device a run it would carry past a Convex limit
(runtime/limits/transactions.md, Predicted).

## Delta

A collaborative value is flushed as its edit of the run's `B` (between unchanged ends, or an object's
changed fields, `server/delta.ts`), or whole when that `B` is unread or the edit's JSON no shorter; an
edit that does not decode or apply on the same `B` is `EMBEDDED_INVARIANT`.

## Half

A flush's calls keep their arguments within half of Convex's 16 MiB, so only the transaction's own
bound applies.

## Random

A nested call of an application function runs on a generator seeded by its caller's next draw
(`start_nested_udf`), on the device (`random.enter`, `crates/runtime/src/native/random.rs`) and the
replay alike, so later draws agree whatever it drew or threw; a call of the embedded component draws
nothing.

## Placements

A hosted run joins its nested calls the same way, and a local mutation's nested call stages as a
replicated one's does; a call across placements is `EMBEDDED_INVALID_ARGUMENT`.
