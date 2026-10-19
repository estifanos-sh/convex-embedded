import type { Value as ConvexValue } from "convex/values";

import { Value } from "./value";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";
import type { Core } from "./core";
import type { JobOutcome } from "../storage/call";
import type { JobHandler, ScheduleSurface, ScheduledJob } from "../storage/types";
import type { Ids } from "./doc";
import type { Effects } from "./effects";
import type { Meter } from "./meter";
import type { FunctionReference } from "./functions";
import { functionName, type RuntimeCalls } from "./service";
import type { Trace } from "./trace";

interface SchedulerStore {
  readonly schedule: Pick<ScheduleSurface, "write" | "cancel" | "changed">;
}

export interface SchedulerHost {
  readonly ids: Ids;
  readonly store: SchedulerStore;
  readonly trace: Trace;
  now(): number;
}

interface SchedulerOptions {
  /** A device-only function's scheduler, which schedules and cancels only device-only jobs. */
  local?: boolean;
  /** A mutation's: its jobs and cancels ride its outermost commit. */
  effects?: Effects;
  /** A mutation's transaction meter, which bounds what it schedules. */
  meter?: Meter;
  /**
   * An action's: runs a write only while the store stands in the partition
   * the action began in.
   */
  fenced?: <T>(work: () => Promise<T>) => Promise<T>;
}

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
        schedule.changed();
      });
      return;
    }
    const cancel = () => schedule.cancel(jobId, local === true);
    const canceled = await (this.options.fenced?.(cancel) ?? cancel());
    if (canceled) jobSpan(this.host.trace);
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
    if (effects) {
      this.options.meter?.schedule(job.args);
      effects.schedule(job);
      effects.after(() => {
        jobSpan(host.trace);
        schedule.changed();
      });
    } else {
      const write = () => schedule.write(job);
      await (this.options.fenced?.(write) ?? write());
      jobSpan(host.trace);
    }
    return job.jobId;
  }
}

/**
 * Runs the jobs the core leases (`crates/device/src/schedule.rs`), one at a time, each fenced to
 * the partition it was leased in. A replicating device runs only the jobs of its device-only
 * functions: every other job is the deployment's, which runs it from the replay that scheduled it.
 */
export class Jobs implements JobHandler {
  private stopped = false;

  constructor(
    private readonly core: Core,
    private readonly calls: RuntimeCalls,
  ) {
    core.store.schedule.run(this, core.remoteEnabled);
  }

  run(job: ScheduledJob, partition: string): void {
    if (!this.stopped) void this.execute(job, partition);
  }

  stop(): void {
    this.stopped = true;
  }

  private async execute(job: ScheduledJob, partition: string): Promise<void> {
    const { core, calls } = this;
    jobSpan(core.trace);
    let outcome: JobOutcome;
    try {
      const args = Value.plain(job.args);
      if (args === undefined)
        throw new EmbeddedInvariantError("scheduled job arguments must be an object");
      if (job.kind === "mutation") {
        // The run's own commit completes the job, so a crash leaves it unrun or complete.
        await calls.mutation(job.name, args, job.jobId, partition);
        outcome = { kind: "committed" };
      } else {
        // An action commits nothing of its own; a crash before it completes fails it on the next
        // lease, so it runs at most once.
        await calls.action(job.name, args, partition, job.jobId);
        outcome = { kind: "completed" };
      }
    } catch (error) {
      outcome = { kind: "failed", error: uncaught(error) };
    }
    core.store.schedule.finish(job.jobId, outcome);
    jobSpan(core.trace);
  }
}

/** A job's failure as convex-backend's `JsError` spells an uncaught one (`common/src/errors.rs`). */
function uncaught(error: unknown): string {
  return `Uncaught ${error instanceof Error ? `${error.name}: ${error.message}` : String(error)}`;
}

function jobSpan(trace: Trace): void {
  trace.change("local", ["_scheduled_jobs"], { writes: 1 });
}
