import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { internal } from "../../src/component/_generated/api";
import type { Id } from "../../src/component/_generated/dataModel";
import { Arena, type ArenaTree } from "../../src/component/merge/arena";
import { COLLECT_SLICE } from "../../src/component/retention";
import { KINDS, Workload, type Kind } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

vi.setConfig({ testTimeout: 1_800_000 });

const TREES: readonly ArenaTree[] = ["values", "order", "root"];
const WHOLE = [["", "￿"]] as const;

type Pages = Record<ArenaTree, Record<string, string>>;

const hexOf = (bytes: ArrayBuffer) =>
  Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");

/** Every page of every tree, read live or as the tree stood at `cursor`. */
async function pages(host: Host, fieldId: Id<"fields">, cursor?: bigint): Promise<Pages> {
  return await host.convex.run(async (ctx) => {
    const arena = new Arena(ctx);
    const out: Partial<Pages> = {};
    for (const tree of TREES) {
      const read =
        cursor === undefined ? arena.read(fieldId, tree) : arena.at(fieldId, tree, cursor);
      out[tree] = Object.fromEntries(
        [...(await read(WHOLE))].map(([position, bytes]) => [position, hexOf(bytes)]),
      );
    }
    return out as Pages;
  });
}

/** The roots the field keeps, oldest first, each at the commit that published it. */
async function roots(host: Host, fieldId: Id<"fields">) {
  return await host.convex.run(async (ctx) =>
    (
      await ctx.db
        .query("roots")
        .withIndex("by_fieldid_and_through", (q) => q.eq("fieldId", fieldId))
        .collect()
    ).map(({ cursor, root }) => {
      if (typeof cursor !== "bigint") throw new Error("a root's cursor is committed");
      return { cursor, values: root.values };
    }),
  );
}

/**
 * The arena is persistent: a fold writes new versions of the pages it changes and supersedes the
 * ones it read, so every root a fold published reads, at the commit that published it, exactly
 * the pages the live arena held right after that fold, whatever the kind, history and cadence.
 */
test.each(KINDS)(
  "every published %s root reads as the arena stood when it was published",
  async (kind: Kind) => {
    // Scheduled folds run only when a test runs them: each fold here is the test's own.
    vi.useFakeTimers();
    await hegel.testAsync(async (tc) => {
      const at: Address = { table: "projects", rowId: `projects:snapshot-${kind}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, kind, tc.draw(gs.integers({ minValue: 1, maxValue: 3 })));
      await workload.seed(host, tc.draw(gs.integers({ minValue: 128, maxValue: 256 })));
      const fieldId = await host.fieldId(at);
      const seen = new Map<bigint, Pages>();
      const remember = async () => {
        const newest = (await roots(host, fieldId)).at(-1);
        if (newest !== undefined) seen.set(newest.cursor, await pages(host, fieldId));
      };
      await remember();
      const rounds = tc.draw(gs.integers({ minValue: 1, maxValue: 6 }));
      for (let round = 0; round < rounds; round += 1) {
        await workload.tail(host, tc, tc.draw(gs.integers({ minValue: 1, maxValue: 64 })), 4);
        await remember();
      }
      for (const [cursor, held] of seen) expect(await pages(host, fieldId, cursor)).toEqual(held);
    }, settings(4));
    vi.useRealTimers();
  },
);

/**
 * Collection keeps the roots back to the newest one at or below the image floor and deletes the
 * page versions no kept root reads; every kept root still reads as it stood. It reads what it
 * deletes and the root it keeps.
 */
test("collection keeps every root back to the image floor, and the versions they read", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:collect", field: "board" };
    const host = new Host();
    const workload = new Workload(at, "map");
    await workload.seed(host, 512);
    const fieldId = await host.fieldId(at);
    const image = () => host.convex.mutation(internal.protocol.image, { fieldId });
    await image();
    for (let round = 0; round < 12; round += 1) {
      await workload.tail(host, tc, 256, 8);
      await image();
    }
    const before = await roots(host, fieldId);
    const held = new Map<bigint, Pages>();
    for (const root of before) held.set(root.cursor, await pages(host, fieldId, root.cursor));
    const versions = async () =>
      await host.convex.run(async (ctx) => (await ctx.db.query("arenaPages").collect()).length);
    const stored = await versions();
    const collected = await host.measure((ctx) =>
      ctx.runMutation(internal.protocol.collect, { fieldId, limit: 4096 }),
    );
    const after = await roots(host, fieldId);
    expect(after.length).toBeGreaterThan(0);
    expect(after.length).toBeLessThanOrEqual(before.length);
    for (const root of after) {
      expect(await pages(host, fieldId, root.cursor)).toEqual(held.get(root.cursor));
    }
    const freed = stored - (await versions()) + (before.length - after.length);
    console.log(
      JSON.stringify({ stored, freed, roots: [before.length, after.length], cost: collected.cost }),
    );
    expect(before.length - after.length).toBeGreaterThan(0);
    expect(collected.cost.documentsWritten).toBeGreaterThanOrEqual(freed);
  }, settings(2));
  vi.useRealTimers();
});

/**
 * Collection only deletes page versions: every version it leaves reads exactly as it did, and
 * the versions it leaves are the live arena and what the roots back to the image floor read,
 * level however much history lies behind them. A map's tail rewrites the keys its seed wrote, so
 * the live arena is the same size at every history.
 */
test("collection deletes and never patches, and leaves versions level beside the history, as it scales", async () => {
  vi.useFakeTimers();
  try {
    const scaling = new Scaling([Scaling.constant("rounds", 32, 48)], {
      factor: 4,
      slack: { versions: 64, roots: 2 },
    });
    await hegel.testAsync(async (tc) => {
      await scaling.check(tc, async (shape) => {
        const at: Address = { table: "projects", rowId: "projects:level", field: "board" };
        const host = new Host();
        const workload = new Workload(at, "map");
        await workload.seed(host, 256);
        const fieldId = await host.fieldId(at);
        for (let round = 0; round < (shape["rounds"] ?? 0); round += 1) {
          await workload.tail(host, tc, 64, 4);
          await host.convex.mutation(internal.protocol.image, { fieldId });
        }
        // Read a page of versions a call: every version at once is past one function's reads.
        const versions = async () => {
          const out: (readonly [string, string])[] = [];
          for (let cursor: string | null = null, done = false; !done;) {
            const page = await host.convex.run(
              async (ctx) => await ctx.db.query("arenaPages").paginate({ numItems: 256, cursor }),
            );
            for (const version of page.page) {
              out.push([version._id, `${version.until}:${version.since}:${hexOf(version.bytes)}`]);
            }
            ({ continueCursor: cursor, isDone: done } = page);
          }
          return out;
        };
        const before = new Map(await versions());
        for (let done = false; !done;) {
          done = (
            await host.convex.mutation(internal.protocol.collect, { fieldId, limit: COLLECT_SLICE })
          ).isDone;
        }
        const after = await versions();
        for (const [id, version] of after) expect(version, id).toBe(before.get(id));
        return {
          versions: after.length,
          roots: (await roots(host, fieldId)).length,
        };
      });
    }, settings(2));
  } finally {
    vi.useRealTimers();
  }
});

/**
 * A root a few folds behind the head reads at the cost of a live read and of what changed since
 * it, never the history before it: the same churn after it at 1x and 10x the history before.
 */
test("a root reads at the cost of what changed since, beside 1x and 10x the history before it", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const spent: number[] = [];
    for (const scale of [1, 10]) {
      const at: Address = { table: "projects", rowId: `projects:cost-${scale}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, "map");
      await workload.seed(host, 256);
      for (let round = 0; round < 4 * scale; round += 1) {
        await workload.tail(host, tc, 64, 4);
      }
      const fieldId = await host.fieldId(at);
      const root = (await roots(host, fieldId)).at(-1);
      if (root === undefined) throw new Error("no root");
      await workload.tail(host, tc, 64, 4);
      const read = await host.measure(async (ctx) => {
        const lookup = new Arena(ctx).at(fieldId, "values", root.cursor);
        return (await lookup([["/", "/"]])).size;
      });
      spent.push(read.cost.documentsRead);
    }
    console.log(JSON.stringify({ spent }));
    const [small, large] = spent;
    expect(large).toBeLessThanOrEqual(2 * (small ?? 0));
  }, settings(1));
  vi.useRealTimers();
});

/**
 * A collection slice reads what it deletes and a constant, never the history it keeps: the same
 * slice beside 1x and 10x the history the field holds.
 */
test("a collection slice reads what it deletes, flat beside 1x and 10x the history kept", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const limit = tc.draw(gs.sampledFrom([4, 8]));
    const slices: { deleted: number; read: number; queries: number }[] = [];
    for (const scale of [1, 10]) {
      const at: Address = { table: "projects", rowId: `projects:slice-${scale}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, "map");
      await workload.seed(host, 64 * scale);
      const fieldId = await host.fieldId(at);
      const image = () => host.convex.mutation(internal.protocol.image, { fieldId });
      await image();
      for (let round = 0; round < 4; round += 1) {
        await workload.tail(host, tc, 128, 8);
        await image();
      }
      const { result, cost } = await host.measure((ctx) =>
        ctx.runMutation(internal.protocol.collect, { fieldId, limit }),
      );
      slices.push({
        deleted: result.deleted,
        read: cost.documentsRead,
        queries: cost.queries,
      });
    }
    console.log(JSON.stringify({ limit, slices }));
    const [one, ten] = slices;
    if (one === undefined || ten === undefined) throw new Error("missing measurement");
    // Each scale has more to collect than one slice takes: both delete exactly `limit`.
    expect([one.deleted, ten.deleted]).toEqual([limit, limit]);
    expect(ten.read).toBeLessThanOrEqual(one.read + 4);
    expect(ten.queries).toBeLessThanOrEqual(one.queries + 4);
  }, settings(2));
  vi.useRealTimers();
});
