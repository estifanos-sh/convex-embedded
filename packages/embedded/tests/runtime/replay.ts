import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable } from "convex/server";
import type { DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { LocalRunner } from "../../src/runtime/runner";
import { settings } from "../testkit/merge/history";
import { defineFunctions } from "../testkit/functions";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { embedded } from "../testkit/schema";

/**
 * Mutation replay under drawn interleavings on one native store: rounds of mutations issued at
 * once, each new under its own mutation id or a retry of an earlier one, beside concurrent reads.
 * A retry answers exactly what its first attempt answered, value or error, and runs nothing; the
 * store ends where the first attempts alone, applied one at a time in issue order, leave a fresh
 * store; and every concurrent read observes one of the states between those applications.
 */

const KEYS = ["a", "b", "c"] as const;

const appSchema = defineSchema({
  counters: defineTable({ key: v.string(), n: v.number() }).index("by_key", ["key"]),
});
type Model = DataModelFromSchemaDefinition<typeof appSchema>;
const layout = embedded(appSchema).analysis.storeSchema;
const { mutation, query } = defineFunctions<Model>().replicated;

const handled = { count: 0 };

const counters = {
  bump: mutation({
    args: { key: v.string(), by: v.number() },
    handler: async (ctx, { key, by }) => {
      handled.count += 1;
      const row = await ctx.db
        .query("counters")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) {
        await ctx.db.insert("counters", { key, n: by });
        return by;
      }
      await ctx.db.patch(row._id, { n: row.n + by });
      return row.n + by;
    },
  }),
  fail: mutation({
    args: { key: v.string(), by: v.number() },
    handler: async (ctx, { key, by }) => {
      handled.count += 1;
      await ctx.db.insert("counters", { key, n: by });
      throw new Error(`refused ${key} ${by}`);
    },
  }),
  drop: mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      handled.count += 1;
      const rows = await ctx.db
        .query("counters")
        .withIndex("by_key", (q) => q.eq("key", key))
        .collect();
      for (const row of rows) await ctx.db.delete(row._id);
      return null;
    },
  }),
  all: query({
    args: {},
    handler: async (ctx) => await ctx.db.query("counters").collect(),
  }),
};

type Call =
  | { fn: "counters:bump" | "counters:fail"; args: { key: string; by: number } }
  | { fn: "counters:drop"; args: { key: string } };

interface Issued {
  call: Call;
  mutationId: string;
  fresh: boolean;
}

type Outcome = { ok: true; value: unknown } | { ok: false; error: string };

async function outcome(run: Promise<unknown>): Promise<Outcome> {
  try {
    return { ok: true, value: await run };
  } catch (error) {
    return { ok: false, error: error instanceof Error ? error.message : String(error) };
  }
}

function contents(rows: unknown): string[] {
  if (!Array.isArray(rows)) throw new Error("counters:all answered a non-array");
  return rows.map((row: { key: string; n: number }) => `${row.key}=${row.n}`).sort();
}

async function opened<T>(run: (runner: LocalRunner) => Promise<T>): Promise<T> {
  const store = await openNativeStore(nativeModule().Store, temporaryPath("replay"));
  try {
    await store.setup(layout);
    const runner = new LocalRunner({ counters }, store, layout);
    try {
      return await run(runner);
    } finally {
      runner.close();
    }
  } finally {
    await store.close();
  }
}

function draw(tc: hegel.TestCase, issued: readonly Issued[], ordinal: number): Issued {
  if (issued.length > 0 && tc.draw(gs.integers({ minValue: 0, maxValue: 2 })) === 0) {
    const earlier = issued[tc.draw(gs.integers({ minValue: 0, maxValue: issued.length - 1 }))];
    if (earlier !== undefined) return { ...earlier, fresh: false };
  }
  const key = tc.draw(gs.sampledFrom(KEYS));
  const by = tc.draw(gs.integers({ minValue: 1, maxValue: 9 }));
  const fn = tc.draw(gs.sampledFrom(["counters:bump", "counters:fail", "counters:drop"] as const));
  const call: Call = fn === "counters:drop" ? { fn, args: { key } } : { fn, args: { key, by } };
  return { call, mutationId: `mutation:${ordinal}`, fresh: tc.draw(gs.booleans()) };
}

describe("mutation replay", () => {
  test("a retry answers its first attempt and runs nothing, the store ends where the first attempts alone leave it, and a concurrent read sees a state between them", async () => {
    await hegel.testAsync(async (tc) => {
      const issued: Issued[] = [];
      const answers: Array<{ issued: Issued; answer: Outcome }> = [];
      handled.count = 0;
      const reads: string[][] = [];
      const final = await opened(async (runner) => {
        const rounds = tc.draw(gs.integers({ minValue: 1, maxValue: 5 }));
        for (let round = 0; round < rounds; round += 1) {
          const width = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
          const pending: Array<Promise<void>> = [];
          for (let at = 0; at < width; at += 1) {
            const next = draw(tc, issued, issued.length);
            issued.push(next);
            const options = { mutationId: next.mutationId, mutationIsFresh: next.fresh };
            pending.push(
              outcome(runner.mutation(next.call.fn, next.call.args, options)).then((answer) => {
                answers.push({ issued: next, answer });
              }),
            );
            if (tc.draw(gs.booleans())) {
              pending.push(
                runner.query("counters:all", {}).then((rows) => {
                  reads.push(contents(rows));
                }),
              );
            }
          }
          await Promise.all(pending);
        }
        return contents(await runner.query("counters:all", {}));
      });
      const runs = handled.count;

      const first = new Map<string, Outcome>();
      const order: Issued[] = [];
      for (const each of issued) {
        if (order.some((earlier) => earlier.mutationId === each.mutationId)) continue;
        order.push(each);
      }
      for (const { issued: each, answer } of answers) {
        const seen = first.get(each.mutationId);
        if (seen === undefined) first.set(each.mutationId, answer);
        else expect(answer, `retry of ${each.mutationId}`).toEqual(seen);
      }
      expect(runs, "handler runs against distinct mutation ids").toBe(order.length);

      const states: string[][] = [];
      const oracle = await opened(async (runner) => {
        states.push(contents(await runner.query("counters:all", {})));
        for (const each of order) {
          const answer = await outcome(runner.mutation(each.call.fn, each.call.args));
          expect(answer, `first attempt of ${each.mutationId}`).toEqual(first.get(each.mutationId));
          states.push(contents(await runner.query("counters:all", {})));
        }
        return contents(await runner.query("counters:all", {}));
      });
      expect(final).toEqual(oracle);
      for (const read of reads) expect(states).toContainEqual(read);
    }, settings(200));
  }, 300_000);
});
