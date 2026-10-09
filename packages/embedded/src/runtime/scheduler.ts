import type { Value as ConvexValue } from "convex/values";

import { Value } from "./value";
import {
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  EmbeddedUnsupportedError,
  storeReopen,
} from "../lib/error";
import type { Core } from "./core";
import type { RuntimeStorageWriter, ScheduleSurface, ScheduledJob } from "../storage/types";
import { getTimerTime } from "../lib/time";
import type { Ids } from "./doc";
import type { Effects } from "./effects";
import type { FunctionReference } from "./functions";
import { fullStore, functionName, type RuntimeCalls, type ServiceStore } from "./service";
import type { Trace } from "./trace";

type SchedulerStore = Pick<RuntimeStorageWriter, "clock"> & {
  readonly schedule?: Pick<ScheduleSurface, "write" | "cancel">;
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
  /** A mutation's: its jobs and cancels wait for its outermost commit. */
  effects?: Effects;
  /** Whether that commit writes the jobs' rows, rather than writing them once it lands. */
  carried?: boolean;
}

const MAX_SCHEDULER_TIMER_MS = 2_147_483_647;
const NO_SCHEDULER = "Convex embedded runtime storage backend does not support scheduler.";

function scheduleArgs(args: Record<string, unknown>): Record<string, ConvexValue | undefined> {
  const checked = Value.object(args);
  Value.settled(checked, "scheduled function arguments");
  return checked;
}

/**
 * `ctx.scheduler`. Inside a mutation its jobs and cancels wait in `options.effects` for the
 * outermost commit, which carries the job rows when `options.carried` and a device-only
 * function's cancels.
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
    if (!schedule) throw new EmbeddedUnsupportedError(NO_SCHEDULER);
    const { effects, local } = this.options;
    if (effects && local) {
      effects.cancel({ jobId, nowMs: this.host.now() });
      effects.after(async () => {
        jobSpan(this.host.trace);
        this.options.wake?.(0);
      });
      return;
    }
    const apply = async () => {
      const job = await schedule.cancel(jobId, this.host.now(), local === true);
      if (job) jobSpan(this.host.trace);
      this.options.wake?.(0);
    };
    if (effects) effects.after(apply);
    else await apply();
  }

  private async insert(
    delayOrTime: number,
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    absolute: boolean,
  ): Promise<string> {
    const { host, calls } = this;
    const { effects, carried = false } = this.options;
    const schedule = host.store.schedule;
    if (!schedule) throw new EmbeddedUnsupportedError(NO_SCHEDULER);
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
    const armed = async () => {
      jobSpan(host.trace);
      this.options.wake?.(Math.max(0, job.dueTime - host.now()));
    };
    const write = async () => {
      await schedule.write(job);
      await armed();
    };
    if (effects) {
      effects.schedule(job, carried);
      effects.after(carried ? armed : write);
    } else {
      await write();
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
  private readonly surface: ServiceStore["schedule"];
  private readonly local: boolean;

  constructor(
    private readonly core: Core,
    private readonly calls: RuntimeCalls,
  ) {
    this.surface = fullStore(core.store).schedule;
    this.local = core.remoteEnabled;
  }

  wake(delayMs = 0): void {
    if (this.state === "run") {
      this.dirty = true;
      return;
    }
    this.schedule(delayMs);
  }

  stop(): void {
    this.state = "stopped";
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
    this.timerAt = Number.POSITIVE_INFINITY;
  }

  private schedule(delayMs: number): void {
    if (this.state === "stopped" || this.surface === undefined) return;
    const delay = clampSchedulerDelay(delayMs);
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
    if (schedule === undefined || this.state !== "idle") {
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

  private async due(schedule: NonNullable<ServiceStore["schedule"]>): Promise<void> {
    const { core, calls } = this;
    for (;;) {
      if (this.state !== "run") return;
      const job = await schedule.lease.write(core.now(), this.local);
      if (!job) break;
      jobSpan(core.trace);
      try {
        const args = Value.plain(job.args);
        if (args === undefined)
          throw new EmbeddedInvariantError("scheduled job arguments must be an object");
        if (job.kind === "mutation") {
          // The run's own commit completes the job, so a crash leaves it unrun or complete.
          await calls.mutation(job.name, args, job.jobId);
        } else {
          // An action commits nothing of its own; a crash before it completes fails it on the
          // next lease, so it runs at most once.
          await calls.action(job.name, args);
          await schedule.complete(job.jobId, core.now());
        }
        jobSpan(core.trace);
      } catch {
        const failed = await schedule.fail(job.jobId, core.now());
        if (failed) jobSpan(core.trace);
      }
    }
  }
}

function jobSpan(trace: Trace): void {
  trace.change("local", ["_scheduled_jobs"], { writes: 1 });
}

function clampSchedulerDelay(delayMs: number): number {
  if (!Number.isFinite(delayMs)) return MAX_SCHEDULER_TIMER_MS;
  return Math.max(0, Math.min(MAX_SCHEDULER_TIMER_MS, Math.ceil(delayMs)));
}
