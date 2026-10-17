import type { StoreBinding } from "../storage/binding";
import type { Value as ConvexValue } from "convex/values";

import { Value } from "./value";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError, storeReopen } from "../lib/error";
import type { Core } from "./core";
import type { ScheduleSurface, ScheduledJob } from "../storage/types";
import { getTimerTime } from "../lib/time";
import type { Ids } from "./doc";
import type { Effects } from "./effects";
import type { Meter } from "./meter";
import type { FunctionReference } from "./functions";
import { functionName, type RuntimeCalls } from "./service";
import type { Trace } from "./trace";

type SchedulerStore = Pick<StoreBinding, "clock"> & {
  readonly schedule: Pick<ScheduleSurface, "write" | "cancel">;
};

export interface SchedulerHost {
  readonly ids: Ids;
  readonly store: SchedulerStore;
  readonly trace: Trace;
  now(): number;
}

interface SchedulerOptions {
  /** A device-only function's scheduler, which schedules and cancels only device-only jobs. */
  local?: boolean;
  wake?: (delayMs: number) => void;
  /** A mutation's: its jobs and cancels ride its outermost commit. */
  effects?: Effects;
  /** A mutation's transaction meter, which bounds what it schedules. */
  meter?: Meter;
  /**
   * An action's: runs a write in the store queue only while the store stands in the partition
   * the action began in.
   */
  fenced?: <T>(work: () => Promise<T>) => Promise<T>;
}

const MAX_SCHEDULER_TIMER_MS = 2_147_483_647;

function scheduleArgs(args: Record<string, unknown>): Record<string, ConvexValue | undefined> {
  const checked = Value.object(args, 1);
  Value.settled(checked, "scheduled function arguments");
  return checked;
}

/**
 * `ctx.scheduler`. Inside a mutation its jobs and cancels wait in `options.effects` for the
 * outermost commit, which writes them with the mutation's rows.
 */
export class Scheduler {
  constructor(
    private readonly host: SchedulerHost,
    private readonly calls: Pick<RuntimeCalls, "kind">,
    private readonly options: SchedulerOptions = {},
  ) {}

  runAfter(
    delayMs: number,
    ref: FunctionReference,
    args?: Record<string, unknown>,
  ): Promise<string> {
    if (typeof delayMs !== "number")
      return Promise.reject(new EmbeddedInvalidArgumentError("`delayMs` must be a number"));
    if (!Number.isFinite(delayMs)) {
      return Promise.reject(new EmbeddedInvalidArgumentError("`delayMs` must be a finite number"));
    }
    if (delayMs < 0)
      return Promise.reject(new EmbeddedInvalidArgumentError("`delayMs` must be non-negative"));
    return this.insert(delayMs, ref, args, false);
  }

  runAt(
    timeMs: number | Date,
    ref: FunctionReference,
    args?: Record<string, unknown>,
  ): Promise<string> {
    const at = timeMs instanceof Date ? timeMs.getTime() : timeMs;
    if (typeof at !== "number" || !Number.isFinite(at)) {
      return Promise.reject(
        new EmbeddedInvalidArgumentError("The invoke time must be a Date or a finite timestamp"),
      );
    }
    return this.insert(at, ref, args, true);
  }

  async cancel(jobId: string): Promise<void> {
    const schedule = this.host.store.schedule;
    const { effects, local } = this.options;
    if (effects) {
      effects.cancel({ jobId, nowMs: this.host.now() });
      effects.after(() => {
        jobSpan(this.host.trace);
        this.options.wake?.(0);
      });
      return;
    }
    const cancel = () => schedule.cancel(jobId, this.host.now(), local === true);
    const job = await (this.options.fenced?.(cancel) ?? cancel());
    if (job) jobSpan(this.host.trace);
    this.options.wake?.(0);
  }

  private async insert(
    delayOrTime: number,
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    absolute: boolean,
  ): Promise<string> {
    const { host, calls } = this;
    const { effects } = this.options;
    const schedule = host.store.schedule;
    const now = host.now();
    const kind = await calls.kind(ref);
    const job: ScheduledJob = {
      jobId: host.ids.fresh("_scheduled_functions"),
      kind,
      name: functionName(ref),
      args: scheduleArgs(args),
      dueTime: Math.trunc(absolute ? delayOrTime : now + delayOrTime),
      state: "pending",
      createdTime: now,
      updatedTime: now,
    };
    const armed = () => {
      jobSpan(host.trace);
      this.options.wake?.(Math.max(0, job.dueTime - host.now()));
    };
    if (effects) {
      this.options.meter?.schedule(job.args);
      effects.schedule(job);
      effects.after(armed);
    } else {
      const write = () => schedule.write(job);
      await (this.options.fenced?.(write) ?? write());
      armed();
    }
    return job.jobId;
  }
}

/**
 * Runs due jobs from the store's schedule; `idle` waits for the next due time, `run` drains. A
 * replicating device runs only the jobs of its device-only functions: every other job is the
 * deployment's, which runs it from the replay that scheduled it.
 */
export class Pump {
  state: "idle" | "run" | "stopped" = "idle";
  private dirty = false;
  private timer: (ReturnType<typeof setTimeout> & { unref?(): void }) | undefined;
  private timerAt = Number.POSITIVE_INFINITY;
  private readonly surface: StoreBinding["schedule"];
  private readonly local: boolean;

  constructor(
    private readonly core: Core,
    private readonly calls: RuntimeCalls,
  ) {
    this.surface = core.store.schedule;
    this.local = core.remoteEnabled;
  }

  wake(delayMs = 0): void {
    if (this.state === "run") {
      this.dirty = true;
      return;
    }
    this.schedule(delayMs);
  }

  /**
   * The store entered a partition: the timer set from the one it left is cancelled, and the next
   * drain leases from, and sets the timer by, the partition entered.
   */
  rescope(): void {
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
    this.timerAt = Number.POSITIVE_INFINITY;
    this.wake(0);
  }

  stop(): void {
    this.state = "stopped";
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
    this.timerAt = Number.POSITIVE_INFINITY;
  }

  // A job due now runs on the event that made it due (its write, a cancel, a drain that left
  // work); only a job due later waits for its own time, as Convex's scheduler runs a job at its
  // `scheduledTime`.
  private schedule(delayMs: number): void {
    if (this.state === "stopped") return;
    const delay = clampSchedulerDelay(delayMs);
    if (delay === 0) {
      void this.drain();
      return;
    }
    const target = getTimerTime() + delay;
    if (this.timer !== undefined && this.timerAt <= target) return;
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timerAt = target;
    this.timer = setTimeout(() => {
      this.timer = undefined;
      this.timerAt = Number.POSITIVE_INFINITY;
      void this.drain();
    }, delay);
    this.timer.unref?.();
  }

  private async drain(): Promise<void> {
    const schedule = this.surface;
    if (this.state !== "idle") {
      this.dirty = true;
      return;
    }
    this.state = "run";
    try {
      do {
        this.dirty = false;
        await this.due(schedule);
      } while (this.dirty && this.state === "run");
      if (this.state !== "run") return;
      const nextAt = await schedule.wake.read(this.local);
      if (nextAt !== undefined) this.schedule(Math.max(0, nextAt - this.core.now()));
    } catch (error) {
      // A failed read of the schedule waits for the next wake, which a written job or the store's
      // next open brings; an ended store has none.
      const { trace } = this.core;
      trace.close(trace.open("scheduler.drain", {}), error);
      if (storeReopen(error)) this.stop();
    } finally {
      if (this.state === "run") this.state = "idle";
      if (this.dirty) this.schedule(0);
    }
  }

  private async due(schedule: StoreBinding["schedule"]): Promise<void> {
    const { core, calls } = this;
    for (;;) {
      if (this.state !== "run") return;
      // A job belongs to the identity partition it is leased in: its run, completion and failure
      // are fenced to that partition, and a move away ends the drain as a crash would, leaving
      // the job to its partition's next lease.
      const { job, partition } = await core.queue(async () => ({
        job: await schedule.lease.write(core.now(), this.local),
        partition: core.partition,
      }));
      if (!job) break;
      const fenced = <T>(work: () => Promise<T>): Promise<{ value: T } | undefined> =>
        core.queue(async () =>
          core.partition === partition ? { value: await work() } : undefined,
        );
      jobSpan(core.trace);
      try {
        const args = Value.plain(job.args);
        if (args === undefined)
          throw new EmbeddedInvariantError("scheduled job arguments must be an object");
        if (job.kind === "mutation") {
          // The run's own commit completes the job, so a crash leaves it unrun or complete.
          await calls.mutation(job.name, args, job.jobId, partition);
        } else {
          // An action commits nothing of its own; a crash before it completes fails it on the
          // next lease, so it runs at most once.
          await calls.action(job.name, args, partition, job.jobId);
          if ((await fenced(() => schedule.complete(job.jobId, core.now()))) === undefined) return;
        }
        jobSpan(core.trace);
      } catch (error) {
        if (core.partition !== partition) return;
        const failed = await fenced(() => schedule.fail(job.jobId, core.now(), uncaught(error)));
        if (failed === undefined) return;
        if (failed.value) jobSpan(core.trace);
      }
    }
  }
}

/** A job's failure as convex-backend's `JsError` spells an uncaught one (`common/src/errors.rs`). */
function uncaught(error: unknown): string {
  return `Uncaught ${error instanceof Error ? `${error.name}: ${error.message}` : String(error)}`;
}

function jobSpan(trace: Trace): void {
  trace.change("local", ["_scheduled_jobs"], { writes: 1 });
}

function clampSchedulerDelay(delayMs: number): number {
  if (!Number.isFinite(delayMs)) return MAX_SCHEDULER_TIMER_MS;
  return Math.max(0, Math.min(MAX_SCHEDULER_TIMER_MS, Math.ceil(delayMs)));
}
