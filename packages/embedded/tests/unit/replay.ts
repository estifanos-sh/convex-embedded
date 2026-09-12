import { describe, expect, test } from "vitest";

import {
  progress,
  replayConsume,
  replayTokenHash,
  replayWrite,
} from "../../src/component/protocol";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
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
    if (table === "replicas" && index === "by_identity_and_replicaid") {
      return all.filter(
        (row) => row.identity === values.identity && row.replicaId === values.replicaId,
      );
    }
    if (table === "mutations" && index === "by_identity_and_replica_and_commitseq") {
      return all
        .filter(
          (row) =>
            row.identity === values.identity &&
            row.replicaId === values.replicaId &&
            (values.commitSeq === undefined ||
              BigInt(row.commitSeq as bigint) <= BigInt(values.commitSeq as bigint)),
        )
        .sort((a, b) => Number(BigInt(a.commitSeq as bigint) - BigInt(b.commitSeq as bigint)));
    }
    if (table === "replays") {
      if (index === "by_tokenhash") return all.filter((row) => row.tokenHash === values.tokenHash);
      if (index === "by_expiresat")
        return all.filter((row) => Number(row.expiresAt) < Number(values.expiresAt));
    }
    if (table === "captures") {
      if (index === "by_captureid") return all.filter((row) => row.captureId === values.captureId);
      if (index === "by_blobid") return all.filter((row) => row.blobId === values.blobId);
    }
    if (table === "blobs") return all.filter((row) => row.hash === values.hash);
    if (table === "chunks") return all.filter((row) => row.blobId === values.blobId);
    if (table === "snapshots") return all.filter((row) => row.blobId === values.blobId);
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
          lte(field: string, value: unknown): unknown;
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
          lte: (field: string, value: unknown) => {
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
    replicaId: "0123456789abcdef0123456789abcdef",
    commitSeq: 1n,
    consumedSeq: 0n,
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
    expect(state.table("chunks")).toHaveLength(1);
    expect(state.table("captures")).toHaveLength(1);

    await handler<null>(replayWrite)(ctx, input);
    expect(state.table("replays")).toHaveLength(1);
    expect(state.table("replicas")).toHaveLength(1);
    expect(state.table("chunks")).toHaveLength(1);
    expect(state.table("captures")).toHaveLength(1);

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
    expect(state.table("captures").map((row) => row.captureId)).toEqual(["live:0"]);
    expect(state.table("chunks")).toHaveLength(1);

    const blobId = state.table("blobs")[0]!._id as string;
    await state.db.insert("snapshots", {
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
    expect(state.table("captures")).toHaveLength(0);
    expect(state.table("blobs")).toHaveLength(1);
    expect(state.table("chunks")).toHaveLength(1);
  });
});

describe("replica settlement progress", () => {
  async function seed(
    state: ReturnType<typeof memory>,
    identity: string,
    replicaId: string,
    commitSeq: bigint,
  ) {
    await state.db.insert("replicas", { identity, replicaId, seenSeq: commitSeq, consumedSeq: 0n });
    await state.db.insert("mutations", {
      identity,
      replicaId,
      commitSeq,
      mutationId: `mutation:${identity}:${commitSeq}`,
      replayId: `replay:${identity}:${commitSeq}`,
      fingerprint: "fingerprint",
      logicalFingerprint: "logical",
      settlement: { outcome: "applied" },
    });
  }

  test("scopes pruning by server identity and replica", async () => {
    const state = memory();
    const ctx = { db: state.db };
    await seed(state, "identity-a", "0123456789abcdef0123456789abcdef", 1n);
    await seed(state, "identity-b", "0123456789abcdef0123456789abcdef", 1n);

    await handler(progress)(ctx, {
      identity: "identity-b",
      replicaId: "0123456789abcdef0123456789abcdef",
      consumedSeq: 1n,
    });

    expect(state.table("mutations").map((row) => row.identity)).toEqual(["identity-a"]);
  });

  test("raises progress monotonically and leaves invalid watermarks unchanged", async () => {
    const state = memory();
    const ctx = { db: state.db };
    await seed(state, "identity", "0123456789abcdef0123456789abcdef", 2n);

    await handler(progress)(ctx, {
      identity: "identity",
      replicaId: "0123456789abcdef0123456789abcdef",
      consumedSeq: 1n,
    });
    await handler(progress)(ctx, {
      identity: "identity",
      replicaId: "0123456789abcdef0123456789abcdef",
      consumedSeq: 0n,
    });
    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 2n, consumedSeq: 1n });

    await expect(
      handler(progress)(ctx, {
        identity: "identity",
        replicaId: "0123456789abcdef0123456789abcdef",
        consumedSeq: -1n,
      }),
    ).rejects.toThrow(/non-negative/);
    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 2n, consumedSeq: 1n });
  });

  test("rejects a mutation envelope whose receipt includes itself", async () => {
    const state = memory();
    const ctx = { db: state.db };

    await expect(
      handler(replayWrite)(ctx, {
        ...(await request("invalid", "request:invalid", readTime() + 60_000)),
        commitSeq: 3n,
        consumedSeq: 3n,
      }),
    ).rejects.toThrow(/cannot include/);
    expect(state.table("replicas")).toEqual([]);
  });

  test("rejects malformed replica identities before recording progress", async () => {
    const state = memory();
    const ctx = { db: state.db };
    for (const replicaId of [
      "",
      "0123456789abcdef0123456789abcde",
      "0123456789ABCDEF0123456789ABCDEF",
      "00000000000000000000000000000000",
      "client-1",
      "123",
    ]) {
      await expect(
        handler(progress)(ctx, { identity: "identity", replicaId, consumedSeq: 0n }),
      ).rejects.toThrow(/Replica ID/);
    }
    expect(state.table("replicas")).toEqual([]);
  });

  test("clamps idle progress to hosted progress", async () => {
    const state = memory();
    const ctx = { db: state.db };
    const replicaId = "0123456789abcdef0123456789abcdef";
    const otherReplicaId = "fedcba9876543210fedcba9876543210";
    for (const [identity, id] of [
      ["identity-a", replicaId],
      ["identity-b", otherReplicaId],
    ] as const) {
      await state.db.insert("replicas", { identity, replicaId: id, seenSeq: 3n, consumedSeq: 0n });
      for (const commitSeq of [1n, 2n, 3n]) {
        await state.db.insert("mutations", {
          identity,
          replicaId: id,
          commitSeq,
          mutationId: `mutation:${identity}:${commitSeq}`,
          replayId: `replay:${identity}:${commitSeq}`,
          fingerprint: "fingerprint",
          logicalFingerprint: "logical",
          settlement: { outcome: "applied" },
        });
      }
    }

    await handler(progress)(ctx, { identity: "identity-a", replicaId, consumedSeq: 9n });
    await handler(progress)(ctx, {
      identity: "identity-c",
      replicaId: "abcdef0123456789abcdef0123456789",
      consumedSeq: 9n,
    });

    expect(state.table("replicas")).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          identity: "identity-a",
          replicaId,
          seenSeq: 3n,
          consumedSeq: 3n,
        }),
        expect.objectContaining({
          identity: "identity-b",
          replicaId: otherReplicaId,
          seenSeq: 3n,
          consumedSeq: 0n,
        }),
      ]),
    );
    expect(state.table("mutations").map((row) => row.identity)).toEqual([
      "identity-b",
      "identity-b",
      "identity-b",
    ]);
    expect(state.table("replicas")).not.toContainEqual(
      expect.objectContaining({ identity: "identity-c" }),
    );
  });

  test("accepts a stale envelope using the stored consumed watermark", async () => {
    const state = memory();
    const ctx = { db: state.db };
    await state.db.insert("replicas", {
      identity: "identity",
      replicaId: "0123456789abcdef0123456789abcdef",
      seenSeq: 80n,
      consumedSeq: 79n,
    });

    await handler(replayWrite)(ctx, {
      ...(await request("stale", "request:stale", readTime() + 60_000)),
      identity: "identity",
      commitSeq: 80n,
      consumedSeq: 0n,
    });

    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 80n, consumedSeq: 79n });
  });

  test("rejects progress outside the supported in-flight window", async () => {
    const state = memory();
    const ctx = { db: state.db };
    await state.db.insert("replicas", {
      identity: "identity",
      replicaId: "0123456789abcdef0123456789abcdef",
      seenSeq: 65n,
      consumedSeq: 0n,
    });

    await expect(
      handler(progress)(ctx, {
        identity: "identity",
        replicaId: "0123456789abcdef0123456789abcdef",
        consumedSeq: 0n,
      }),
    ).rejects.toThrow(/in-flight window/);
    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 65n, consumedSeq: 0n });
  });
});
