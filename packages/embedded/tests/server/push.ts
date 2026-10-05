import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { makeFunctionReference } from "convex/server";
import { expect, test, vi } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import type { Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";
import { Notes } from "../testkit/notes";

vi.setConfig({ testTimeout: 600_000 });

/**
 * The push endpoint's work is the replay it settles: a replayed write, its retry, and a progress
 * report each read and write the same documents however many other rows and settlements there are,
 * whether the settlements are this replica's own, consumed or not, or other replicas'.
 */

const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};
const push = makeFunctionReference<"mutation">("notes:push");

function replica(index: number) {
  return index.toString(16).padStart(32, "0");
}

async function request(
  id: string,
  replicaId: string,
  seq: number,
  consumed: number,
  value: number,
) {
  const mutationId = `${replicaId}:${seq}`;
  return {
    kind: "mutation" as const,
    functionName: "notes:set",
    args: { id, field: "a", value },
    replicaId,
    commitSeq: BigInt(seq),
    consumedSeq: BigInt(consumed),
    mutationId,
    replayId: mutationId,
    logicalFingerprint: mutationId,
    runtime,
    mutationTime: 1,
    randomSeed: "seed",
    inserts: [],
    reads: [],
    schedules: [],
    uploads: [],
    merge: [],
    revisionCheckpoints: [],
    afterImages: [],
  };
}

async function measured(notes: Notes, args: Record<string, unknown>) {
  return await notes.as("ada").run(async (ctx) => {
    const result: unknown = await ctx.runMutation(push, args);
    const used = await ctx.meta.getTransactionMetrics();
    const cost: Cost = {
      queries: used.databaseQueries.used,
      documentsRead: used.documentsRead.used,
      bytesRead: used.bytesRead.used,
      documentsWritten: used.documentsWritten.used,
      bytesWritten: used.bytesWritten.used,
    };
    return { result, cost };
  });
}

test("a push's replay, its retry and a progress report cost the same whatever the rows and settlements, as it scales", async () => {
  const scaling = new Scaling([Scaling.constant("rows", 10, 20)]);
  await hegel.testAsync(async (tc) => {
    const kept = tc.draw(gs.integers({ minValue: 0, maxValue: 8 }));
    const others = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    const value = tc.draw(gs.integers({ minValue: 1, maxValue: 1_000 }));
    const pushes = async (size: number) => {
      const notes = new Notes();
      const ids: string[] = [];
      for (let row = 0; row < size; row += 1) ids.push(await notes.run<string>("notes:seed", {}));
      const id = ids[Math.floor(size / 2)] ?? "";
      const own = replica(1);
      // This replica's earlier settlements, all consumed but the last `kept`, and as many again
      // from `others` replicas, each keeping as many.
      const settled = async (replicaId: string, seq: number, row: string) => {
        const consumed = Math.max(0, seq - 1 - kept);
        await notes.run(
          "notes:push",
          { request: await request(row, replicaId, seq, consumed, seq) },
          "ada",
        );
      };
      for (let seq = 1; seq <= size; seq += 1) await settled(own, seq, ids[seq - 1] ?? id);
      for (let at = 0; at < size; at += 1)
        await settled(replica(2 + (at % others)), Math.floor(at / others) + 1, ids[at] ?? id);
      const next = await request(id, own, size + 1, Math.max(0, size - kept), value);
      const replay = await measured(notes, { request: next });
      expect(replay.result).toMatchObject({ outcome: "applied" });
      const retry = await measured(notes, { request: next });
      expect(retry.result).toMatchObject({ outcome: "applied" });
      const progress = await measured(notes, {
        request: { kind: "progress", replicaId: own, consumedSeq: BigInt(size + 1), runtime },
      });
      expect(await notes.run("notes:read", { id })).toMatchObject({ a: value });
      return { replay: replay.cost, retry: retry.cost, progress: progress.cost };
    };
    // What each call reads and writes; the bytes grow with the drawn rows' ids.
    const counted = ({ queries, documentsRead, documentsWritten }: Cost) => ({
      queries,
      documentsRead,
      documentsWritten,
    });
    await scaling.check(tc, async (shape) => {
      const { replay, retry, progress } = await pushes(shape["rows"] ?? 0);
      return {
        ...Scaling.named("replay", counted(replay)),
        ...Scaling.named("retry", counted(retry)),
        ...Scaling.named("progress", counted(progress)),
      };
    });
  }, settings(4));
});
