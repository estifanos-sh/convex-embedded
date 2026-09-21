import { describe, expect, test, vi } from "vitest";

import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import { WorkerRunner } from "../../src/browser/proxy";
import { WorkerCommand, WorkerEvent, type EmbeddedWorker } from "../../src/browser/protocol";
import { commitSpan, reported } from "../testkit/runtime";
import type { Signal } from "../../src/lib/signal";

interface FakeWorker extends EmbeddedWorker {
  emit(type: "error" | "message" | "messageerror", event: unknown): void;
  requests: Array<{ id?: number; op?: number }>;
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
      this.requests.push(message as { id?: number; op?: number });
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

describe("worker runner death surfacing", () => {
  test("uses one local runner address without forwarding it to remote startup", async () => {
    const worker = fakeWorker();
    const runner = new WorkerRunner(worker, {
      remote: { url: "https://fixture.convex.cloud" },
      storagePath: "test.db",
    });

    await Promise.resolve();
    const request = worker.requests[0] as Record<string, unknown>;
    expect(request.runnerId).toMatch(/^runner:/);
    expect(request).not.toHaveProperty("clientId");
    const remote = request.remote as Record<string, unknown>;
    expect(remote).not.toHaveProperty("clientId");
    expect(remote).not.toHaveProperty("runnerId");
    runner.terminate();
  });

  test("a settled frame refreshes every field handle once, refusals first", async () => {
    const worker = fakeWorker();
    const runner = new WorkerRunner(worker);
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
      worker.emit("message", { data: { op: WorkerEvent.Settled, rejected: false } });
      worker.emit("message", { data: { op: WorkerEvent.Settled, rejected: true } });
    });

    expect(order).toEqual([
      "field-applied",
      "field-after-error",
      "field-rejected",
      "field-after-error",
    ]);
    expect(errors).toHaveLength(2);
  });

  test("publishes forwarded spans into the page trace and tells the worker when anyone listens", async () => {
    const worker = fakeWorker();
    const runner = new WorkerRunner(worker, { storagePath: "test.db" });
    await Promise.resolve();
    worker.emit("message", { data: { id: worker.requests[0]?.id, op: WorkerEvent.Result } });
    await runner.initialized();
    const spans: Span[] = [];
    const span = commitSpan("remote", ["documents"]);

    worker.emit("message", { data: { op: WorkerEvent.Span, span } });
    const stop = runner.trace.subscribe((received) => spans.push(received));
    await Promise.resolve();
    worker.emit("message", { data: { op: WorkerEvent.Span, span } });
    stop();
    await Promise.resolve();

    expect(spans).toEqual([span]);
    expect(worker.requests.filter((request) => request.op === WorkerCommand.TraceObserve)).toEqual([
      expect.objectContaining({ observe: true, op: WorkerCommand.TraceObserve }),
      expect.objectContaining({ observe: false, op: WorkerCommand.TraceObserve }),
    ]);
    runner.terminate();
  });

  test("delivers decoded connection frames and drops a frame that fails to decode", () => {
    const worker = fakeWorker();
    const runner = new WorkerRunner(worker);
    const frames: ConnectionFrame[] = [];
    runner.connection.subscribe((frame) => frames.push(frame));

    worker.emit("message", {
      data: {
        frame: {
          fence: { generation: 1, incarnation: "leader", leader: "3", sequence: 2 },
          replication: { status: "online", sync: "idle" },
        },
        op: WorkerEvent.Connection,
      },
    });
    worker.emit("message", {
      data: {
        frame: { replication: { status: "online", sync: "soon" } },
        op: WorkerEvent.Connection,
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

  test("releases external ownership whenever the runner is disposed", () => {
    const worker = fakeWorker();
    let releases = 0;
    const runner = new WorkerRunner(worker, {
      onDispose: () => {
        releases += 1;
      },
      storagePath: "test.db",
    });

    runner.terminate();
    runner.terminate();

    expect(releases).toBe(1);
  });

  test("a terminal store event disposes the runner and releases page ownership", async () => {
    const worker = fakeWorker();
    let releases = 0;
    const runner = new WorkerRunner(worker, {
      onDispose: () => {
        releases += 1;
      },
      storagePath: "test.db",
    });

    worker.emit("message", {
      data: {
        error: { message: "store instance is terminal", name: "StoreTerminalError" },
        op: WorkerEvent.Terminal,
      },
    });

    expect(worker.terminated).toBe(true);
    expect(releases).toBe(1);
    await expect(runner.initialized()).rejects.toMatchObject({
      message: "store instance is terminal",
      name: "StoreTerminalError",
    });
  });

  test("terminates synchronously during page teardown", async () => {
    const worker = fakeWorker();
    const runner = new WorkerRunner(worker, { storagePath: "test.db" });
    const initialized = runner.initialized();

    runner.terminate();

    expect(worker.terminated).toBe(true);
    await expect(initialized).rejects.toThrow("terminated during page teardown");
  });

  test("uses the dedicated initialization timeout instead of the ordinary request timeout", async () => {
    const worker = fakeWorker();
    const runner = new WorkerRunner(worker, {
      initTimeoutMs: 40,
      requestTimeoutMs: 5,
      storagePath: "test.db",
    });

    await new Promise((resolve) => setTimeout(resolve, 15));
    expect(worker.terminated).toBe(false);
    await expect(runner.initialized()).rejects.toThrow('request "init" timed out after 40ms');
    expect(worker.terminated).toBe(true);
  });

  test("treats initialization timeout as a no-progress watchdog", async () => {
    vi.useFakeTimers();
    try {
      const worker = fakeWorker();
      const runner = new WorkerRunner(worker, {
        initTimeoutMs: 15_000,
        storagePath: "test.db",
      });
      const initialized = runner.initialized();

      await vi.advanceTimersByTimeAsync(14_900);
      worker.emit("message", {
        data: { frame: { local: { status: "starting" } }, op: WorkerEvent.Connection },
      });
      await vi.advanceTimersByTimeAsync(14_900);
      expect(worker.terminated).toBe(false);

      worker.emit("message", {
        data: { frame: { replication: { status: "starting" } }, op: WorkerEvent.Connection },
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
      const runner = new WorkerRunner(worker, {
        initTimeoutMs: 1_000,
        requestTimeoutMs: 50,
        storagePath: "test.db",
      });
      await vi.advanceTimersByTimeAsync(0);
      expect(worker.requests).toHaveLength(1);
      worker.emit("message", {
        data: { id: worker.requests[0]?.id, op: WorkerEvent.Result },
      });
      await runner.initialized();

      const read = runner.identity.read();
      const rejected = expect(read).rejects.toThrow('request "identityRead" timed out after 50ms.');
      await vi.advanceTimersByTimeAsync(0);
      expect(worker.requests).toHaveLength(2);
      await vi.advanceTimersByTimeAsync(49);
      worker.emit("message", {
        data: { frame: { local: { status: "starting" } }, op: WorkerEvent.Connection },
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
    const runner = new WorkerRunner(worker);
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
    const runner = new WorkerRunner(worker);
    const frames: ConnectionFrame[] = [];
    runner.connection.subscribe((frame) => frames.push(frame));

    worker.emit("messageerror", { type: "messageerror" });
    worker.emit("messageerror", { type: "messageerror" });

    expect(frames).toEqual([
      expect.objectContaining({ local: expect.objectContaining({ status: "failed" }) }),
    ]);
  });
});
