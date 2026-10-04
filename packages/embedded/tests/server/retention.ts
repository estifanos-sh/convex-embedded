import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import type { Id } from "../../src/component/_generated/dataModel";
import { COLLECT_SLICE, Retention } from "../../src/component/retention";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 120_000 });

// A hold lapses on the wall clock. Freezing `Date` keeps a live hold live however slowly a loaded
// machine runs the folds before the collection that must see it; expired holds are written expired.
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
});
afterEach(() => {
  vi.useRealTimers();
});

const views: Address = { table: "documents", rowId: "documents:retained", field: "views" };

type Reason = "export" | "read";

async function add(host: Host) {
  await host.edit(views, "count", (editor) => editor.add({ delta: 1n }));
}

/** A field folded twice, so it holds a superseded checkpoint beside its latest. */
async function folded(host: Host) {
  for (let run = 0; run < 64; run += 1) await add(host);
  await host.folds();
}

async function checkpoints(host: Host) {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, views);
    const rows = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
      .collect();
    return rows.map((row) => ({
      id: row._id,
      image: row.imageBlobId,
      through: row.throughCursor,
    }));
  });
}

async function rows(host: Host, table: "effects" | "groups") {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, views);
    const found =
      table === "effects"
        ? await ctx.db
            .query("effects")
            .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", fieldId))
            .collect()
        : await ctx.db
            .query("groups")
            .withIndex("by_fieldid_and_groupid", (q) => q.eq("fieldId", fieldId))
            .collect();
    return found.length;
  });
}

async function hold(host: Host, reason: Reason, checkpointId?: Id<"checkpoints">, ttlMs = 60_000) {
  const fieldId = await host.fieldId(views);
  return await host.convex.mutation(internal.protocol.hold, {
    fieldId,
    reason,
    ...(checkpointId === undefined ? {} : { checkpointId }),
    ttlMs,
  });
}

describe("history retention", () => {
  test("a device reading a replaced state image is told stale, deterministically", async () => {
    const host = new Host();
    for (let run = 0; run < 32; run += 1) await add(host);
    await host.folds();
    const [first] = await checkpoints(host);
    const image = first?.image;
    if (image === undefined) throw new Error("no first checkpoint image");
    // Grow until a newer image replaces the first: its blob is then released.
    for (let run = 32; run < 4_096; run += 1) {
      await add(host);
      if (run % 32 !== 31) continue;
      await host.folds();
      const [latest] = (await checkpoints(host)).toReversed();
      if (latest?.image !== undefined && latest.image !== image) break;
    }
    const read = () =>
      host.convex.query(api.protocol.checkpointRead, {
        ...views,
        checkpointId: image,
        cursor: null,
      });
    const answers = await Promise.all([read(), read()]);
    expect(answers[0]).toEqual({ kind: "stale" });
    expect(answers[1]).toEqual(answers[0]);
  });
});

async function scheduled(host: Host) {
  return await host.convex.run(
    async (ctx) => (await ctx.db.system.query("_scheduled_functions").collect()).length,
  );
}

async function passes(host: Host) {
  return await host.convex.run(async (ctx) => (await ctx.db.query("passes").collect()).length);
}

async function blobs(host: Host) {
  return await host.convex.run(async (ctx) => ({
    blobs: (await ctx.db.query("blobs").collect()).length,
    chunks: (await ctx.db.query("chunks").collect()).length,
  }));
}

describe("scheduled collection and orphan blobs", () => {
  test("a scheduled pass takes every superseded checkpoint and the log below the image across reschedules, keeps every group, and leaves no marker", async () => {
    const host = new Host();
    await folded(host);
    const held = await hold(host, "export");
    await add(host);
    await host.folds();
    await host.convex.mutation(internal.protocol.release, { holdId: held });
    const fieldId = await host.fieldId(views);
    await host.convex.mutation(internal.protocol.schedule, { fieldId, limit: 1 });
    await host.folds();
    expect(await checkpoints(host)).toHaveLength(1);
    expect(await rows(host, "effects")).toBeLessThan(65);
    expect(await rows(host, "groups")).toBe(65);
    expect(await passes(host)).toBe(0);
  });

  test("scheduling a field already being collected starts no second pass", async () => {
    const host = new Host();
    await folded(host);
    const fieldId = await host.fieldId(views);
    const before = await scheduled(host);
    await host.convex.mutation(internal.protocol.schedule, { fieldId, limit: 16 });
    await host.convex.mutation(internal.protocol.schedule, { fieldId, limit: 16 });
    expect((await scheduled(host)) - before).toBe(1);
    await host.folds();
    expect(await passes(host)).toBe(0);
  });

  test("releasing the last hold on a field schedules its collection", async () => {
    const host = new Host();
    await folded(host);
    const held = await hold(host, "export");
    await add(host);
    await host.folds();
    await host.convex.mutation(internal.protocol.release, { holdId: held });
    await host.folds();
    expect(await checkpoints(host)).toHaveLength(1);
  });

  test("a finished collection pass sweeps orphan blobs itself, slice by slice", async () => {
    const host = new Host();
    await folded(host);
    const orphaned = COLLECT_SLICE + 8;
    await host.convex.run(async (ctx) => {
      for (let at = 0; at < orphaned; at += 1) {
        await ctx.db.insert("blobs", {
          hash: `orphan${at}`,
          bytes: 0,
          chunks: 0,
          createdAt: 0,
          updatedAt: 0,
        });
      }
    });
    const before = await blobs(host);
    const fieldId = await host.fieldId(views);
    await host.convex.mutation(internal.protocol.schedule, { fieldId, limit: 16 });
    await host.folds();
    expect((await blobs(host)).blobs).toBeLessThanOrEqual(before.blobs - orphaned);
    expect(await host.convex.run(async (ctx) => await ctx.db.query("sweeps").collect())).toEqual(
      [],
    );
  });

  test("orphan blobs and their chunks go, and blobs a checkpoint holds stay", async () => {
    const host = new Host();
    await folded(host);
    const orphan = await host.convex.run(async (ctx) => {
      const blob = await ctx.db.insert("blobs", {
        hash: "orphan",
        bytes: 6,
        chunks: 3,
        createdAt: 0,
        updatedAt: 0,
      });
      for (let ordinal = 0; ordinal < 3; ordinal += 1) {
        await ctx.db.insert("chunks", {
          blobId: blob,
          ordinal,
          bytes: new ArrayBuffer(2),
          hash: `c${ordinal}`,
        });
      }
      const lost = await ctx.db.insert("blobs", {
        hash: "lost",
        bytes: 2,
        chunks: 1,
        createdAt: 0,
        updatedAt: 0,
      });
      await ctx.db.insert("chunks", {
        blobId: lost,
        ordinal: 0,
        bytes: new ArrayBuffer(2),
        hash: "l",
      });
      await ctx.db.delete(lost);
      return blob;
    });
    const before = await blobs(host);
    let cursor: string | null = null;
    let swept;
    do {
      swept = await host.convex.mutation(internal.protocol.orphans, { cursor, limit: 2 });
      expect(swept.deleted).toBeLessThanOrEqual(2);
      cursor = swept.cursor;
    } while (!swept.isDone);
    const after = await blobs(host);
    expect(after.blobs).toBe(before.blobs - 1);
    expect(after.chunks).toBe(before.chunks - 4);
    expect(await host.convex.run(async (ctx) => await ctx.db.get(orphan))).toBeNull();
    const [kept] = await checkpoints(host);
    const image = kept?.image;
    if (image === undefined) throw new Error("no checkpoint image");
    expect(await host.convex.run(async (ctx) => await ctx.db.get(image))).not.toBeNull();
  });

  test("collection and a fold's hold check read the unexpired holds, beside 1x and 10x expired ones", async () => {
    const expired = async (count: number) => {
      const host = new Host();
      await folded(host);
      const fieldId = await host.fieldId(views);
      const [latest] = await checkpoints(host);
      if (latest === undefined) throw new Error("no checkpoint");
      await host.convex.run(async (ctx) => {
        for (let at = 0; at < count; at += 1) {
          await ctx.db.insert("holds", { fieldId, reason: "read", expiresAt: at });
        }
      });
      await hold(host, "read", latest.id);
      const collected = await host.measure((ctx) =>
        ctx.runMutation(internal.protocol.collect, { fieldId, limit: 1024 }),
      );
      expect(collected.result.held).toEqual([{ reason: "read", checkpointId: latest.id }]);
      const protects = await host.measure(async (ctx) => {
        const checkpoint = await ctx.db.get(latest.id);
        if (checkpoint === null) throw new Error("checkpoint missing");
        return await new Retention(ctx).protects(checkpoint);
      });
      expect(protects.result).toBe(true);
      return { collect: collected.cost.documentsRead, protects: protects.cost.documentsRead };
    };
    const small = await expired(20);
    const large = await expired(200);
    expect(large.collect).toBe(small.collect);
    expect(large.protects).toBe(small.protects);
  });
});

describe("collection passes and orphan sweeps at 1x and 10x", () => {
  const widest = (costs: readonly Cost[], key: keyof Cost) =>
    costs.reduce((most, cost) => Math.max(most, cost[key]), 0);
  const total = (costs: readonly Cost[], key: keyof Cost) =>
    costs.reduce((sum, cost) => sum + cost[key], 0);

  test("each scheduled collection pass spends its limit, and a whole collection steps linear in what it collects", async () => {
    await hegel.testAsync(async (tc) => {
      const deltas = tc.draw(
        gs.arrays(gs.integers({ minValue: 1, maxValue: 1_000 }), { minSize: 1, maxSize: 8 }),
      );
      const limit = tc.draw(gs.integers({ minValue: 8, maxValue: 64 }));
      const passes = async (adds: number) => {
        const host = new Host();
        for (let run = 0; run < adds; run += 1) {
          const delta = BigInt(deltas[run % deltas.length] ?? 1);
          await host.edit(views, "count", (editor) => editor.add({ delta }));
          if (run % 64 === 63) await host.folds();
        }
        await host.folds();
        const fieldId = await host.fieldId(views);
        // The pass's own reschedules stay queued, so each step is measured as it runs here.
        vi.useFakeTimers();
        await host.convex.mutation(internal.protocol.schedule, { fieldId, limit });
        const steps: Cost[] = [];
        while (
          (await host.convex.run(async (ctx) => await ctx.db.query("passes").first())) !== null
        ) {
          const step = await host.measure((ctx) =>
            ctx.runMutation(internal.protocol.collectPass, { fieldId }),
          );
          steps.push(step.cost);
        }
        vi.useFakeTimers({ toFake: ["Date"] });
        expect(await checkpoints(host)).toHaveLength(1);
        expect(await rows(host, "effects")).toBeLessThanOrEqual(adds);
        expect(await rows(host, "groups")).toBe(adds);
        return steps;
      };
      const small = await passes(64);
      const large = await passes(640);
      const shape = (steps: readonly Cost[]) => ({
        steps: steps.length,
        documentsRead: total(steps, "documentsRead"),
        documentsWritten: total(steps, "documentsWritten"),
        step: {
          queries: widest(steps, "queries"),
          documentsRead: widest(steps, "documentsRead"),
          documentsWritten: widest(steps, "documentsWritten"),
        },
      });
      const [one, ten] = [shape(small), shape(large)];
      console.log(JSON.stringify({ limit, one, ten }));
      expect(ten.steps).toBeLessThanOrEqual(12 * one.steps + 2);
      expect(ten.documentsRead).toBeLessThanOrEqual(12 * one.documentsRead);
      expect(ten.documentsWritten).toBeLessThanOrEqual(12 * one.documentsWritten);
      // A pass deletes at most its limit; the one that finishes also deletes its marker and starts
      // the orphan sweep, a marker and its scheduled call.
      expect(ten.step.documentsWritten).toBeLessThanOrEqual(limit + 3);
      expect(ten.step.documentsRead).toBeLessThanOrEqual(2 * one.step.documentsRead + 8);
      expect(ten.step.queries).toBeLessThanOrEqual(2 * one.step.queries + 8);
    }, settings(3));
  });

  test("each orphan sweep call spends its limit, and a whole sweep steps linear in the blobs it visits", async () => {
    await hegel.testAsync(async (tc) => {
      const limit = tc.draw(gs.integers({ minValue: 4, maxValue: 64 }));
      const sizes = tc.draw(
        gs.arrays(gs.integers({ minValue: 1, maxValue: 4 }), { minSize: 1, maxSize: 6 }),
      );
      const orphaned = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      const sweep = async (blobs: number) => {
        const host = new Host();
        await folded(host);
        await host.convex.run(async (ctx) => {
          for (let at = 0; at < blobs; at += 1) {
            const chunks = sizes[at % sizes.length] ?? 1;
            const blob = await ctx.db.insert("blobs", {
              hash: `blob${at}`,
              bytes: 2 * chunks,
              chunks,
              createdAt: 0,
              updatedAt: 0,
            });
            for (let ordinal = 0; ordinal < chunks; ordinal += 1)
              await ctx.db.insert("chunks", {
                blobId: blob,
                ordinal,
                bytes: new ArrayBuffer(2),
                hash: `c${at}:${ordinal}`,
              });
            // Every `orphaned`th blob has lost its row, leaving its chunks to the chunk phase.
            if (at % orphaned === 0) await ctx.db.delete(blob);
          }
        });
        const calls: Cost[] = [];
        let cursor: string | null = null;
        for (;;) {
          const swept = await host.measure((ctx) =>
            ctx.runMutation(internal.protocol.orphans, { cursor, limit }),
          );
          calls.push(swept.cost);
          expect(swept.result.deleted).toBeLessThanOrEqual(limit);
          if (swept.result.isDone) break;
          cursor = swept.result.cursor;
        }
        return calls;
      };
      const small = await sweep(40);
      const large = await sweep(400);
      const [one, ten] = [small, large].map((calls) => ({
        calls: calls.length,
        documentsRead: total(calls, "documentsRead"),
        call: {
          queries: widest(calls, "queries"),
          documentsRead: widest(calls, "documentsRead"),
          documentsWritten: widest(calls, "documentsWritten"),
        },
      }));
      if (one === undefined || ten === undefined) throw new Error("two sweeps");
      console.log(JSON.stringify({ limit, sizes, orphaned, one, ten }));
      expect(ten.calls).toBeLessThanOrEqual(12 * one.calls + 2);
      expect(ten.documentsRead).toBeLessThanOrEqual(12 * one.documentsRead);
      expect(ten.call.documentsWritten).toBeLessThanOrEqual(limit);
      expect(ten.call.documentsRead).toBeLessThanOrEqual(2 * one.call.documentsRead + 8);
      expect(ten.call.queries).toBeLessThanOrEqual(2 * one.call.queries + 8);
    }, settings(3));
  });
});
