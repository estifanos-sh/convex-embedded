import { describe, expect, test } from "vite-plus/test";

import { replayConsume, replayTokenHash, replayWrite } from "../../src/component/protocol";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/protocol";
import { read as readTime } from "../testkit/time";

function handler<T>(registered: unknown): (ctx: unknown, args: unknown) => Promise<T> {
  return (registered as { _handler: (ctx: unknown, args: unknown) => Promise<T> })._handler;
}

function memory() {
  const tables = new Map<string, Map<string, Record<string, unknown>>>();
  let nextId = 0;
  const rows = (table: string) => tables.get(table) ?? new Map<string, Record<string, unknown>>();
  const select = (table: string, index: string, values: Record<string, unknown>) => {
    const all = [...rows(table).values()];
    if (table === "clients") return all.filter((row) => row.clientId === values.clientId);
    if (table === "replays") {
      if (index === "by_tokenhash") return all.filter((row) => row.tokenHash === values.tokenHash);
      if (index === "by_clientid_and_requestid_and_functionname") {
        return all.filter(
          (row) =>
            row.clientId === values.clientId &&
            row.requestId === values.requestId &&
            row.functionName === values.functionName,
        );
      }
      if (index === "by_expiresat")
        return all.filter((row) => Number(row.expiresAt) < Number(values.expiresAt));
    }
    if (table === "revisionStaging") {
      if (index === "by_captureid") return all.filter((row) => row.captureId === values.captureId);
      if (index === "by_blobid") return all.filter((row) => row.blobId === values.blobId);
    }
    if (table === "blobs") return all.filter((row) => row.hash === values.hash);
    if (table === "blobChunks") return all.filter((row) => row.blobId === values.blobId);
    if (table === "revisionCrdt") return all.filter((row) => row.blobId === values.blobId);
    return [];
  };
  const db = {
    get: async (table: string, id: string) => rows(table).get(id) ?? null,
    insert: async (table: string, value: Record<string, unknown>) => {
      const id = `${table}:${++nextId}`;
      const row = { ...value, _id: id, _creationTime: nextId };
      const target = rows(table);
      target.set(id, row);
      tables.set(table, target);
      return id;
    },
    replace: async (table: string, id: string, value: Record<string, unknown>) => {
      const target = rows(table);
      target.set(id, { ...value, _id: id, _creationTime: target.get(id)?._creationTime ?? 0 });
      tables.set(table, target);
    },
    patch: async (table: string, id: string, value: Record<string, unknown>) => {
      const target = rows(table);
      target.set(id, { ...target.get(id), ...value });
      tables.set(table, target);
    },
    delete: async (table: string, id: string) => rows(table).delete(id),
    query: (table: string) => ({
      withIndex: (
        index: string,
        range: (query: {
          eq(field: string, value: unknown): unknown;
          lt(field: string, value: unknown): unknown;
        }) => unknown,
      ) => {
        const values: Record<string, unknown> = {};
        const query = {
          eq: (field: string, value: unknown) => {
            values[field] = value;
            return query;
          },
          lt: (field: string, value: unknown) => {
            values[field] = value;
            return query;
          },
        };
        range(query);
        const chain = {
          unique: async () => select(table, index, values)[0] ?? null,
          first: async () => select(table, index, values)[0] ?? null,
          take: async (limit: number) => select(table, index, values).slice(0, limit),
          order: () => chain,
        };
        return chain;
      },
    }),
    vars: { commitTs: 1 },
  };
  return { db, table: (name: string) => [...rows(name).values()] };
}

async function checkpoint() {
  const bytes = new Uint8Array([1, 2, 3]).buffer;
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return {
    rowId: "documents:1",
    ordinal: 0,
    operation: "create" as const,
    table: "documents",
    snapshots: [
      {
        field: "body",
        kind: "text" as const,
        bytes,
        hash: Array.from(new Uint8Array(digest), (value) =>
          value.toString(16).padStart(2, "0"),
        ).join(""),
      },
    ],
  };
}

async function request(
  replayId: string,
  requestId: string,
  expiresAt: number,
  checkpoints?: Awaited<ReturnType<typeof checkpoint>>[],
) {
  return {
    tokenHash: await replayTokenHash(requestId, "documents:write"),
    kind: "push" as const,
    clientId: "client:1",
    requestId,
    functionName: "documents:write",
    mutationId: replayId,
    replayId,
    fingerprint: replayId,
    logicalFingerprint: replayId,
    resultHash: replayId,
    mutationTime: 1,
    randomSeed: replayId,
    reads: [],
    inserts: [],
    schedules: [],
    uploads: [],
    crdt: [],
    revisionCheckpoints: checkpoints ?? [await checkpoint()],
    runtime: {
      schemaHash: "schema",
      moduleGraphHash: "modules",
      contractId: CURRENT_WIRE_CONTRACT_ID,
    },
    expiresAt,
  };
}

describe("replay revision captures", () => {
  test("stores bytes once, hydrates them only while consuming, and accepts an identical retry", async () => {
    const state = memory();
    const ctx = { db: state.db };
    const input = await request("replay:1", "request:1", readTime() + 60_000);
    await handler<null>(replayWrite)(ctx, input);

    const replay = state.table("replays")[0]!;
    const reference = (replay.revisionCheckpoints as Array<Record<string, unknown>>)[0]!;
    expect(reference.snapshots).toEqual([expect.objectContaining({ field: "body", kind: "text" })]);
    expect((reference.snapshots as Array<Record<string, unknown>>)[0]).not.toHaveProperty("bytes");
    expect(state.table("blobChunks")).toHaveLength(1);
    expect(state.table("revisionStaging")).toHaveLength(1);

    await handler<null>(replayWrite)(ctx, input);
    expect(state.table("blobChunks")).toHaveLength(1);
    expect(state.table("revisionStaging")).toHaveLength(1);

    const consumed = await handler<Record<string, unknown> | null>(replayConsume)(ctx, {
      requestId: "request:1",
      functionName: "documents:write",
    });
    const consumedCheckpoint = (
      consumed!.revisionCheckpoints as Array<Record<string, unknown>>
    )[0]!;
    expect(consumedCheckpoint.rowId).toBe("documents:1");
    expect(
      (consumedCheckpoint.snapshots as Array<Record<string, unknown>>)[0]!.bytes,
    ).toBeInstanceOf(ArrayBuffer);
    await expect(
      handler<Record<string, unknown> | null>(replayConsume)(ctx, {
        requestId: "request:1",
        functionName: "documents:write",
      }),
    ).resolves.toBeNull();
  });

  test("replay expiry removes only unreferenced capture blobs", async () => {
    const state = memory();
    const ctx = { db: state.db };
    const source = await checkpoint();
    await handler<null>(replayWrite)(
      ctx,
      await request("expired", "request:expired", readTime() + 60_000, [source]),
    );
    await handler<null>(replayWrite)(
      ctx,
      await request("live", "request:live", readTime() + 60_000, [source]),
    );
    const expired = state.table("replays").find((row) => row.replayId === "expired")!;
    expired.expiresAt = 0;

    await handler<null>(replayWrite)(
      ctx,
      await request("trigger", "request:trigger", readTime() + 60_000, []),
    );
    expect(state.table("revisionStaging").map((row) => row.captureId)).toEqual(["live:0"]);
    expect(state.table("blobChunks")).toHaveLength(1);

    const blobId = state.table("blobs")[0]!._id as string;
    await state.db.insert("revisionCrdt", {
      revId: "retained",
      field: "body",
      kind: "text",
      blobId,
    });
    state.table("replays").find((row) => row.replayId === "live")!.expiresAt = 0;
    await handler<null>(replayWrite)(
      ctx,
      await request("trigger:2", "request:trigger:2", readTime() + 60_000, []),
    );
    expect(state.table("revisionStaging")).toHaveLength(0);
    expect(state.table("blobs")).toHaveLength(1);
    expect(state.table("blobChunks")).toHaveLength(1);
  });
});
