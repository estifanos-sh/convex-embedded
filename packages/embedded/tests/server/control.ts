import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

vi.setConfig({ testTimeout: 300_000 });

const views: Address = { table: "documents", rowId: "documents:held", field: "views" };
const REPLICA = "0123456789abcdef0123456789abcdef";

/**
 * A deployment holding `others` of everything a control call could scan past: fields with a hold
 * and a pass each, and settlements and progress rows of other replicas. The measured replica has
 * `settled + 1` settlements of its own, and the measured rows three fields each.
 */
async function crowded(others: number, settled: number, deleted: number) {
  const host = new Host();
  await host.edit(views, "count", (editor) => editor.add({ delta: 1n }));
  await host.push([]);
  await host.convex.run(async (ctx) => {
    const own = await ctx.db.query("mutations").first();
    const replica = await ctx.db.query("replicas").first();
    if (own === null || replica === null) throw new Error("a settlement");
    const { _id, _creationTime, ...settlement } = own;
    const seen = BigInt(settled + 1);
    for (let seq = 2n; seq <= seen; seq += 1n)
      await ctx.db.insert("mutations", { ...settlement, commitSeq: seq });
    await ctx.db.patch(replica._id, { seenSeq: seen });
    for (let other = 0; other < others; other += 1) {
      const fieldId = await ctx.db.insert("fields", {
        table: "documents",
        rowId: `documents:other${other}`,
        field: "views",
        kind: "count",
        detached: false,
        createdAt: 0,
        updatedAt: 0,
      });
      await ctx.db.insert("holds", { fieldId, reason: "read", expiresAt: 0 });
      await ctx.db.insert("passes", { fieldId, limit: 64 });
      const replicaId = `other${other}`;
      await ctx.db.insert("replicas", { replicaId, seenSeq: 4n, consumedSeq: 0n });
      for (let seq = 1n; seq <= 4n; seq += 1n)
        await ctx.db.insert("mutations", { ...settlement, replicaId, commitSeq: seq });
    }
    for (let row = 0; row < deleted; row += 1)
      for (let field = 0; field < 3; field += 1)
        await ctx.db.insert("fields", {
          table: "documents",
          rowId: `documents:deleted${row}`,
          field: `f${field}`,
          kind: "count",
          detached: false,
          createdAt: 0,
          updatedAt: 0,
        });
  });
  return host;
}

test("hold, release, schedule, progress and detach cost the same whatever other fields and replicas, as it scales", async () => {
  const scaling = new Scaling([Scaling.constant("others", 10, 20)]);
  await hegel.testAsync(async (tc) => {
    const settled = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    const consumed = tc.draw(gs.integers({ minValue: 1, maxValue: settled }));
    const deleted = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    const reason = tc.draw(gs.sampledFrom(["export", "read"] as const));
    const controls = async (others: number) => {
      const host = await crowded(others, settled, deleted);
      const fieldId = await host.fieldId(views);
      const costs: Record<string, Cost> = {};
      const held = await host.measure((ctx) =>
        ctx.runMutation(internal.protocol.hold, { fieldId, reason, ttlMs: 60_000 }),
      );
      costs.hold = held.cost;
      costs.release = (
        await host.measure((ctx) =>
          ctx.runMutation(internal.protocol.release, { holdId: held.result }),
        )
      ).cost;
      costs.schedule = (
        await host.measure((ctx) =>
          ctx.runMutation(internal.protocol.schedule, { fieldId, limit: 8 }),
        )
      ).cost;
      costs.progress = (
        await host.measure((ctx) =>
          ctx.runMutation(api.protocol.progress, {
            replicaId: REPLICA,
            consumedSeq: BigInt(consumed),
          }),
        )
      ).cost;
      costs.detach = (
        await host.measure((ctx) =>
          ctx.runMutation(api.protocol.detach, {
            rows: Array.from({ length: deleted }, (_, row) => ({
              table: "documents",
              rowId: `documents:deleted${row}`,
            })),
          }),
        )
      ).cost;
      const left = await host.convex.run(async (ctx) => ({
        settlements: (
          await ctx.db
            .query("mutations")
            .withIndex("by_identity_and_replica_and_commitseq", (q) =>
              q.eq("identity", undefined).eq("replicaId", REPLICA),
            )
            .collect()
        ).length,
        detached: (await ctx.db.query("fields").collect()).filter((field) => field.detached).length,
      }));
      expect(left).toEqual({ settlements: settled + 1 - consumed, detached: 3 * deleted });
      return costs;
    };
    await scaling.check(tc, async (shape) => {
      const costs = await controls(shape["others"] ?? 0);
      return Object.fromEntries(
        Object.entries(costs).flatMap(([call, { queries, documentsRead, documentsWritten }]) =>
          Object.entries(Scaling.named(call, { queries, documentsRead, documentsWritten })),
        ),
      );
    });
  }, settings(5));
});
