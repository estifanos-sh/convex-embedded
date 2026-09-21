import { FrameRunner, HOSTED, prebuiltClient } from "../testkit/runtime";
import { failed, type ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import { describe, expect, test, vi } from "vitest";
import { makeFunctionReference } from "convex/server";

import { EMBEDDED_ERROR_CODES, embeddedError } from "../../src/lib/error";
import { EmbeddedClient, type EmbeddedRuntimeStart } from "../../src/runtime/client";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { BrowserClient } from "../../src/browser/client";
import { Ownership, type OwnershipState } from "../../src/browser/ownership";
import { WorkerRunner, type BrowserGlobal } from "../../src/browser/proxy";
import type { RuntimeIdentity, WorkerRequest, WorkerResponse } from "../../src/browser/protocol";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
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

test("mutation replica identity requires cryptographic entropy", () => {
  for (const crypto of [
    undefined,
    {},
    { getRandomValues: (bytes: Uint8Array) => bytes },
    {
      getRandomValues: () => {
        throw new Error("entropy unavailable");
      },
    },
  ]) {
    vi.stubGlobal("crypto", crypto);
    try {
      expect(() => prebuiltClient({ runner: new FrameRunner() })).toThrow();
    } finally {
      vi.unstubAllGlobals();
    }
  }
});

function identity(storageId: string): RuntimeIdentity {
  return {
    moduleGraphHash: "modules",
    packageVersion: "0.0.0",
    contractId: CURRENT_WIRE_CONTRACT_ID,
    schemaHash: "schema",
    storageId,
    storageBindingId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
  };
}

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
  options: { global?: BrowserGlobal; hosted?: boolean } = {},
): { runtime: WorkerRunner; workers: FakeWorker[] } {
  const workers: FakeWorker[] = [];
  const runtime = new WorkerRunner(
    () => {
      const worker = new FakeWorker(answer);
      workers.push(worker);
      return worker;
    },
    {
      identity: identity("page-lifecycle"),
      remote: options.hosted ? { url: "https://fixture.convex.cloud" } : undefined,
      storagePath: "documents.db",
    },
    undefined,
    grantedLocks,
    options.global ?? {},
  );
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
    expect(embeddedError(suspended)).toBe(suspended);
    expect(at(suspended, "code")).toBe("EMBEDDED_RUNTIME");
    expect(text(at(suspended, "code")) in EMBEDDED_ERROR_CODES).toBe(true);

    await runtime.close();
    const closed: unknown = await runtime.query("documents:read").catch((error: unknown) => error);
    expect(embeddedError(closed, "EMBEDDED_CLOSED")).toBe(closed);
  });
});

describe("browser storage ownership", () => {
  test("holds initial ownership in the page until close", async () => {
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
    const ownership = new Ownership(identity("page-owner-test"), locks);

    await expect(ownership.initial).resolves.toBe(true);
    expect(held).toBe(true);

    ownership.close();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(held).toBe(false);
  });

  test("starts as a follower and reports a later page-level handoff", async () => {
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
    const ownership = new Ownership(identity("page-follower-test"), locks);

    await expect(ownership.initial).resolves.toBe(false);
    await Promise.resolve();
    const states: OwnershipState[] = [];
    ownership.state.subscribe((state) => states.push(state));
    void queued?.({});
    await Promise.resolve();
    expect(states).toEqual(["held"]);

    ownership.close();
    expect(queuedSignal?.aborted).toBe(true);
  });

  test("releases ownership when close races the queued lock callback", async () => {
    let queued: ((lock: object | null) => unknown) | undefined;
    let queuedResult: Promise<unknown> | undefined;
    const locks = pageLocks({
      request: <T>(
        _name: string,
        options: { ifAvailable: true } | { signal: AbortSignal },
        callback: (lock: object | null) => T | Promise<T>,
      ): Promise<T> => {
        if ("ifAvailable" in options) return Promise.resolve(callback(null));
        let granted = false;
        queued = callback;
        const result = new Promise<T>((resolve, reject) => {
          options.signal.addEventListener(
            "abort",
            () => {
              if (!granted) reject(options.signal.reason);
            },
            { once: true },
          );
          queued = (lock) => {
            granted = true;
            const result = Promise.resolve(callback(lock));
            result.then(resolve, reject);
            return result;
          };
        });
        queuedResult = result;
        return result;
      },
    });
    const ownership = new Ownership(identity("page-owner-race-test"), locks);

    await expect(ownership.initial).resolves.toBe(false);
    await Promise.resolve();
    ownership.state.subscribe((state) => {
      if (state === "held") ownership.close();
    });
    void queued?.({});

    await expect(queuedResult).resolves.toBeUndefined();
  });

  test("fails before worker startup when Web Locks are unavailable", async () => {
    const ownership = new Ownership(identity("page-owner-unsupported-test"), forged(null));

    await expect(ownership.initial).rejects.toThrow("requires Web Locks support");
  });

  test("closing before the initial lock callback settles ownership", async () => {
    const locks = pageLocks({
      request: <T>(
        _name: string,
        _options: { ifAvailable: true } | { signal: AbortSignal },
        _callback: (lock: object | null) => T | Promise<T>,
      ): Promise<T> => new Promise<T>(() => undefined),
    });
    const ownership = new Ownership(identity("page-owner-close-test"), locks);

    ownership.close();

    await expect(ownership.initial).rejects.toThrow("storage ownership closed");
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
      await expect(client.open(stale)).rejects.toThrow("loaded browser module graph");
      expect(touches).toEqual([]);
    } finally {
      await client.close();
      if (storageDescriptor) Object.defineProperty(globalThis, "localStorage", storageDescriptor);
      else Reflect.deleteProperty(globalThis, "localStorage");
    }
  });

  test("rejects a setup from another graph before creating a worker", async () => {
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
    try {
      await expect(client.open(stale)).rejects.toThrow("loaded browser module graph");
      expect(workers).toBe(0);
    } finally {
      await client.close();
      if (workerDescriptor) Object.defineProperty(globalThis, "Worker", workerDescriptor);
      else Reflect.deleteProperty(globalThis, "Worker");
    }
  });

  test("rejects an unknown same-graph setup reference before creating a worker", async () => {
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
    try {
      await expect(client.open(missing)).rejects.toThrow("not registered");
      expect(workers).toBe(0);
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
  test("releases runner ownership when adoption rejects", async () => {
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
      { close: async () => void cleanup.push("owner"), runner },
      { hosted: HOSTED },
    );
    try {
      await expect(client.open()).rejects.toThrow("identity partition unavailable");
      expect(cleanup).toEqual(["trace", "connection", "owner"]);
      expect(client.connection.get().local.status).toBe("failed");

      await client.close();
      expect(cleanup).toEqual(["trace", "connection", "owner"]);
    } finally {
      await client.close();
    }
  });

  test("closes a pending prebuilt runner after it resolves", async () => {
    let resolveStart: (start: EmbeddedRuntimeStart) => void = () => undefined;
    const pendingStart = new Promise<EmbeddedRuntimeStart>((resolve) => {
      resolveStart = resolve;
    });
    const cleanup: string[] = [];
    const runner = new FakeRunner({
      local: { configured: false },
      identity: { read: async () => undefined, write: async () => undefined },
      trace: new FakeTrace({ subscribe: () => () => cleanup.push("trace") }),
      connection: { subscribe: () => () => cleanup.push("connection") },
    });
    const client = prebuiltClient(pendingStart);
    await Promise.resolve();
    const closing = client.close();
    let closed = false;
    void closing.then(() => {
      closed = true;
    });
    await Promise.resolve();
    expect(closed).toBe(false);

    resolveStart({ close: () => void cleanup.push("owner"), runner });
    await closing;
    expect(cleanup).toEqual(["trace", "connection", "owner"]);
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
    const client = prebuiltClient({ runner });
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
    const client = new TestClient({ start: async () => ({ runner }) });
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

  test("disposing the client closes it", async () => {
    const runner = new FrameRunner();
    const client = prebuiltClient({ runner });
    await client.open();
    await client[Symbol.asyncDispose]();
    expect(client.connection.get()).toEqual({
      local: { status: "closed" },
      replication: { status: "closed" },
    });
  });

  test("publishes only changed nested connection snapshots and closes terminally", async () => {
    const runner = new FrameRunner();
    const frame = (frame: ConnectionFrame) => runner.frame(frame);
    const client = prebuiltClient({ runner }, { hosted: HOSTED });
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
