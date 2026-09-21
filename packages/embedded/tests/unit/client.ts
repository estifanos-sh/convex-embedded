import { commitSpan, createFrameRunner, HOSTED, prebuiltClient } from "../testkit/runtime";
import { failed, type ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import { describe, expect, test, vi } from "vitest";
import { makeFunctionReference } from "convex/server";

import { EMBEDDED_ERROR_CODES, embeddedError } from "../../src/lib/error";
import { EmbeddedClient, type EmbeddedRuntimeStart } from "../../src/runtime/client";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import {
  ConvexEmbeddedClient,
  createBrowserStorageOwnership,
  setBrowserLocalModules,
} from "../../src/browser/client";
import { BrowserLifecycleRunner, type BrowserGlobal } from "../../src/browser/lifecycle";
import type { WorkerRunner } from "../../src/browser/proxy";
import type { FieldBackend } from "../../src/merge/binding";
import type { MergeFieldAddress } from "../../src/runtime/field";
import type { RuntimeIdentity } from "../../src/browser/protocol";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import type { Runner } from "../../src/runtime/runner";
import { setEmbeddedIdentity } from "../../src/browser/identity";
import { defineLocal, stampLocal } from "../../src/local/internal";
import { locks as pageLocks } from "../testkit/browser/locks";
import { at, forged, text } from "../testkit/value";
import { runner as fakeRunner, worker, type Sketch } from "../testkit/fake";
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
      expect(() => prebuiltClient({ runner: createFrameRunner().runner })).toThrow();
    } finally {
      vi.unstubAllGlobals();
    }
  }
});

function lifecycleWorker(): Sketch<WorkerRunner> {
  return {
    close: async () => undefined,
    upload: async () => ({ storageId: "upload" }),
    identity: { read: async () => undefined, write: async () => undefined },
    invalidate: () => undefined,
    watch: () => () => undefined,
    remote: {
      identity: { read: async () => undefined },
      network: { write: async () => undefined },
      scope: { write: async () => undefined },
    },
    rerun: () => undefined,
    route: async () => ({ execution: "local", placement: "local" }),
    action: async () => undefined,
    mutation: async () => undefined,
    query: async () => undefined,
    local: { configured: false },
    storage: { owner: { write: async () => undefined } },
    connection: { subscribe: () => () => undefined },
    trace: { subscribe: () => () => undefined },
  };
}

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

describe("browser page lifecycle", () => {
  test("forwards field opens to the active page worker generation", async () => {
    const open = vi.fn();
    const runner = worker({
      ...lifecycleWorker(),
      field: {
        open: async <S>(
          address: MergeFieldAddress,
          apply: (update: ArrayBuffer) => Promise<void>,
        ) => {
          open(address, apply);
          return forged<FieldBackend<S>>({ epoch: () => 7n });
        },
      },
    });
    const runtime = new BrowserLifecycleRunner(() => ({
      close: () => undefined,
      closeNow: () => undefined,
      runner,
    }));
    const address = {
      table: "notes",
      rowId: "note-1",
      field: "body",
      kind: "doc",
    } as const;
    const apply = vi.fn(async () => undefined);

    await runtime.field.open(address, apply);

    expect(open).toHaveBeenCalledWith(address, apply);
    await runtime.close();
  });

  test("ignores field settlement signals without an active worker", async () => {
    const settled = vi.fn();
    const runner = worker({
      ...lifecycleWorker(),
      field: { open: vi.fn(), settled },
    });
    const runtime = new BrowserLifecycleRunner(() => ({
      close: () => undefined,
      closeNow: () => undefined,
      runner,
    }));

    runtime.suspend();
    expect(() => runtime.field.settled(false)).not.toThrow();
    await runtime.close();
    expect(() => runtime.field.settled(true)).not.toThrow();
    expect(settled).not.toHaveBeenCalled();
  });

  test("binds freeze and page handoff events", async () => {
    const { global, listeners } = browserGlobal();
    let opens = 0;
    let suspends = 0;
    const runtime = new BrowserLifecycleRunner(
      () => {
        opens += 1;
        return {
          close: () => undefined,
          closeNow: () => {
            suspends += 1;
          },
          runner: worker(lifecycleWorker()),
        };
      },
      { global },
    );

    listeners.get("freeze")?.();
    listeners.get("pageshow")?.();
    listeners.get("pagehide")?.();
    listeners.get("resume")?.();
    await Promise.resolve();

    expect(suspends).toBe(2);
    expect(opens).toBe(3);
    await runtime.close();
    expect(listeners.size).toBe(0);
  });

  test("replaces the worker generation and reattaches watches without publishing teardown errors", async () => {
    const callbacks: Array<(value: unknown) => void> = [];
    const watchErrors: Array<(error: unknown) => void> = [];
    const closed: string[] = [];
    const opened: WorkerRunner[] = [];
    const makeRunner = (): WorkerRunner => {
      const runner = worker({
        ...lifecycleWorker(),
        watch: (
          _ref: unknown,
          _args: unknown,
          callback: (value: unknown) => void,
          onError: (error: unknown) => void,
        ) => {
          callbacks.push(callback);
          watchErrors.push(onError);
          return () => undefined;
        },
      });
      opened.push(runner);
      return runner;
    };
    let generation = 0;
    const runtime = new BrowserLifecycleRunner(() => {
      const name = `worker-${generation++}`;
      const runner = makeRunner();
      return {
        close: () => {
          closed.push(`${name}:close`);
        },
        closeNow: () => {
          closed.push(`${name}:terminate`);
        },
        runner,
      };
    });
    const values: unknown[] = [];
    const errors: unknown[] = [];
    const stop = runtime.watch(
      "documents:read",
      {},
      (value) => values.push(value),
      (error) => errors.push(error),
    );

    callbacks[0]?.("first");
    runtime.suspend();
    watchErrors[0]?.(new Error("worker teardown"));
    await runtime.resume();
    callbacks[1]?.("second");

    expect(opened).toHaveLength(2);
    expect(closed).toEqual(["worker-0:terminate"]);
    expect(values).toEqual(["first", "second"]);
    expect(errors).toEqual([]);

    stop();
    await runtime.close();
    expect(closed).toEqual(["worker-0:terminate", "worker-1:close"]);
  });

  test("forwards a failed local frame without replacing the worker behind open handles", async () => {
    let publish: ((frame: ConnectionFrame) => void) | undefined;
    let opened = 0;
    const runner = worker({
      ...lifecycleWorker(),
      connection: {
        subscribe: (listener: (frame: ConnectionFrame) => void) => {
          publish = listener;
          return () => undefined;
        },
      },
    });
    const runtime = new BrowserLifecycleRunner(() => {
      opened++;
      return {
        close: () => undefined,
        closeNow: () => undefined,
        runner,
      };
    });
    const frames: ConnectionFrame[] = [];
    runtime.connection.subscribe((frame) => frames.push(frame));

    publish?.(failed("embedded store instance wedged on pull lane"));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(opened).toBe(1);
    expect(frames.at(-1)).toEqual({
      local: {
        error: { code: "EMBEDDED_RUNTIME", message: "embedded store instance wedged on pull lane" },
        status: "failed",
      },
    });
    await runtime.close();
  });

  test("relays the worker's spans only while the page trace has a listener", () => {
    const stops: string[] = [];
    let publish: ((span: Span) => void) | undefined;
    const runner = worker({
      ...lifecycleWorker(),
      trace: {
        subscribe: (listener: (span: Span) => void) => {
          publish = listener;
          return () => {
            stops.push("worker");
            publish = undefined;
          };
        },
      },
    });
    const runtime = new BrowserLifecycleRunner(() => ({
      close: () => undefined,
      closeNow: () => undefined,
      runner,
    }));
    expect(publish).toBeUndefined();

    const spans: Span[] = [];
    const stop = runtime.trace.subscribe((span) => spans.push(span));
    const span = commitSpan("local", ["documents"]);
    publish?.(span);
    stop();

    expect(spans).toEqual([span]);
    expect(stops).toEqual(["worker"]);
    expect(publish).toBeUndefined();
  });

  test("keeps a temporary memory store alive while the page is hidden", async () => {
    let publish: ((frame: ConnectionFrame) => void) | undefined;
    let terminated = 0;
    const runner = worker({
      ...lifecycleWorker(),
      connection: {
        subscribe: (listener: (frame: ConnectionFrame) => void) => {
          publish = listener;
          return () => undefined;
        },
      },
    });
    const runtime = new BrowserLifecycleRunner(() => ({
      close: () => undefined,
      closeNow: () => {
        terminated += 1;
      },
      runner,
    }));
    const network = vi.spyOn(runner.remote.network, "write");

    publish?.({ local: { persistence: "temporary", status: "ready" } });
    await runtime.remote.network.write(false);
    network.mockRejectedValueOnce(new Error("network state replay failed"));
    runtime.suspend();

    expect(terminated).toBe(0);
    await expect(runtime.query("documents:read")).rejects.toThrow("browser runtime is suspended");
    await runtime.resume();
    await expect(runtime.query("documents:read")).resolves.toBeUndefined();
    expect(network).toHaveBeenCalledTimes(2);
    expect(terminated).toBe(0);
    await runtime.close();
  });

  test("refuses a suspended and a closed facade under registered error codes", async () => {
    const runner = worker({
      local: { configured: false },
      close: async () => undefined,
      watch: () => () => undefined,
      remote: {
        identity: { read: async () => undefined },
        network: { write: async () => undefined },
        scope: { write: async () => undefined },
      },
      query: async () => undefined,
      connection: { subscribe: () => () => undefined },
      trace: { subscribe: () => () => undefined },
    });
    const runtime = new BrowserLifecycleRunner(() => ({
      close: () => undefined,
      closeNow: () => undefined,
      runner,
    }));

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
    const ownership = createBrowserStorageOwnership(identity("page-owner-test"), locks);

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
    const ownership = createBrowserStorageOwnership(identity("page-follower-test"), locks);

    await expect(ownership.initial).resolves.toBe(false);
    await Promise.resolve();
    let acquired = 0;
    ownership.bind(
      () => {
        acquired += 1;
      },
      () => undefined,
    );
    void queued?.({});
    await Promise.resolve();
    expect(acquired).toBe(1);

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
    const ownership = createBrowserStorageOwnership(identity("page-owner-race-test"), locks);

    await expect(ownership.initial).resolves.toBe(false);
    await Promise.resolve();
    ownership.bind(
      () => ownership.close(),
      () => undefined,
    );
    void queued?.({});

    await expect(queuedResult).resolves.toBeUndefined();
  });

  test("fails before worker startup when Web Locks are unavailable", async () => {
    const ownership = createBrowserStorageOwnership(
      identity("page-owner-unsupported-test"),
      forged(null),
    );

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
    const ownership = createBrowserStorageOwnership(identity("page-owner-close-test"), locks);

    ownership.close();

    await expect(ownership.initial).rejects.toThrow("storage ownership closed");
  });
});

describe("browser runtime startup", () => {
  test("constructing a client touches no origin storage until open allocates the id", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const local = defineLocal(defineEmbeddedSchema({}));
    const stale = local.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    stampLocal("local/setup", "stale-modules", { stale });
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
    const client = new ConvexEmbeddedClient();
    try {
      expect(touches).toEqual([]);
      await expect(client.open(stale)).rejects.toThrow("loaded browser module graph");
      expect(touches).toContain("set convex-embedded.storageId=origin");
    } finally {
      await client.close();
      if (storageDescriptor) Object.defineProperty(globalThis, "localStorage", storageDescriptor);
      else Reflect.deleteProperty(globalThis, "localStorage");
    }
  });

  test("rejects a setup from another graph before creating a worker", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const local = defineLocal(defineEmbeddedSchema({}));
    const stale = local.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    stampLocal("local/setup", "stale-modules", { stale });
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
    const client = new ConvexEmbeddedClient();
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
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const local = defineLocal(defineEmbeddedSchema({}));
    const missing = local.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    stampLocal("local/missing", "modules", { missing });
    setBrowserLocalModules({ "local/registered": async () => ({}) });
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
    const client = new ConvexEmbeddedClient();
    try {
      await expect(client.open(missing)).rejects.toThrow("not registered");
      expect(workers).toBe(0);
    } finally {
      await client.close();
      setBrowserLocalModules(undefined);
      if (workerDescriptor) Object.defineProperty(globalThis, "Worker", workerDescriptor);
      else Reflect.deleteProperty(globalThis, "Worker");
    }
  });

  test("preserves a worker startup failure when page ownership is still pending", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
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
    const client = new ConvexEmbeddedClient();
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
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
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
      const first = new ConvexEmbeddedClient();
      const firstOpen = first.open();
      await Promise.resolve();
      await Promise.resolve();
      workers[0]?.emit({
        error: { message: "init failed", name: "Error" },
        op: "terminal",
      });
      await expect(firstOpen).rejects.toThrow("init failed");

      const second = new ConvexEmbeddedClient();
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
  /** A hosted lifecycle runner over a fake page, recording the hints it writes to its worker. */
  function hosted(navigator: { onLine?: boolean }) {
    const { global, listeners } = browserGlobal(navigator);
    const writes: boolean[] = [];
    const runtime = new BrowserLifecycleRunner(
      () => ({
        close: () => undefined,
        closeNow: () => undefined,
        runner: worker({
          ...lifecycleWorker(),
          remote: {
            identity: { read: async () => undefined },
            network: {
              write: async (online: boolean) => {
                writes.push(online);
              },
            },
            scope: { write: async () => undefined },
          },
        }),
      }),
      { global, hosted: true },
    );
    return { listeners, runtime, writes };
  }

  test("reports delayed offline and online transitions in arrival order", async () => {
    const { listeners, runtime, writes } = hosted({ onLine: false });

    await Promise.resolve();
    expect(writes).toEqual([false]);
    listeners.get("online")?.();
    listeners.get("offline")?.();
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
    const runner = fakeRunner({
      local: { configured: false },
      identity: {
        read: async () => {
          throw new Error("identity partition unavailable");
        },
      },
      trace: { subscribe: () => () => cleanup.push("trace") },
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
    const runner = fakeRunner({
      local: { configured: false },
      identity: { read: async () => undefined, write: async () => undefined },
      trace: { subscribe: () => () => cleanup.push("trace") },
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
    const runner = fakeRunner({
      local: { configured: false },
      identity: { read: async () => undefined, write: async () => undefined },
      route: async () => ({ execution: "local", placement: "local" }),
      mutation: async (_ref: unknown, _args: unknown, options: typeof runOptions) => {
        runOptions = options;
        return "saved";
      },
      trace: { subscribe: () => () => undefined },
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
    const runner = fakeRunner({
      local: { configured: false },
      upload: async () => {
        uploads += 1;
        return { storageId: `upload-${uploads}` };
      },
      identity: { read: async () => undefined, write: async () => undefined },
      trace: { subscribe: () => () => undefined },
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
    const { runner } = createFrameRunner();
    const client = prebuiltClient({ runner });
    await client.open();
    await client[Symbol.asyncDispose]();
    expect(client.connection.get()).toEqual({
      local: { status: "closed" },
      replication: { status: "closed" },
    });
  });

  test("publishes only changed nested connection snapshots and closes terminally", async () => {
    const { runner, frame } = createFrameRunner();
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
