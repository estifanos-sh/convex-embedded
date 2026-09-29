import { expect, test, vi } from "vitest";

import { EmbeddedError } from "../../src/lib/error";
import type { ContainerRef, FieldStatus } from "../../src/merge/binding";
import type { ContainerKind } from "../../src/merge/operation";
import { Field, type FieldSignals, type MergeFieldAddress } from "../../src/runtime/field";
import { Change, type Commit } from "../../src/runtime/change";
import type { FieldRef, MergeFieldPort } from "../../src/storage/types";
import { surface } from "../testkit/native";
import { at, forged } from "../testkit/value";
import { until } from "../testkit/runtime";

const token = (byte: number, key = `token-${byte}`) => ({
  bytes: Uint8Array.of(byte).buffer,
  key,
});

function rowChange(id: string): Change {
  const change = new Change();
  change.rows.set("documents", new Map([[id, undefined]]));
  return change;
}

const closed = (error: unknown) =>
  error instanceof EmbeddedError && error.code === "EMBEDDED_CLOSED";

const address = {
  table: "documents",
  rowId: "documents:1",
  field: "body",
  kind: "doc",
} as const;
const counter = { ...address, kind: "count" } as const;

type Event = { type: "change" } | { type: "status"; value: FieldStatus };

/** A field over the port, taking the signals the old backend took positionally. */
const open = <K extends "map" | "text" | "count" = "map">(
  port: MergeFieldPort,
  at: MergeFieldAddress,
  committed?: FieldSignals["committed"],
  settlements?: FieldSignals["settlements"],
  refused?: FieldSignals["refused"],
) => Field.open<unknown, K>(port, at, { committed, settlements, refused });

/** Every change and status transition, in order, as one listener saw the old backend's events. */
const subscribe = <K extends ContainerKind>(
  field: Field<unknown, K>,
  listener: (event: Event) => void,
): (() => void) => {
  let subscribing = true;
  const stops = [
    field.change.subscribe({ listener: () => listener({ type: "change" }) }),
    field.status.subscribe({
      listener: (value) => {
        if (!subscribing) listener({ type: "status", value });
      },
    }),
  ];
  subscribing = false;
  return () => {
    for (const stop of stops) stop();
  };
};

test("flush waits for a durable fence and reports its failure", async () => {
  let rejectFence!: (error: Error) => void;
  const fence = vi.fn(
    () =>
      new Promise<void>((_resolve, reject) => {
        rejectFence = reject;
      }),
  );
  const backend = await open(
    {
      ...surface({ manifestRead: vi.fn(async () => undefined) }),
      wal: { fence: { write: fence } },
    },
    address,
  );

  const flushed = backend.flush();
  await until(() => expect(fence).toHaveBeenCalledOnce());
  rejectFence(new Error("WAL sync failed"));
  await expect(flushed).rejects.toThrow("WAL sync failed");
  await backend.close();
});

test("close waits for an in-flight flush's fence", async () => {
  let finishFence!: () => void;
  const fence = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finishFence = resolve;
      }),
  );
  const backend = await open(
    surface({ manifestRead: vi.fn(async () => undefined), fenceWrite: fence }),
    address,
  );

  const flushed = backend.flush();
  await until(() => expect(fence).toHaveBeenCalledOnce());
  const closed = backend.close();
  let closeSettled = false;
  void closed.then(() => {
    closeSettled = true;
  });
  await Promise.resolve();
  expect(closeSettled).toBe(false);
  finishFence();
  await flushed;
  await closed;
});

test("two concurrent flushes each fence and terminal close reports a failed fence", async () => {
  const fences: Array<PromiseWithResolvers<void>> = [];
  const fence = vi.fn(() => {
    const pending = Promise.withResolvers<void>();
    fences.push(pending);
    return pending.promise;
  });
  const backend = await open(
    {
      ...surface({ manifestRead: vi.fn(async () => undefined) }),
      wal: { fence: { write: fence } },
    },
    address,
  );

  const first = backend.flush();
  const second = backend.flush();
  const closing = backend.close();
  const firstFailed = expect(first).rejects.toThrow("first WAL sync failed");
  const closingFailed = expect(closing).rejects.toThrow("first WAL sync failed");
  await until(() => expect(fence).toHaveBeenCalledTimes(2));
  fences[0].reject(new Error("first WAL sync failed"));
  fences[1].resolve();
  await firstFailed;
  await second;
  await closingFailed;
  expect(backend.status.get().lifecycle).toBe("closed");
  await expect(backend.flush()).rejects.toSatisfy(closed);
});

test("close is terminal without claiming a storage durability fence", async () => {
  const fence = vi.fn(async () => undefined);
  const backend = await open(
    {
      ...surface({ manifestRead: vi.fn(async () => undefined) }),
      wal: { fence: { write: fence } },
    },
    address,
  );

  await backend.close();
  expect(fence).not.toHaveBeenCalled();
  await expect(backend.flush()).rejects.toSatisfy(closed);
});

test("a field handle reads only through its containers, never a raw wire request", async () => {
  const backend = await open(surface({ manifestRead: vi.fn(async () => undefined) }), address);
  expect(Reflect.has(backend, "read")).toBe(false);
  await backend.close();
});

test("an authorized field reads before its first causal operation", async () => {
  const backend = await open(
    surface({
      manifestRead: vi.fn(async () => undefined),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
  );

  await expect(backend.root.get({ key: "title" })).resolves.toBe(null);
  await backend.close();
});

test("native field status clears when an applied settlement arrives without table changes", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  const backend = await open(
    surface({
      fieldHas: vi.fn(async () => pending),
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  expect(backend.status.get().draft).toBe(true);
  pending = false;
  settle(false);
  await until(() => expect(backend.status.get().draft).toBe(false));
  await backend.close();
});

test("native field applied settlement preserves draft while durable work remains", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  const hasPending = vi.fn(async () => pending);
  const backend = await open(
    surface({
      fieldHas: hasPending,
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  settle(false);
  await until(() => expect(hasPending).toHaveBeenCalledTimes(2));
  expect(backend.status.get().draft).toBe(true);
  pending = false;
  await backend.close();
});

test("native field settlement refreshes again when pending status is in flight", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  let pendingReads = 0;
  let resolveInFlight!: (value: boolean) => void;
  const hasPending = vi.fn(async () => {
    pendingReads++;
    if (pendingReads === 2) {
      return await new Promise<boolean>((resolve) => {
        resolveInFlight = resolve;
      });
    }
    return pending;
  });
  const backend = await open(
    surface({
      fieldHas: hasPending,
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  settle(false);
  await until(() => expect(pendingReads).toBe(2));
  pending = false;
  settle(false);
  resolveInFlight!(true);
  await until(() => expect(pendingReads).toBe(3));
  await until(() => expect(backend.status.get().draft).toBe(false));
  await backend.close();
});

test("native field rejection refreshes pending", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  const hasPending = vi.fn(async () => pending);
  const backend = await open(
    surface({
      fieldHas: hasPending,
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  pending = false;
  settle(true);
  await until(() => expect(backend.status.get().draft).toBe(false));
  expect(hasPending).toHaveBeenCalledTimes(2);
  await backend.close();
});

test("native field settlement refreshes content on rejection", async () => {
  let pending = true;
  let version = 1;
  let settle!: (rejected: boolean) => void;
  const events: string[] = [];
  const backend = await open(
    surface({
      fieldHas: vi.fn(async () => pending),
      manifestRead: vi.fn(async () => ({ epoch: 1, version })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  subscribe(backend, (event) => events.push(event.type));
  pending = false;
  version = 2;
  settle(true);
  await until(() => expect(backend.status.get().draft).toBe(false));
  expect(events).toContain("change");
  await backend.close();
});

test("native field committed change does not emit after close begins", async () => {
  let resolveManifest!: (value: { epoch: number; version: number }) => void;
  let manifestReads = 0;
  let emitEvent!: (commit: Commit) => void;
  const backend = await open(
    surface({
      fieldHas: vi.fn(async () => false),
      manifestRead: vi.fn(async () => {
        manifestReads++;
        if (manifestReads === 1) return { epoch: 1, version: 1 };
        return await new Promise<{ epoch: number; version: number }>((resolve) => {
          resolveManifest = resolve;
        });
      }),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    (listener) => {
      emitEvent = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  subscribe(backend, (event) => events.push(event.type));
  emitEvent({ change: Change.wholesale(["documents"]), source: "local" });
  await until(() => expect(manifestReads).toBe(2));
  const eventsBeforeClose = events.length;
  const closing = backend.close();
  resolveManifest!({ epoch: 1, version: 2 });
  await closing;
  await Promise.resolve();
  expect(events.slice(eventsBeforeClose)).toEqual(["status"]);
});

test("native field settlement refresh is silent after close", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  let resolvePending!: (value: boolean) => void;
  let reads = 0;
  const backend = await open(
    surface({
      fieldHas: vi.fn(async () => {
        reads++;
        if (reads === 2) {
          return await new Promise<boolean>((resolve) => {
            resolvePending = resolve;
          });
        }
        return pending;
      }),
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  subscribe(backend, (event) => events.push(event.type));
  settle(false);
  await until(() => expect(reads).toBe(2));
  const eventsBeforeClose = events.length;
  const closing = backend.close();
  pending = false;
  resolvePending!(false);
  await closing;
  await Promise.resolve();
  expect(events.slice(eventsBeforeClose)).toEqual(["status"]);
});

test("native field close rejects new work while an existing fence drains", async () => {
  let finishFence!: () => void;
  const fence = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finishFence = resolve;
      }),
  );
  const read = vi.fn(async () => "null");
  const backend = await open(
    surface({
      fieldHas: vi.fn(async () => false),
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: read,
      fenceWrite: fence,
    }),
    address,
  );
  const existing = backend.flush();
  await until(() => expect(fence).toHaveBeenCalledTimes(1));
  const closing = backend.close();

  await expect(backend.root.get({ key: "" })).rejects.toSatisfy(closed);
  await expect(backend.flush()).rejects.toSatisfy(closed);
  expect(fence).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledTimes(0);

  finishFence();
  await existing;
  await closing;
  expect(fence).toHaveBeenCalledTimes(1);
  await expect(backend.flush()).rejects.toSatisfy(closed);
});

test("native field status stays draft until its durable group settles", async () => {
  let pending = true;
  let committed: ((commit: Commit) => void) | undefined;
  let settle!: (rejected: boolean) => void;
  const backend = await open(
    surface({
      fieldHas: async () => pending,
      manifestRead: async () => ({ epoch: 1, version: 1 }),
      fieldRead: async () => "null",
    }),
    address,
    (listener) => {
      committed = listener;
      return () => undefined;
    },
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  expect(backend.status.get().draft).toBe(true);
  const events: Array<{ type: string; value?: { draft: boolean } }> = [];
  subscribe(backend, (event) => events.push(event));
  committed?.({ change: rowChange("documents:1"), source: "local" });
  await Promise.resolve();
  expect(backend.status.get().draft).toBe(true);
  pending = false;
  settle(false);
  await until(() => expect(backend.status.get().draft).toBe(false));
  expect(events.some((event) => event.type === "status" && event.value?.draft === false)).toBe(
    true,
  );
  await backend.close();
});

test("native field container activity and close stay local to the authorized address", async () => {
  const store = {
    manifestRead: vi.fn(async () => ({ epoch: 3 })),
    fieldRead: vi
      .fn()
      .mockResolvedValueOnce('"active"')
      .mockResolvedValueOnce('"dormant"')
      .mockResolvedValueOnce("null"),
  };
  const backend = await open(surface(store), address);
  const activity = (byte: number) =>
    backend.container.get({
      ref: forged<ContainerRef<unknown, "tree">>({ id: token(byte), kind: "tree" }),
    });
  await expect(activity(1)).resolves.toMatchObject({ state: "active" });
  await expect(activity(2)).resolves.toEqual({ state: "dormant" });
  await expect(activity(3)).resolves.toBeNull();
  expect(store.fieldRead.mock.calls.map((call) => JSON.parse(call[1]))).toEqual([
    {
      address: { kind: "tree", ref: { id: { bytes: [1], key: "token-1" }, kind: "tree" } },
      method: "activity",
      args: {},
    },
    {
      address: { kind: "tree", ref: { id: { bytes: [2], key: "token-2" }, kind: "tree" } },
      method: "activity",
      args: {},
    },
    {
      address: { kind: "tree", ref: { id: { bytes: [3], key: "token-3" }, kind: "tree" } },
      method: "activity",
      args: {},
    },
  ]);
  await backend.close();
  expect(backend.status.get()).toEqual({ lifecycle: "closed", draft: false, error: null });
  await expect(backend.root.get({ key: "x" })).rejects.toThrow("closed");
  await expect(backend.flush()).rejects.toThrow("closed");
  expect(() => subscribe(backend, () => undefined)).toThrow("closed");
});

test("a mutation's local commit drives the handle's status and change boundary", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  let materialized = '"1"';
  let version = 1;
  let pending = false;
  const backend = await open<"count">(
    surface({
      manifestRead: vi.fn(async () => ({ epoch: 4, version })),
      fieldRead: vi.fn(async () => materialized),
      fieldHas: vi.fn(async () => pending),
    }),
    counter,
    (listener) => {
      committed = listener;
      return () => {
        committed = undefined;
      };
    },
  );
  const events: unknown[] = [];
  let observed: Promise<unknown> | undefined;
  subscribe(backend, (event) => {
    events.push(event);
    if (event.type !== "change") return;
    observed = Promise.all([backend.root.get(), Promise.resolve(backend.status.get())]);
  });
  committed?.({ change: rowChange("documents:other"), source: "local" });
  await Promise.resolve();
  expect(events).not.toContainEqual({ type: "change" });
  materialized = '"2"';
  version = 2;
  pending = true;
  committed?.({ change: rowChange("documents:1"), source: "local" });
  await until(() => expect(events).toContainEqual({ type: "change" }));
  await until(() => expect(backend.status.get().draft).toBe(true));
  await expect(observed).resolves.toEqual([2n, expect.objectContaining({ lifecycle: "ready" })]);
  expect(events.filter((event) => JSON.stringify(event) === '{"type":"change"}')).toHaveLength(1);
});

test("native fields publish committed remote imports and restores for their table", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  let materialized = '"0"';
  let epoch = 4;
  let version = 1;
  const backend = await open<"count">(
    surface({
      manifestRead: vi.fn(async () => ({ epoch, version })),
      fieldRead: vi.fn(async () => materialized),
    }),
    counter,
    (listener) => {
      committed = listener;
      return () => {
        committed = undefined;
      };
    },
  );
  const observed: unknown[] = [];
  subscribe(backend, (event) => {
    if (event.type !== "change") return;
    void Promise.all([backend.root.get(), Promise.resolve(backend.status.get())]).then((value) =>
      observed.push(value),
    );
  });

  materialized = '"1"';
  version = 2;
  committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  await until(() =>
    expect(observed).toEqual([[1n, { lifecycle: "ready", draft: false, error: null }]]),
  );

  materialized = '"2"';
  epoch = 5;
  version = 1;
  committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  await until(() =>
    expect(observed).toEqual([
      [1n, { lifecycle: "ready", draft: false, error: null }],
      [2n, { lifecycle: "ready", draft: false, error: null }],
    ]),
  );

  committed?.({ change: rowChange("documents:other"), source: "local" });
  committed?.({ change: rowChange("documents:1"), source: "local" });
  await Promise.resolve();
  expect(observed).toEqual([
    [1n, { lifecycle: "ready", draft: false, error: null }],
    [2n, { lifecycle: "ready", draft: false, error: null }],
  ]);
});

test("a remote commit landing during a local one is still announced", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  let version = 1;
  const backend = await open(
    surface({
      manifestRead: vi.fn(async () => ({ epoch: 1, version })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    (listener) => {
      committed = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  subscribe(backend, (event) => events.push(event.type));

  committed?.({ change: rowChange("documents:1"), source: "local" });
  version = 2;
  committed?.({ change: Change.wholesale(["documents"]), source: "remote" });

  await until(() => expect(events).toContain("change"));
  await backend.close();
});

test("native position capture sends canonical exact unsigned indexes", async () => {
  const requests: unknown[] = [];
  const field = await open<"text">(
    surface({
      manifestRead: vi.fn(async () => ({ epoch: 4 })),
      fieldRead: vi.fn(async (_at: FieldRef, request: string) => {
        requests.push(JSON.parse(request));
        return JSON.stringify({ bytes: [7], key: "cp_position" });
      }),
    }),
    { ...address, kind: "text" },
  );

  await field.root.position.capture({ index: 0n, affinity: "left" });
  await field.root.position.capture({ index: 9_007_199_254_740_993n, affinity: "right" });
  await expect(field.root.position.capture({ index: -1n, affinity: "left" })).rejects.toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
  await expect(
    field.root.position.capture({ index: 0x1_0000_0000_0000_0000n, affinity: "left" }),
  ).rejects.toThrow(expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }));
  expect(requests.map((request) => at(request, "args", "index"))).toEqual([
    "0",
    "9007199254740993",
  ]);
});

test("a restore reaches the handle as a committed change and reads continue", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  let epoch = 4;
  const native = {
    manifestRead: vi.fn(async () => ({ epoch, version: 1 })),
    fieldRead: vi.fn(async () => JSON.stringify({ page: [], isDone: true, continueCursor: "" })),
  };
  const textAddress = { ...address, kind: "text" } as const;
  const field = await open<"text">(surface(native), textAddress, (listener) => {
    committed = listener;
    return () => {
      committed = undefined;
    };
  });
  const changes: number[] = [];
  field.change.subscribe({ listener: () => changes.push(changes.length) });
  const pageArgs = { paginationOpts: { numItems: 1, cursor: null } };
  await expect(field.root.list(pageArgs)).resolves.toMatchObject({ page: [] });

  epoch = 5;
  committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  await until(() => expect(changes).toEqual([0]));
  await expect(field.root.list(pageArgs)).resolves.toMatchObject({ page: [] });
  expect(native.manifestRead).toHaveBeenCalledTimes(2);
});

test("native field subscriptions stop idempotently and close detaches committed changes", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  const backend = await open(
    surface({
      manifestRead: vi.fn(async () => ({ epoch: 4 })),
      fieldRead: vi.fn(async () => '"ready"'),
    }),
    address,
    (listener) => {
      committed = listener;
      return () => {
        committed = undefined;
      };
    },
  );
  const calls: unknown[] = [];
  const stop = subscribe(backend, (event) => calls.push(event));
  stop();
  stop();
  committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  await Promise.resolve();
  expect(calls).toEqual([]);

  const afterClose: unknown[] = [];
  subscribe(backend, (event) => afterClose.push(event));
  await backend.close();
  expect(afterClose).toEqual([
    {
      type: "status",
      value: { lifecycle: "closed", draft: false, error: null },
    },
  ]);
  committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  await Promise.resolve();
  expect(calls).toEqual([]);
  expect(afterClose).toEqual([
    {
      type: "status",
      value: { lifecycle: "closed", draft: false, error: null },
    },
  ]);
});

test("native field serializes manifest refreshes across consecutive remote transitions", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  let resolveFirst: ((value: { epoch: number; version: number }) => void) | undefined;
  const first = new Promise<{ epoch: number; version: number }>((resolve) => {
    resolveFirst = resolve;
  });
  const manifests = vi
    .fn()
    .mockResolvedValueOnce({ epoch: 4, version: 1 })
    .mockReturnValueOnce(first)
    .mockResolvedValueOnce({ epoch: 4n, version: 3n });
  const backend = await open(
    surface({ manifestRead: manifests, fieldRead: vi.fn(async () => '"latest"') }),
    address,
    (listener) => {
      committed = listener;
      return () => undefined;
    },
  );
  const changes: unknown[] = [];
  subscribe(backend, (event) => {
    if (event.type === "change") changes.push(event);
  });
  const transition = () =>
    committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  transition();
  transition();
  expect(manifests).toHaveBeenCalledTimes(2);
  resolveFirst?.({ epoch: 4, version: 2 });
  await until(() => expect(manifests).toHaveBeenCalledTimes(3));
  await until(() => expect(changes).toHaveLength(2));
});

test("a throwing change listener is reported and the others still hear the commit", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  let version = 1;
  const backend = await open(
    surface({ manifestRead: vi.fn(async () => ({ epoch: 4, version })), fieldRead: vi.fn() }),
    address,
    (listener) => {
      committed = listener;
      return () => undefined;
    },
  );
  const events: unknown[] = [];
  const reported: unknown[] = [];
  Object.defineProperty(globalThis, "reportError", {
    configurable: true,
    value: (error: unknown) => reported.push(error),
    writable: true,
  });
  subscribe(backend, () => {
    throw new Error("listener failure");
  });
  subscribe(backend, (event) => events.push(event));
  version = 2;
  committed?.({ change: rowChange("documents:1"), source: "local" });
  await until(() => expect(events).toContainEqual({ type: "change" }));
  expect(backend.status.get()).toEqual({ lifecycle: "ready", draft: false, error: null });
  Reflect.deleteProperty(globalThis, "reportError");
  expect(reported.length).toBeGreaterThan(0);
});
