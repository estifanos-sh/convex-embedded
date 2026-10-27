# Scheduler

`ctx.scheduler` in a replicated mutation, and how long the device keeps a finished job.

## Any

A replicated mutation schedules any function Convex's would, hosted ones (`mutation`, `action`,
`internalMutation`, `internalAction`) included.

## Named

The pack names every hosted function by path and kind (`bundler/packer.ts`, `__script.describe`), so
the device refuses a path no function has, or a query, `EMBEDDED_INVALID_ARGUMENT`, committing nothing.

## Pending

The call answers at once with a device-minted id (`_scheduled_functions|…`), the job pending in
`_scheduled_functions` for `ctx.db.system` reads and never leased while it replicates
(`ScheduledJob::local`): the device runs no hosted code.

## Once

The record carries an ordinal per job (`schedules`) and the replay schedules in its own transaction
(`server/run.ts`, `server/push.ts`), `Allocations` matching ids to ordinals; a replay that throws or is
refused schedules nothing, and a resent, `acked` or `reclaimed` record never reruns, so each job is
scheduled once.

## Mapped

The settlement maps device ids to the deployment's (`schedule_remote_complete`), as inserts are
(storage/ids.md, Settled): the device job reads `success` once the deployment holds it, the
deployment's id names it on the device too, and a stored id is the device's on the device and the
deployment's there, localized as the row lands, and never swaps.

## Failed

A refused record's job reads `failed` with the refusal's code.

## Cancel

`ctx.scheduler.cancel` cancels the device's job, pending or settled; its record waits until the id is
mapped, and its replay cancels the deployment's job.

## Unreplicated

A device that does not replicate runs every job itself; a hosted one fails as an unregistered
function.

## Placement

A local function schedules only local ones, and a replicated one no local one:
`EMBEDDED_INVALID_ARGUMENT`.

## Retention

A finished job (succeeded, failed, canceled) stays as long as Convex keeps it
(`SCHEDULED_JOB_RETENTION`, one week from its `updated_time`), then is deleted with its id mapping;
after that the get answers `null` and the query omits it.

## Live

A pending or running job never expires.

## Deadline

Expiry is a deadline in the scheduled-job wake's queue: `Step::Idle { wake }` names the earlier of the
next run time and the earliest expiry.

## Queue

Each finished job is an entry of a queue by expiry (`SchedulesByExpiry`), written and deleted with it,
so the front is the earliest deadline and no scan reads finished jobs.

## Collect

A turn past the deadline, or a store opening past it, deletes expired jobs in commits of 100
(`SCHEDULED_JOB_GARBAGE_COLLECTION_BATCH_SIZE`) until none is left.

## Cost

A job costs O(log n), and the store holds the live jobs and those within the window (scale gate `job
churn`).
