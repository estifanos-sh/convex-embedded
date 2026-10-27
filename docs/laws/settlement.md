# Settlement and durability

A settlement keeps its decisions apart: applied, as `merge`, `head` or `none` ("Fields");
`EMBEDDED_INADMISSIBLE` with its `refusal` (a bound the record or its run crossed, in the one
refusal vocabulary both languages share); `EMBEDDED_REJECTED` (the application's own decision, its
handler threw); and `EMBEDDED_REPLAY_RECLAIMED` (another copy of the store pushed the counter,
"Admission laws"). A refused record is a `settled` event with its `outcome` on the `remote.tick`
span; its replica's writer is unchanged. A write's
`Disposition` is its durable lifecycle: `absent`, `failed`, `queued`, `committed`, or `rejected`
with its `Rejection` code and, for `EMBEDDED_REJECTED`, the `ConvexError` data its handler threw
(`errors/redaction.md`, Settlement), which a same-id retry answers as `EmbeddedError.data`. A rejection whose data
would carry the deployment's receipt, or the device's, past Convex's
document bounds, 16 levels of nesting or 1 MiB (measured Convex's way, `Value.measure` and
`storage::DocumentSize`, the
ledger's `_id` read off its first row only when the bound depends on it, as a hosted insert reads
it, and the receipt's the shortest) settles `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's own text and
no data instead, so no commit fails untyped, and its device keeps the write as a `rejected`
revision as it does for any refusal.
`docs/content/features/guarantees/+page.md` is the normative matrix.

A device authors each replicated mutation's record in the transaction that commits it
(`fields().author`): each collaborative value the mutation wrote diffed against its field's overlay,
at the seq S the overlay stands on, under the replica's next counter and clocks, held unsent; a
mutation that writes no field, or changes none, has a record of no field. A record is judged at the
base it was authored on: it is authored again only over a snapshot it installs, and its ids are
minted again only for a `clock` answer or a reclaim ("Retention and recovery"). A device pushes
its records in batches: while a merged record of its replica awaits its
entries through the feed it sends nothing new, and then sends every queued mutation with its
record as authored, as one call of `embedded:push`. The call
admits each record before it runs ("Admission laws") and reads ahead the `B` of every field of each row each
reads, as it stands once the records before it merged as authored (`sequencer.prepare`, one query a
sequencer batch of records, `LIMITS.sequencerBatch`, under half of what the call holds, read again as
the call reaches the end of the last, so no query folds more records than one batch; the first on
the push's own snapshot, outside its conflicts, and the rest, which read what the call's records
wrote, in its transaction); then each
admitted record runs its replicated mutation once, through the mutation's transport, in a nested
`ctx.runMutation` of its own, under what
the call has left less what settling a refusal spends (`Meter.SETTLE`). A mutation's transport is an internal mutation
the bundler generates for each replicated mutation (`embeddedTransport/<module>`, beside its
queries' transports, ("Pages", Transport)), which takes the mutation's own arguments and the reserved
`embeddedTransport` (a record's replay, or a nested call's join) and runs the same handler, whose
`ctx.meta.getFunctionMetadata()` answers the mutation's own name and visibility: so the
mutation's own function registers exactly the arguments and return value its definition declares,
and a call of it from a client or a function no replicated mutation runs is a hosted run. A record
naming an internal mutation is refused `EMBEDDED_UNSUPPORTED`, as a device calls only public
functions, and one naming a function the deployment's manifest does not hold (a deployment older
or newer than the device's bundle) `EMBEDDED_INVALID_ARGUMENT` with Convex's text for a call of a
function a deployment lacks; either settles the record `rejected`, kept on its device. The push
and page endpoints (`convex/embedded.ts`) hold the whole manifest, the only one a record or page
is checked against. A module's replicated functions run on the manifest of its generated
builders (`_embedded/<module>`, which the module imports `replicated` and `revisions` from, a
directory Convex deploys as modules registering no function):
its own functions and every one a reference in its import closure can name,
read from the text (`api.x.y`, `internal.x.y`, `anyApi.x.y`, `makeFunctionReference("x:y")`);
a chain cut by a computed segment names every function under its static part, and a bare `api`
or a reference built from anything but a literal names every function. A nested call is checked
against that manifest, which holds every target the handlers reach, so a module's deployed bundle
changes only when its own functions, or the placements of the ones it reaches, do. A
transport module refuses, as Convex analyzes a deploy, an application module the bundler did not
generate it from (`Transport.of`), so a deploy made before the bundler regenerated it fails
instead of leaving a replicated function no record reaches. A record applies or is
refused alone, and the batch commits as if its records ran back to back, in the order the device
committed them. A handler that throws settles its record `rejected` (`sequencer.refuse`), which
spends its counter so the records behind it are admitted; a record after the first that the call's
budget cannot hold, or that crosses a Convex limit, ends the call, which answers the records it ran,
and the device sends the rest in its next; the first record of a call that crosses a limit is
refused `limitExceeded`, since no fresher call would hold it. A record whose push would cross
Convex's limit on a function's arguments travels as a stub (its counter and clock, the mutation and
the size) and is refused `limitExceeded` with Convex's text, which spends its counter so the records
behind it run. A record whose admission or read-ahead throws is refused `EMBEDDED_REJECTED`, as a
record whose run throws is (`#prepare` admits the segment's first record alone before it blames
it), and a nested call that folds a batch's records stops only at a Convex limit, so the only
failure of a call left untyped is Convex's own rollback of it (its time or memory limit, a conflict
past its retries). Convex's client rejects a mutation its deployment failed rather than send it
again, and a device ends such a failure in a typed answer the same way, sending no failed call
again as it was: once the reconnect clock lets it, each record the failed call carried goes in a
call of its own, carrying no pin, until the last of them is answered, and when a call of one
record fails untyped (a call of one record that carried pins counts as a failure of its pins, and goes again without them), the next carries that record as a stub (as an oversized one travels) naming
the failure (`failed`), which the deployment refuses `EMBEDDED_REJECTED` with Convex's words for it
without running it, spending its counter; the device keeps it as a `rejected` revision and the
records behind it run. A failure that is no record's run (the call's fold of its records, its
pins) so fails once and every record settles by its own call; the record whose run fails fails
once more, alone, and is refused; the next batch carries its pins again. Each failure is the tick's `push.error`, and the refusal it ends in is logged as
any refused write is. A batch names its replica's pending records once: a record's are those and the
batch's records before it, and each field's `B` folds on only the batch-mates since the record
before it read the field. Each answer carries the record's
settlement and every row the deployment's run of its handler wrote, as the deployment holds it:
only that run authorizes disclosing a row, so a receipt or a refusal answers none.

A replica pushes over its one session, one batch call at a time (`crates/remote`, `driver/dispatch.rs`):
it sends the next only once the last is answered and no merged record of it awaits its entries
through the feed, but for the records past what a call answered (a split at a record boundary, an
`out-of-order` answer, which it sends again from `readyThrough + 1`, or a `clock` answer, after
which it and every record behind it mint again from past the clock named, each id they minted
renamed wherever they and their fields name it), which go at once, as every queued record
does while a feed page or a snapshot waits for one of the replica's records to be answered. A
replica answered `reclaimed` or `acked` takes a fresh one before it sends past what the deployment
settled ("Retention and recovery"). A call carries the
queued mutations, oldest first, each with the record its mutation authored, in the replica's counter
order, as many as one Convex array holds and its arguments hold within Convex's bound on a
function's arguments (`functionArgumentBytes`, measured as Convex measures them), and names the
newest counter whose answer the device holds (`acked`); the records a bound held back go at once
once it is answered. Only the records a call carries are marked sent; one held back, for a bound,
an upload or a row an earlier record inserts, goes later as it was authored. A
record that alone crosses the bound goes as its stub (its counter and first clock, no edits or
arguments, and `oversize`), which the deployment refuses `limitExceeded` in Convex's words,
spending its counter, and the device archives it as any refusal. Each answer settles
its mutation and its record in one store transaction, in that order, so a record leaves the device
only once answered and, merged, once the feed brings its entries; one the deployment admitted whose
answer the device lost goes again byte for byte, its claim unchanged, and is answered from its
receipt, or as reclaimed once retired. A snapshot is opened only on the session the pushes go on,
after them, so `held` names exactly the pending records the deployment placed; no batch is sent
while one installs, and after a refusal, a Head, a `none` or an install the next batch waits until
the feeds reach the deployment's state at that answer.

Plain fields are plain Convex. A device runs a mutation optimistically on what it holds, and its
replay re-runs the same handler on what the deployment holds; that run is the truth, so for plain
fields the later sync wins unless the handler reads and decides. No plain read is witnessed: a
replay that reads a range the device never fully held runs over the deployment's whole range. A
replay the application's handler throws on is `EMBEDDED_REJECTED`. A settlement answers every
row the deployment's run wrote, one whose collaborative fields alone it wrote included, as the
deployment left it (its plain fields, beside the record's `follow`: the ref and seq of each field it moved), and the device writes each over its
optimistic write in the settlement's transaction, unless a later local write still stands on the
row; a row its own run wrote that the answer leaves out the deployment's run left as it was, and
the device settles it onto the row's base, the version its pages hold, and a row with no base
(one it inserted that no run made) leaves the device; a page that
reaches the device while a write of a row is queued updates the row's base and leaves the
optimistic row in place, as a Convex optimistic update stays until its mutation settles. The run wins on inserts too: within each table
the device's inserts take the run's in order (`server/inserts.ts`); the settlement names each it took by the device's
ordinal, and the device binds those to their hosted ids and drops every row of its own the run did
not make in the settling transaction; a row the run made beyond them is the deployment's, seeded
by it as a hosted insert is, and reaches every device by sync. Collaborative fields merge and
never conflict: a record whose run compiles what it carries merges with every other writer's entry
since its base, and one whose run writes otherwise is Head ("Fields"); nothing is sent again.

A refusal online: online, a replicated mutation's outcome is the deployment's run; a device run
that throws leaves nothing to replay, so the call goes to the deployment. A run that returns is
decided there by its record's replay; one that throws commits and records nothing, so the call
itself is sent, as a client's call of the mutation (a hosted run, `crates/kernel/src/dispatch.rs`,
`decides`), and answers what the deployment answers, its value or its error; what it wrote reaches
the device through the pages that hold it. Online the store is only part of what a handler reads
(a row a released page showed has left the device, a row no held page lists was never on it, a
field no held page discloses is only a manifest), so
the device's throw is no answer, as a query that showed a row is no proof a mutation finds it
(Principle 1). The call is a barrier in the push queue, never in the run queue: it is sent once
the pushes queued before it have settled, the pushes queued after it are sent once it is
answered, so the deployment runs one client's mutations in order, and every mutation called after
it runs on the device and resolves at once, as ever. Offline, or once the deployment is out of
reach before the call was sent, the store is the device's whole truth: the mutation runs on the
device again and its outcome is the answer. A call the deployment was sent waits for its answer as
any hosted mutation does, and nothing else waits for it. A refusal of the device's own is not the
handler's throw and stays the device's: a bound, what a device does not run (above). A field
held only as a manifest is the deployment's: online, a run refused on it goes to the deployment
as a throw does, and offline it is refused ("Disclosure").

Optimistic updates: `client.mutation(ref, args, { optimisticUpdate })` (and `useMutation`'s
`withOptimisticUpdate`) runs the update as Convex's client runs it
(`browser/sync/optimistic_updates_impl.ts`) only for a mutation the deployment runs, a plain
Convex mutation: from when the client routes the call there until the mutation returns, the
update is laid over the client's query results, every update still in flight run again in order
over each result that lands, and any query it set reads its value (`undefined` reads loading). A
replicated or local mutation is not one: it commits on the device before it returns, and every
watch it changes answers the commit itself, which is the optimistic write Convex's update stands
in for, so its update is not run and nothing renders a value the commit then replaces
(Principle 4). A plain mutation's update stands in for a write the device cannot make, which is
the application's own choice; it is lifted when the mutation returns, which Convex's client does
once the deployment's queries reflect it, and a replicated query reading what it wrote reflects
it when the device's pages bring the write back.
A replicated mutation's nested `ctx.runMutation` of another runs as Convex runs it, in its
caller's transaction (convex-backend `isolate/src/environment/udf/async_syscall.rs`, a
subtransaction). On the device it stages into the caller's store run (`handlers/nest.rs`), so the
record the caller's commit authors holds its collaborative writes, its inserts, schedules, upload
URLs and revision checkpoints follow the caller's in run order, and its writes count toward the
caller's transaction limits and the record's 256 commands ("Fields"). On the deployment it is
Convex's own nested `runMutation`, joined to the replay's run (`server/run.ts`) through the
component's join (`component/joins.ts`): rows only the run's transaction holds, opened at its first
nested call with what its nested calls read of the replay (its record's writer and clock, the bases
by `fieldRef` and the checkpoints the run has not taken, a row each), and ended before the run's
transaction commits, so no call from outside a run joins it; a `sweep` pass deletes the rows it
held after that commit, so the run never reads back what it handed the join. The run's
ledger (the rows written and inserted, each collaborative value written last, the scheduled
functions, upload URLs and revisions named for checkpoints) lives in the join: a run hands it what
it wrote since its last nested call before each one starts, a nested call reads only the rows it
reads (a row's values, a field's base, a checkpoint, by point lookup) and hands it what it wrote as
it returns, and the call, through the callee's transport, carries only the join's id and its
generator's state, and answers only how far the join's counters went. A value the join holds
names the flush that wrote it last, and a run keeps every value it wrote or read with the flush it
came from, so it reads one again only once another flush wrote it. So a nested call costs what it
writes and reads, never the record or the ledger before it, and the run takes the whole ledger
back once, as its handler returns, to compile and settle every write as the caller's; a
nested call's rows are among those the settlement answers. A nested call that throws rolls back what it wrote on
both: the device rewinds its run to the call's mark (its staged rows, edits, effects and
checkpoints) and Convex rolls the subtransaction back, the rows it handed the join among them, so
a caller that catches it goes on as if it never wrote. A nested call whose return value its validator
refuses has returned: its writes stay, as Convex checks the value after the subtransaction commits,
and the join keeps what it handed it before the refusal reaches the caller. The join's reads and
writes are the deployment's own work, counted in the replay's transaction as the reads of `B` and
the record's enqueue are, and predicted by the device's meter, which refuses on the device a run
whose record they would carry past a Convex limit ("Bounds"). A run hands the join each
collaborative value as its edit of the `B` the run holds of the field (the run between the
value's unchanged ends, or an object's changed fields, `server/delta.ts`), or whole when the run
has not read that `B` or the edit's JSON is no shorter than the value's, and a nested call that
reads the value applies the edit to the same `B`, an edit that does not decode or apply being an
`EMBEDDED_INVARIANT`;
a flush goes in calls whose arguments stay within half of Convex's 16 MiB a call, so what a run
writes between nested calls never meets that bound, only the transaction's own. A nested call of an application function runs on
a generator its caller's next draw seeds, as Convex seeds a nested function's
(`start_nested_udf`), on the device (`random.enter`, `crates/runtime/src/native/random.rs`) and in
the replay alike, so the caller's draws after it agree whatever the call drew or threw; a call of
the embedded component draws nothing. A hosted run joins its nested calls the same way, and a
local mutation's nested call of another stages into its run as a replicated one's does; a call
across placements is refused `EMBEDDED_INVALID_ARGUMENT`.

Scheduled functions: a replicated mutation's `ctx.scheduler` schedules any function Convex's
would, a hosted one (a plain `mutation`, `action`, `internalMutation` or `internalAction`)
included, so the device's run and the replay of one handler agree. The bundler names every hosted
function in the pack by path and kind (`bundler/packer.ts`, `__script.describe`), so the device
checks the name as Convex does: a path no function has, or a query, is `EMBEDDED_INVALID_ARGUMENT`
on the device and commits nothing. The call answers at once with an id the device mints for the
job (`_scheduled_functions|…`), as Convex answers one; the device holds the job pending in
`_scheduled_functions`, where `ctx.db.system.get` and `ctx.db.system.query` read it, and never
leases it while it replicates (a hosted job is not a device job, `ScheduledJob::local`): the device
runs no hosted code. The record carries one ordinal for each job (`schedules`), and the replay's
`ctx.scheduler` schedules the same function inside the replay's own transaction, a nested
`ctx.runMutation` of the push (`server/run.ts`, `server/push.ts`), whose ids `Allocations` matches
to the ordinals the record carried; a replay that throws, crosses a limit or is refused
(`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`) rolls that transaction back and schedules nothing,
and a resend, `acked` or `reclaimed` record is answered from its receipt or refused before its
handler runs, so the job is scheduled exactly once. The settlement maps each device id to the
deployment's (`schedule_remote_complete`), as an insert's row is mapped (`identity.md`,
References): the device's job reads `success` once the deployment holds it, and the deployment's
id names it on the device too, so a row that stores the id holds the device's id on the device and
the deployment's on the deployment, the device localizing the deployment's to its own when the row
lands, and never swaps; a refused record's job reads `failed` with the refusal's code. A later
replicated mutation's `ctx.scheduler.cancel` of it cancels the device's job, pending or settled,
and its record waits until the scheduling record has mapped the id, then names the deployment's,
whose replay cancels the deployment's job. A device that does not replicate runs every job itself,
and a hosted one fails there as an unregistered function does. A local function schedules local
functions only, and a replicated one may not schedule a local one; both stay
`EMBEDDED_INVALID_ARGUMENT`.

A replicated function's read of a table the deployment alone holds (a plain `defineTable`), which
the pack names (`kind: "table"`), is `EMBEDDED_UNSUPPORTED` with the deployment's words
(`assertReplicatedTable`) on the device as on the deployment; a name in no schema stays
`EMBEDDED_INVALID_ARGUMENT`.

Mutations resolve locally;
nothing waits on a verdict. A write its settlement refuses is logged by every client of its store
through the client's `logger`, as Convex's client logs a failed mutation (`[CONVEX M(<function>)]`,
the code and words of the `ConvexError` data its refusal carries, which the deployment's redaction
leaves out of its reason, else its settlement code and reason), so a refusal is never silent. When a write resolves, every subscribed watch it changed has already
answered at or after it, and no answer read before it follows, on every runner: in process, and
across a browser worker's leader and its followers. The core holds the order (`outbox.rs`): a commit
reaches the watches whose reads it hits, each reruns pinned at the commit or later, and a run a
later commit reached while it ran is dropped and runs again; one queue releases every publication
and every settlement, and a commit's settlement leaves only behind the publications of the watches
it reached. A leader forwards a publication to each follower in that queue's order. A host that delivers an answer after minting the local URLs of the files it names holds the settlement of every call and commit released behind it until it has delivered the answer, or a later one superseded it. A write committed at any point before or during a remote's start, on
any leader the store passes to, is pushed exactly once after that start completes.

A refused write is never lost, and it is recovered through revisions alone:

| Law       | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Archive   | A replay settled `EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED`, or applied as a Head or `none` (its record not merged, so the deployment holds the run's write and not the device's), keeps, on its device, one revision per row it wrote (a Head or `none`, per row whose collaborative fields it wrote): the row's whole after-image, every field the row holds: its plain values and each collaborative value the write changed as the device rendered them after the write, and every other collaborative value as the device holds it when the write is archived. The push names the collaborative fields its write changed and carries none of their values: the device's field store renders each at the write's record while it is pending, so queuing a write costs what it changed, never the field. The store holds each plain after-image as what the write changed against the row's queued base, the row's image in the first push the queue held for it since the queue was last empty, kept once until the queue empties (so the bases a partition holds are one per distinct row a push named since its queue was last empty, never one per write), and the push's runtime once among the partition's queued runtimes; a read of a queued push names its runtime whole, and only one that archives, settles or replays it rebuilds its images whole (the push lane names a written row by its id alone), so a queued keystroke costs what it changed, never the row. A refused write no device row carries (an outbox replay, which ran nothing on its device: `storage/outbox.md`, Rejected) is archived from its after-image alone. A refused record, and one answered Head or `none`, is archived at its answer (`remote_settlement_write`); a Head'ed one stays shown until the deployment's write for it lands, and one answered merged whose field's feed later brings a Head entry for it is archived when that entry lands. |
| Origin    | The revision's origin is `rejected`, and its `mutationId` the refused write's; a refused write's revision also names why, in the settling transaction from the answer the receipt keeps: `code` its closed code (`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED`) and `data` the `ConvexError` data an `EMBEDDED_REJECTED` handler threw, or `{ refusal: "limitExceeded" }` for an inadmissible write. A record the sequencer refused ("Fields", Refusal) names the failure its Head entry carries, from the feed entry that archives it: `EMBEDDED_REJECTED` with the `ConvexError` data its batch of one threw (no data for an untyped throw), or `EMBEDDED_INADMISSIBLE` `{ refusal: "limitExceeded" }` for a placement that alone crosses a Convex limit; any other Head or `none` names neither. A savepoint or displaced revision a device's mutation retained names that mutation on every replica.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Denial    | A refused write is never stored on the deployment, which would hold what it denied: its revision stays on its device alone, listed under the device's archive id, named by the refused write and the row (`refused_rev_id`, `archive:` and 32 hex digits), never by content, so the settlement's listing, the device's archive and the replay of its restore name it alike; it shares no id space with a content address.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| One id    | A revision is named by its content: `revId` is the hash of its table, its row and its values (`revisionAddress`), the row and every id its table types in the values named by lineage id, so one state of a row is one revision with one `revId` on every replica, and a `create` or `retain` of a state already held is that revision. A replica holds one row per `revId`, whichever copy reached it first. Each side derives the address from what it holds, and the deployment never takes one from a replay: a savepoint the device created and the deployment's copy of it its replay made are one revision whenever the run found the row as the device did, and the settlement names the revision the run made for each `create` and `retain` the replay carried, so a device copy the run did not make leaves the device in the settling transaction, as a row the device inserted and the run did not make does, and the deployment's copy reaches it through its pages. A revision is held per row (`by_table_and_rowid_and_revid`).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Replicas  | A revision the deployment holds replicates like any row: a page of the application's replicated query that reads a row's revisions (calling `list` or `get` of `revisions(table)`) discloses each one it returns, and every revision the row gains, changes or loses re-runs that page. So every replica whose query reads the row's history pulls it, holds it offline and lists it under the one `revId`, and nothing is disclosed that the query would not return.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Restore   | `restore` of any revision is a write of the replicated mutation that calls it: it marks the revision `active`, and the one active before it `retained` (a refused write's revision, which its device alone holds, changes no revision's status, so every replica keeps the deployment's `active` one), keeps the row as it stands as a `displaced` revision when the value differs, a restore of a refused write included (a version a retained revision already holds is that revision), so every restore is itself undoable; a replay names that decision before the refused revision it carries, and the deployment decides it again from the row its run holds, and writes its value over the row (or deletes it) with `ctx.db.patch`: every plain field the value leaves out is cleared, a collaborative field it does not hold is left as it stands, and each collaborative value it holds is the record's write, which model A diffs against `B` ("Fields"), so it lands as one record and merges with what landed since wherever the value does not touch it. A savepoint holds the row's values, collaborative ones as a read renders them, and restores the same way: a concurrent edit merges with it. A list item or tree node the revision holds that the field has dropped since is written back as a new item at its saved place, under a fresh `_id` the next read carries; one the field still holds is kept and moved. A restore whose record would hold more than 256 commands is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, as any such write is, writes nothing and keeps its revision retained. A refused write's replay carries the revision, so the deployment replays a restore of a write it never held; an id the table types in the value names the restoring replica's row on the device and the hosted row on replay. The refused bytes are never offered again.                                                                               |
| Empty     | A savepoint holds every field its row held, an empty or never-written collaborative field as its empty value, and its restore writes that back: such a field restores as empty on both sides.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Helpers   | `revisions(table)` registers no function: it returns a receiver whose `create`, `get`, `list`, `restore` and `remove` take the calling query's or mutation's `ctx` first, so a revision is read or written only inside the application's own replicated function, after its own access check (Principle 6), on the device and the deployment alike.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Retention | A revision is kept until the application `remove`s it; nothing collects one, and the active one is never removed. A deleted row's revisions are kept too: collecting its fields ("Retention and recovery") never touches one.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |

`flush` fences local durability only: `client.flush()` resolves once every write the client
committed before it is synced, in the browser by the store's leader for every tab. The store's own calls (`flush`, the
leader's fence, `reset` and `close`) are inputs to the core, each answered by a `Settle` under its
call; a fence's sync runs in a unit of `Core::exchange` on the core's thread, and the `Settle` of
the `flush` or `close` it serves is released only after the sync returns. One sync answers every
`flush` of the inputs a call took, since a sync covers each commit before it. On a Durable Object
the output gate is the fence: nothing the object sends leaves before the writes ahead of it are
durable. `close` is idempotent and terminal; it stops issuing work (the replication client is
stopped, the run in flight finishes, and so does every write the application had already asked
for, which the core grants in the order it arrived; a call asked after the close, a write
included, is refused `EMBEDDED_CLOSED` as Convex's client takes no call once closed, so a
close never waits behind new work), then a store's close captures its target, the log's end
when the close begins, and refuses every later commit `EMBEDDED_CLOSED`. It fences every
commit up to the target in its first unit, then folds the log to the target, never past it, and
finishes the merges under way, one bounded step (`lsm::STEP`) per unit of `Core::exchange`, so a
close holds the core no longer than a maintenance step; its `Settle` answers once the store has
closed, and rejects rather than drops a failure. A `flush`, fence or `reset` given after the close answers `EMBEDDED_CLOSED`, and a second `close` answers as the first did. Every call the application asked before the close is settled by the core before the close's own `Settle`, so a host fails no waiting call itself; a host's call after its store has gone answers `EMBEDDED_CLOSED` too. `EMBEDDED_STORE_ENDED` names only an instance that ended under the core. The host frees the core only after that `Settle`. A failed
durable sync ends the store instance: that call answers `EMBEDDED_COMMIT_INDETERMINATE`, every
later call answers `EMBEDDED_STORE_ENDED`, and the core reopens the same path, on every host: it
stops the instance's replication client, opens a new instance at the path and keys it opened, and
gives it again what the host asked of the old one and has not withdrawn (the installed pack, its
jobs, its token providers, its replication options and its watches, each routed once the pack is
installed), so the host serves on with no step of its own and the reopened store decides whether
the commit landed. The restored watches publish on from the ended instance's commit sequence, and
a settlement it held waits for their publications, as any commit's does. A call that arrives
while the instance stops answers `EMBEDDED_STORE_ENDED`; a reopen that fails ends the core with
the `ended` effect. A panic inside a
store job ends it the same way, on every host: that call answers `EMBEDDED_INVARIANT` naming the
panic, and nothing waits on the dead job. The native artifacts unwind, so the Node addon's core
and the host library's core catch it at the job boundary (`EmbeddedStore::job`) and
serve on, and a panic in the replication client ends the client alone (`RemoteDriver::panicked`);
the browser module aborts, so the call traps and the worker's `WasmInstance` answers in its place,
never entering the module again, and its store is abandoned. A turn of the host's loop that
throws (the core's exchange, or the host reading or performing what it released) ends the core
under its host as a trap does, one end on every host (`Host.end`): every call waiting on it rejects
and every open watch answers the failure, `EMBEDDED_RUNTIME` unless it carries a code of its own,
and a watch opened after it answers at once; the client's local connection reads `failed`; a
worker's supervision abandons the store and fails its pages, which answer their own watches. A
store instance ends only by an event: a failed durable sync, a panic or trap, a host turn that
threw, or its owner's close. Elapsed time never ends one: a store slow by any amount is
waited for, and one that stops with no event hangs, as a page's own infinite loop would; a socket
silent for 60 s is closed and reconnected, as Convex's client does, a retry that changes no outcome.

Replication is a state machine its host advances (`crates/remote/src/driver`): the host hands it
inputs (its calls, its socket's frames and closes, the completions of what it asked, the network's
changes, the instant it asked to be woken at) and performs the effects it answers with, each completion naming the operation or socket
it answers, and one that answers nothing current is dropped and counted (`stale`). The driver
keeps no timer and waits on nothing but the store; every wait in it ends on a named input. A round
trip (a page request, a snapshot request, a push, an upload's reservation or binding, the identity
read) ends on the frame answering it: the session keeps every query and unanswered mutation
across connections and sends them again on each new one, as Convex's client does, so such a wait
always names a live request and nothing holds on a request the deployment no longer has. An upload's POST ends only on its answer, which outlives the driver that issued it, and a
driver's close settles once every POST it issued has answered. A connect
ends on its completion or the socket's close, a token on the provider's answer, and a wait after a
failure (a lost socket, a push the deployment failed untyped, a refused page or entry, a transfer
walk that failed) on the reconnect clock or the network coming up; a wait for the network, on its
coming up. A connect that fails before its socket opens is a lost socket, waiting as a close after
an open does, and a socket the core lets go of while it connects (the network going down, its
silence) is released by its host at once, never left to finish its handshake: a browser opens one
connection to a host at a time (RFC 6455, section 4.1), so a hung handshake would hold every later
connect behind it. For the same reason a page whose network hint is down as it starts its worker
says so with the deployment it names: the worker dials nothing early, as its module loads, and the
core holds its first start for the network, since a dial the network cannot carry would hold the
first connect once the network returns (WebKit keeps a handshake it was told to close about five
seconds). Exactly three clocks remain, each Convex's own, and the core keeps all three
(`crates/remote/src/driver/clock.rs`, whose `Cause` names them and admits no fourth): the reconnect
backoff, whose first wait follows how the last connection ended as `WebSocketManager.nextBackoff`
classifies it (100 ms after a close the client made, the first wait of a `serverDisconnectErrors`
prefix the deployment's close reason starts with, else 1 s), doubled for each failure in a row,
capped at 16 s, jittered by up to half either way from the core's entropy, running only while the
network is up, and whose failures start over once the session has synced past its last reconnect
(`hasSyncedPastLastReconnect`) and everything that failed since has succeeded; a socket's 60 s
silence, counted from its connect, its open and each frame the core takes, and only while the core
waits on it for a frame, so a frame backpressure holds in the core's queue never counts as silence;
and the store's next deadline, a scheduled job's own time, after which the core leases and hands out
one due job at a time, ending each on the host's `finished`, or a finished job's expiry, after which
the core deletes the expired jobs (`retention.md`, "Scheduled jobs"). The core does every clock's arithmetic and its idle step names
the earliest monotonic instant it must be woken at and why (`Step::Idle { wake }`); a host keeps one
timer, armed at that instant and replaced by each step, and hands the core the network's changes:
a browser page's change is what `navigator.onLine` reads as an `online` or `offline` event announces
it, never the event's name alone, since Chromium fires `online` at a document it is navigating away
from while its emulated network stays down, and the core would dial on it.
The reconnect clock outlives the replication client that armed it, and the core holds a start while
the network is down or that clock runs.

The core supervises replication itself (`crates/kernel/src/replication.rs`); a host only performs
its effects and shows what it reports. A host's `start` names the deployment, and is
answered once the core took it; `stop` is answered once the client has ended.
The core starts its client, reads the identity the deployment accepts, and pulls once attached, on
each local commit, on each reconnect and while a turn drains queued uploads. It starts the client
again after a failure once the reconnect clock lets it, after the store moved to another
partition, and under a `start` whose options differ, and holds every start while the store holds
an identity and no provider holds the session, so a session never signs a held identity out before
a client sets or clears its source. The last client that replicates leaving stops replication, as
a `stop` does. One failure ends replication, reported once by the `ended` effect: a deployment
this build cannot speak to (`EMBEDDED_PROTOCOL_MISMATCH`). It is decided once a connection: the socket closes and no reconnect
clock runs for it, and only an event connects again, the host's next `start` or its network coming
back up after it went down, each reading the identity once more. Until one is accepted, every
answer that waits on the deployment is that error ("Watches", Mismatch), and every write the device commits
stays in its outbox, unsent and counted in flight, until a session the deployment accepts carries
it, which for a deployment on another contract is the store opened by a build of that contract.
The error's `data` is the deployment's: `expected` names the contracts the deployment speaks and
`received` the ones the device offered; contract ids are digests, so neither says which side is
newer. A store that ended is not one: the core reopens it and starts replication again on the new
instance.

Inbound frames are bounded by the driver taking them. A host queues each frame its socket
received under the driver's number for the socket, and the driver takes the next only on the
credit it grants (`Effect::Receive`); the host is answered once the driver took the frame, or the
core let it go because no client reads it (the core's `taken` effect, or `cem_frame`, which a mobile
socket's own reader thread waits on), and a host that can hold its socket back reads the next frame only
then, so the frames the driver has not taken wait in the socket, whose TCP window slows the
deployment. The deployment computes a new transition only while fewer than two wait in its send
buffer (convex-backend `SYNC_MAX_SEND_TRANSITION_COUNT`), and the next covers everything since, so
a device that reads slowly receives fewer, coarser transitions and loses nothing; it closes a
socket that has answered nothing for 120 s (`CLIENT_TIMEOUT`), which the driver reconnects. The
browser has no inbound backpressure: only Chromium ships `WebSocketStream`, and one path rules out
a second beside the WHATWG `WebSocket` every engine has, so a browser device queues each frame as it
arrives, one copy of it, behind the deployment's two-transition bound, until every engine ships it.

Maintenance (folding the log, merging segments) is the engine's one state machine
(`lsm::Maintenance`), which keeps its debt (work commits paid for and not yet done) and extent (work
under way or called for) as counters, hands out at most one step at a time, and is counted, never
timed. A commit
does no fold or merge work: it accrues as debt the share of the work owed (the frozen log's fold
and the merges under way or called for, less the debt already accrued) that its bytes take of the
room left before its log reaches the backlog, recalculated at every commit as TigerBeetle paces
compaction (values remaining over beats remaining, `src/lsm/compaction.zig`), so the work owed is
accrued by the time the log reaches its backlog. The debt never passes the work owed, which counts
each fold's and merge's entries and the table its segment seals, and steps pay it. Steps run one at a time under
the engine's work lock, never the store's: a step slices its fold or merge holding that lock alone,
and takes the state lock commits take only to read what it slices, to write the log's zeros, and
to publish (a freeze of a log
past its backlog, or a finished segment named by a synced manifest, and the version readers pin),
LevelDB's and RocksDB's compaction discipline, so a commit or a wake waits on a publish at most and
a read on neither lock. A commit pays at once only as backpressure, while its log is past its
backlog and that log's fold is under way or the step that freezes it has not run: its share of that
fold (and of the merges the file bound holds it behind) against the room left before the logs an
open replays reach three backlogs, rounded down, so they stay within three backlogs. A payment that
fails leaves paying to the next step, which surfaces it. No commit or step folds a whole log or
runs a merge to its end: every job occupies a bounded step of work units (bytes read and written,
and each sync at its weight), at most one write of the segment it builds (`lsm::STEP`), and an
author waits behind at most one step. Maintenance is one kind of
the device core's unit (`crates/kernel`): each `Core::exchange` runs at most one step, the one the
last commits' wakes owe (`maintenance.due`), else the one an idle wake asks for, and answers `Busy`
when one ran, which its host continues on an event of its own (a message on its loop's channel,
`storage/loop.ts`), so the calls queued meanwhile run between steps. Every call the host makes asks
for that turn, so a commit's step (a run's finish commits inside the call) runs behind the
call that committed. The native host loop's thread (`crates/host`) checks its input queue before every
continuation and waits on that queue only once the core answers `Idle`. While a mutation holds
the gate the core runs neither replication inputs nor maintenance; the core runs a mutation from
its start to its finish inside one exchange, so the gate is released before the host sees the
call's answer, and the inputs that waited run in the same exchange behind it. No host paces maintenance by a timer. Only a log past
its backlog, or a close, calls for a fold: an idle wake runs work already under way or called for
and never creates any. A live log holding less than a step of zeros past its last frame calls for
more: the next step writes a step of them (one write, under the state lock, so no frame lands
among them, and no sync) as its work, its fold and merge taking what its budget leaves, and pays
no debt with them, so a commit's frame lands in bytes the log's file already holds and never
grows the file. Growing a file is a metadata transaction that APFS queues behind every other
process's sync on the volume: measured with another process syncing, a frame that grows its file
waits about 3 ms at the median and up to hundreds, one written into zeros the file holds about
10 µs. Zeros never parse as a frame, and an open cuts them with any tail that holds none. The log is synced only by a fence (`flush`, close, a FULL commit), and a
fence with nothing appended since the last sync syncs nothing, so one sync answers every fence of a
drained queue. Maintenance only orders its writes (the log before the manifest naming the next, a
segment before the manifest naming it, a manifest before the files it retires). A fold at the
file bound waits on the merges under way. A close finishes the merges under way, so no merge begun is
written again from its start once the store reopens. A fold is a merge whose newest source is the frozen
memtable: it takes in the newest segments the tier rule would merge it with, while its work stays
within what the store writes of each of its bytes anyway (once by the fold and once a level), so no
segment is written only to be merged at once and the commits filling the next log owe no more a
byte than the store's depth; a deeper run follows as a merge, which the logs an open replays do not
wait on. The tier rule weighs a segment by its entries' work and the bytes its deletions hide in the
segments older than it, found as its fold or merge writes it (a deletion, the entry the newest older
segment holding its key holds; a range deletion, the older blocks whose first key it covers, by
their block indexes), and a merge takes the newest run through the oldest segment that all newer
ones together reach half the weight of. So at rest every segment weighs more than twice all newer
ones together, the bytes they hide are under half the oldest's, and the segments hold at most twice
the work of the live entries (each key, value and nine bytes), however many were deleted; deletions
still in the logs are folded at the backlog like any commit. The engine sizes the file bound to the store's depth, four
segments and merge outputs per level, within what its files hold: every host's store is a pool of 48 files
(in the browser, OPFS sync access handles), reused rather than created and unlinked by each fold
and merge, two of them the file arenas (`Options::reserved`), which leaves the engine enough for a
store of ten levels, and WebKit refuses one past about 250. So at any depth the files stay within the
bound and the logs an open replays within three backlogs. A file's bytes lie outside the engine,
in the arenas ("Files", Store): the active one takes every append, and once its dead bytes (records
neither a descriptor nor an open stage holds) weigh as much as what those hold, it is sealed and
the other made active. Cleaning then copies each content the sealed arena still holds into the
active one, in the steps the same wakes hand out (a step's budget less the engine's work), names
the copy only where the descriptor still names the records it copied, then moves the records of
every stage still appending there, so no stage, however long it stays open, holds the arena back,
and once none is left truncates the
sealed arena behind one fence (the active arena synced, then the log), since a release or a copy
must be durable before the records it let go of are. So cleaning never copies more than it frees,
the arenas hold at most about twice their live bytes, and nothing is timed: a release, a discard
or a deduped publish is what calls for a look. A read pins the engine's version (the
live memtable up to its last commit, the frozen one and the segments), swapped whole by each
commit, fold and merge. It takes neither the state nor the work lock: the pin holds the version's
mutex only to clone its `Arc`, and a publish holds it only to swap the `Arc`, dropping the version
it replaced after letting go (`Engine::publish`); a block is found or admitted under the block
cache's mutex, which no IO is done under. The memtable has one writer and readers on any
thread (LevelDB's contract), and holds its values, about twice the backlog at most, so no read
touches the log; a segment a merge replaces is deleted once no pinned version reads it. Each appended byte is written about once
per level of the store; a merge orders its sources by a heap, a logarithm of them in comparisons per
entry, and reads each byte of them once, however many steps it spans; and it caches each block it writes over blocks reads were hitting, so a merge keeps the hot
set cached.

A power cut keeps each file's synced bytes plus any subset of its later writes. These hold for
every such cut after every file operation, reopened:

| Law       | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Fence     | A write is durable once `flush` or `close` returns, or once a migration's FULL cutover commit returns: a fence syncs the log (`F_FULLFSYNC` on Apple, which flushes the device cache, so everything written before it is durable). Maintenance syncs only to order its writes (`F_BARRIERFSYNC` on Apple): a power cut may lose its latest fold or merge, which the log or the segments before it still hold, never a commit a fence returned. A leader fence is not a durability point. |
| Atomicity | Every image holds a prefix of committed transactions, each whole, and accepts, fences, folds and merges later work.                                                                                                                                                                                                                                                                                                                                                                      |
| Order     | Maintenance orders its writes: a log before the manifest naming the next, a segment (synced as it is finished) before the manifest naming it, and a manifest before the files it retires are deleted.                                                                                                                                                                                                                                                                                    |
| Ownership | A fold or merge owns its output until a manifest names it: a step that fails, or a close or discard that abandons it, retires the output, unless the publish naming it may have landed (`Indeterminate`); an open deletes every segment and log its manifest does not name.                                                                                                                                                                                                              |
| Outbox    | A transaction's outbox frames are written before its commit reaches the log, and every fence syncs the outbox before the log, so every push the store holds durably the outbox holds; a compaction of the outbox overwrites its older file only once the current one is synced, or when no call is live (`storage/outbox.md`, Compact).                                                                                                                                                  |

A schema change migrates the store in the core, the same on every host
(`crates/kernel/src/setup.rs`): `install` reads the schema its pack holds and answers only once the
store stands on it. The preparation finds that schema active, or prepares a candidate generation;
the units then copy the active generation into it, run the queue policy (each identity's queued
mutations are cut at the first the schema refuses, by its tables' placement and its after-images
against the document validator with collaborative fields free to be absent, and what they depend on
with it; each cut push's call is settled in the outbox as it is cut, so it stays a rejected revision
and is never replayed), finalize, bind and hydrate it (a table the schema drops keeps none of its
rows), check every hydrated row against the document validator whole, and cut over in the FULL
commit the Fence law names. Each unit is one bounded store transaction, a core turn's unit behind
the maintenance its commits owe, and a crash resumes from the candidate the units left. Any failure
leaves the active generation in place, the candidate released; a row the schema refuses is
`EMBEDDED_STORAGE`, naming the generation, the table, the row and the remedy. The generations a
cutover replaced are deleted after `install` is answered, a unit at a time; a deletion that fails is
traced, and the next install's preparation names them again.

A browser leader's fence is visible to the origin's peers once written and need not survive a
power cut: only in-browser peers read it and a power cut ends every one of them, so its write
syncs nothing.

A page that freezes or hides terminates its store worker without a close, and loses no
acknowledged write: a commit returns only once its log frame is written through the OPFS sync
access handle, which sets the file's bytes (File System Standard, `write()`; Chromium's
`base::File::Write`, WebKit's `FileHandle::write` and Firefox's file stream write them to the
file, outside the worker), and `flush()` only makes written bytes survive a power cut. So a
terminated worker's acknowledged commits are in the file, as a crashed tab's are, and a mutation
posted to it and not answered settles indeterminate. A browsing context without OPFS opens no
store: the client is refused `EMBEDDED_UNSUPPORTED` naming OPFS and the check that failed. A worker
opens the store's files once the scope's store lock is granted, which WebKit can grant before an
ended worker has closed all of its access handles, and no event says when it has. So a page that
leaves (`pagehide`, `freeze`) or suspends tells its worker to `depart`: the worker closes every
access handle in that task, before its store lock is released, and ends itself. Only a worker that
never ran it (a crash, a killed tab, or a page torn down while its worker was still busy with an
earlier task) can still hold a file the next opens; such a file refuses the
open `EMBEDDED_STORAGE` (`StoreHeldError`), never a raw DOMException,
and the client opens again on the application's next call or watch, or the page's next `online`,
`pageshow`, `resume`, `focus` or visible `visibilitychange`, its watches resubscribed on the store it
opens. A call made while the store is held waits on that open and then runs, or is refused
`StoreHeldError` when the open met a held file again; a watch subscribed while the store is held
is refused nothing and reads as loading until an open answers it; nothing opens again on its own.

A Node or Bun client runs its store, the application's handlers and replication on a
`worker_threads` Worker it owns, and its main thread holds none of them: it posts each call and
watch to the worker, as a page does, and answers the worker's token requests, each by its id. The
worker ends only by the client's close, answered once the store closed, after which it exits on
its own; a worker that fails (`error`, `messageerror`, or an exit no close asked for) fails the
client `EMBEDDED_RUNTIME`, and every request it held settles at once, a mutation posted to it as
indeterminate.

Connection status is one cell the client holds: the local runtime's state and replication's,
each its own machine, beside the session's Convex facts. Replication's is derived once, by the
core, and reported by its `status` effect each time it moves; every host shows it as it is and
derives none of it. The client is a drop-in for Convex's `ConvexReactClient`, so what an
application reads of it is Convex's `ConnectionState`, through `connectionState` and
`subscribeToConnectionState` (and `useConvexConnectionState`), which tells each listener every
time one of its facts moves; the local and replication machines reach only the package's own
adapters (the devtools), since Convex's shape holds neither. It reads `starting` until the session first attaches, `online` while its
socket is open and the deployment accepted its identity, `offline` while the network is down or a
socket it attached with is lost, `error` while a pull diagnostic holds it, after a terminal
failure, and from the second failed attempt in a row (a client that could not start or read its
identity, or, while it reads its first identity, a connection that failed), and `closed` once
stopped. The effect also
carries Convex's own `ConnectionState` facts (`BaseConvexClient.connectionState`): whether the
socket is connected, whether it ever connected, the connections and the retries in a row, the
actions in flight, and the mutations in flight with the oldest request's wall time. A write the
device committed is a mutation in flight from its commit until the deployment settles it, applied
or refused, whether or not a session runs to carry it (its push queued, counted by the store), and
from then each request of the session's own (a push batch, a page, a snapshot, an upload) is one
until a transition reaches its commit, as Convex's is; a push not yet answered is not counted
again beside the writes it carries. The oldest request's time is the earlier of the first queued
push's queueing and the session's oldest request. So an application that waits for no request in
flight (`hasInflightRequests` false) waits for every write the device holds unsettled, and one
that reloads onto a new build then leaves none only on the device. The deployment's plain
queries, mutations and actions run on the same session, so its facts are the whole client's: one
socket, and its mutations and actions counted as Convex counts them, a hosted mutation waiting for
a session among them. As Convex's client does with `unsavedChangesWarning` (on unless `false`,
where the page has a `window`; `true` without one refuses `EMBEDDED_UNSUPPORTED`), the client asks
the browser to confirm leaving the page while a mutation is in flight as these facts count it, a
write the device holds unsettled included.
A device-only client (no `url`) reports nothing in flight: its writes never leave it. Replication `online` is `idle` only while nothing is
queued, in flight or owed: a merged record whose entries the feed has not brought back holds the
replica's next batch, so replication reads `queued` until they land
(`RemotePending.settlements`); a page request on the wire, a page's `ack` owed, a page to close
or re-run, queued or held by the lane's pass (a page restored at open whose entry no scope names
among them, so a host closed or reloaded on `idle` never leaves it held), and an `ack`, re-run or
push until the results reach its commit, after which the page's watch answers again
("Pages", Ack), read `queued` too (`RemotePending.scope`); and a local commit reads `queued` until a
turn reports. Each of these ends on its own event, so a store holding nothing, a fresh one signed
out and holding no query among them, reaches `idle` once its session attaches and its first pull's
turn reports. A `ready`
local state is a durable store on every host. Diagnostics are spans published to
`trace.subscribe` when they open and close; connection state is never derived from one. A listener
observes a committed transition and cannot change it by throwing.
