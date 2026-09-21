import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  EmbeddedClient,
  type EmbeddedClientOptions,
  type EmbeddedRuntimeStart,
} from "../../src/runtime/client";
import { Worker } from "../../src/browser/runtime";
import type { PthreadRegistry } from "../../src/browser/artifact";
import { Debug } from "../../src/browser/debug";
import { OpfsDirectory } from "../../src/browser/opfs";
import { Page, type WorkerPage } from "../../src/browser/page";
import type { WorkerRemote } from "../../src/browser/remote";
import type { StoreRecovery } from "../../src/browser/recovery";
import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Runner } from "../../src/runtime/runner";
import { Trace, type Span } from "../../src/runtime/trace";
import type { RemoteSurface, RemoteTick } from "../../src/storage/types";
import {
  opfs as fakeOpfs,
  pthreads as fakePthreads,
  runner as fakeRunner,
  store as fakeStore,
  type Sketch,
} from "./fake";

import { getTimerTime } from "../../src/lib/time";

let counter = 0;

export function uniqueName(prefix: string): string {
  counter += 1;
  return `${prefix}_${getTimerTime()}_${counter}`;
}

export function temporaryPath(prefix = "embedded-test"): string {
  return join(tmpdir(), `${uniqueName(prefix)}.sqlite`);
}

/**
 * A client over a runner another owner built, opened the way the browser page opens its worker
 * runtime: construction starts the open, so the connection state is `starting` synchronously.
 */
export function prebuiltClient(
  start: EmbeddedRuntimeStart | Promise<EmbeddedRuntimeStart>,
  options: Omit<EmbeddedClientOptions, "start"> = {},
): EmbeddedClient {
  const client = new EmbeddedClient({ ...options, start: async () => await start });
  client.open().catch(() => undefined);
  return client;
}

export const HOSTED = { url: "https://hosted.example" } as const;

/** A runner that owns nothing but the trace and the connection frames a client applies. */
export function createFrameRunner(): {
  runner: Runner;
  frame: (frame: ConnectionFrame) => void;
  trace: Trace;
} {
  const listeners = new Set<(frame: ConnectionFrame) => void>();
  const trace = new Trace("test");
  const runner = {
    local: { configured: false },
    identity: { read: async () => undefined, write: async () => undefined },
    invalidate: () => undefined,
    remote: { identity: { read: async () => undefined } },
    rerun: () => undefined,
    trace,
    changes: { subscribe: () => () => undefined },
    connection: {
      subscribe: (listener: (frame: ConnectionFrame) => void) => {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
    },
  } as unknown as Runner;
  return {
    runner,
    trace,
    frame: (frame) => {
      for (const listener of listeners) listener(frame);
    },
  };
}

/** A remote surface whose pulls return the ticks queued on it, empty when none is queued. */
export function fakeRemote(ticks: RemoteTick[] = []): RemoteSurface {
  return {
    start: async () => undefined,
    close: async () => undefined,
    pull: async () => ticks.shift() ?? emptyRemoteTick(),
    identity: async () => ({ identity: null, contractId: "test" }),
    doc: { push: async () => ({ state: "settled", tick: emptyRemoteTick() }) },
    scope: { write: async () => undefined },
  };
}

export function emptyRemoteTick(): RemoteTick {
  return {
    changedResults: [],
    changedTables: [],
    pullAttempted: 0,
    pullChangesApplied: 0,
    pullDiagnostics: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushFailed: 0,
    pushRebases: 0,
    pushed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: [],
    settlements: [],
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
    storeWaitMs: 0,
    turnMs: 0,
    pushHostedMsMax: 0,
    receiveMs: 0,
    settleMs: 0,
    dispatchMs: 0,
    planMs: 0,
    pageWriteMs: 0,
    hostedWaitMs: 0,
  };
}

export async function nextUpdate<T>(updates: T[], seen: number): Promise<T> {
  const started = getTimerTime();
  while (updates.length <= seen) {
    if (getTimerTime() - started > 1_000) {
      throw new Error(`timed out waiting for update ${seen + 1}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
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

/** The members a worker double draws; the runner and store are sketched loosely, like a fake. */
export interface WorkerSketch {
  opfs?: Sketch<OpfsDirectory>;
  page?: WorkerPage;
  pthreads?: Sketch<PthreadRegistry>;
  recovery?: StoreRecovery;
  runner?: object;
  store?: object;
  term?: Worker["term"];
}

/** A worker over sketched collaborators, its runner tracing into the worker trace as `open` wires it. */
export function withRemote(sketch: WorkerSketch = {}, remote: Partial<WorkerRemote> = {}): Worker {
  const page = new Page(sketch.page);
  const trace = new Trace("worker", page);
  const worker = new Worker(
    trace,
    page,
    new Debug(),
    sketch.opfs === undefined ? new OpfsDirectory() : fakeOpfs(sketch.opfs),
    fakeRunner({ ...sketch.runner, trace }),
    fakeStore({ ...sketch.store }),
    sketch.pthreads === undefined ? undefined : fakePthreads(sketch.pthreads),
  );
  worker.recovery = sketch.recovery;
  worker.term = sketch.term;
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
  record: { frames?: ConnectionFrame[]; spans?: Span[]; settled?: boolean[] } = {},
): WorkerPage {
  return {
    frame: (frame) => void record.frames?.push(frame),
    observed: () => true,
    settled: (rejected) => void record.settled?.push(rejected),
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
