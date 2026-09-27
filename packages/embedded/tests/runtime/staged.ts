import { v } from "convex/values";
import { afterEach, describe, expect, test } from "vitest";

import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import { Value } from "../../src/runtime/value";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import type { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { DocPage } from "../../src/storage/types";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

/**
 * What a mutation's reads and nested calls cost against what it has already staged. A query
 * inside a mutation reads the staged rows in its index order, so it costs the rows it returns and
 * a logarithmic seek, never every row the mutation wrote before it; a nested `runMutation` marks
 * where it can roll back to without copying what the caller staged. Each gate runs the same
 * mutation at 1x and 10x its writes and asserts the counted work grows no faster than the writes.
 */

const schema = defineEmbeddedSchema({
  issues: localTable({ title: v.string(), priority: v.number() }).index("by_priority", [
    "priority",
  ]),
});
const local = defineLocal(schema);

const child = local.mutation({
  args: { title: v.string() },
  handler: async (ctx, { title }) => {
    await ctx.db.insert("issues", { title, priority: 1 });
  },
});

const failing = local.mutation({
  args: { outer: v.id("issues"), seeded: v.id("issues") },
  handler: async (ctx, { outer, seeded }) => {
    await ctx.db.insert("issues", { title: "rolled back", priority: 0 });
    await ctx.db.patch(outer, { title: "patched by child" });
    await ctx.db.delete(seeded);
    throw new Error("child failed");
  },
});

const issues = {
  seed: local.mutation({
    args: { count: v.number() },
    handler: async (ctx, { count }) => {
      for (let index = 0; index < count; index += 1) {
        await ctx.db.insert("issues", { title: `seed ${index}`, priority: 0 });
      }
    },
  }),
  fill: local.mutation({
    args: { count: v.number() },
    handler: async (ctx, { count }) => {
      let seen = 0;
      for (let index = 0; index < count; index += 1) {
        await ctx.db.insert("issues", { title: `fill ${index}`, priority: 0 });
        const first = await ctx.db
          .query("issues")
          .withIndex("by_priority", (q) => q.eq("priority", 0))
          .order("desc")
          .first();
        if (first?.title === `fill ${index}`) seen += 1;
      }
      return seen;
    },
  }),
  nest: local.mutation({
    args: { count: v.number() },
    handler: async (ctx, { count }) => {
      for (let index = 0; index < count; index += 1) {
        await ctx.db.insert("issues", { title: `outer ${index}`, priority: 2 });
        await ctx.runMutation(child, { title: `inner ${index}` });
      }
    },
  }),
  rollback: local.mutation({
    args: {},
    handler: async (ctx) => {
      const seeded = await ctx.db
        .query("issues")
        .withIndex("by_priority", (q) => q.eq("priority", 0))
        .first();
      if (seeded === null) throw new Error("no seeded row");
      await ctx.db.patch(seeded._id, { title: "patched by caller" });
      const outer = await ctx.db.insert("issues", { title: "outer", priority: 0 });
      await ctx.runMutation(failing, { outer, seeded: seeded._id }).catch(() => undefined);
      return (
        await ctx.db
          .query("issues")
          .withIndex("by_priority", (q) => q.eq("priority", 0))
          .order("desc")
          .take(2)
      ).map((row) => row.title);
    },
  }),
  titles: local.query({
    args: {},
    handler: async (ctx) => (await ctx.db.query("issues").collect()).map((row) => row.title).sort(),
  }),
  child,
  failing,
};

/** Counted work: value comparisons, deep clones, map and set entries written, and store rows read. */
class Work {
  compares = 0;
  clones = 0;
  entries = 0;
  rows = 0;
  private readonly restores: (() => void)[] = [];

  constructor() {
    this.count(Value, "compare", () => (this.compares += 1));
    this.count(Value, "clone", () => (this.clones += 1));
    this.count(Map.prototype, "set", () => (this.entries += 1));
    this.count(Set.prototype, "add", () => (this.entries += 1));
  }

  get total(): number {
    return this.compares + this.clones + this.entries + this.rows;
  }

  store(store: Store): Store {
    const page = store.doc.page;
    const read = page.read.bind(page);
    page.read = async (spec) => {
      const result: DocPage = await read(spec);
      this.rows += result.docs.length;
      return result;
    };
    this.restores.push(() => (page.read = read));
    return store;
  }

  restore(): void {
    for (const restore of this.restores.splice(0)) restore();
  }

  private count(target: object, name: string, tally: () => void): void {
    const original: unknown = Reflect.get(target, name);
    if (typeof original !== "function") throw new Error(`${name} is not a function`);
    Reflect.set(target, name, function (this: unknown, ...args: unknown[]) {
      tally();
      return Reflect.apply(original, this, args);
    });
    this.restores.push(() => Reflect.set(target, name, original));
  }
}

const opened: Store<NativeStore>[] = [];

afterEach(async () => {
  for (const store of opened.splice(0)) await store.close();
});

async function measure(
  name: "fill" | "nest",
  count: number,
): Promise<{ work: Work; value: unknown }> {
  const store = await openNativeStore(nativeModule().Store, temporaryPath("staged"));
  opened.push(store);
  await store.setup(schema.runtime);
  const runner = new LocalRunner({}, store, schema.runtime, {
    localModules: { "local/issues": () => Promise.resolve(issues) },
  });
  await runner.local.ready;
  await runner.mutation(issues.seed, { count: 300 });
  const work = new Work();
  work.store(store);
  try {
    const value = await runner.mutation(issues[name], { count });
    return { work, value };
  } finally {
    work.restore();
  }
}

function report(label: string, small: Work, large: Work): string {
  const row = (key: "compares" | "clones" | "entries" | "rows" | "total") =>
    `${key} ${small[key]}/${large[key]}`;
  return `${label} 1x/10x: ${["compares", "clones", "entries", "rows", "total"].map((key) => row(key as "total")).join(", ")}`;
}

describe("a nested runMutation that fails", () => {
  test("rolls back only its own writes, in every order the caller reads", async () => {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("staged"));
    opened.push(store);
    await store.setup(schema.runtime);
    const runner = new LocalRunner({}, store, schema.runtime, {
      localModules: { "local/issues": () => Promise.resolve(issues) },
    });
    await runner.local.ready;
    await runner.mutation(issues.seed, { count: 2 });
    expect(await runner.mutation(issues.rollback, {})).toEqual(["outer", "seed 1"]);
    expect(await runner.query(issues.titles, {})).toEqual(["outer", "patched by caller", "seed 1"]);
  });
});

describe("the work a mutation spends beside what it staged", () => {
  test("a query after each insert costs what it returns, not every staged row", async () => {
    const small = await measure("fill", 20);
    const large = await measure("fill", 200);
    console.log(report("insert then query", small.work, large.work));
    expect(small.value).toBe(20);
    expect(large.value).toBe(200);
    expect(large.work.rows).toBeLessThanOrEqual(small.work.rows * 10);
    expect(large.work.clones).toBeLessThanOrEqual(small.work.clones * 10);
    // A seek walks the tree's depth, so comparisons may grow by the logarithmic factor alone.
    expect(large.work.compares).toBeLessThanOrEqual(small.work.compares * 20);
    expect(large.work.total).toBeLessThanOrEqual(small.work.total * 13);
  });

  test("a nested runMutation copies nothing its caller staged", async () => {
    const small = await measure("nest", 20);
    const large = await measure("nest", 200);
    console.log(report("insert then runMutation", small.work, large.work));
    expect(large.work.entries).toBeLessThanOrEqual(small.work.entries * 10);
    expect(large.work.total).toBeLessThanOrEqual(small.work.total * 11);
  });
});
