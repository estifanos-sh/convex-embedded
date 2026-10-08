import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import { WorkerRunner, type WorkerRunnerInit } from "../../src/browser/proxy";
import type { EmbeddedWorker, WorkerRequest } from "../../src/browser/protocol";
import { BundleIdentity } from "../../src/browser/identity";
import { Patch } from "../../src/browser/patch";
import { Program } from "../../src/browser/program";
import { settings } from "../testkit/merge/history";
import { commitSpan, until } from "../testkit/runtime";
import { locks as pageLocks, type PageLocks } from "../testkit/browser/locks";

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

const bundle = new BundleIdentity("modules", "schema");

/** Page locks that grant every claim at once. */
const granted = (): PageLocks =>
  pageLocks({ request: async (_name, _options, callback) => await callback({}) });

/** A runner over `worker` whose page holds the storage lock while the generation lives. */
function runnerOver(
  worker: EmbeddedWorker,
  init: Partial<WorkerRunnerInit> = {},
  compile: (() => Promise<Program>) | null = null,
): { held: () => boolean; locks: PageLocks; opened: Promise<void>; runner: WorkerRunner } {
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
    { bundle, ...init },
    undefined,
    { navigator: { locks } },
    () => worker,
    compile,
  );
  const opened = runner.open();
  opened.catch(() => undefined);
  return { held: () => held, locks, opened, runner };
}

describe("worker runner death surfacing", () => {
  test("a worker that dies without a word fails the page and releases its storage claim", async () => {
    const worker = fakeWorker();
    const { held, locks, opened, runner } = runnerOver(worker);
    const frames: ConnectionFrame[] = [];
    runner.connection.subscribe((frame) => frames.push(frame));
    await settled();
    worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
    await opened;
    const watchErrors: unknown[] = [];
    runner.watch(
      "documents:read",
      {},
      () => undefined,
      (error) => watchErrors.push(error),
    );
    await settled();
    expect(held()).toBe(true);

    locks.died();
    await settled();

    expect(frames.at(-1)?.local?.status).toBe("failed");
    expect(held()).toBe(false);
    expect(worker.terminated).toBe(true);
    expect(watchErrors).toHaveLength(1);
    await expect(runner.query("documents:read", {})).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
  });

  test("an owner page posts its init before its compile settles and hands the module over after", async () => {
    const worker = fakeWorker();
    const module = new WebAssembly.Module(Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0));
    const metadata = { files: [""], initialPages: 300 };
    const compiled = Promise.withResolvers<Program>();
    const { runner } = runnerOver(worker, {}, () => compiled.promise);

    await until(() => worker.requests.length > 0);
    expect(worker.requests).toEqual([expect.objectContaining({ op: "init", compiling: true })]);
    expect(worker.requests[0]).not.toHaveProperty("program");

    compiled.resolve(new Program(module, true, metadata));
    await until(() => worker.requests.length > 1);
    const handed = worker.requests[1];
    expect(handed?.op === "program" ? handed.program : undefined).toEqual({
      metadata,
      module,
      streamed: true,
    });
    runner.terminate();
  });

  test("an owner page whose compile failed tells its worker to compile", async () => {
    const worker = fakeWorker();
    const { runner } = runnerOver(worker, {}, async () => {
      throw new Error("the artifact did not compile");
    });

    await until(() => worker.requests.length > 1);
    expect(worker.requests.map((request) => request.op)).toEqual(["init", "program"]);
    expect(worker.requests[1]).not.toHaveProperty("program");
    runner.terminate();
  });

  test("a client starts its worker once constructed and compiles the artifact once it owns storage", async () => {
    const worker = fakeWorker();
    const source = vi.fn(() => worker);
    const compile = vi.fn(async () => {
      throw new Error("the artifact did not compile");
    });
    const runner = new WorkerRunner(
      { bundle },
      undefined,
      { navigator: { locks: granted() } },
      source,
      compile,
    );

    expect(source).toHaveBeenCalledTimes(1);
    expect(compile).toHaveBeenCalledTimes(0);
    expect(worker.requests).toEqual([]);
    const opened = runner.open();
    opened.catch(() => undefined);
    await until(() => worker.requests.length > 0);
    expect(worker.requests[0]?.op).toBe("init");
    expect(source).toHaveBeenCalledTimes(1);
    expect(compile).toHaveBeenCalledTimes(1);
    runner.terminate();
  });

  test("a client closed before it opened ends the worker it started", async () => {
    const worker = fakeWorker();
    const runner = new WorkerRunner(
      { bundle },
      undefined,
      { navigator: { locks: granted() } },
      () => worker,
      null,
    );

    await runner.close();

    expect(worker.terminated).toBe(true);
    expect(worker.requests).toEqual([]);
  });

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

  test("publishes forwarded spans into the page trace and tells the worker when anyone listens", async () => {
    const worker = fakeWorker();
    const { opened, runner } = runnerOver(worker);
    await settled();
    worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
    await opened;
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

  test("a refused owner promotion fails the runner before releasing its storage lock", async () => {
    const worker = fakeWorker();
    let held = false;
    const locks = pageLocks({
      request: async <T>(
        _name: string,
        options: { ifAvailable: true } | { signal: AbortSignal },
        callback: (lock: object | null) => T | Promise<T>,
      ) => {
        if ("ifAvailable" in options) return await callback(null);
        held = true;
        try {
          return await callback({});
        } finally {
          held = false;
        }
      },
    });
    const runner = new WorkerRunner({ bundle }, undefined, { navigator: { locks } }, () => worker);
    const frames: ConnectionFrame[] = [];
    runner.connection.subscribe((frame) => frames.push(frame));
    const opened = runner.open();
    await settled();
    worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
    await opened;
    await until(() => worker.requests.some((request) => request.op === "owner"));
    expect(held).toBe(true);
    const owner = worker.requests.find((request) => request.op === "owner");
    worker.emit("message", {
      data: { error: { message: "owner refused", name: "Error" }, id: owner?.id, op: "result" },
    });

    await until(() => worker.terminated);

    expect(held).toBe(false);
    expect(frames.at(-1)?.local?.status).toBe("failed");
  });

  test("a terminal store event disposes the runner and releases page ownership", async () => {
    const worker = fakeWorker();
    const { held, opened } = runnerOver(worker);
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
    await expect(opened).rejects.toMatchObject({
      message: "store instance is terminal",
      name: "StoreTerminalError",
    });
  });

  test("an indeterminate remote commit ends the generation without a lifecycle retry", async () => {
    const worker = fakeWorker();
    const { held, opened, runner } = runnerOver(worker, {
      remote: { url: "https://fixture.convex.cloud" },
    });
    await settled();
    worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
    await opened;

    worker.emit("message", {
      data: {
        frame: {
          replication: {
            error: {
              code: "EMBEDDED_COMMIT_INDETERMINATE",
              message: "the remote page may have committed",
            },
            status: "error",
          },
        },
        op: "connection",
      },
    });
    await settled();

    expect(worker.terminated).toBe(true);
    expect(held()).toBe(false);
    await expect(runner.query("documents:read", {})).rejects.toMatchObject({
      code: "EMBEDDED_COMMIT_INDETERMINATE",
    });
    runner.suspend();
    await runner.resume();
    await expect(runner.open()).rejects.toMatchObject({
      code: "EMBEDDED_COMMIT_INDETERMINATE",
    });
    expect(worker.requests.filter((request) => request.op === "init")).toHaveLength(1);
    expect(worker.requests.filter((request) => request.op === "close")).toHaveLength(0);
    await runner.close();
  });

  test("terminates synchronously during page teardown", async () => {
    const worker = fakeWorker();
    const { opened, runner } = runnerOver(worker);

    runner.terminate();

    expect(worker.terminated).toBe(true);
    await expect(opened).rejects.toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
  });

  test("an init that makes no progress for its interval ends its worker", async () => {
    vi.useFakeTimers();
    try {
      const worker = fakeWorker();
      const { opened } = runnerOver(worker, { initTimeoutMs: 40 });
      const refused = expect(opened).rejects.toMatchObject({ code: "EMBEDDED_RUNTIME" });

      await vi.advanceTimersByTimeAsync(39);
      expect(worker.terminated).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      await refused;
      expect(worker.terminated).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  test("treats initialization timeout as a no-progress watchdog", async () => {
    vi.useFakeTimers();
    try {
      const worker = fakeWorker();
      const { opened } = runnerOver(worker, { initTimeoutMs: 15_000 });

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

      await expect(opened).rejects.toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
      expect(worker.terminated).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  /**
   * Law: a request settles by its answer or by its worker's end, never by how long it took. A
   * read answered after a drawn delay resolves; one whose worker errors first rejects with the
   * error, and a mutation the worker accepted rejects as indeterminate, since it may have run.
   */
  test("a request settles by its answer or its worker's end, however long it takes", async () => {
    await hegel.testAsync(async (tc) => {
      vi.useFakeTimers();
      try {
        const delay =
          tc.draw(gs.sampledFrom([0, 1_000, 31_000, 301_000, 3_600_000, 86_400_000])) +
          tc.draw(gs.integers({ minValue: 0, maxValue: 1_000 }));
        const ending = tc.draw(gs.sampledFrom(["answer", "error"] as const));
        const write = tc.draw(gs.booleans());
        const worker = fakeWorker();
        const { opened, runner } = runnerOver(worker, { initTimeoutMs: 1_000 });
        await vi.advanceTimersByTimeAsync(0);
        worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
        await opened;
        const sent = worker.requests.length;
        const call = write ? runner.mutation("messages:send", {}) : runner.identity.read();
        const outcome = call.then(
          (value) => ({ settled: "resolved" as const, value }),
          (error: unknown) => ({ settled: "rejected" as const, error }),
        );
        await vi.advanceTimersByTimeAsync(0);
        const request = worker.requests[sent];
        if (write)
          worker.emit("message", { data: { id: request?.id, mutationId: "m", op: "accepted" } });
        await vi.advanceTimersByTimeAsync(delay);
        expect(worker.terminated).toBe(false);
        if (ending === "answer") {
          worker.emit("message", { data: { id: request?.id, op: "result", result: "done" } });
          expect(await outcome).toEqual({ settled: "resolved", value: "done" });
        } else {
          worker.emit("error", { message: "worker failed", type: "error" });
          const settled = await outcome;
          expect(settled.settled).toBe("rejected");
          expect(settled).toMatchObject({
            error: { code: write ? "EMBEDDED_COMMIT_INDETERMINATE" : "EMBEDDED_RUNTIME" },
          });
        }
        runner.terminate();
      } finally {
        vi.useRealTimers();
      }
    }, settings(20));
  });

  test("requests in flight arm no timer, at 10 and at 100", async () => {
    vi.useFakeTimers();
    try {
      const armed = async (count: number): Promise<number> => {
        const worker = fakeWorker();
        const { opened, runner } = runnerOver(worker, { initTimeoutMs: 1_000 });
        await vi.advanceTimersByTimeAsync(0);
        worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
        await opened;
        const answered = worker.requests.length;
        const before = vi.getTimerCount();
        const reads = Array.from({ length: count }, () => runner.identity.read());
        await vi.advanceTimersByTimeAsync(0);
        const timers = vi.getTimerCount() - before;
        for (const request of worker.requests.slice(answered)) {
          worker.emit("message", { data: { id: request.id, op: "result" } });
        }
        await Promise.all(reads);
        runner.terminate();
        return timers;
      };
      expect(await armed(10)).toBe(0);
      expect(await armed(100)).toBe(0);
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

/**
 * Law: a page's watches of one query share one subscription to its worker. Under drawn
 * subscribes, stops, answers (whole or patched) and errors, the worker holds exactly one open
 * watch per query some subscriber holds and none for any other, every live subscriber has seen
 * the query's latest answer or error since it joined, and a stopped subscriber hears nothing more.
 */
test("a page's watches of one query share one worker subscription under drawn steps", async () => {
  await hegel.testAsync(async (tc) => {
    const worker = fakeWorker();
    const { opened, runner } = runnerOver(worker);
    await settled();
    worker.emit("message", { data: { id: worker.requests[0]?.id, op: "result" } });
    await opened;
    interface Seen {
      key: number;
      live: boolean;
      heard: unknown[];
      stop: () => void;
    }
    const subscribers: Seen[] = [];
    const latest = new Map<number, { value: unknown } | { error: string }>();
    const late: number[] = [];
    const open = (key: number): number[] => {
      const ids = new Set<number>();
      for (const request of worker.requests) {
        if (request.op === "watch.open" && request.args["view"] === key) ids.add(request.watchId);
        if (request.op === "watch.close") ids.delete(request.watchId);
      }
      return [...ids];
    };
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
    for (let step = 0; step < steps; step += 1) {
      const key = tc.draw(gs.integers({ minValue: 0, maxValue: 1 }));
      const kind = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      if (kind === 0) {
        const seen: Seen = { key, live: true, heard: [], stop: () => undefined };
        seen.stop = runner.watch(
          "documents:read",
          { view: key },
          (value) => {
            if (!seen.live) late.push(seen.key);
            seen.heard.push({ value });
          },
          (error) => {
            if (!seen.live) late.push(seen.key);
            seen.heard.push({ error: error instanceof Error ? error.message : String(error) });
          },
        );
        subscribers.push(seen);
      } else if (kind === 1) {
        const live = subscribers.filter((seen) => seen.live);
        if (live.length === 0) continue;
        const seen = live[tc.draw(gs.integers({ minValue: 0, maxValue: live.length - 1 }))];
        if (seen === undefined) continue;
        seen.live = false;
        seen.stop();
        // The query's last subscriber gone, its next subscription is a new watch.
        if (!subscribers.some((each) => each.live && each.key === seen.key))
          latest.delete(seen.key);
      } else {
        const [watchId] = open(key);
        if (watchId === undefined) continue;
        if (kind === 2) {
          const value = { page: [{ _id: `r${step}`, body: `step ${step}` }], key };
          const previous = latest.get(key);
          const patch =
            previous !== undefined && "value" in previous && tc.draw(gs.booleans())
              ? Patch.between(previous.value, value)
              : undefined;
          worker.emit("message", {
            data:
              patch === undefined
                ? { op: "watch.value", value, watchId }
                : { op: "watch.patch", patch, watchId },
          });
          latest.set(key, { value });
        } else {
          worker.emit("message", {
            data: { error: { message: `failed at ${step}` }, op: "watch.error", watchId },
          });
          latest.set(key, { error: `failed at ${step}` });
        }
      }
      await settled();
      for (const each of [0, 1]) {
        const held = subscribers.some((seen) => seen.live && seen.key === each);
        expect(open(each)).toHaveLength(held ? 1 : 0);
      }
      for (const seen of subscribers.filter((each) => each.live)) {
        const last = latest.get(seen.key);
        if (last === undefined) continue;
        expect(seen.heard.at(-1)).toEqual(last);
      }
      expect(late).toEqual([]);
    }
    runner.terminate();
  }, settings(60));
});
