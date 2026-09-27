import { expect, test, vi } from "vitest";

import { EmbeddedError } from "../../src/lib/error";
import type { ContainerRef, FieldStatus } from "../../src/merge/binding";
import type { ContainerKind } from "../../src/merge/operation";
import { Field, type FieldSignals, type MergeFieldAddress } from "../../src/runtime/field";
import { Change, type Commit } from "../../src/runtime/change";
import type { FieldRef, MergeFieldPort } from "../../src/storage/types";
import { surface } from "../testkit/native";
import { at, forged } from "../testkit/value";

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
  apply: (update: ArrayBuffer) => Promise<void>,
  committed?: FieldSignals["committed"],
  settlements?: FieldSignals["settlements"],
  refused?: FieldSignals["refused"],
) => Field.open<unknown, K>(port, at, apply, { committed, settlements, refused });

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

const group = <K extends ContainerKind>(field: Field<unknown, K>) => field.author(() => null);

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
    async () => undefined,
  );

  const flushed = backend.flush();
  await vi.waitFor(() => expect(fence).toHaveBeenCalledOnce());
  rejectFence(new Error("WAL sync failed"));
  await expect(flushed).rejects.toThrow("WAL sync failed");
  await backend.close();
});

test("flush follows the in-flight publication and close waits for its fence", async () => {
  let finishApply!: () => void;
  let finishFence!: () => void;
  const fence = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finishFence = resolve;
      }),
  );
  const apply = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finishApply = resolve;
      }),
  );
  const backend = await open(
    surface({
      manifestRead: vi.fn(async () => undefined),
      fieldAuthor: vi.fn(async () => ({
        groupId: { bytes: Uint8Array.of(1), key: "group" },
        result: "null",
        update: Uint8Array.of(2),
      })),
      fenceWrite: fence,
    }),
    address,
    apply,
  );

  const authored = group(backend);
  const flushed = backend.flush();
  await vi.waitFor(() => expect(apply).toHaveBeenCalledOnce());
  expect(fence).not.toHaveBeenCalled();
  const closed = backend.close();
  finishApply();
  await authored;
  await vi.waitFor(() => expect(fence).toHaveBeenCalledOnce());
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
    async () => undefined,
  );

  const first = backend.flush();
  const second = backend.flush();
  const closing = backend.close();
  const firstFailed = expect(first).rejects.toThrow("first WAL sync failed");
  const closingFailed = expect(closing).rejects.toThrow("first WAL sync failed");
  await vi.waitFor(() => expect(fence).toHaveBeenCalledTimes(2));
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
    async () => undefined,
  );

  await backend.close();
  expect(fence).not.toHaveBeenCalled();
  await expect(backend.flush()).rejects.toSatisfy(closed);
});

test("a field handle reads only through its containers, never a raw wire request", async () => {
  const backend = await open(
    surface({ manifestRead: vi.fn(async () => undefined) }),
    address,
    async () => undefined,
  );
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
    async () => undefined,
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
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  expect(backend.status.get().draft).toBe(true);
  pending = false;
  settle(false);
  await vi.waitFor(() => expect(backend.status.get().draft).toBe(false));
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
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  settle(false);
  await vi.waitFor(() => expect(hasPending).toHaveBeenCalledTimes(2));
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
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  settle(false);
  await vi.waitFor(() => expect(pendingReads).toBe(2));
  pending = false;
  settle(false);
  resolveInFlight!(true);
  await vi.waitFor(() => expect(pendingReads).toBe(3));
  await vi.waitFor(() => expect(backend.status.get().draft).toBe(false));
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
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  pending = false;
  settle(true);
  await vi.waitFor(() => expect(backend.status.get().draft).toBe(false));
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
    async () => undefined,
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
  await vi.waitFor(() => expect(backend.status.get().draft).toBe(false));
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
    async () => undefined,
    (listener) => {
      emitEvent = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  subscribe(backend, (event) => events.push(event.type));
  emitEvent({ change: Change.wholesale(["documents"]), source: "local" });
  await vi.waitFor(() => expect(manifestReads).toBe(2));
  const eventsBeforeClose = events.length;
  const closing = backend.close();
  resolveManifest!({ epoch: 1, version: 2 });
  await closing;
  await Promise.resolve();
  expect(events.slice(eventsBeforeClose)).toEqual(["status"]);
});

test("a field close never reports ready again through a completed publication", async () => {
  const releases: Array<() => void> = [];
  let started!: () => void;
  const startedOne = new Promise<void>((resolve) => {
    started = resolve;
  });
  const backend = await open(
    surface({
      fieldAuthor: async () => {
        started();
        await new Promise<void>((resolve) => {
          releases.push(resolve);
        });
        return {
          groupId: { bytes: Uint8Array.of(1), key: "group" },
          result: "null",
          update: Uint8Array.of(2),
        };
      },
      fieldHas: vi.fn(async () => false),
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    async () => undefined,
  );
  const statuses: FieldStatus[] = [];
  subscribe(backend, (event) => {
    if (event.type === "status") statuses.push(event.value);
  });

  // The group is fenced by close, so its finish races the close that clears it.
  const first = group(backend);
  await expect(group(backend)).rejects.toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
  await startedOne;
  const beforeClose = statuses.length;
  const closing = backend.close();
  releases[0]!();
  await first;
  await closing;

  const afterClose = statuses.slice(beforeClose);
  expect(afterClose.length).toBeGreaterThan(0);
  expect(afterClose.map((status) => status.lifecycle)).toEqual(afterClose.map(() => "closed"));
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
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  subscribe(backend, (event) => events.push(event.type));
  settle(false);
  await vi.waitFor(() => expect(reads).toBe(2));
  const eventsBeforeClose = events.length;
  const closing = backend.close();
  pending = false;
  resolvePending!(false);
  await closing;
  await Promise.resolve();
  expect(events.slice(eventsBeforeClose)).toEqual(["status"]);
});

test("native field settlement cannot clear an active publication", async () => {
  let resolveExecute!: (value: {
    groupId: { bytes: Uint8Array; key: string };
    result: "null";
    update: Uint8Array;
  }) => void;
  let settle!: (rejected: boolean) => void;
  const backend = await open(
    surface({
      fieldAuthor: () =>
        new Promise((resolve) => {
          resolveExecute = resolve;
        }),
      fieldHas: vi.fn(async () => false),
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  const publishing = group(backend);
  await vi.waitFor(() => expect(backend.status.get().draft).toBe(true));
  settle(false);
  await Promise.resolve();
  expect(backend.status.get().draft).toBe(true);
  resolveExecute!({
    groupId: { bytes: Uint8Array.of(1), key: "group" },
    result: "null",
    update: Uint8Array.of(2),
  });
  await publishing;
  await backend.close();
});

test("native field close rejects new work while an existing publication drains", async () => {
  let resolveExecute!: (value: {
    groupId: { bytes: Uint8Array; key: string };
    result: "null";
    update: Uint8Array;
  }) => void;
  const execute = vi.fn(
    () =>
      new Promise<{
        groupId: { bytes: Uint8Array; key: string };
        result: "null";
        update: Uint8Array;
      }>((resolve) => {
        resolveExecute = resolve;
      }),
  );
  const read = vi.fn(async () => "null");
  const backend = await open(
    surface({
      fieldAuthor: execute,
      fieldHas: vi.fn(async () => false),
      manifestRead: vi.fn(async () => ({ epoch: 1, version: 1 })),
      fieldRead: read,
      fieldVisibility: vi.fn(async () => forged({})),
    }),
    address,
    async () => undefined,
  );
  const existing = group(backend);
  await vi.waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
  const closing = backend.close();

  await expect(group(backend)).rejects.toSatisfy(closed);
  await expect(backend.root.get({ key: "" })).rejects.toSatisfy(closed);
  await expect(backend.flush()).rejects.toSatisfy(closed);
  await expect(
    backend.group.visibility.assign({
      targetGroupId: { bytes: new Uint8Array([1]).buffer, key: "group" },
      visible: true,
    }),
  ).rejects.toSatisfy(closed);
  expect(execute).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledTimes(0);

  resolveExecute!({
    groupId: { bytes: Uint8Array.of(1), key: "group" },
    result: "null",
    update: Uint8Array.of(2),
  });
  await existing;
  await closing;
  expect(execute).toHaveBeenCalledTimes(1);
  await expect(backend.flush()).rejects.toSatisfy(closed);
});

test("native field status stays draft until its durable group settles", async () => {
  let pending = true;
  const backend = await open(
    surface({
      fieldAuthor: async () => ({
        groupId: { bytes: Uint8Array.of(1), key: "group" },
        result: "null",
        update: Uint8Array.of(2),
      }),
      fieldHas: async () => pending,
      manifestRead: async () => ({ epoch: 1, version: 1 }),
      fieldRead: async () => "null",
      fieldVisibility: async () => forged({}),
    }),
    address,
    async () => undefined,
  );
  expect(backend.status.get().draft).toBe(true);
  pending = false;
  const events: Array<{ type: string; value?: { draft: boolean } }> = [];
  subscribe(backend, (event) => events.push(event));
  await group(backend);
  expect(backend.status.get().draft).toBe(false);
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
  const backend = await open(surface(store), address, async () => undefined);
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

test("native field publication drives the local status, flush, and change boundary", async () => {
  let finishApply: (() => void) | undefined;
  let committed: ((commit: Commit) => void) | undefined;
  let materialized = '"1"';
  let version = 1;
  const apply = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finishApply = resolve;
      }),
  );
  const execute = vi.fn(async () => ({
    groupId: { bytes: Uint8Array.of(5), key: "cg_group" },
    result: "null",
    update: Uint8Array.of(6, 7),
  }));
  const backend = await open<"count">(
    surface({
      manifestRead: vi.fn(async () => ({ epoch: 4, version })),
      fieldRead: vi.fn(async () => materialized),
      fieldAuthor: execute,
    }),
    counter,
    apply,
    (listener) => {
      committed = listener;
      return () => {
        committed = undefined;
      };
    },
  );
  const events: unknown[] = [];
  let observed: Promise<unknown> | undefined;
  let publicationSettled = false;
  subscribe(backend, (event) => {
    events.push(event);
    if (event.type !== "change") return;
    expect(publicationSettled).toBe(true);
    observed = Promise.all([backend.root.get(), Promise.resolve(backend.status.get())]);
  });
  const published = group(backend);
  void published.then(() => {
    publicationSettled = true;
  });
  await vi.waitFor(() => expect(apply).toHaveBeenCalledOnce());
  expect(backend.status.get().draft).toBe(true);
  let flushed = false;
  void backend.flush().then(() => {
    flushed = true;
  });
  await Promise.resolve();
  expect(flushed).toBe(false);
  materialized = '"2"';
  version = 2;
  committed?.({ change: rowChange("documents:1"), source: "local" });
  expect(events).not.toContainEqual({ type: "change" });
  finishApply?.();
  await expect(published).resolves.toEqual({
    id: { bytes: Uint8Array.of(5).buffer, key: "cg_group" },
    result: null,
  });
  await backend.flush();
  expect(events).toContainEqual({ type: "change" });
  expect(backend.status.get()).toEqual({ lifecycle: "ready", draft: false, error: null });
  await expect(observed).resolves.toEqual([2n, { lifecycle: "ready", draft: false, error: null }]);
  expect(execute).toHaveBeenCalledOnce();
});

test("native field fallback change callbacks begin after local publication settles", async () => {
  const execute = vi.fn(async () => ({
    groupId: { bytes: Uint8Array.of(5), key: "cg_group" },
    result: "null",
    update: Uint8Array.of(6, 7),
  }));
  const backend = await open(
    surface({
      manifestRead: vi.fn(async () => ({ epoch: 4, version: 1 })),
      fieldRead: vi.fn(async () => '"committed"'),
      fieldAuthor: execute,
    }),
    address,
    async () => undefined,
  );
  const observed: Array<{ settled: boolean; status: unknown }> = [];
  let settled = false;
  subscribe(backend, (event) => {
    if (event.type !== "change") return;
    observed.push({ settled, status: backend.status.get() });
  });
  const published = group(backend);
  void published.then(() => {
    settled = true;
  });
  await published;
  await vi.waitFor(() => expect(observed).toHaveLength(1));
  expect(observed).toEqual([
    { settled: true, status: { lifecycle: "ready", draft: false, error: null } },
  ]);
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
    async () => undefined,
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
  await vi.waitFor(() =>
    expect(observed).toEqual([[1n, { lifecycle: "ready", draft: false, error: null }]]),
  );

  materialized = '"2"';
  epoch = 5;
  version = 1;
  committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  await vi.waitFor(() =>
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

test("a remote commit landing during a group that then fails is still announced", async () => {
  let committed: ((commit: Commit) => void) | undefined;
  let version = 1;
  let fail!: (error: Error) => void;
  const backend = await open(
    surface({
      fieldAuthor: () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
      manifestRead: vi.fn(async () => ({ epoch: 1, version })),
      fieldRead: vi.fn(async () => "null"),
    }),
    address,
    async () => undefined,
    (listener) => {
      committed = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  subscribe(backend, (event) => events.push(event.type));

  const publishing = group(backend);
  version = 2;
  committed?.({ change: Change.wholesale(["documents"]), source: "remote" });
  await vi.waitFor(() => expect(fail).toBeDefined());
  fail(new Error("refused"));
  await expect(publishing).rejects.toThrow("refused");

  await vi.waitFor(() => expect(events).toContain("change"));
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
    async () => undefined,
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
  const field = await open<"text">(
    surface(native),
    textAddress,
    async () => undefined,
    (listener) => {
      committed = listener;
      return () => {
        committed = undefined;
      };
    },
  );
  const changes: number[] = [];
  field.change.subscribe({ listener: () => changes.push(changes.length) });
  const pageArgs = { paginationOpts: { numItems: 1, cursor: null } };
  await expect(field.root.list(pageArgs)).resolves.toMatchObject({ page: [] });

  epoch = 5;
  committed?.({ change: Change.wholesale(["documents"]), source: "local" });
  await vi.waitFor(() => expect(changes).toEqual([0]));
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
    async () => undefined,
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
    async () => undefined,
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
  await vi.waitFor(() => expect(manifests).toHaveBeenCalledTimes(3));
  await vi.waitFor(() => expect(changes).toHaveLength(2));
});

test("visibility publication has an isolated authorized lifecycle", async () => {
  let finishApply: (() => void) | undefined;
  const apply = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finishApply = resolve;
      }),
  );
  const encode = vi.fn(async () => ({
    groupId: { bytes: Uint8Array.of(11), key: "cg_group" },
    operationId: { bytes: Uint8Array.of(12), key: "ci_operation" },
    update: Uint8Array.of(13, 14),
  }));
  const backend = await open(
    surface({
      manifestRead: vi.fn(async () => ({ epoch: 4 })),
      fieldRead: vi.fn(),
      fieldAuthor: vi.fn(),
      fieldVisibility: encode,
    }),
    address,
    apply,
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
  const targetGroupId = token(10, "cg_target");
  const publication = backend.group.visibility.assign({ targetGroupId, visible: false });
  await vi.waitFor(() => expect(apply).toHaveBeenCalledOnce());
  expect(backend.status.get().draft).toBe(true);
  expect(encode).toHaveBeenCalledWith(
    address,
    { bytes: Uint8Array.of(10), key: "cg_target" },
    false,
  );
  new Uint8Array(targetGroupId.bytes)[0] = 99;
  let flushed = false;
  void backend.flush().then(() => {
    flushed = true;
  });
  await Promise.resolve();
  expect(flushed).toBe(false);
  finishApply?.();
  await expect(publication).resolves.toEqual({
    id: { bytes: Uint8Array.of(11).buffer, key: "cg_group" },
    operationId: { bytes: Uint8Array.of(12).buffer, key: "ci_operation" },
  });
  await backend.flush();
  expect(events).toContainEqual({ type: "change" });
  expect(backend.status.get()).toEqual({ lifecycle: "ready", draft: false, error: null });
  Reflect.deleteProperty(globalThis, "reportError");
  expect(reported.length).toBeGreaterThan(0);
});
