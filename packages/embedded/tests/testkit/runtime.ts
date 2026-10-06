import { vi } from "vitest";

import {
  EmbeddedClient,
  type EmbeddedClientOptions,
  type EmbeddedRunner,
} from "../../src/runtime/client";
import { Worker, type WorkerPage } from "../../src/browser/runtime";
import type { Threads } from "../../src/browser/threads";
import { Opfs } from "../../src/browser/opfs";
import type { WorkerRemote } from "../../src/browser/remote";
import type { Recovery } from "../../src/browser/recovery";
import type { ConnectionFrame } from "../../src/runtime/connection";
import { Trace, type Span } from "../../src/runtime/trace";
import { FakeRunner, type RunnerDrawn } from "./fake/runner";
import { FakeStore, type StoreDrawn } from "./fake/store";

import { getTimerTime } from "../../src/lib/time";
import { Scratch } from "./scratch";

let counter = 0;

export function temporaryPath(prefix = "embedded-test"): string {
  return Scratch.path(`${prefix}.sqlite`);
}

/**
 * A client over a runner another owner built, opened the way the browser page opens its worker
 * runtime: construction starts the open, so the connection state is `starting` synchronously.
 */
export function prebuiltClient(
  runner: EmbeddedRunner,
  options: Omit<EmbeddedClientOptions, "runner"> = {},
): EmbeddedClient {
  const client = new EmbeddedClient({ ...options, runner });
  client.open().catch(() => undefined);
  return client;
}

export const HOSTED = { url: "https://hosted.example" } as const;

/** A runner that owns nothing but its trace and the connection frames a test hands the client. */
export class FrameRunner extends FakeRunner {
  private readonly listeners: Set<(frame: ConnectionFrame) => void>;

  constructor() {
    const listeners = new Set<(frame: ConnectionFrame) => void>();
    super({
      trace: new Trace("test"),
      connection: {
        subscribe: (listener) => {
          listeners.add(listener);
          return () => {
            listeners.delete(listener);
          };
        },
      },
    });
    this.listeners = listeners;
  }

  frame(frame: ConnectionFrame): void {
    for (const listener of this.listeners) listener(frame);
  }
}

/**
 * Polls `check` until it holds: returns anything but `false` without throwing, so it takes a
 * predicate or an assertion. There is no deadline: the test's timeout is the hang guard, so a
 * loaded machine makes the wait longer and never changes its verdict. Under fake timers each poll
 * advances the fake clock, as `vi.waitFor` does.
 */
export async function until(check: () => unknown): Promise<void> {
  for (;;) {
    try {
      if ((await check()) !== false) return;
    } catch {}
    if (vi.isFakeTimers()) await vi.advanceTimersByTimeAsync(1);
    else await new Promise((resolve) => setTimeout(resolve, 1));
  }
}

/**
 * Runs `act`, then waits until the watch work it started has finished: at least one watch
 * notification or rerun opened, and every one opened since has closed. A test that asserts a watch
 * did not emit waits on this instead of a sleep, which a loaded machine outlasts.
 */
export async function settled(trace: Trace, act: () => unknown): Promise<void> {
  const open = new Set<string>();
  let started = false;
  const stop = trace.subscribe((span) => {
    if (span.name !== "watch.notify" && span.name !== "watch.rerun") return;
    started = true;
    if (span.end === undefined) open.add(span.id);
    else open.delete(span.id);
  });
  try {
    await act();
    await until(() => started && open.size === 0);
  } finally {
    stop();
  }
}

export async function nextUpdate<T>(updates: T[], seen: number): Promise<T> {
  await until(() => updates.length > seen);
  const update = updates[seen];
  if (update === undefined) throw new Error(`update ${seen + 1} is missing`);
  return update;
}

export async function waitUntil<T>(
  read: () => Promise<T>,
  accept: (value: T) => boolean,
  label: string,
  timeoutMs = 20_000,
): Promise<T> {
  const deadline = getTimerTime() + timeoutMs;
  let value = await read();
  while (!accept(value) && getTimerTime() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 100));
    value = await read();
  }
  if (!accept(value)) throw new Error(`Timed out waiting for ${label}.`);
  return value;
}

/** The collaborators a worker double draws; the runner and store are fakes drawn the same way. */
export interface WorkerDrawn {
  opfs?: Opfs;
  page?: WorkerPage;
  pthreads?: Pick<Threads, "close">;
  /** What the WASM artifact wrote to stderr, read only beside `pthreads`. */
  stderr?: string;
  recovery?: Recovery;
  runner?: RunnerDrawn;
  store?: StoreDrawn;
  term?: Worker["term"];
}

/** A worker over drawn collaborators, its runner tracing into the worker trace as `open` wires it. */
export function withRemote(drawn: WorkerDrawn = {}, remote: Partial<WorkerRemote> = {}): Worker {
  let worker: Worker;
  const trace = new Trace("worker", {
    upstream: (span) => worker.page?.span(span),
    observed: () => worker.page?.observed() === true,
  });
  worker = new Worker(
    trace,
    drawn.page,
    drawn.opfs ?? new Opfs(),
    new FakeRunner({ ...drawn.runner, trace }),
    new FakeStore(drawn.store),
    drawn.pthreads === undefined
      ? undefined
      : { pthreads: drawn.pthreads, stderr: drawn.stderr ?? "" },
  );
  worker.recovery = drawn.recovery;
  worker.term = drawn.term;
  Object.assign(worker.remote, remote);
  return worker;
}

/** A closed `store.commit` span naming `tables`, as the worker trace publishes one. */
export function commitSpan(source: "local" | "remote", tables: string[]): Span {
  const at = getTimerTime();
  return {
    attributes: { source, tables },
    end: at,
    events: [],
    id: `test:${++counter}`,
    name: "store.commit",
    start: at,
  };
}

/** A page side that records what the worker sends it. */
export function workerPage(
  record: { frames?: ConnectionFrame[]; spans?: Span[] } = {},
): WorkerPage {
  return {
    frame: (frame) => void record.frames?.push(frame),
    observed: () => true,
    span: (span) => void record.spans?.push(span),
  };
}

/** Runs `run` with `reportError` collecting instead of throwing; returns what was reported. */
export async function reported(run: () => void | Promise<void>): Promise<unknown[]> {
  const errors: unknown[] = [];
  const previous = Object.getOwnPropertyDescriptor(globalThis, "reportError");
  Object.defineProperty(globalThis, "reportError", {
    configurable: true,
    value: (error: unknown) => errors.push(error),
    writable: true,
  });
  try {
    await run();
  } finally {
    if (previous === undefined) Reflect.deleteProperty(globalThis, "reportError");
    else Object.defineProperty(globalThis, "reportError", previous);
  }
  return errors;
}
