import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, describe, expect, test, vi } from "vitest";

import { commit, progress } from "../../src/component/protocol";
import { hashValue } from "../../src/lib/hash";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { settings } from "../testkit/merge/history";

function handler<T>(registered: unknown): (ctx: unknown, args: unknown) => Promise<T> {
  return (registered as { _handler: (ctx: unknown, args: unknown) => Promise<T> })._handler;
}

function memory() {
  const tables = new Map<string, Map<string, Record<string, unknown>>>();
  let nextId = 0;
  const rows = (table: string) => tables.get(table) ?? new Map<string, Record<string, unknown>>();
  const select = (
    table: string,
    index: string,
    values: Record<string, unknown> & { commitSeq?: { operator: "gt" | "lte"; value: bigint } },
  ) => {
    const all = [...rows(table).values()];
    if (table === "replicas" && index === "by_identity_and_replicaid") {
      return all.filter(
        (row) => row.identity === values.identity && row.replicaId === values.replicaId,
      );
    }
    if (table === "mutations" && index === "by_identity_and_replica_and_commitseq") {
      const bound = values.commitSeq;
      return all
        .filter(
          (row) =>
            row.identity === values.identity &&
            row.replicaId === values.replicaId &&
            (bound === undefined ||
              (bound.operator === "gt"
                ? BigInt(row.commitSeq as bigint) > bound.value
                : BigInt(row.commitSeq as bigint) <= bound.value)),
        )
        .sort((a, b) => Number(BigInt(a.commitSeq as bigint) - BigInt(b.commitSeq as bigint)));
    }
    if (table === "mutations" && index === "by_identity_and_replayid") {
      return all.filter(
        (row) => row.identity === values.identity && row.replayId === values.replayId,
      );
    }
    if (table === "mutations" && index === "by_identity_and_mutationid") {
      return all.filter(
        (row) => row.identity === values.identity && row.mutationId === values.mutationId,
      );
    }
    if (table === "replays") {
      if (index === "by_tokenhash") return all.filter((row) => row.tokenHash === values.tokenHash);
      if (index === "by_replicaid_and_mutationid")
        return all.filter(
          (row) => row.replicaId === values.replicaId && row.mutationId === values.mutationId,
        );
    }
    if (table === "blobs") return all.filter((row) => row.hash === values.hash);
    if (table === "chunks") return all.filter((row) => row.blobId === values.blobId);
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
          gt(field: string, value: bigint): unknown;
          lt(field: string, value: unknown): unknown;
          lte(field: string, value: bigint): unknown;
        }) => unknown,
      ) => {
        const values: Record<string, unknown> & {
          commitSeq?: { operator: "gt" | "lte"; value: bigint };
        } = {};
        const query = {
          eq: (field: string, value: unknown) => {
            values[field] = value;
            return query;
          },
          gt: (field: string, value: bigint) => {
            values[field] = { operator: "gt", value };
            return query;
          },
          lt: (field: string, value: unknown) => {
            values[field] = value;
            return query;
          },
          lte: (field: string, value: bigint) => {
            values[field] = { operator: "lte", value };
            return query;
          },
        };
        range(query);
        const chain = {
          unique: async () => select(table, index, values)[0] ?? null,
          first: async () => select(table, index, values)[0] ?? null,
          take: async (limit: number) => select(table, index, values).slice(0, limit),
          collect: async () => select(table, index, values),
          order: () => chain,
        };
        return chain;
      },
    }),
    vars: { commitTs: 1 },
  };
  return { db, table: (name: string) => [...rows(name).values()] };
}

/** A settled push with nothing but its replica progress: what `commit` records for one envelope. */
async function envelope(mutationId: string, requestId: string) {
  return {
    kind: "failure" as const,
    replicaId: "0123456789abcdef0123456789abcdef",
    commitSeq: 1n,
    consumedSeq: 0n,
    replayId: mutationId,
    fingerprint: mutationId,
    logicalFingerprint: mutationId,
    tokenHash: await hashValue({ requestId, functionName: "documents:write" }),
    runtime: {
      schemaHash: "schema",
      moduleGraphHash: "modules",
      contractId: CURRENT_WIRE_CONTRACT_ID,
    },
    settlement: {
      mutationId,
      inserts: [],
      schedules: [],
      uploads: [],
      outcome: "rejected" as const,
      error: { code: "EMBEDDED_REJECTED" },
    },
    changes: [],
  };
}

describe("the request ledger", () => {
  test("a retry on the same request carrying another mutation is refused", async () => {
    const state = memory();
    const ctx = { db: state.db };
    await handler(commit)(ctx, { request: await envelope("first", "request:1") });
    expect(state.table("replays")).toHaveLength(1);
    await expect(
      handler(commit)(ctx, {
        request: { ...(await envelope("second", "request:1")), commitSeq: 2n },
      }),
    ).rejects.toThrow(/reused/);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  /**
   * Law: a request's token, reused for another mutation, is refused while the mutation it first
   * settled is unconsumed, however long passes between the two pushes; once the replica reports
   * that mutation consumed, its token row is retired with it. Time decides nothing.
   */
  test("a reused token is refused until its mutation is consumed, however long passes", async () => {
    await hegel.testAsync(async (tc) => {
      vi.useFakeTimers();
      const elapsed = tc.draw(gs.integers({ minValue: 0, maxValue: 24 * 3_600_000 }));
      const state = memory();
      const ctx = { db: state.db };
      await handler(commit)(ctx, { request: await envelope("first", "request:1") });
      vi.advanceTimersByTime(elapsed);
      await expect(
        handler(commit)(ctx, {
          request: { ...(await envelope("second", "request:1")), commitSeq: 2n },
        }),
      ).rejects.toMatchObject({ data: { code: "EMBEDDED_REPLAY_TOKEN_REUSE" } });
      expect(state.table("replays").map((row) => row.mutationId)).toEqual(["first"]);
      await handler(commit)(ctx, {
        request: { ...(await envelope("third", "request:3")), commitSeq: 3n, consumedSeq: 1n },
      });
      expect(state.table("replays").map((row) => row.mutationId)).toEqual(["third"]);
    }, settings(20));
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
      handler(commit)(ctx, {
        request: {
          ...(await envelope("invalid", "request:invalid")),
          commitSeq: 3n,
          consumedSeq: 3n,
        },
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
      ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_REPLICA_ID" } });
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

    await handler(commit)(ctx, {
      request: {
        ...(await envelope("stale", "request:stale")),
        identity: "identity",
        commitSeq: 80n,
        consumedSeq: 0n,
      },
    });

    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 80n, consumedSeq: 79n });
  });

  test("bounds retained settlements by count, not by the sparse commit sequence", async () => {
    // Every local commit takes a sequence, replicated or not, so two queued pushes may stand
    // far apart in sequence while the replica retains only the two of them.
    const state = memory();
    const ctx = { db: state.db };
    const replicaId = "0123456789abcdef0123456789abcdef";
    const push = async (commitSeq: bigint, consumedSeq: bigint) =>
      await handler(commit)(ctx, {
        request: {
          ...(await envelope(`mutation:${commitSeq}`, `request:${commitSeq}`)),
          commitSeq,
          consumedSeq,
        },
      });
    await push(1n, 0n);
    await push(100n, 0n);
    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 100n, consumedSeq: 0n });
    expect(state.table("mutations")).toHaveLength(2);

    for (let held = 3; held <= 64; held += 1) await push(100n + BigInt(held), 0n);
    await expect(push(200n, 0n)).rejects.toThrow(/in-flight window/);
    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 164n, consumedSeq: 0n });
    expect(state.table("mutations")).toHaveLength(64);

    await handler(progress)(ctx, { replicaId, consumedSeq: 1n });
    await push(200n, 1n);
    expect(state.table("mutations")).toHaveLength(64);
  });
});

describe("replay identity across reclamation and restart", () => {
  const replicaId = "0123456789abcdef0123456789abcdef";
  const settled = (state: ReturnType<typeof memory>) =>
    state.table("mutations").map((row) => [row.mutationId, row.commitSeq]);

  test("a replay on its own request is answered from the settled row, never re-applied", async () => {
    const state = memory();
    const ctx = { db: state.db };
    const first = await envelope("ttl", "request:ttl");
    await handler(commit)(ctx, { request: first });

    await expect(handler(commit)(ctx, { request: first })).rejects.toMatchObject({
      data: { code: "EMBEDDED_DUPLICATE" },
    });
    expect(settled(state)).toEqual([["ttl", 1n]]);
  });

  test("a restarted replica's retry on a new request is recognized by its replay id", async () => {
    const state = memory();
    const ctx = { db: state.db };
    await handler(commit)(ctx, { request: await envelope("restart", "request:before") });

    await expect(
      handler(commit)(ctx, { request: await envelope("restart", "request:after-restart") }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_DUPLICATE" } });
    expect(settled(state)).toEqual([["restart", 1n]]);
  });

  test("a replay of a mutation its replica's progress reclaimed is refused, never re-applied", async () => {
    const state = memory();
    const ctx = { db: state.db };
    const first = await envelope("reclaimed", "request:reclaimed");
    await handler(commit)(ctx, { request: first });
    await handler(commit)(ctx, {
      request: { ...(await envelope("later", "request:later")), commitSeq: 2n, consumedSeq: 1n },
    });
    expect(settled(state)).toEqual([["later", 2n]]);
    expect(state.table("replays").map((row) => row.mutationId)).toEqual(["later"]);

    for (const request of [first, await envelope("reclaimed", "request:reclaimed-again")]) {
      await expect(handler(commit)(ctx, { request })).rejects.toMatchObject({
        data: { code: "EMBEDDED_REPLAY_RECLAIMED", consumedSeq: 1n },
      });
    }
    expect(settled(state)).toEqual([["later", 2n]]);
    expect(state.table("replicas")[0]).toMatchObject({ seenSeq: 2n, consumedSeq: 1n });
  });

  test("a forged fingerprint on a live token is refused", async () => {
    const state = memory();
    const ctx = { db: state.db };
    const first = await envelope("forged", "request:forged");
    await handler(commit)(ctx, { request: first });

    await expect(
      handler(commit)(ctx, { request: { ...first, fingerprint: "forged-bytes" } }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_REPLAY_TOKEN_REUSE" } });
    expect(settled(state)).toEqual([["forged", 1n]]);
  });

  test("the same replay id with other bytes on another request is refused", async () => {
    const state = memory();
    const ctx = { db: state.db };
    const first = await envelope("rebytes", "request:rebytes");
    await handler(commit)(ctx, { request: first });
    const again = await envelope("rebytes", "request:rebytes-again");

    for (const request of [
      { ...again, fingerprint: "other-bytes" },
      { ...again, fingerprint: "other-bytes", logicalFingerprint: "other-logical" },
    ]) {
      await expect(handler(commit)(ctx, { request })).rejects.toMatchObject({
        data: { code: "EMBEDDED_MUTATION_ID_REUSE" },
      });
    }
    expect(settled(state)).toEqual([["rebytes", 1n]]);
    expect(replicaId).toHaveLength(32);
  });
});
