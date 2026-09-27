import { FrameRunner, HOSTED, prebuiltClient } from "../testkit/runtime";
import { failed, type ConnectionFrame } from "../../src/runtime/connection";
import { Trace, type Span } from "../../src/runtime/trace";
import { describe, expect, test, vi } from "vitest";
import { makeFunctionReference } from "convex/server";

import { EMBEDDED_ERROR_CODES, EmbeddedClosedError, EmbeddedError } from "../../src/lib/error";
import { EmbeddedClient } from "../../src/runtime/client";
import { BrowserClient } from "../../src/browser/client";
import { WorkerRunner, type BrowserGlobal, type PageLockManager } from "../../src/browser/proxy";
import type { WorkerRequest, WorkerResponse } from "../../src/browser/protocol";
import type { Runner } from "../../src/runtime/runner";
import { BundleIdentity } from "../../src/browser/identity";
import { defineLocal, stampLocal } from "../../src/local/internal";
import { locks as pageLocks } from "../testkit/browser/locks";
import { at, first as one, forged, text } from "../testkit/value";
import { FakeRunner } from "../testkit/fake/runner";
import { FakeTrace } from "../testkit/fake/trace";
import { answered, FakeWorker } from "../testkit/worker";
import { defineEmbeddedSchema } from "../../src/schema/define";
import { v } from "convex/values";

const bundle = new BundleIdentity("modules", "schema");

const grantedLocks = pageLocks({
  request: async <T>(
    _name: string,
    _options: { ifAvailable: true } | { signal: AbortSignal },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T> => await callback({}),
});

/** A page runner over fake worker generations, each answering as `answer` says. */
function pageRunner(
  answer: (request: WorkerRequest) => WorkerResponse | undefined = answered,
  options: { global?: BrowserGlobal; hosted?: boolean; locks?: PageLockManager } = {},
): { runtime: WorkerRunner; workers: FakeWorker[] } {
  const workers: FakeWorker[] = [];
  const global = options.global ?? {};
  global.navigator ??= {};
  global.navigator.locks = options.locks ?? grantedLocks;
  const runtime = new WorkerRunner(
    { bundle, remote: options.hosted ? { url: "https://fixture.convex.cloud" } : undefined },
    undefined,
    global,
    () => {
      const worker = new FakeWorker(answer);
      workers.push(worker);
      return worker;
    },
    null,
  );
  runtime.open(undefined).catch(() => undefined);
  return { runtime, workers };
}

async function settled(): Promise<void> {
  for (let index = 0; index < 8; index += 1) await Promise.resolve();
}

describe("browser page lifecycle", () => {
  test("ignores field settlement signals without an active worker", async () => {
    const { runtime } = pageRunner();
    runtime.suspend();
    expect(() => runtime.field.settled(false)).not.toThrow();
    await runtime.close();
    expect(() => runtime.field.settled(true)).not.toThrow();
  });

  /**
   * The worker builds a push envelope for every mutation that carries a push call: witnesses of
   * each row it reads, a result hash, and the envelope itself. A local mutation never pushes, so
   * the page carries a push call only when its caller asked for one.
   */
  test("a mutation crosses to the worker with a push call only when its caller made one", async () => {
    const calls: unknown[][] = [];
    const { runtime } = pageRunner((request) => {
      if (request.op === "call" && request.path === "mutation") calls.push(request.args);
      return answered(request);
    });
    try {
      const ref = makeFunctionReference<"mutation">("local/notes:save");
      await runtime.mutation(ref, {});
      await runtime.mutation(
        ref,
        {},
        {
          mutationId: "page:7",
          mutationIsFresh: true,
          pushCall: { fn: "notes:save", rngSeed: "rng" },
        },
      );
      const options = calls.map((args) => args[2]);
      expect(options[0]).not.toHaveProperty("pushCall");
      expect(options[0]).toMatchObject({ mutationIsFresh: true });
      expect(options[1]).toMatchObject({
        mutationId: "page:7",
        pushCall: { fn: "notes:save", rngSeed: "rng" },
      });
    } finally {
      await runtime.close();
    }
  });

  test("binds freeze and page handoff events", async () => {
    const { global, listeners } = browserGlobal();
    const { runtime, workers } = pageRunner(answered, { global });

    listeners.get("freeze")?.();
    listeners.get("pageshow")?.();
    listeners.get("pagehide")?.();
    listeners.get("resume")?.();
    await settled();

    expect(workers.map((worker) => worker.terminated)).toEqual([true, true, false]);
    await runtime.close();
    expect(listeners.size).toBe(0);
  });

  test("replaces the worker generation and reattaches watches without publishing teardown errors", async () => {
    const { runtime, workers } = pageRunner();
    const values: unknown[] = [];
    const errors: unknown[] = [];
    const stop = runtime.watch(
      "documents:read",
      {},
      (value) => values.push(value),
      (error) => errors.push(error),
    );
    await settled();
    const first = one(workers[0]?.of("watch.open") ?? [], "watch").watchId;

    workers[0]?.emit("message", { data: { op: "watch.value", value: "first", watchId: first } });
    runtime.suspend();
    workers[0]?.emit("message", {
      data: { error: { message: "worker teardown" }, op: "watch.error", watchId: first },
    });
    await runtime.resume();
    await settled();
    const second = one(workers[1]?.of("watch.open") ?? [], "watch").watchId;
    workers[1]?.emit("message", { data: { op: "watch.value", value: "second", watchId: second } });

    expect(workers).toHaveLength(2);
    expect(workers.map((worker) => worker.terminated)).toEqual([true, false]);
    expect(values).toEqual(["first", "second"]);
    expect(errors).toEqual([]);

    stop();
    await runtime.close();
    expect(workers[1]?.of("close")).toHaveLength(1);
    expect(workers[1]?.terminated).toBe(false);
  });

  test("forwards a failed local frame without replacing the worker behind open handles", async () => {
    const { runtime, workers } = pageRunner();
    const frames: ConnectionFrame[] = [];
    runtime.connection.subscribe((frame) => frames.push(frame));

    workers[0]?.emit("message", {
      data: { frame: failed("embedded store instance wedged on pull lane"), op: "connection" },
    });
    await settled();

    expect(workers).toHaveLength(1);
    expect(frames.at(-1)).toEqual({
      local: {
        error: { code: "EMBEDDED_RUNTIME", message: "embedded store instance wedged on pull lane" },
        status: "failed",
      },
    });
    await runtime.close();
  });

  test("keeps a temporary memory store alive while the page is hidden", async () => {
    const { runtime, workers } = pageRunner();
    await settled();

    workers[0]?.emit("message", {
      data: { frame: { local: { persistence: "temporary", status: "ready" } }, op: "connection" },
    });
    await runtime.remote.network.write(false);
    runtime.suspend();

    expect(workers[0]?.terminated).toBe(false);
    await expect(runtime.query("documents:read")).rejects.toThrow("browser runtime is suspended");
    await runtime.resume();
    await expect(runtime.query("documents:read")).resolves.toBeUndefined();
    expect(workers[0]?.of("network").map((request) => request.online)).toEqual([false, false]);
    expect(workers).toHaveLength(1);
    await runtime.close();
  });

  test("refuses a suspended and a closed facade under registered error codes", async () => {
    const { runtime } = pageRunner();

    runtime.suspend();
    const suspended: unknown = await runtime
      .query("documents:read")
      .catch((error: unknown) => error);
    expect(suspended).toBeInstanceOf(EmbeddedError);
    expect(at(suspended, "code")).toBe("EMBEDDED_RUNTIME");
    expect(text(at(suspended, "code")) in EMBEDDED_ERROR_CODES).toBe(true);

    await runtime.close();
    const closed: unknown = await runtime.query("documents:read").catch((error: unknown) => error);
    expect(closed).toBeInstanceOf(EmbeddedClosedError);
  });
});

describe("browser storage ownership", () => {
  test("holds the storage lock in the page until the runner is disposed", async () => {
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
    const { runtime, workers } = pageRunner(answered, { locks });
    await settled();
    expect(workers[0]?.of("init").map((request) => request.storageOwner)).toEqual([true]);
    expect(held).toBe(true);

    await runtime.close();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(held).toBe(false);
  });

  test("starts as a follower and tells the worker when the lock arrives", async () => {
    let queued: ((lock: object | null) => unknown) | undefined;
    let queuedSignal: AbortSignal | undefined;
    const locks = pageLocks({
      request: <T>(
        _name: string,
        options: { ifAvailable: true } | { signal: AbortSignal },
        callback: (lock: object | null) => T | Promise<T>,
      ): Promise<T> => {
        if ("ifAvailable" in options) return Promise.resolve(callback(null));
        queued = callback;
        queuedSignal = options.signal;
        return new Promise<T>((resolve, reject) => {
          options.signal.addEventListener("abort", () => reject(options.signal.reason), {
            once: true,
          });
        });
      },
    });
    const { runtime, workers } = pageRunner(answered, { locks });
    await settled();
    expect(workers[0]?.of("init").map((request) => request.storageOwner)).toEqual([false]);
    expect(workers[0]?.of("owner")).toHaveLength(0);

    void queued?.({});
    await settled();
    expect(workers[0]?.of("owner")).toHaveLength(1);

    await runtime.close();
    expect(queuedSignal?.aborted).toBe(true);
  });

  test("fails the open when Web Locks are unavailable", async () => {
    const { workers } = pageRunner(answered, { locks: forged(null) });
    const runtime = new WorkerRunner({ bundle }, undefined, {}, () => new FakeWorker(answered));
    await expect(runtime.open(undefined)).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_RUNTIME" }),
    );
    expect(workers).toHaveLength(1);
  });

  test("a runner disposed before the lock answers rejects its open", async () => {
    const locks = pageLocks({
      request: <T>(): Promise<T> => new Promise<T>(() => undefined),
    });
    const runtime = new WorkerRunner(
      { bundle },
      undefined,
      { navigator: { locks } },
      () => new FakeWorker(answered),
    );
    const opening = runtime.open(undefined);
    runtime.terminate();
    await expect(opening).rejects.toThrow(expect.objectContaining({ code: "EMBEDDED_RUNTIME" }));
  });
});

describe("browser runtime startup", () => {
  test("constructing a client or refusing a mismatched setup touches no origin storage", async () => {
    const local = defineLocal(defineEmbeddedSchema({}));
    const stale = local.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    stampLocal("local/setup", { stale }, "stale-modules");
    const touches: string[] = [];
    const storageDescriptor = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
    Object.defineProperty(globalThis, "localStorage", {
      configurable: true,
      value: {
        getItem: (key: string) => {
          touches.push(`get ${key}`);
          return null;
        },
        setItem: (key: string, value: string) => {
          touches.push(`set ${key}=${value}`);
        },
      },
    });
    const client = new BrowserClient({}, bundle, undefined);
    try {
      expect(touches).toEqual([]);
      await expect(client.open(stale)).rejects.toThrow(
        expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
      );
      expect(touches).toEqual([]);
    } finally {
      await client.close();
      if (storageDescriptor) Object.defineProperty(globalThis, "localStorage", storageDescriptor);
      else Reflect.deleteProperty(globalThis, "localStorage");
    }
  });

  test("rejects a setup from another graph before starting a worker generation", async () => {
    const local = defineLocal(defineEmbeddedSchema({}));
    const stale = local.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    stampLocal("local/setup", { stale }, "stale-modules");
    let workers = 0;
    const workerDescriptor = Object.getOwnPropertyDescriptor(globalThis, "Worker");
    Object.defineProperty(globalThis, "Worker", {
      configurable: true,
      value: class {
        constructor() {
          workers += 1;
        }
      },
    });
    const client = new BrowserClient({}, bundle, undefined);
    // The client starts its worker when constructed; a refused setup starts no generation on it.
    expect(workers).toBe(1);
    try {
      await expect(client.open(stale)).rejects.toThrow(
        expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
      );
      expect(workers).toBe(1);
    } finally {
      await client.close();
      if (workerDescriptor) Object.defineProperty(globalThis, "Worker", workerDescriptor);
      else Reflect.deleteProperty(globalThis, "Worker");
    }
  });

  test("rejects an unknown same-graph setup reference before starting a worker generation", async () => {
    const local = defineLocal(defineEmbeddedSchema({}));
    const missing = local.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    stampLocal("local/missing", { missing }, "modules");
    let workers = 0;
    const workerDescriptor = Object.getOwnPropertyDescriptor(globalThis, "Worker");
    Object.defineProperty(globalThis, "Worker", {
      configurable: true,
      value: class {
        constructor() {
          workers += 1;
        }
      },
    });
    const client = new BrowserClient({}, bundle, { "local/registered": async () => ({}) });
    // The client starts its worker when constructed; a refused setup starts no generation on it.
    expect(workers).toBe(1);
    try {
      await expect(client.open(missing)).rejects.toThrow("not registered");
      expect(workers).toBe(1);
    } finally {
      await client.close();
      if (workerDescriptor) Object.defineProperty(globalThis, "Worker", workerDescriptor);
      else Reflect.deleteProperty(globalThis, "Worker");
    }
  });

  test("preserves a worker startup failure when page ownership is still pending", async () => {
    const workers: WorkerStub[] = [];
    class WorkerStub {
      private readonly listeners = new Map<string, Set<(event: unknown) => void>>();

      constructor() {
        workers.push(this);
      }

      addEventListener(type: string, callback: (event: unknown) => void): void {
        const callbacks = this.listeners.get(type) ?? new Set();
        callbacks.add(callback);
        this.listeners.set(type, callbacks);
      }

      removeEventListener(type: string, callback: (event: unknown) => void): void {
        this.listeners.get(type)?.delete(callback);
      }

      postMessage(): void {}
      start(): void {}
      terminate(): void {}

      fail(error: Error): void {
        for (const listener of this.listeners.get("error") ?? []) {
          listener({ message: error.message, type: "error" });
        }
      }
    }
    const workerDescriptor = Object.getOwnPropertyDescriptor(globalThis, "Worker");
    const navigatorDescriptor = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    const locks = pageLocks({
      request: <T>(): Promise<T> => new Promise<T>(() => undefined),
    });
    Object.defineProperty(globalThis, "Worker", { configurable: true, value: WorkerStub });
    Object.defineProperty(globalThis, "navigator", {
      configurable: true,
      value: { locks, storage: { persist: async () => true } },
    });
    const client = new BrowserClient({}, bundle, undefined);
    try {
      const opening = client.open();
      await Promise.resolve();
      await Promise.resolve();
      workers[0]?.fail(new Error("worker module failed to load"));
      await expect(opening).rejects.toThrow("worker module failed to load");
    } finally {
      await client.close();
      if (workerDescriptor) Object.defineProperty(globalThis, "Worker", workerDescriptor);
      else Reflect.deleteProperty(globalThis, "Worker");
      if (navigatorDescriptor) Object.defineProperty(globalThis, "navigator", navigatorDescriptor);
      else Reflect.deleteProperty(globalThis, "navigator");
    }
  });

  test("starts a new worker after initialization fails", async () => {
    const workers: WorkerStub[] = [];
    class WorkerStub {
      private readonly listeners = new Set<(event: unknown) => void>();

      constructor() {
        workers.push(this);
      }

      addEventListener(type: string, callback: (event: unknown) => void): void {
        if (type === "message") this.listeners.add(callback);
      }

      removeEventListener(type: string, callback: (event: unknown) => void): void {
        if (type === "message") this.listeners.delete(callback);
      }

      postMessage(): void {}
      start(): void {}
      terminate(): void {}

      emit(message: unknown): void {
        for (const listener of this.listeners) listener({ data: message });
      }
    }
    const workerDescriptor = Object.getOwnPropertyDescriptor(globalThis, "Worker");
    const navigatorDescriptor = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    const locks = pageLocks({
      request: async <T>(
        _name: string,
        _options: { ifAvailable: true } | { signal: AbortSignal },
        callback: (lock: object | null) => T | Promise<T>,
      ): Promise<T> => await callback({}),
    });
    Object.defineProperty(globalThis, "Worker", { configurable: true, value: WorkerStub });
    Object.defineProperty(globalThis, "navigator", {
      configurable: true,
      value: { locks, storage: { persist: async () => true } },
    });
    try {
      const first = new BrowserClient({}, bundle, undefined);
      const firstOpen = first.open();
      await Promise.resolve();
      await Promise.resolve();
      workers[0]?.emit({
        error: { message: "init failed", name: "Error" },
        op: "terminal",
      });
      await expect(firstOpen).rejects.toThrow("init failed");

      const second = new BrowserClient({}, bundle, undefined);
      const secondOpen = second.open();
      await Promise.resolve();
      expect(workers).toHaveLength(2);
      workers[1]?.emit({
        error: { message: "done", name: "Error" },
        op: "terminal",
      });
      await expect(secondOpen).rejects.toThrow("done");
      await second.close();
    } finally {
      if (workerDescriptor) Object.defineProperty(globalThis, "Worker", workerDescriptor);
      else Reflect.deleteProperty(globalThis, "Worker");
      if (navigatorDescriptor) Object.defineProperty(globalThis, "navigator", navigatorDescriptor);
      else Reflect.deleteProperty(globalThis, "navigator");
    }
  });
});

describe("browser network lifecycle", () => {
  /** A hosted page runner over a fake page, recording the hints it writes to its worker. */
  function hosted(navigator: { onLine?: boolean }) {
    const { global, listeners } = browserGlobal(navigator);
    const writes: boolean[] = [];
    const { runtime } = pageRunner(
      (request) => {
        if (request.op === "network") writes.push(request.online);
        return answered(request);
      },
      { global, hosted: true },
    );
    return { listeners, runtime, writes };
  }

  test("reports delayed offline and online transitions in arrival order", async () => {
    const { listeners, runtime, writes } = hosted({ onLine: false });

    await settled();
    expect(writes).toEqual([false]);
    listeners.get("online")?.();
    listeners.get("offline")?.();
    await settled();
    expect(writes).toEqual([false, true, false]);

    await runtime.close();
    expect(listeners.size).toBe(0);
  });

  test("releases a stuck offline hint that never sees an online event", async () => {
    vi.useFakeTimers();
    try {
      const { listeners, runtime, writes } = hosted({ onLine: false });

      await vi.advanceTimersByTimeAsync(0);
      expect(writes).toEqual([false]);

      await vi.advanceTimersByTimeAsync(60_000);
      expect(writes).toEqual([false, true]);

      await runtime.close();
      expect(listeners.size).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  test("recovers from a damped offline hint as soon as the hint itself flips", async () => {
    vi.useFakeTimers();
    try {
      const navigator = { onLine: false };
      const { runtime, writes } = hosted(navigator);

      await vi.advanceTimersByTimeAsync(0);
      expect(writes).toEqual([false]);

      navigator.onLine = true;
      await vi.advanceTimersByTimeAsync(5_000);
      expect(writes).toEqual([false, true]);

      await vi.advanceTimersByTimeAsync(120_000);
      expect(writes).toEqual([false, true]);

      await runtime.close();
    } finally {
      vi.useRealTimers();
    }
  });
});

/** A page global that records its listeners, so a test can raise its events. */
function browserGlobal(navigator?: { onLine?: boolean }): {
  global: BrowserGlobal;
  listeners: Map<string, () => void>;
} {
  const listeners = new Map<string, () => void>();
  return {
    global: {
      addEventListener: (type, callback) => listeners.set(type, callback),
      navigator,
      removeEventListener: (type) => listeners.delete(type),
    },
    listeners,
  };
}

describe("connection invariants", () => {
  test("stops observing a runner whose adoption rejects and closes it with the client", async () => {
    const cleanup: string[] = [];
    const runner = new FakeRunner({
      local: { configured: false },
      identity: {
        read: async () => {
          throw new Error("identity partition unavailable");
        },
      },
      trace: new FakeTrace({ subscribe: () => () => cleanup.push("trace") }),
      connection: { subscribe: () => () => cleanup.push("connection") },
    });
    const client = prebuiltClient(
      { ...runner, close: () => void cleanup.push("owner") },
      { hosted: HOSTED },
    );
    client.trace.subscribe(() => undefined);
    try {
      await expect(client.open()).rejects.toThrow("identity partition unavailable");
      expect(cleanup).toEqual(["trace", "connection"]);
      expect(client.connection.get().local.status).toBe("failed");

      await client.close();
      expect(cleanup).toEqual(["trace", "connection", "owner"]);
      await client.close();
      expect(cleanup).toEqual(["trace", "connection", "owner"]);
    } finally {
      await client.close();
    }
  });

  test("closes a pending prebuilt runner after it opens", async () => {
    let resolveOpen: () => void = () => undefined;
    const pendingOpen = new Promise<void>((resolve) => {
      resolveOpen = resolve;
    });
    const cleanup: string[] = [];
    const runner = new FakeRunner({
      local: { configured: false },
      identity: { read: async () => undefined, write: async () => undefined },
      trace: new FakeTrace({ subscribe: () => () => cleanup.push("trace") }),
      connection: { subscribe: () => () => cleanup.push("connection") },
      close: () => void cleanup.push("owner"),
    });
    const client = prebuiltClient({ ...runner, open: () => pendingOpen });
    client.trace.subscribe(() => undefined);
    await Promise.resolve();
    const closing = client.close();
    let closed = false;
    void closing.then(() => {
      closed = true;
    });
    await Promise.resolve();
    expect(closed).toBe(false);

    resolveOpen();
    await closing;
    expect(cleanup).toEqual(["trace", "connection", "owner"]);
  });

  /**
   * A runtime behind a worker posts every span it produces while it is observed, two messages per
   * span, so a client nobody watches must leave its runner unobserved.
   */
  test("the client observes its runner's spans only while its own trace has a listener", async () => {
    const trace = new Trace("runner");
    const runner = new FakeRunner({
      local: { configured: false },
      identity: { read: async () => undefined, write: async () => undefined },
      trace,
    });
    const client = prebuiltClient(runner);
    try {
      await client.open();
      expect(trace.observed).toBe(false);

      const spans: Span[] = [];
      const stop = client.trace.subscribe((span) => spans.push(span));
      expect(trace.observed).toBe(true);
      trace.close(trace.open("runner.query", {}));
      expect(spans.map((span) => span.name)).toEqual(["runner.query", "runner.query"]);

      stop();
      expect(trace.observed).toBe(false);
      trace.close(trace.open("runner.query", {}));
      expect(spans).toHaveLength(2);
    } finally {
      await client.close();
    }
  });

  test("local mutations do not allocate replication metadata", async () => {
    let runOptions: Parameters<Runner["mutation"]>[2];
    const runner = new FakeRunner({
      local: { configured: false },
      identity: { read: async () => undefined, write: async () => undefined },
      route: async () => ({ execution: "local", placement: "local" }),
      mutation: async (_ref: unknown, _args: unknown, options: typeof runOptions) => {
        runOptions = options;
        return "saved";
      },
      trace: new FakeTrace({ subscribe: () => () => undefined }),
    });
    const client = prebuiltClient(runner);
    try {
      const mutation = makeFunctionReference<"mutation", Record<string, never>, string>(
        "preferences:save",
      );
      await expect(client.mutation(mutation, {})).resolves.toBe("saved");
      expect(runOptions).not.toHaveProperty("mutationId");
      expect(runOptions).not.toHaveProperty("pushCall");
      expect(runOptions).toHaveProperty("parent", expect.stringMatching(/^client:\d+$/));
    } finally {
      await client.close();
    }
  });

  /**
   * A `local/` function runs on the device or nowhere: the runtime routes every such name to its
   * device registry. Asking the runner where it runs would be one more round trip to a worker
   * before the first call of each, so the client does not.
   */
  test("a local query or mutation runs without asking the runner where it runs", async () => {
    let routes = 0;
    const runner = new FakeRunner({
      local: { configured: true },
      identity: { read: async () => undefined, write: async () => undefined },
      route: async () => {
        routes += 1;
        return { execution: "local", placement: "local" };
      },
      query: async () => "rows",
      mutation: async () => "saved",
      trace: new FakeTrace({ subscribe: () => () => undefined }),
    });
    const client = prebuiltClient(runner);
    try {
      const list = makeFunctionReference<"query">("local/issues:list");
      const save = makeFunctionReference<"mutation">("local/issues:save");
      await expect(client.query(list, {})).resolves.toBe("rows");
      await expect(client.mutation(save, {})).resolves.toBe("saved");
      expect(routes).toBe(0);
      await expect(client.query(makeFunctionReference<"query">("issues:list"), {})).resolves.toBe(
        "rows",
      );
      expect(routes).toBe(1);
    } finally {
      await client.close();
    }
  });

  test("an upload is one client.upload span carrying its size and storage id", async () => {
    let uploads = 0;
    const runner = new FakeRunner({
      local: { configured: false },
      upload: async () => {
        uploads += 1;
        return { storageId: `upload-${uploads}` };
      },
      identity: { read: async () => undefined, write: async () => undefined },
      trace: new FakeTrace({ subscribe: () => () => undefined }),
    });
    class TestClient extends EmbeddedClient {
      override upload(url: string, blob: Blob): Promise<{ storageId: string }> {
        return super.upload(url, blob);
      }
    }
    const client = new TestClient({ runner });
    void client.open();
    const blob = new Blob(["upload"], { type: "text/plain" });
    try {
      const spans: Span[] = [];
      const stop = client.trace.subscribe((span) => spans.push(span));
      await expect(client.upload("/upload/two", blob)).resolves.toEqual({ storageId: "upload-1" });
      stop();
      expect(spans.map((span) => span.name)).toEqual(["client.upload", "client.upload"]);
      expect(spans.at(-1)).toMatchObject({
        attributes: {
          function: "storage.upload",
          size: 6,
          content_type: "text/plain",
          storage_id: "upload-1",
        },
        end: expect.any(Number),
      });
    } finally {
      await client.close();
    }
  });

  test("disposing the client closes it, once", async () => {
    const runner = new FrameRunner();
    const close = vi.spyOn(runner, "close");
    const client = prebuiltClient(runner);
    await client.open();
    await Promise.all([client[Symbol.asyncDispose](), client[Symbol.asyncDispose]()]);
    await client[Symbol.asyncDispose]();
    expect(close).toHaveBeenCalledOnce();
    expect(client.connection.get()).toEqual({
      local: { status: "closed" },
      replication: { status: "closed" },
    });
  });

  test("a watch refuses a listener after the client closes and delivers nothing to one before", async () => {
    let deliver: ((value: unknown) => void) | undefined;
    const runner = Object.assign(new FrameRunner(), {
      route: async () => ({ execution: "local", placement: "local" }) as const,
      watch: (_ref: unknown, _args: unknown, callback: (value: unknown) => void) => {
        deliver = callback;
        return () => {
          deliver = undefined;
        };
      },
    });
    const client = prebuiltClient(runner);
    await client.open();
    const watch = client.watch(makeFunctionReference<"query">("documents:list"), {});
    const updates: unknown[] = [];
    watch.onUpdate(() => updates.push(watch.localQueryResult()));
    await new Promise((resolve) => setTimeout(resolve, 0));
    deliver?.(["first"]);
    expect(updates).toEqual([["first"]]);

    await client.close();
    deliver?.(["late"]);
    expect(updates).toEqual([["first"]]);
    expect(() => watch.onUpdate(() => undefined)).toThrow(EmbeddedClosedError);
  });

  test("a runner whose open failed is still closed with the client", async () => {
    const runner = Object.assign(new FrameRunner(), {
      open: async () => {
        throw new Error("no store");
      },
    });
    const close = vi.spyOn(runner, "close");
    const client = prebuiltClient(runner);
    await expect(client.open()).rejects.toThrow("no store");
    expect(close).not.toHaveBeenCalled();
    await client.close();
    expect(close).toHaveBeenCalledOnce();
  });

  test("an auth change during a failing open leaves no rejection unhandled", async () => {
    const runner = Object.assign(new FrameRunner(), {
      open: async () => {
        throw new Error("no store");
      },
    });
    const rejections: unknown[] = [];
    const listeners = process.listeners("unhandledRejection");
    process.removeAllListeners("unhandledRejection");
    process.on("unhandledRejection", (reason) => void rejections.push(reason));
    try {
      const client = prebuiltClient(runner);
      client.auth.set(async () => "token");
      await expect(client.open()).rejects.toThrow("no store");
      await new Promise((resolve) => setTimeout(resolve, 0));
      await client.close();
      expect(rejections).toEqual([]);
    } finally {
      process.removeAllListeners("unhandledRejection");
      for (const listener of listeners) process.on("unhandledRejection", listener);
    }
  });

  test("publishes only changed nested connection snapshots and closes terminally", async () => {
    const runner = new FrameRunner();
    const frame = (frame: ConnectionFrame) => runner.frame(frame);
    const client = prebuiltClient(runner, { hosted: HOSTED });
    const states: unknown[] = [];
    const reported: unknown[] = [];
    const reportError = globalThis.reportError;
    Object.defineProperty(globalThis, "reportError", {
      configurable: true,
      value: (error: unknown) => reported.push(error),
      writable: true,
    });
    try {
      await new Promise((resolve) => setTimeout(resolve, 0));
      frame({ replication: { status: "online", sync: "queued" } });
      const lateStates: unknown[] = [];
      const stopLate = client.connection.subscribe((state) => lateStates.push(state));
      await client.open();
      expect(lateStates).toEqual([]);
      stopLate();

      const stopThrowing = client.connection.subscribe(() => {
        throw new Error("listener failure");
      });
      const stop = client.connection.subscribe((state) => states.push(state));

      frame({ replication: { status: "online", sync: "queued" } });
      frame({ replication: { status: "online", sync: "idle" } });
      expect(states).toEqual([]);
      await Promise.resolve();
      expect(states).toEqual([
        {
          local: { persistence: "durable", status: "ready" },
          replication: { status: "online", sync: "idle" },
        },
      ]);
      expect(reported).toHaveLength(1);

      frame({ replication: { status: "online", sync: "idle" } });
      await Promise.resolve();
      expect(states).toHaveLength(1);
      stop();
      stop();
      stopThrowing();
      await client.close();
      await Promise.resolve();
      expect(client.connection.get()).toEqual({
        local: { status: "closed" },
        replication: { status: "closed" },
      });

      let postCloseCalls = 0;
      const stopPostClose = client.connection.subscribe(() => {
        postCloseCalls += 1;
      });
      frame({ replication: { status: "online", sync: "queued" } });
      await Promise.resolve();
      expect(postCloseCalls).toBe(0);
      stopPostClose();
      stopPostClose();
      expect(client.connection.get()).toEqual({
        local: { status: "closed" },
        replication: { status: "closed" },
      });
    } finally {
      if (reportError === undefined) {
        Reflect.deleteProperty(globalThis, "reportError");
      } else {
        Object.defineProperty(globalThis, "reportError", {
          configurable: true,
          value: reportError,
          writable: true,
        });
      }
      await client.close();
    }
  });
});
