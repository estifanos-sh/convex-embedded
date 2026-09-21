import { describe, expect, test, vi } from "vitest";

import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import { WorkerRunner, type WorkerRunnerInit } from "../../src/browser/proxy";
import type { EmbeddedWorker, RuntimeIdentity, WorkerRequest } from "../../src/browser/protocol";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { commitSpan, reported } from "../testkit/runtime";
import { locks as pageLocks } from "../testkit/browser/locks";
import type { Signal } from "../../src/lib/signal";

interface FakeWorker extends EmbeddedWorker {
  emit(type: "error" | "message" | "messageerror", event: unknown): void;
  requests: WorkerRequest[];
  terminated: boolean;
}

function fakeWorker(): FakeWorker {
  const listeners = new Map<string, Set<(event: unknown) => void>>();
  return {
    requests: [],
    terminated: false,
    addEventListener(type: string, callback: (event: unknown) => void) {
      const set = listeners.get(type) ?? new Set();
      set.add(callback);
      listeners.set(type, set);
    },
    removeEventListener(type: string, callback: (event: unknown) => void) {
      listeners.get(type)?.delete(callback);
    },
    postMessage(message) {
      this.requests.push(message);
    },
    start() {},
    terminate() {
      this.terminated = true;
    },
    close() {},
    emit(type, event) {
      for (const callback of listeners.get(type) ?? []) callback(event);
    },
  } as FakeWorker;
}

const identity: RuntimeIdentity = {
  moduleGraphHash: "modules",
  packageVersion: "0.0.0",
  contractId: CURRENT_WIRE_CONTRACT_ID,
  schemaHash: "schema",
  storageId: "proxy",
  storageBindingId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
};

/** A runner over `worker` whose page holds the storage lock while the generation lives. */
function runnerOver(
  worker: EmbeddedWorker,
  init: Partial<WorkerRunnerInit> = {},
): { held: () => boolean; runner: WorkerRunner } {
  let held = false;
  const locks = pageLocks({
    request: async <T>(
      _name: string,
      _options: { ifAvailable: true } | { signal: AbortSignal },
      callback: (lock: object | null) => T | Promise<T>,
    ) => {
      held = true;
      try {
        return await callback({});
      } finally {
        held = false;
      }
    },
  });
  const runner = new WorkerRunner(
    () => worker,
    { identity, storagePath: "test.db", ...init },
    undefined,
    locks,
    {},
  );
  return { held: () => held, runner };
}

describe("worker runner death surfacing", () => {
  test("uses one local runner address without forwarding it to remote startup", async () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker, { remote: { url: "https://fixture.convex.cloud" } });

    await settled();
    const request = worker.requests[0];
    expect(request?.runnerId).toMatch(/^runner:/);
    expect(request).not.toHaveProperty("clientId");
    expect(request?.op === "init" ? request.remote : undefined).not.toHaveProperty("clientId");
    runner.terminate();
  });

  test("a settled frame refreshes every field handle once, refusals first", async () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker);
    const order: string[] = [];
    const { settlements } = runner as unknown as { settlements: Signal<boolean> };
    settlements.subscribe((rejected) => {
      order.push(rejected ? "field-rejected" : "field-applied");
    });
    settlements.subscribe(() => {
      throw new Error("field listener failed");
    });
    settlements.subscribe(() => order.push("field-after-error"));

    const errors = await reported(() => {
      worker.emit("message", { data: { op: "settled", rejected: false } });
      worker.emit("message", { data: { op: "settled", rejected: true } });
    });

    expect(order).toEqual([
      "field-applied",
      "field-after-error",
      "field-rejected",
      "field-after-error",
    ]);
    expect(errors).toHaveLength(2);
    runner.terminate();
  });

  test("publishes forwarded spans into the page trace and tells the worker when anyone listens", async () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker);
    await settled();
    worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
    await runner.initialized();
    const spans: Span[] = [];
    const span = commitSpan("remote", ["documents"]);

    worker.emit("message", { data: { op: "span", span } });
    const stop = runner.trace.subscribe((received) => spans.push(received));
    await Promise.resolve();
    worker.emit("message", { data: { op: "span", span } });
    stop();
    await Promise.resolve();

    expect(spans).toEqual([span]);
    expect(worker.requests.filter((request) => request.op === "observe")).toEqual([
      expect.objectContaining({ op: "observe", spans: true }),
      expect.objectContaining({ op: "observe", spans: false }),
    ]);
    runner.terminate();
  });

  test("delivers connection frames", () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker);
    const frames: ConnectionFrame[] = [];
    runner.connection.subscribe((frame) => frames.push(frame));

    worker.emit("message", {
      data: {
        frame: {
          fence: { generation: 1, incarnation: "leader", leader: "3", sequence: 2 },
          replication: { status: "online", sync: "idle" },
        },
        op: "connection",
      },
    });

    expect(frames).toEqual([
      {
        fence: { generation: 1, incarnation: "leader", leader: "3", sequence: 2 },
        replication: { status: "online", sync: "idle" },
      },
    ]);
    runner.terminate();
  });

  test("releases the page's storage lock whenever the runner is disposed", async () => {
    const worker = fakeWorker();
    const { held, runner } = runnerOver(worker);
    await settled();
    expect(held()).toBe(true);

    runner.terminate();
    runner.terminate();
    await settled();

    expect(held()).toBe(false);
  });

  test("a terminal store event disposes the runner and releases page ownership", async () => {
    const worker = fakeWorker();
    const { held, runner } = runnerOver(worker);
    await settled();

    worker.emit("message", {
      data: {
        error: { message: "store instance is terminal", name: "StoreTerminalError" },
        op: "terminal",
      },
    });
    await settled();

    expect(worker.terminated).toBe(true);
    expect(held()).toBe(false);
    await expect(runner.initialized()).rejects.toMatchObject({
      message: "store instance is terminal",
      name: "StoreTerminalError",
    });
  });

  test("terminates synchronously during page teardown", async () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker);
    const initialized = runner.initialized();

    runner.terminate();

    expect(worker.terminated).toBe(true);
    await expect(initialized).rejects.toThrow("terminated during page teardown");
  });

  test("uses the dedicated initialization timeout instead of the ordinary request timeout", async () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker, { initTimeoutMs: 40, requestTimeoutMs: 5 });

    await new Promise((resolve) => setTimeout(resolve, 15));
    expect(worker.terminated).toBe(false);
    await expect(runner.initialized()).rejects.toThrow('request "init" timed out after 40ms');
    expect(worker.terminated).toBe(true);
  });

  test("treats initialization timeout as a no-progress watchdog", async () => {
    vi.useFakeTimers();
    try {
      const worker = fakeWorker();
      const { runner } = runnerOver(worker, { initTimeoutMs: 15_000 });
      const initialized = runner.initialized();

      await vi.advanceTimersByTimeAsync(14_900);
      worker.emit("message", {
        data: { frame: { local: { status: "starting" } }, op: "connection" },
      });
      await vi.advanceTimersByTimeAsync(14_900);
      expect(worker.terminated).toBe(false);

      worker.emit("message", {
        data: { frame: { replication: { status: "starting" } }, op: "connection" },
      });
      await vi.advanceTimersByTimeAsync(100);

      await expect(initialized).rejects.toThrow(
        'request "init" timed out after 15000ms without progress',
      );
      expect(worker.terminated).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  test("does not refresh ordinary request timeouts from runtime progress", async () => {
    vi.useFakeTimers();
    try {
      const worker = fakeWorker();
      const { runner } = runnerOver(worker, { initTimeoutMs: 1_000, requestTimeoutMs: 50 });
      await vi.advanceTimersByTimeAsync(0);
      expect(worker.requests).toHaveLength(1);
      worker.emit("message", {
        data: { id: worker.requests[0]?.id, op: "result" },
      });
      await runner.initialized();

      const read = runner.identity.read();
      const rejected = expect(read).rejects.toThrow(
        'request "identity.read" timed out after 50ms.',
      );
      await vi.advanceTimersByTimeAsync(0);
      expect(worker.requests).toHaveLength(2);
      await vi.advanceTimersByTimeAsync(49);
      worker.emit("message", {
        data: { frame: { local: { status: "starting" } }, op: "connection" },
      });
      await vi.advanceTimersByTimeAsync(1);

      await rejected;
      expect(worker.terminated).toBe(false);
      runner.terminate();
    } finally {
      vi.useRealTimers();
    }
  });

  test("reports a failed local runtime when the worker errors", () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker);
    const frames: ConnectionFrame[] = [];
    runner.connection.subscribe((frame) => frames.push(frame));

    worker.emit("error", {
      colno: 7,
      filename: "browser-worker-abc123.mjs",
      lineno: 42,
      message: "RuntimeError: unreachable executed",
      type: "error",
    });

    expect(frames).toEqual([
      {
        local: {
          error: {
            code: "EMBEDDED_RUNTIME",
            message: "RuntimeError: unreachable executed (browser-worker-abc123.mjs:42:7)",
          },
          status: "failed",
        },
      },
    ]);
    expect(worker.terminated).toBe(true);
  });

  test("reports a failed local runtime once when the worker posts a messageerror", () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker);
    const frames: ConnectionFrame[] = [];
    runner.connection.subscribe((frame) => frames.push(frame));

    worker.emit("messageerror", { type: "messageerror" });
    worker.emit("messageerror", { type: "messageerror" });

    expect(frames).toEqual([
      expect.objectContaining({ local: expect.objectContaining({ status: "failed" }) }),
    ]);
  });
});

async function settled(): Promise<void> {
  for (let index = 0; index < 5; index += 1) await Promise.resolve();
}
