import { EmbeddedUnsupportedError } from "../lib/error";
import { changeSpan, type Core } from "./core";
import type { RuntimeStorageWriter, ScheduleSurface, ScheduledJob } from "../storage/types";
import { getTimerTime } from "../lib/time";
import { checkObject, decode, encode, plain } from "./codec";
import { assertNoPendingCommitTs } from "./pending";
import { createId } from "./doc";
import type { FunctionReference } from "./functions";
import { fullStore, functionName, type RuntimeCalls, type ServiceStore } from "./service";
import type { Trace } from "./trace";

export interface SchedulerService {
  cancel(jobId: string): Promise<void>;
  runAfter(
    delayMs: number,
    ref: FunctionReference,
    args?: Record<string, unknown>,
  ): Promise<string>;
  runAt(
    timeMs: number | Date,
    ref: FunctionReference,
    args?: Record<string, unknown>,
  ): Promise<string>;
}

export interface SchedulerPump {
  wake(delayMs?: number): void;
  stop(): void;
}

type SchedulerStore = Pick<RuntimeStorageWriter, "clock"> & {
  readonly schedule?: Pick<ScheduleSurface, "write" | "cancel">;
};

export interface SchedulerHost {
  readonly store: SchedulerStore;
  readonly remoteEnabled: boolean;
  readonly trace: Trace;
}

export interface SchedulerOptions {
  wake?: SchedulerPump["wake"];
  pending?: Array<() => Promise<void>>;
  scheduled?: string[];
  pendingRows?: ScheduledJob[];
}

type SchedulerTimer = ReturnType<typeof setTimeout>;

const MAX_SCHEDULER_TIMER_MS = 2_147_483_647;
const SCHEDULER_RETRY_MS = 1_000;

const scheduleAnchors = new WeakMap<
  Pick<RuntimeStorageWriter, "clock">,
  { absolute: number; timer: number }
>();

function scheduleTime(store: Pick<RuntimeStorageWriter, "clock">): number {
  let anchor = scheduleAnchors.get(store);
  if (anchor === undefined) {
    anchor = { absolute: store.clock.read(), timer: getTimerTime() };
    scheduleAnchors.set(store, anchor);
  }
  return Math.trunc(anchor.absolute + (getTimerTime() - anchor.timer));
}

function scheduleArgs(args: Record<string, unknown>): Record<string, unknown> {
  const checked = checkObject(args);
  assertNoPendingCommitTs(checked, "scheduled function arguments");
  return checked;
}

export function createSchedulerService(
  host: SchedulerHost,
  calls: RuntimeCalls | undefined,
  options: SchedulerOptions = {},
): SchedulerService {
  const { store, trace } = host;
  const { pending, scheduled, pendingRows, wake = () => undefined } = options;
  const insert = async (
    delayOrTime: number,
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    absolute: boolean,
  ) => {
    const schedule = store.schedule;
    if (!schedule) {
      throw new Error("Convex embedded runtime storage backend does not support scheduler.");
    }
    if (!calls) {
      throw new Error("Convex embedded scheduler cannot run from this context.");
    }
    const now = scheduleTime(store);
    const kind = await calls.kind(ref);
    if (kind === "action" && !host.remoteEnabled) {
      throw new EmbeddedUnsupportedError(
        "Scheduled actions are unsupported without a remote action runtime.",
      );
    }
    const job: ScheduledJob = {
      jobId: createId("_scheduled_functions"),
      kind,
      name: functionName(ref),
      args: encode(scheduleArgs(args)),
      dueTime: Math.trunc(absolute ? delayOrTime : now + delayOrTime),
      state: "pending",
      createdTime: now,
      updatedTime: now,
    };
    scheduled?.push(job.jobId);
    const apply = async () => {
      await schedule.write(job);
      jobSpan(trace);
      wake(Math.max(0, job.dueTime - scheduleTime(store)));
    };
    if (pending && pendingRows) {
      pendingRows.push(job);
      pending.push(async () => {
        jobSpan(trace);
        wake(Math.max(0, job.dueTime - scheduleTime(store)));
      });
    } else if (pending) {
      pending.push(apply);
    } else {
      await apply();
    }
    return job.jobId;
  };
  return {
    runAfter: (delayMs: number, ref: FunctionReference, args?: Record<string, unknown>) =>
      insert(delayMs, ref, args, false),
    runAt: (timeMs: number | Date, ref: FunctionReference, args?: Record<string, unknown>) =>
      insert(timeMs instanceof Date ? timeMs.getTime() : timeMs, ref, args, true),
    cancel: async (jobId: string) => {
      const schedule = store.schedule;
      if (!schedule) {
        throw new Error("Convex embedded runtime storage backend does not support scheduler.");
      }
      const apply = async () => {
        const job = await schedule.cancel(jobId, scheduleTime(store));
        if (job) jobSpan(trace);
        wake(0);
      };
      if (pending) pending.push(apply);
      else await apply();
    },
  };
}

export function createSchedulerPump(core: Core, calls: RuntimeCalls): SchedulerPump {
  const { store, trace } = core;
  const surface = fullStore(store).schedule;
  if (!surface) return { stop: () => undefined, wake: () => undefined };
  let running = false;
  let dirty = false;
  let stopped = false;
  let timer: SchedulerTimer | undefined;
  let timerAt = Number.POSITIVE_INFINITY;

  const schedule = (delayMs: number): void => {
    if (stopped) return;
    const delay = clampSchedulerDelay(delayMs);
    const target = getTimerTime() + delay;
    if (timer !== undefined && timerAt <= target) return;
    if (timer !== undefined) clearTimeout(timer);
    timerAt = target;
    timer = setTimeout(() => {
      timer = undefined;
      timerAt = Number.POSITIVE_INFINITY;
      void pump();
    }, delay);
    timer.unref();
  };

  const pump = async (): Promise<void> => {
    if (running) {
      dirty = true;
      return;
    }
    running = true;
    try {
      do {
        dirty = false;
        await runScheduledDue(store, surface, calls, trace, () => stopped);
      } while (dirty && !stopped);
      if (stopped) return;
      const nextDelay = await nextSchedulerDelay(store, surface);
      if (nextDelay !== undefined) schedule(nextDelay);
    } catch {
      schedule(SCHEDULER_RETRY_MS);
    } finally {
      running = false;
      if (dirty) schedule(0);
    }
  };

  return {
    stop(): void {
      stopped = true;
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
      timerAt = Number.POSITIVE_INFINITY;
    },
    wake(delayMs = 0): void {
      if (running) {
        dirty = true;
        return;
      }
      schedule(delayMs);
    },
  };
}

async function runScheduledDue(
  store: RuntimeStorageWriter,
  schedule: NonNullable<ServiceStore["schedule"]>,
  calls: RuntimeCalls,
  trace: Trace,
  stopped: () => boolean,
): Promise<void> {
  for (;;) {
    if (stopped()) return;
    const job = await schedule.lease.write(scheduleTime(store));
    if (!job) break;
    jobSpan(trace);
    try {
      const args = plain(decode(job.args));
      if (args === undefined) throw new Error("scheduled job arguments must be an object");
      if (job.kind === "mutation") {
        await calls.mutation(job.name, args);
      } else if (calls.action) {
        await calls.action(job.name, args);
      } else {
        throw new Error("scheduled action runner is unavailable");
      }
      const completed = await schedule.complete(job.jobId, scheduleTime(store));
      if (completed) jobSpan(trace);
    } catch {
      const failed = await schedule.fail(job.jobId, scheduleTime(store));
      if (failed) jobSpan(trace);
    }
  }
}

async function nextSchedulerDelay(
  store: RuntimeStorageWriter,
  schedule: NonNullable<ServiceStore["schedule"]>,
): Promise<number | undefined> {
  const nextAt = await schedule.wake.read();
  return nextAt === undefined ? undefined : Math.max(0, nextAt - scheduleTime(store));
}

function jobSpan(trace: Trace): void {
  changeSpan(trace, "local", ["_scheduled_jobs"], { writes: 1 });
}

function clampSchedulerDelay(delayMs: number): number {
  if (!Number.isFinite(delayMs)) return MAX_SCHEDULER_TIMER_MS;
  return Math.max(0, Math.min(MAX_SCHEDULER_TIMER_MS, Math.ceil(delayMs)));
}
