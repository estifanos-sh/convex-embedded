import { readFileSync } from "node:fs";

import { expect, test, vi } from "vitest";

import { bindField, type FieldStatus } from "../../src/merge/binding";
import { openDocument, openNativeFieldBackend } from "../../src/runtime/field";
import type { DiagnosticEvent } from "../../src/runtime/events";
import { StoreAdapter } from "../../src/storage/binding";

const contract = JSON.parse(
  readFileSync(
    new URL("../../../../protocol/merge/binding/materialized-read.json", import.meta.url),
    "utf8",
  ),
) as {
  bounds: { maximumPageItems: number };
  selectorShapes: { textMarkGetAndList: string[] };
};

const token = (byte: number, key = `token-${byte}`) => ({
  bytes: Uint8Array.of(byte).buffer,
  key,
});

const address = {
  table: "documents",
  rowId: "documents:1",
  field: "body",
  kind: "doc",
} as const;

test("document fields apply an authored group through the replicated mutation boundary", async () => {
  const query = vi.fn(async () => ({
    field: "body",
    kind: "docField" as const,
    rowId: "documents:1",
    table: "documents",
  }));
  const mutation = vi.fn(async () => null);
  const execute = vi.fn(async () => ({
    groupId: { bytes: Uint8Array.of(5), key: "cg_group" },
    result: null,
    update: Uint8Array.of(6, 7),
  }));
  const capability = {} as never;
  const apply = {} as never;
  const release = vi.fn();
  const watchQuery = vi.fn(() => ({ onUpdate: () => release }));
  const field = await openDocument(
    { mutation, query, watchQuery } as never,
    { apply, args: { id: "documents:1" }, capability },
    async (resolved, commit) =>
      await openNativeFieldBackend(
        {
          mergeFieldAuthorExecute: execute,
          mergeManifestRead: vi.fn(async () => ({ epoch: 1n })),
          mergeMaterializedRead: vi.fn(),
        } as never,
        resolved,
        commit,
      ),
  );

  await field.group.create((group) => {
    group.map.assign({ target: group.root, key: "title", value: "durable" });
    return null;
  });

  expect(query).toHaveBeenCalledWith(capability, { id: "documents:1" });
  expect(mutation).toHaveBeenCalledWith(apply, {
    id: "documents:1",
    update: Uint8Array.of(6, 7).buffer,
  });
  expect(watchQuery).toHaveBeenCalledWith(capability, { id: "documents:1" });
  expect(release).not.toHaveBeenCalled();
  await field.close();
  expect(release).toHaveBeenCalledOnce();
});

test("an authorized field opens at epoch zero before its first causal operation", async () => {
  const backend = await openNativeFieldBackend(
    {
      mergeManifestRead: vi.fn(async () => undefined),
      mergeMaterializedRead: vi.fn(async () => JSON.stringify({ type: "null" })),
    } as never,
    address,
    async () => undefined,
  );

  expect(backend.epoch()).toBe(0n);
  await expect(
    backend.read({
      address: { kind: "map", ref: null },
      args: { key: "title" },
      method: "get",
    } as never),
  ).resolves.toBe(null);
  await backend.close();
});

test("native field status clears when an applied settlement arrives without table changes", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  const backend = await openNativeFieldBackend(
    {
      mergeFieldHasPending: vi.fn(async () => pending),
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
    address,
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  expect(backend.status().dirty).toBe(true);
  pending = false;
  settle(false);
  await vi.waitFor(() => expect(backend.status().dirty).toBe(false));
  await backend.close();
});

test("native field applied settlement preserves dirty while durable work remains", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  const hasPending = vi.fn(async () => pending);
  const backend = await openNativeFieldBackend(
    {
      mergeFieldHasPending: hasPending,
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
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
  expect(backend.status().dirty).toBe(true);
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
  const backend = await openNativeFieldBackend(
    {
      mergeFieldHasPending: hasPending,
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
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
  await vi.waitFor(() => expect(backend.status().dirty).toBe(false));
  await backend.close();
});

test("native field rejection still refreshes pending without refusal APIs", async () => {
  let pending = true;
  let settle!: (rejected: boolean) => void;
  const hasPending = vi.fn(async () => pending);
  const backend = await openNativeFieldBackend(
    {
      mergeFieldHasPending: hasPending,
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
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
  await vi.waitFor(() => expect(backend.status().dirty).toBe(false));
  expect(hasPending).toHaveBeenCalledTimes(2);
  await backend.close();
});

test("native field settlement refreshes content and refusals on rejection", async () => {
  let pending = true;
  let version = 1n;
  let refused = 0;
  let settle!: (rejected: boolean) => void;
  const events: string[] = [];
  const backend = await openNativeFieldBackend(
    {
      mergeFieldHasPending: vi.fn(async () => pending),
      mergeRefusalCount: vi.fn(async () => refused),
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
    address,
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  backend.subscribe((event) => events.push(event.type));
  pending = false;
  version = 2n;
  refused = 1;
  settle(true);
  await vi.waitFor(() => {
    expect(backend.status().dirty).toBe(false);
    expect(backend.status().refused).toBe(1);
  });
  expect(events).toContain("change");
  await backend.close();
});

test("native field committed change does not emit after close begins", async () => {
  let resolveManifest!: (value: { epoch: bigint; version: bigint }) => void;
  let manifestReads = 0;
  let emitEvent!: (event: DiagnosticEvent) => void;
  const backend = await openNativeFieldBackend(
    {
      mergeFieldHasPending: vi.fn(async () => false),
      mergeManifestRead: vi.fn(async () => {
        manifestReads++;
        if (manifestReads === 1) return { epoch: 1n, version: 1n };
        return await new Promise<{ epoch: bigint; version: bigint }>((resolve) => {
          resolveManifest = resolve;
        });
      }),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
    address,
    async () => undefined,
    (listener) => {
      emitEvent = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  backend.subscribe((event) => events.push(event.type));
  emitEvent({
    at: 0,
    type: "data",
    source: "remote",
    changedTables: ["documents"],
    deletes: [],
    docWrites: [],
  });
  await vi.waitFor(() => expect(manifestReads).toBe(2));
  const eventsBeforeClose = events.length;
  const closing = backend.close();
  resolveManifest!({ epoch: 1n, version: 2n });
  await closing;
  await Promise.resolve();
  expect(events.slice(eventsBeforeClose)).toEqual(["status"]);
});

test("a field close never reports ready again through a completed publication", async () => {
  const releases: Array<() => void> = [];
  let started = 0;
  let bothStarted!: () => void;
  const startedBoth = new Promise<void>((resolve) => {
    bothStarted = resolve;
  });
  const backend = await openNativeFieldBackend(
    {
      mergeFieldAuthorExecute: async () => {
        started += 1;
        if (started === 2) bothStarted();
        await new Promise<void>((resolve) => {
          releases.push(resolve);
        });
        return {
          groupId: { bytes: Uint8Array.of(1), key: "group" },
          result: null,
          update: Uint8Array.of(2),
        };
      },
      mergeFieldHasPending: vi.fn(async () => false),
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
    address,
    async () => undefined,
  );
  const statuses: FieldStatus[] = [];
  backend.subscribe((event) => {
    if (event.type === "status") statuses.push(event.value);
  });

  // Both groups are fenced by close, so the first to finish races the close that clears them.
  const first = backend.execute({ commands: [], result: { type: "null" } } as never);
  const second = backend.execute({ commands: [], result: { type: "null" } } as never);
  await startedBoth;
  const beforeClose = statuses.length;
  const closing = backend.close();
  releases[0]!();
  await first;
  releases[1]!();
  await second;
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
  const backend = await openNativeFieldBackend(
    {
      mergeFieldHasPending: vi.fn(async () => {
        reads++;
        if (reads === 2) {
          return await new Promise<boolean>((resolve) => {
            resolvePending = resolve;
          });
        }
        return pending;
      }),
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
    address,
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  const events: string[] = [];
  backend.subscribe((event) => events.push(event.type));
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
    result: null;
    update: Uint8Array;
  }) => void;
  let settle!: (rejected: boolean) => void;
  const backend = await openNativeFieldBackend(
    {
      mergeFieldAuthorExecute: () =>
        new Promise((resolve) => {
          resolveExecute = resolve;
        }),
      mergeFieldHasPending: vi.fn(async () => false),
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => "null"),
    } as never,
    address,
    async () => undefined,
    undefined,
    (listener) => {
      settle = listener;
      return () => undefined;
    },
  );
  const publishing = backend.execute({ commands: [], result: { type: "null" } } as never);
  await vi.waitFor(() => expect(backend.status().dirty).toBe(true));
  settle(false);
  await Promise.resolve();
  expect(backend.status().dirty).toBe(true);
  resolveExecute!({
    groupId: { bytes: Uint8Array.of(1), key: "group" },
    result: null,
    update: Uint8Array.of(2),
  });
  await publishing;
  await backend.close();
});

test("native field close rejects new work while an existing publication drains", async () => {
  let resolveExecute!: (value: {
    groupId: { bytes: Uint8Array; key: string };
    result: null;
    update: Uint8Array;
  }) => void;
  const execute = vi.fn(
    () =>
      new Promise<{
        groupId: { bytes: Uint8Array; key: string };
        result: null;
        update: Uint8Array;
      }>((resolve) => {
        resolveExecute = resolve;
      }),
  );
  const read = vi.fn(async () => "null");
  const backend = await openNativeFieldBackend(
    {
      mergeFieldAuthorExecute: execute,
      mergeFieldHasPending: vi.fn(async () => false),
      mergeManifestRead: vi.fn(async () => ({ epoch: 1n, version: 1n })),
      mergeMaterializedRead: read,
      mergeFieldVisibilityEncode: vi.fn(async () => ({}) as never),
    } as never,
    address,
    async () => undefined,
  );
  const existing = backend.execute({ commands: [], result: { type: "null" } } as never);
  await vi.waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
  const closing = backend.close();

  await expect(
    backend.execute({ commands: [], result: { type: "null" } } as never),
  ).rejects.toThrow("Native field backend is closed");
  await expect(
    backend.read({ address: { kind: "map", ref: null }, method: "get", args: {} } as never),
  ).rejects.toThrow("Native field backend is closed");
  await expect(backend.flush()).rejects.toThrow("Native field backend is closed");
  await expect(
    backend.visibility({
      targetGroupId: { bytes: new Uint8Array([1]).buffer, key: "group" },
      visible: true,
    }),
  ).rejects.toThrow("Native field backend is closed");
  expect(execute).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledTimes(0);

  resolveExecute!({
    groupId: { bytes: Uint8Array.of(1), key: "group" },
    result: null,
    update: Uint8Array.of(2),
  });
  await existing;
  await closing;
  expect(execute).toHaveBeenCalledTimes(1);
  await expect(backend.flush()).rejects.toThrow("Native field backend is closed");
});

test("native field status stays dirty until its durable group settles", async () => {
  let pending = true;
  const backend = await openNativeFieldBackend(
    {
      mergeFieldAuthorExecute: async () => ({
        groupId: { bytes: Uint8Array.of(1), key: "group" },
        result: null,
        update: Uint8Array.of(2),
      }),
      mergeFieldHasPending: async () => pending,
      mergeManifestRead: async () => ({ epoch: 1n, version: 1n }),
      mergeMaterializedRead: async () => "null",
      mergeFieldVisibilityEncode: async () => ({}) as never,
    },
    address,
    async () => undefined,
  );
  expect(backend.status().dirty).toBe(true);
  pending = false;
  const events: Array<{ type: string; value?: { dirty: boolean } }> = [];
  backend.subscribe((event) => events.push(event));
  await backend.execute({ commands: [], result: { type: "null" } } as never);
  expect(backend.status().dirty).toBe(false);
  expect(events.some((event) => event.type === "status" && event.value?.dirty === false)).toBe(
    true,
  );
  await backend.close();
});

test("native field reads use the registered materialized-read wire values", async () => {
  expect(contract.bounds.maximumPageItems).toBe(64);
  const reads: string[] = [];
  const store = {
    mergeManifestRead: vi.fn(async () => ({ epoch: 7n })),
    mergeMaterializedRead: vi.fn(
      async (_table: string, _rowId: string, _field: string, request: string) => {
        reads.push(request);
        return JSON.stringify({
          page: [
            {
              key: "nested",
              operationId: { bytes: [1, 2], key: "ci_operation" },
              value: {
                type: "object",
                entries: [
                  { key: "count", value: { type: "integer", value: "9007199254740993" } },
                  { key: "negativeZero", value: { type: "float", bits: "8000000000000000" } },
                  { key: "bytes", value: { type: "bytes", base64: "AP8=" } },
                  {
                    key: "child",
                    value: {
                      type: "container",
                      id: { bytes: [3, 4], key: "ci_container" },
                      kind: "tree",
                    },
                  },
                ],
              },
            },
          ],
          isDone: true,
          continueCursor: "",
        });
      },
    ),
  };
  const backend = await openNativeFieldBackend(store as never, address, async () => undefined);
  const ref = { id: token(9), kind: "map" } as const;
  const result = (await backend.read({
    address: { kind: "map", ref },
    method: "list",
    args: { paginationOpts: { numItems: 64, cursor: null } },
  })) as any;

  expect(backend.epoch()).toBe(7n);
  expect(JSON.parse(reads[0]!)).toEqual({
    address: { kind: "map", ref: { id: { bytes: [9], key: "token-9" }, kind: "map" } },
    method: "list",
    args: { paginationOpts: { numItems: 64, cursor: null } },
  });
  expect(result.page[0].operationId).toEqual({
    bytes: Uint8Array.from([1, 2]).buffer,
    key: "ci_operation",
  });
  expect(result.page[0].value.count).toBe(9007199254740993n);
  expect(Object.is(result.page[0].value.negativeZero, -0)).toBe(true);
  expect(new Uint8Array(result.page[0].value.bytes)).toEqual(Uint8Array.of(0, 255));
  expect(result.page[0].value.child).toEqual({
    id: { bytes: Uint8Array.from([3, 4]).buffer, key: "ci_container" },
    kind: "tree",
  });
});

test("native field input values and stable position indexes retain their exact types", async () => {
  const requests: unknown[] = [];
  const responses = ["true", '"18446744073709551615"', '{"parentNodeId":null,"index":"9"}'];
  const store = {
    mergeManifestRead: vi.fn(async () => ({ epoch: 1 })),
    mergeMaterializedRead: vi.fn(async (...args: unknown[]) => {
      requests.push(JSON.parse(args[3] as string));
      return responses.shift()!;
    }),
  };
  const backend = await openNativeFieldBackend(store as never, address, async () => undefined);
  const events: Array<{ type: string; value?: { dirty: boolean; refused: number } }> = [];
  backend.subscribe((event) => events.push(event));
  await expect(
    backend.read({
      address: { kind: "set", ref: null },
      method: "has",
      args: {
        value: {
          exact: 2n,
          float: Number.NaN,
          bytes: Uint8Array.of(5, 6).buffer,
        },
      },
    }),
  ).resolves.toBe(true);
  await expect(
    backend.read({
      address: { kind: "sequence", ref: null },
      method: "position.locate",
      args: { position: token(4) },
    }),
  ).resolves.toBe(18446744073709551615n);
  await expect(
    backend.read({
      address: { kind: "tree", ref: null },
      method: "position.locate",
      args: { position: token(5) },
    }),
  ).resolves.toEqual({ parentNodeId: null, index: 9n });
  expect(requests[0]).toEqual({
    address: { kind: "set", ref: null },
    method: "has",
    args: {
      value: {
        type: "object",
        entries: [
          { key: "bytes", value: { type: "bytes", base64: "BQY=" } },
          { key: "exact", value: { type: "integer", value: "2" } },
          { key: "float", value: { type: "float", bits: "7ff8000000000000" } },
        ],
      },
    },
  });
});

test("native text mark reads send selectors without scalar-identity fields", async () => {
  expect(contract.selectorShapes.textMarkGetAndList).toEqual(["operationId", "scalarOffset"]);
  const requests: unknown[] = [];
  const store = {
    mergeManifestRead: vi.fn(async () => ({ epoch: 1n })),
    mergeMaterializedRead: vi.fn(async (...args: unknown[]) => {
      requests.push(JSON.parse(args[3] as string));
      return requests.length === 1 ? "null" : '{"page":[],"isDone":true,"continueCursor":""}';
    }),
  };
  const backend = await openNativeFieldBackend(
    store as never,
    { ...address, kind: "text" },
    async () => undefined,
  );
  const operation = token(4, "ci_operation");
  const scalar = {
    bytes: Uint8Array.of(5).buffer,
    key: "cs_scalar",
    operationId: operation,
    scalarOffset: 0,
  };

  await expect(
    backend.read({
      address: { kind: "text", ref: null },
      method: "mark.get",
      args: { scalarId: scalar, key: "bold" },
    }),
  ).resolves.toBeNull();
  await expect(
    backend.read({
      address: { kind: "text", ref: null },
      method: "mark.list",
      args: { scalarId: scalar, paginationOpts: { numItems: 1, cursor: null } },
    }),
  ).resolves.toEqual({ page: [], isDone: true, continueCursor: "" });
  expect(requests).toEqual([
    {
      address: { kind: "text", ref: null },
      method: "mark.get",
      args: {
        scalarId: { operationId: { bytes: [4], key: "ci_operation" }, scalarOffset: 0 },
        key: "bold",
      },
    },
    {
      address: { kind: "text", ref: null },
      method: "mark.list",
      args: {
        scalarId: { operationId: { bytes: [4], key: "ci_operation" }, scalarOffset: 0 },
        paginationOpts: { numItems: 1, cursor: null },
      },
    },
  ]);
});

test("native change pages keep change tags distinct from tagged field values", async () => {
  const store = {
    mergeManifestRead: vi.fn(async () => ({ epoch: 7n })),
    mergeChangeList: vi.fn(async () => ({
      page: [
        {
          type: "map",
          version: "10",
          isLast: true,
          origin: {
            type: "authoring",
            groupKind: "ordinary",
            groupId: { bytes: [1], key: "cg_group" },
          },
          container: { kind: "map", ref: null },
          owners: [],
          key: "title",
          value: {
            key: "title",
            operationId: { bytes: [2], key: "ci_operation" },
            value: { type: "string", value: "Draft" },
          },
        },
        {
          type: "count",
          version: "11",
          isLast: true,
          origin: { type: "restore", previousEpoch: "6", epoch: "7" },
          container: { kind: "count", ref: null },
          owners: [],
          value: "9007199254740993",
        },
        {
          type: "container",
          version: "12",
          isLast: true,
          origin: { type: "baseline" },
          container: {
            kind: "tree",
            ref: { id: { bytes: [3], key: "ci_container" }, kind: "tree" },
          },
          owners: [{ kind: "map", ref: null }],
          state: "dormant",
        },
      ],
      isDone: true,
      continueCursor: "",
    })),
  };
  const backend = await openNativeFieldBackend(store as never, address, async () => undefined);

  const result = (await backend.read({
    address: { kind: "map", ref: null },
    method: "change.list",
    args: { paginationOpts: { numItems: 64, cursor: null } },
  })) as any;

  expect(result.page[0]).toMatchObject({
    type: "map",
    version: 10n,
    origin: { type: "authoring", groupId: { key: "cg_group" } },
    value: { value: "Draft", operationId: { key: "ci_operation" } },
  });
  expect(result.page[1]).toMatchObject({
    type: "count",
    version: 11n,
    origin: { type: "restore", previousEpoch: 6n, epoch: 7n },
    value: 9007199254740993n,
  });
  expect(result.page[2]).toMatchObject({
    type: "container",
    version: 12n,
    container: { ref: { id: { key: "ci_container" }, kind: "tree" } },
    state: "dormant",
  });
  expect(store.mergeChangeList).toHaveBeenCalledWith({
    table: "documents",
    rowId: "documents:1",
    field: "body",
    limit: 64,
  });
});

test("native field container activity and close stay local to the authorized address", async () => {
  const store = {
    mergeManifestRead: vi.fn(async () => ({ epoch: 3n })),
    mergeMaterializedRead: vi
      .fn()
      .mockResolvedValueOnce('"active"')
      .mockResolvedValueOnce('"dormant"')
      .mockResolvedValueOnce("null"),
  };
  const backend = await openNativeFieldBackend(store as never, address, async () => undefined);
  await expect(backend.container({ id: token(1), kind: "tree" })).resolves.toBe("active");
  await expect(backend.container({ id: token(2), kind: "tree" })).resolves.toBe("dormant");
  await expect(backend.container({ id: token(3), kind: "tree" })).resolves.toBeNull();
  expect(store.mergeMaterializedRead.mock.calls.map((call) => JSON.parse(call[3]))).toEqual([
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
  expect(backend.status()).toEqual({ lifecycle: "closed", dirty: false, error: null, refused: 0 });
  await expect(
    backend.read({ address: { kind: "map", ref: null }, method: "get", args: { key: "x" } }),
  ).rejects.toThrow("closed");
  await expect(backend.flush()).rejects.toThrow("closed");
  expect(() => backend.subscribe(() => undefined)).toThrow("closed");
});

test("native field refusal recovery reads, removes, and publishes its durable count", async () => {
  const refusal = {
    id: { bytes: Uint8Array.of(8), key: "cg_refused" },
    code: "limitExceeded" as const,
    cause: { code: "APPLICATION_REFUSED", message: "policy refused" },
  };
  const count = vi.fn().mockResolvedValueOnce(1).mockResolvedValueOnce(0);
  const store = {
    mergeManifestRead: vi.fn(async () => ({ epoch: 5n })),
    mergeMaterializedRead: vi.fn(),
    mergeRefusalCount: count,
    mergeRefusalGet: vi.fn(async () => refusal),
    mergeRefusalList: vi.fn(async () => ({ page: [refusal], isDone: true, continueCursor: "" })),
    mergeRefusalRemove: vi.fn(async () => true),
  };
  const backend = await openNativeFieldBackend(store as never, address, async () => undefined);
  const events: Array<{ type: string; value?: { dirty: boolean; refused: number } }> = [];
  backend.subscribe((event) => events.push(event));

  expect(backend.status().refused).toBe(1);
  await expect(
    backend.read({
      address: { kind: "map", ref: null },
      method: "refusal.get",
      args: { id: token(8, "cg_refused") },
    }),
  ).resolves.toEqual({
    id: { bytes: Uint8Array.of(8).buffer, key: "cg_refused" },
    code: "limitExceeded",
    cause: { code: "APPLICATION_REFUSED", message: "policy refused" },
  });
  await expect(
    backend.read({
      address: { kind: "map", ref: null },
      method: "refusal.list",
      args: { paginationOpts: { numItems: 1, cursor: null } },
    }),
  ).resolves.toEqual({
    page: [
      {
        id: { bytes: Uint8Array.of(8).buffer, key: "cg_refused" },
        code: "limitExceeded",
        cause: { code: "APPLICATION_REFUSED", message: "policy refused" },
      },
    ],
    isDone: true,
    continueCursor: "",
  });

  await backend.removeRefusal({ id: token(8, "cg_refused") });

  expect(store.mergeRefusalRemove).toHaveBeenCalledWith({
    table: "documents",
    rowId: "documents:1",
    field: "body",
    id: { bytes: Uint8Array.of(8), key: "cg_refused" },
  });
  expect(backend.status().refused).toBe(0);
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
  expect(events.filter((event) => event.type === "change")).toHaveLength(1);
  expect(events).toContainEqual({
    type: "status",
    value: { lifecycle: "ready", dirty: true, error: null, refused: 1 },
  });
  expect(events).toContainEqual({
    type: "status",
    value: { lifecycle: "ready", dirty: false, error: null, refused: 0 },
  });
});

test("missing and dependent refusal removal do not publish a change", async () => {
  const refusal = {
    id: { bytes: Uint8Array.of(8), key: "cg_refused" },
    code: "limitExceeded" as const,
    cause: { code: "APPLICATION_REFUSED", message: "policy refused" },
  };
  const missing = {
    mergeManifestRead: vi.fn(async () => ({ epoch: 5n })),
    mergeMaterializedRead: vi.fn(),
    mergeRefusalCount: vi.fn(async () => 0),
    mergeRefusalGet: vi.fn(async () => null),
    mergeRefusalList: vi.fn(),
    mergeRefusalRemove: vi.fn(async () => false),
  };
  const missingBackend = await openNativeFieldBackend(
    missing as never,
    address,
    async () => undefined,
  );
  const missingEvents: unknown[] = [];
  missingBackend.subscribe((event) => missingEvents.push(event));
  await missingBackend.removeRefusal({ id: token(8, "cg_refused") });
  expect(missing.mergeRefusalRemove).not.toHaveBeenCalled();
  expect(missingEvents).toEqual([]);

  const dependent = {
    ...missing,
    mergeRefusalGet: vi.fn(async () => refusal),
    mergeRefusalRemove: vi.fn(async () => {
      throw new Error("remove refusal descendants first");
    }),
  };
  const dependentBackend = await openNativeFieldBackend(
    dependent as never,
    address,
    async () => undefined,
  );
  const dependentEvents: Array<{ type: string }> = [];
  dependentBackend.subscribe((event) => dependentEvents.push(event));
  await expect(dependentBackend.removeRefusal({ id: token(8, "cg_refused") })).rejects.toThrow(
    "remove refusal descendants first",
  );
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
  expect(dependentEvents.filter((event) => event.type === "change")).toEqual([]);
});

test("storage exposes native primitives only when both are available", async () => {
  const capable = new StoreAdapter({
    mergeFieldHasPending: vi.fn(async () => false),
    mergeManifestRead: vi.fn(async () => ({ epoch: 2n })),
    mergeMaterializedRead: vi.fn(async () => "null"),
    mergeRefusalCount: vi.fn(async () => 0),
    mergeRefusalGet: vi.fn(async () => null),
    mergeRefusalList: vi.fn(async () => ({ page: [], isDone: true, continueCursor: "" })),
    mergeRefusalRemove: vi.fn(async () => false),
    mergeChangeList: vi.fn(async () => ({ page: [], isDone: true, continueCursor: "" })),
    mergeFieldAuthorExecute: vi.fn(),
    mergeFieldVisibilityEncode: vi.fn(),
  } as never);
  expect(capable.nativeField).toBeDefined();
  const backend = await openNativeFieldBackend(
    capable.nativeField!,
    address,
    async () => undefined,
  );
  expect(backend.epoch()).toBe(2n);

  const incomplete = new StoreAdapter({ mergeManifestRead: vi.fn() } as never);
  expect(incomplete.nativeField).toBeUndefined();
});

test("native field publication drives the local status, flush, and change boundary", async () => {
  let finishApply: (() => void) | undefined;
  let committed:
    | ((event: Parameters<import("../../src/runtime/events").DiagnosticEventListener>[0]) => void)
    | undefined;
  let materialized = '"before"';
  let version = 1n;
  const apply = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finishApply = resolve;
      }),
  );
  const execute = vi.fn(async () => ({
    groupId: { bytes: Uint8Array.of(5), key: "cg_group" },
    result: null,
    update: Uint8Array.of(6, 7),
  }));
  const backend = await openNativeFieldBackend(
    {
      mergeManifestRead: vi.fn(async () => ({ epoch: 4n, version })),
      mergeMaterializedRead: vi.fn(async () => materialized),
      mergeFieldAuthorExecute: execute,
    } as never,
    address,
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
  backend.subscribe((event) => {
    events.push(event);
    if (event.type !== "change") return;
    expect(publicationSettled).toBe(true);
    observed = Promise.all([
      backend.read({ address: { kind: "register", ref: null }, method: "get", args: {} }),
      Promise.resolve(backend.status()),
    ]);
  });
  const published = backend.execute({ commands: [], result: { type: "null" } });
  void published.then(() => {
    publicationSettled = true;
  });
  await vi.waitFor(() => expect(apply).toHaveBeenCalledOnce());
  expect(backend.status().dirty).toBe(true);
  let flushed = false;
  void backend.flush().then(() => {
    flushed = true;
  });
  await Promise.resolve();
  expect(flushed).toBe(false);
  materialized = '"committed"';
  version = 2n;
  committed?.({
    at: 1,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [{ table: "documents", id: "documents:1", row: {} }],
    source: "local",
    type: "data",
  });
  expect(events).not.toContainEqual({ type: "change" });
  finishApply?.();
  await expect(published).resolves.toEqual({
    id: { bytes: Uint8Array.of(5).buffer, key: "cg_group" },
    result: null,
  });
  await backend.flush();
  expect(events).toContainEqual({ type: "change" });
  expect(backend.status()).toEqual({ lifecycle: "ready", dirty: false, error: null, refused: 0 });
  await expect(observed).resolves.toEqual([
    "committed",
    { lifecycle: "ready", dirty: false, error: null, refused: 0 },
  ]);
  expect(execute).toHaveBeenCalledOnce();
});

test("native field fallback change callbacks begin after local publication settles", async () => {
  const execute = vi.fn(async () => ({
    groupId: { bytes: Uint8Array.of(5), key: "cg_group" },
    result: null,
    update: Uint8Array.of(6, 7),
  }));
  const backend = await openNativeFieldBackend(
    {
      mergeManifestRead: vi.fn(async () => ({ epoch: 4n, version: 1n })),
      mergeMaterializedRead: vi.fn(async () => '"committed"'),
      mergeFieldAuthorExecute: execute,
    } as never,
    address,
    async () => undefined,
  );
  const observed: Array<{ settled: boolean; status: unknown }> = [];
  let settled = false;
  backend.subscribe((event) => {
    if (event.type !== "change") return;
    observed.push({ settled, status: backend.status() });
  });
  const published = backend.execute({ commands: [], result: { type: "null" } });
  void published.then(() => {
    settled = true;
  });
  await published;
  await vi.waitFor(() => expect(observed).toHaveLength(1));
  expect(observed).toEqual([
    { settled: true, status: { lifecycle: "ready", dirty: false, error: null, refused: 0 } },
  ]);
});

test("native fields publish committed remote imports and restores for their table", async () => {
  let committed:
    | ((event: Parameters<import("../../src/runtime/events").DiagnosticEventListener>[0]) => void)
    | undefined;
  let materialized = '"before"';
  let epoch = 4n;
  let version = 1n;
  const backend = await openNativeFieldBackend(
    {
      mergeManifestRead: vi.fn(async () => ({ epoch, version })),
      mergeMaterializedRead: vi.fn(async () => materialized),
    } as never,
    address,
    async () => undefined,
    (listener) => {
      committed = listener;
      return () => {
        committed = undefined;
      };
    },
  );
  const observed: unknown[] = [];
  backend.subscribe((event) => {
    if (event.type !== "change") return;
    void Promise.all([
      backend.read({ address: { kind: "register", ref: null }, method: "get", args: {} }),
      Promise.resolve(backend.status()),
    ]).then((value) => observed.push(value));
  });

  materialized = '"after-import"';
  version = 2n;
  committed?.({
    at: 1,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [],
    source: "remote",
    type: "data",
  });
  await vi.waitFor(() =>
    expect(observed).toEqual([
      ["after-import", { lifecycle: "ready", dirty: false, error: null, refused: 0 }],
    ]),
  );

  materialized = '"after-restore"';
  epoch = 5n;
  version = 1n;
  committed?.({
    at: 2,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [],
    source: "remote",
    type: "data",
  });
  await vi.waitFor(() =>
    expect(observed).toEqual([
      ["after-import", { lifecycle: "ready", dirty: false, error: null, refused: 0 }],
      ["after-restore", { lifecycle: "ready", dirty: false, error: null, refused: 0 }],
    ]),
  );

  committed?.({
    at: 3,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [{ table: "documents", id: "documents:other", row: {} }],
    source: "remote",
    type: "data",
  });
  committed?.({
    at: 4,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [{ table: "documents", id: "documents:1", row: { otherField: "changed" } }],
    source: "remote",
    type: "data",
  });
  await Promise.resolve();
  expect(observed).toEqual([
    ["after-import", { lifecycle: "ready", dirty: false, error: null, refused: 0 }],
    ["after-restore", { lifecycle: "ready", dirty: false, error: null, refused: 0 }],
  ]);
});

test("native position capture sends canonical exact unsigned indexes", async () => {
  const requests: Array<{ args: { index: string } }> = [];
  const backend = await openNativeFieldBackend(
    {
      mergeManifestRead: vi.fn(async () => ({ epoch: 4n })),
      mergeMaterializedRead: vi.fn(
        async (_table: string, _rowId: string, _field: string, request: string) => {
          const parsed = JSON.parse(request) as { args: { index: string } };
          requests.push(parsed);
          return JSON.stringify({ bytes: [7], key: "cp_position" });
        },
      ),
    } as never,
    { ...address, kind: "text" },
    async () => undefined,
  );
  const field = bindField(backend, "text");

  await field.root.position.capture({ index: 0n, affinity: "left" });
  await field.root.position.capture({ index: 9_007_199_254_740_993n, affinity: "right" });
  await expect(field.root.position.capture({ index: -1n, affinity: "left" })).rejects.toThrow(
    "Position requires a bigint gap",
  );
  await expect(
    field.root.position.capture({ index: 0x1_0000_0000_0000_0000n, affinity: "left" }),
  ).rejects.toThrow("Position requires a bigint gap");
  expect(requests.map(({ args }) => args.index)).toEqual(["0", "9007199254740993"]);
});

test("restore stales a text handle and a fresh handle uses the new epoch", async () => {
  let committed:
    | ((event: Parameters<import("../../src/runtime/events").DiagnosticEventListener>[0]) => void)
    | undefined;
  let epoch = 4n;
  const authorOpen = vi.fn();
  const native = {
    mergeManifestRead: vi.fn(async () => ({ epoch, version: 1n })),
    mergeMaterializedRead: vi.fn(
      async (_table: string, _rowId: string, _field: string, request: string) => {
        const method = (JSON.parse(request) as { method: string }).method;
        if (method === "position.capture")
          return JSON.stringify({ bytes: [7], key: "cp_position" });
        if (method === "position.locate") return '"0"';
        return JSON.stringify({ page: [], isDone: true, continueCursor: "" });
      },
    ),
    mergeFieldAuthorOpen: authorOpen,
  };
  const textAddress = { ...address, kind: "text" } as const;
  const backend = await openNativeFieldBackend(
    native as never,
    textAddress,
    async () => undefined,
    (listener) => {
      committed = listener;
      return () => {
        committed = undefined;
      };
    },
  );
  const field = bindField(backend, "text");
  const position = token(7, "cp_position") as never;
  await expect(field.root.position.locate({ position })).resolves.toBe(0n);

  epoch = 5n;
  committed?.({
    at: 1,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [],
    source: "remote",
    type: "data",
  });
  await vi.waitFor(() => expect(backend.epoch()).toBe(5n));

  await expect(field.root.list({ paginationOpts: { numItems: 1, cursor: null } })).rejects.toThrow(
    "staleEpoch",
  );
  await expect(field.root.position.locate({ position })).rejects.toThrow("staleEpoch");
  await expect(
    field.group.create((group) => {
      group.text.insert({ target: group.root, at: { type: "start" }, text: "blocked" });
      return null;
    }),
  ).rejects.toThrow("staleEpoch");
  expect(authorOpen).not.toHaveBeenCalled();

  const fresh = bindField(
    await openNativeFieldBackend(native as never, textAddress, async () => undefined),
    "text",
  );
  await expect(fresh.root.position.locate({ position })).resolves.toBe(0n);
});

test("native field subscriptions stop idempotently and close detaches committed changes", async () => {
  let committed:
    | ((event: Parameters<import("../../src/runtime/events").DiagnosticEventListener>[0]) => void)
    | undefined;
  const backend = await openNativeFieldBackend(
    {
      mergeManifestRead: vi.fn(async () => ({ epoch: 4n })),
      mergeMaterializedRead: vi.fn(async () => '"ready"'),
    } as never,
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
  const stop = backend.subscribe((event) => calls.push(event));
  stop();
  stop();
  committed?.({
    at: 1,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [],
    source: "remote",
    type: "data",
  });
  await Promise.resolve();
  expect(calls).toEqual([]);

  const afterClose: unknown[] = [];
  backend.subscribe((event) => afterClose.push(event));
  await backend.close();
  expect(afterClose).toEqual([
    {
      type: "status",
      value: { lifecycle: "closed", dirty: false, error: null, refused: 0 },
    },
  ]);
  committed?.({
    at: 2,
    changedTables: ["documents"],
    deletes: [],
    docWrites: [],
    source: "remote",
    type: "data",
  });
  await Promise.resolve();
  expect(calls).toEqual([]);
  expect(afterClose).toEqual([
    {
      type: "status",
      value: { lifecycle: "closed", dirty: false, error: null, refused: 0 },
    },
  ]);
});

test("native field serializes manifest refreshes across consecutive remote transitions", async () => {
  let committed:
    | ((event: Parameters<import("../../src/runtime/events").DiagnosticEventListener>[0]) => void)
    | undefined;
  let resolveFirst: ((value: { epoch: bigint; version: bigint }) => void) | undefined;
  const first = new Promise<{ epoch: bigint; version: bigint }>((resolve) => {
    resolveFirst = resolve;
  });
  const manifests = vi
    .fn()
    .mockResolvedValueOnce({ epoch: 4n, version: 1n })
    .mockReturnValueOnce(first)
    .mockResolvedValueOnce({ epoch: 4n, version: 3n });
  const backend = await openNativeFieldBackend(
    { mergeManifestRead: manifests, mergeMaterializedRead: vi.fn(async () => '"latest"') } as never,
    address,
    async () => undefined,
    (listener) => {
      committed = listener;
      return () => undefined;
    },
  );
  const changes: unknown[] = [];
  backend.subscribe((event) => {
    if (event.type === "change") changes.push(event);
  });
  const transition = (at: number) =>
    committed?.({
      at,
      changedTables: ["documents"],
      deletes: [],
      docWrites: [],
      source: "remote",
      type: "data",
    });
  transition(1);
  transition(2);
  expect(manifests).toHaveBeenCalledTimes(2);
  resolveFirst?.({ epoch: 4n, version: 2n });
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
  const backend = await openNativeFieldBackend(
    {
      mergeManifestRead: vi.fn(async () => ({ epoch: 4n })),
      mergeMaterializedRead: vi.fn(),
      mergeFieldAuthorExecute: vi.fn(),
      mergeFieldVisibilityEncode: encode,
    },
    address,
    apply,
  );
  const events: unknown[] = [];
  backend.subscribe(() => {
    throw new Error("listener failure");
  });
  backend.subscribe((event) => events.push(event));
  const targetGroupId = token(10, "cg_target");
  const publication = backend.visibility({ targetGroupId, visible: false });
  await vi.waitFor(() => expect(apply).toHaveBeenCalledOnce());
  expect(backend.status().dirty).toBe(true);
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
  expect(backend.status()).toEqual({ lifecycle: "ready", dirty: false, error: null, refused: 0 });
});
