import { AsyncResource, createHook } from "node:async_hooks";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";

import { defineSchema, defineTable, type DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { afterEach, describe, expect, test, vi } from "vitest";

import * as hash from "../../src/lib/hash";
import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import type { Span } from "../../src/runtime/trace";
import * as validate from "../../src/runtime/validate";
import { Value } from "../../src/runtime/value";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import type { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import { nativeModule, openNativeStore } from "../testkit/native";
import { settings } from "../testkit/merge/history";
import { temporaryPath } from "../testkit/runtime";
import { Scaling, type Shape } from "../testkit/scaling";
import { defineFunctions } from "../testkit/functions";
import { embedded } from "../testkit/schema";

vi.mock("../../src/lib/hash", async (original) => {
  const actual = await original<typeof import("../../src/lib/hash")>();
  return {
    ...actual,
    hashDocument: vi.fn(actual.hashDocument),
    hashValue: vi.fn(actual.hashValue),
  };
});
vi.mock("../../src/runtime/validate", async (original) => {
  const actual = await original<typeof import("../../src/runtime/validate")>();
  return { ...actual, validateJson: vi.fn(actual.validateJson) };
});

const schema = defineEmbeddedSchema({
  issues: localTable({
    title: v.string(),
    priority: v.number(),
    labels: v.array(v.string()),
  }).index("by_priority", ["priority"]),
});
const local = defineLocal(schema);
const issue = v.object({ title: v.string(), priority: v.number(), labels: v.array(v.string()) });
const issues = {
  insert: local.mutation({
    args: { rows: v.array(issue) },
    handler: async (ctx, { rows }) => {
      const ids = [];
      for (const row of rows) ids.push(await ctx.db.insert("issues", row));
      return ids;
    },
  }),
  detail: local.query({
    args: { id: v.id("issues"), related: v.array(v.id("issues")) },
    handler: async (ctx, { id, related }) => {
      const [row, peers] = await Promise.all([
        ctx.db.get(id),
        ctx.db
          .query("issues")
          .withIndex("by_priority", (q) => q.eq("priority", 0))
          .collect(),
      ]);
      const others = await Promise.all(related.map((other) => ctx.db.get(other)));
      return { row, peers, others };
    },
  }),
  top: local.query({
    args: { limit: v.number() },
    handler: (ctx, { limit }) =>
      ctx.db
        .query("issues")
        .withIndex("by_priority", (q) => q.eq("priority", 0))
        .take(limit),
  }),
  page: local.query({
    args: { numItems: v.number(), cursor: v.union(v.string(), v.null()) },
    handler: (ctx, paginationOpts) =>
      ctx.db
        .query("issues")
        .withIndex("by_priority", (q) => q.eq("priority", 0))
        .paginate(paginationOpts),
  }),
  tally: local.query({
    args: { priority: v.number() },
    handler: (ctx, { priority }) =>
      ctx.db
        .query("issues")
        .withIndex("by_priority", (q) => q.eq("priority", priority))
        .count(),
  }),
  swap: local.mutation({
    args: { out: v.id("issues"), into: v.id("issues") },
    handler: async (ctx, { out, into }) => {
      await ctx.db.patch(out, { priority: 3 });
      await ctx.db.patch(into, { priority: 0 });
      const rows = await ctx.db
        .query("issues")
        .withIndex("by_priority", (q) => q.eq("priority", 0))
        .take(1_000);
      return rows.map((row) => row._id);
    },
  }),
  prioritize: local.mutation({
    args: { id: v.id("issues"), priority: v.number() },
    handler: async (ctx, { id, priority }) => {
      await ctx.db.patch(id, { priority });
    },
  }),
};

/**
 * Promises `run` creates: every `async` call, `await` and `then` it makes, and those of the work
 * it starts. Only descendants of its own async scope count, so work an earlier call left running
 * (a deferred commit, a store's background flush) never adds to the count.
 */
async function promises<T>(run: () => Promise<T>): Promise<{ count: number; value: T }> {
  let count = 0;
  const scope = new AsyncResource("promises");
  const ours = new Set([scope.asyncId()]);
  const hook = createHook({
    init(id, type, trigger) {
      if (!ours.has(trigger)) return;
      ours.add(id);
      if (type === "PROMISE") count += 1;
    },
  });
  hook.enable();
  try {
    const value = await scope.runInAsyncScope(run);
    return { count, value };
  } finally {
    hook.disable();
    scope.emitDestroy();
  }
}

/** Every call into the store, by receiver path, through any nesting of receivers. */
class Calls {
  readonly counts = new Map<string, number>();

  wrap<T extends object>(target: T, path = ""): T {
    return new Proxy(target, {
      get: (object, key, receiver) => {
        const value: unknown = Reflect.get(object, key, receiver);
        if (typeof key === "symbol") return value;
        const at = path === "" ? key : `${path}.${key}`;
        if (typeof value === "function") {
          return (...args: unknown[]) => {
            this.counts.set(at, (this.counts.get(at) ?? 0) + 1);
            return Reflect.apply(value, object, args);
          };
        }
        return typeof value === "object" && value !== null ? this.wrap(value, at) : value;
      },
    });
  }

  get total(): number {
    let total = 0;
    for (const count of this.counts.values()) total += count;
    return total;
  }
}

/** Deep walks of a value: each outermost entry into a walking helper counts once. */
class Walks {
  readonly counts = new Map<string, number>();
  private depth = 0;
  private readonly restores: (() => void)[] = [];

  constructor() {
    const names = ["check", "object", "clone", "freeze", "pending", "json", "convexJson", "verify"];
    for (const name of names) {
      const original: unknown = Reflect.get(Value, name);
      if (typeof original !== "function") throw new Error(`Value.${name} is not a walk`);
      Reflect.set(Value, name, (...args: unknown[]) =>
        this.enter(name, () => original.apply(Value, args)),
      );
      this.restores.push(() => Reflect.set(Value, name, original));
    }
    vi.mocked(validate.validateJson).mockClear();
  }

  private enter(name: string, run: () => unknown): unknown {
    if (this.depth === 0) this.counts.set(name, (this.counts.get(name) ?? 0) + 1);
    this.depth += 1;
    try {
      return run();
    } finally {
      this.depth -= 1;
    }
  }

  get total(): number {
    let total = vi.mocked(validate.validateJson).mock.calls.length;
    for (const count of this.counts.values()) total += count;
    return total;
  }

  restore(): void {
    for (const restore of this.restores) restore();
  }
}

const opened: Store<NativeStore>[] = [];

afterEach(async () => {
  for (const store of opened.splice(0)) await store.close();
});

/** A runner whose store calls are counted, and beneath them the binding calls that cross into the artifact. */
async function runner(): Promise<{
  runner: LocalRunner;
  store: Store;
  calls: Calls;
  crossings: Calls;
}> {
  const native = await openNativeStore(nativeModule().Store, temporaryPath("work"));
  opened.push(native);
  const crossings = new Calls();
  const store = new Store(crossings.wrap(native.binding));
  await store.setup(schema.runtime);
  const calls = new Calls();
  const counted = new LocalRunner({}, calls.wrap(store), schema.runtime, {
    localModules: { "local/issues": () => Promise.resolve(issues) },
  });
  await counted.local.ready;
  return { runner: counted, store, calls, crossings };
}

/** What the page sends with a local mutation: its crossing id and, from an older page, a push call. */
const crossing = (ordinal: number) => ({
  mutationId: `page:${ordinal}`,
  mutationIsFresh: true,
  pushCall: { fn: "local/issues:insert", rngSeed: `rng-${ordinal}` },
});

const rows = (count: number) =>
  Array.from({ length: count }, (_, index) => ({
    title: `issue ${index}`,
    priority: index % 5,
    labels: ["bug", "p1"],
  }));

/**
 * A device-placement mutation never pushes, so it builds no push envelope: no row witness, no
 * version read, no hash. Its work is one commit and a bounded number of walks per row it writes.
 */
describe("the work a local mutation does", () => {
  /**
   * Law: a mutation commits through the one batch commit whatever observes the store: a watch, a
   * trace subscriber or nothing at all, one row or many.
   */
  test("a mutation commits through the one batch commit, whatever observes it", async () => {
    await hegel.testAsync(async (tc) => {
      const watched = tc.draw(gs.booleans());
      const traced = tc.draw(gs.booleans());
      const count = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      const { runner: counted, calls } = await runner();
      const stops: (() => void)[] = [];
      if (watched) stops.push(counted.watch("local/issues:top", { limit: 4 }, () => undefined));
      const spans: Span[] = [];
      if (traced) stops.push(counted.trace.subscribe((span) => spans.push(span)));
      try {
        calls.counts.clear();
        await counted.mutation(
          issues.insert,
          { rows: rows(count) },
          { mutationId: "page:0", mutationIsFresh: true },
        );
        const commits = [...calls.counts].filter(([path]) => path.endsWith("commit"));
        expect(commits, JSON.stringify({ watched, traced, count })).toEqual([["commit", 1]]);
        // The commit reports the rows it wrote, whoever observes it.
        if (traced)
          expect(
            spans
              .filter((span) => span.name === "store.commit" && span.end !== undefined)
              .map((span) => span.attributes.writes),
          ).toEqual([count]);
      } finally {
        for (const stop of stops) stop();
        counted.close();
      }
    }, settings(12));
  });

  test("an insert of 1 or 10 rows hashes nothing and walks each row a bounded number of times", async () => {
    const { runner: counted, calls } = await runner();
    const work = [];
    for (const [ordinal, count] of [1, 10].entries()) {
      calls.counts.clear();
      vi.mocked(hash.hashDocument).mockClear();
      vi.mocked(hash.hashValue).mockClear();
      const walks = new Walks();
      try {
        await counted.mutation(issues.insert, { rows: rows(count) }, crossing(ordinal));
      } finally {
        walks.restore();
      }
      work.push({
        count,
        hashes:
          vi.mocked(hash.hashDocument).mock.calls.length +
          vi.mocked(hash.hashValue).mock.calls.length,
        commits: calls.counts.get("commit") ?? 0,
        calls: calls.total,
        versions: calls.counts.get("doc.version.read") ?? 0,
        walks: walks.total,
      });
    }
    const [one, ten] = work;
    expect(one).toMatchObject({ hashes: 0, commits: 1, versions: 0 });
    expect(ten).toMatchObject({ hashes: 0, commits: 1, versions: 0 });
    // Pinned at what the runtime spends today; the single validate-and-encode pass lowers both.
    expect(one?.walks).toBeLessThanOrEqual(14);
    expect((ten?.walks ?? 0) - (one?.walks ?? 0)).toBeLessThanOrEqual(9 * 7);
    expect(one?.calls).toBeLessThanOrEqual(1 + 3);
    expect(ten?.calls).toBeLessThanOrEqual(10 + 3);
  });

  test("a patch reads its row once, reads no version and hashes nothing", async () => {
    const { runner: counted, calls } = await runner();
    const inserted = await counted.mutation(issues.insert, { rows: rows(1) }, crossing(0));
    const id = Array.isArray(inserted) ? inserted[0] : undefined;
    calls.counts.clear();
    vi.mocked(hash.hashDocument).mockClear();
    vi.mocked(hash.hashValue).mockClear();
    await counted.mutation(issues.prioritize, { id, priority: 4 }, crossing(1));
    expect(vi.mocked(hash.hashDocument).mock.calls.length).toBe(0);
    expect(calls.counts.get("doc.version.read") ?? 0).toBe(0);
    expect(calls.counts.get("doc.read")).toBe(1);
  });
});

/**
 * A query's reads reach the store once each: a get is one document read and an index read one
 * page read, with no version, manifest or device-field read for a table that has none of them.
 * The reads a handler issues together cross into the artifact as one batch, and its result is
 * checked without walking the rows the store handed it.
 */
describe("the work a local query does", () => {
  test("a detail read crosses into the artifact once per round of reads, and walks no row", async () => {
    const { runner: counted, store, calls, crossings } = await runner();
    const inserted = await counted.mutation(issues.insert, { rows: rows(10) }, crossing(0));
    const ids = Array.isArray(inserted) ? inserted : [];
    store.clearReadCacheForBench();
    calls.counts.clear();
    crossings.counts.clear();
    const walked = vi.spyOn(Value, "wellFormed");
    const walks = new Walks();
    let result: unknown;
    try {
      result = await counted.query(issues.detail, { id: ids[0], related: ids.slice(1, 4) });
    } finally {
      walked.mockRestore();
      walks.restore();
    }
    // The runner checks the arguments once as a Convex object; running the query checks no more.
    expect(walks.counts.get("object")).toBe(1);
    expect(Value.plain(result)?.peers).toHaveLength(2);
    // The scheduler's lease belongs to the insert before the query, not to the read.
    const reads = [...calls.counts].filter(([path]) => !path.startsWith("schedule."));
    expect(Object.fromEntries(reads)).toEqual({ "doc.read": 4, "doc.page.read": 1 });
    const crossed = [...crossings.counts].filter(([path]) => !path.startsWith("schedule."));
    expect(Object.fromEntries(crossed)).toEqual({ "doc.batch.read": 2 });
    const rowStrings = walked.mock.calls.filter(([text]) => /^issue \d+$/.test(text));
    expect(rowStrings).toEqual([]);
  });
});

/**
 * A read's promises are the work its awaits schedule, each a microtask turn on the worker: a query
 * makes a fixed number of them, a get a few more, and none repeat per row of a page. Before the
 * index read's two nested generators became one and a get's cache, batch and reader layers
 * chained instead of awaiting, a detail made 79 and each further get 9.8.
 */
describe("the promises a local query makes", () => {
  test("a detail read makes a bounded number, and a bounded number per get", async () => {
    const { runner: counted, store } = await runner();
    const inserted = await counted.mutation(issues.insert, { rows: rows(20) }, crossing(0));
    const ids = Array.isArray(inserted) ? inserted : [];
    const made: number[] = [];
    // The first run also resolves the module and its validators, which later runs reuse.
    for (const related of [1, 1, 10]) {
      store.clearReadCacheForBench();
      const args = { id: ids[0], related: ids.slice(1, 1 + related) };
      made.push((await promises(() => counted.query(issues.detail, args))).count);
    }
    const [, one = 0, ten = 0] = made;
    expect(one).toBeLessThanOrEqual(57);
    expect(ten - one).toBeLessThanOrEqual(9 * 5);
  });
});

/**
 * A `take(n)` asks the store for the `n` rows it returns: every row a page holds is decoded, so a
 * row past the limit is work no one reads (it asked for `n + 1` before). The store answers only
 * rows within the index bounds, so no stored row is compared against them again (two compares a
 * row before).
 */
describe("the rows a local take reads", () => {
  test("take(20) and take(200) each ask for their rows and compare none of them", async () => {
    const { runner: counted, store } = await runner();
    await counted.mutation(issues.insert, { rows: rows(1_100) }, crossing(0));
    const read = vi.spyOn(store.doc.page, "read");
    const compare = vi.spyOn(Value, "compare");
    try {
      for (const limit of [20, 200]) {
        store.clearReadCacheForBench();
        read.mockClear();
        compare.mockClear();
        const result = await counted.query(issues.top, { limit });
        expect(result).toHaveLength(limit);
        expect(read.mock.calls.map(([spec]) => spec.pageSize)).toEqual([limit]);
        expect(compare.mock.calls.length).toBe(0);
      }
    } finally {
      compare.mockRestore();
    }
  });
});

/**
 * The bounds check a stored row skips holds only for the rows the store answered: a row the
 * mutation's own draft moved out of the range leaves the result, and one it moved in joins it,
 * though the store still holds each at its old place.
 */
describe("the rows a draft moves across index bounds", () => {
  test("a take inside a mutation sees its own moves out of and into the range", async () => {
    const { runner: counted } = await runner();
    const inserted = await counted.mutation(issues.insert, { rows: rows(10) }, crossing(0));
    const ids = Array.isArray(inserted) ? inserted.map(String) : [];
    const [out, into] = [ids[0], ids[3]];
    const seen = await counted.mutation(issues.swap, { out, into }, crossing(1));
    const expected = ids.filter((_, at) => at % 5 === 0 && at !== 0).concat([into ?? ""]);
    expect(Array.isArray(seen) ? [...seen].sort() : seen).toEqual([...expected].sort());
  });
});

/**
 * A transaction's commit and a store's open cost what they touch, not what the store holds: a
 * drawn patch commits in the same store calls, artifact crossings and walks however many rows the
 * store holds, and so does a reopen and its first page, a page past a cursor, and a count.
 */
describe("the work a commit and an open do beside the rows a store holds", () => {
  /** Every count of a measurement as one counter, named by its tally and path. */
  const counted = (tallies: Record<string, Record<string, number> | number>) =>
    Object.fromEntries(
      Object.entries(tallies).flatMap(([tally, counts]) =>
        typeof counts === "number"
          ? [[tally, counts]]
          : Object.entries(counts).map(([path, count]) => [`${tally} ${path}`, count]),
      ),
    );
  /**
   * The rows a store holds, in fives so a tally of one priority of five counts them exactly, and at
   * least a hundred so the top twenty of one priority are there to read.
   */
  const held = (shape: Shape) => 5 * (shape["fives"] ?? 0);
  const scaling = new Scaling([Scaling.constant("fives", 20, 24)]);

  test("a drawn patch commits in the same work beside the rows held as it scales", async () => {
    await hegel.testAsync(async (tc) => {
      const priority = tc.draw(gs.integers({ minValue: 0, maxValue: 9 }));
      const fraction = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
      const measured = async (held: number) => {
        const { runner: counted, calls, crossings } = await runner();
        const inserted = await counted.mutation(issues.insert, { rows: rows(held) }, crossing(0));
        const ids = Array.isArray(inserted) ? inserted : [];
        const id = ids[Math.floor(((ids.length - 1) * fraction) / 255)];
        await counted.mutation(issues.prioritize, { id: ids[0], priority }, crossing(1));
        calls.counts.clear();
        crossings.counts.clear();
        const walks = new Walks();
        try {
          await counted.mutation(issues.prioritize, { id, priority: priority + 1 }, crossing(2));
        } finally {
          walks.restore();
        }
        // The scheduler's lease is the runner's own timer, written whenever it falls due.
        const tally = (of: Calls) =>
          Object.fromEntries([...of.counts].filter(([path]) => !path.startsWith("schedule.")));
        return { calls: tally(calls), crossings: tally(crossings), walks: walks.total };
      };
      await scaling.check(tc, async (shape) => counted(await measured(held(shape))));
    }, settings(4));
  });

  test("a first page, a page past its cursor and a count cross into the artifact the same as it scales", async () => {
    await hegel.testAsync(async (tc) => {
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 10 }));
      const priority = tc.draw(gs.integers({ minValue: 0, maxValue: 4 }));
      const measured = async (held: number) => {
        const { runner: counted, store, crossings } = await runner();
        await counted.mutation(issues.insert, { rows: rows(held) }, crossing(0));
        const read = async <T>(run: () => Promise<T>) => {
          store.clearReadCacheForBench();
          crossings.counts.clear();
          const result = await run();
          // The scheduler's lease is the runner's own timer, read whenever it falls due.
          const counts = [...crossings.counts].filter(([path]) => !path.startsWith("schedule."));
          return { result, crossings: Object.fromEntries(counts) };
        };
        const first = await read(() => counted.query(issues.page, { numItems, cursor: null }));
        const page = first.result as { page: unknown[]; continueCursor: string };
        expect(page.page).toHaveLength(numItems);
        const next = await read(() =>
          counted.query(issues.page, { numItems, cursor: page.continueCursor }),
        );
        expect((next.result as { page: unknown[] }).page).toHaveLength(numItems);
        const tally = await read(() => counted.query(issues.tally, { priority }));
        expect(tally.result).toBe(held / 5);
        return { first: first.crossings, next: next.crossings, tally: tally.crossings };
      };
      await scaling.check(tc, async (shape) => counted(await measured(held(shape))));
    }, settings(4));
  });

  test("a reopen and its first page cross into the artifact the same as it scales", async () => {
    await hegel.testAsync(async (tc) => {
      const limit = tc.draw(gs.integers({ minValue: 1, maxValue: 20 }));
      const measured = async (held: number) => {
        const path = temporaryPath("reopen");
        const seeded = await openNativeStore(nativeModule().Store, path);
        await seeded.setup(schema.runtime);
        const writer = new LocalRunner({}, seeded, schema.runtime, {
          localModules: { "local/issues": () => Promise.resolve(issues) },
        });
        await writer.local.ready;
        await writer.mutation(issues.insert, { rows: rows(held) }, crossing(0));
        await seeded.close();
        const crossings = new Calls();
        const native = await openNativeStore(nativeModule().Store, path);
        opened.push(native);
        const store = new Store(crossings.wrap(native.binding));
        await store.setup(schema.runtime);
        const opening = Object.fromEntries(crossings.counts);
        const reader = new LocalRunner({}, store, schema.runtime, {
          localModules: { "local/issues": () => Promise.resolve(issues) },
        });
        await reader.local.ready;
        crossings.counts.clear();
        const top = await reader.query(issues.top, { limit });
        expect(top).toHaveLength(limit);
        // The scheduler's lease is the reader's own timer, written whenever it falls due.
        const page = [...crossings.counts].filter(([path]) => !path.startsWith("schedule."));
        return { opening, page: Object.fromEntries(page) };
      };
      await scaling.check(tc, async (shape) => counted(await measured(held(shape))));
    }, settings(3));
  });
});

/**
 * A reopened store answers each watch an application opens on it at the work of that watch: the
 * crossings into the artifact the watches' first answers make, and those of a later write every
 * watch reads, grow at most linearly with the watches.
 */
test("a reopen's watches answer at work linear in the watches as they scale", async () => {
  const scaling = new Scaling([Scaling.linear("watches", 4, 8)], {
    slack: { first: 64, write: 16 },
  });
  await hegel.testAsync(async (tc) => {
    const limit = tc.draw(gs.integers({ minValue: 1, maxValue: 10 }));
    await scaling.check(tc, async (shape) => {
      const watches = shape["watches"] ?? 0;
      const path = temporaryPath("watched");
      const seeded = await openNativeStore(nativeModule().Store, path);
      await seeded.setup(schema.runtime);
      const writer = new LocalRunner({}, seeded, schema.runtime, {
        localModules: { "local/issues": () => Promise.resolve(issues) },
      });
      await writer.local.ready;
      const inserted = await writer.mutation(issues.insert, { rows: rows(100) }, crossing(0));
      const [id] = Array.isArray(inserted) ? inserted : [];
      await seeded.close();
      const crossings = new Calls();
      const native = await openNativeStore(nativeModule().Store, path);
      opened.push(native);
      const store = new Store(crossings.wrap(native.binding));
      await store.setup(schema.runtime);
      const reader = new LocalRunner({}, store, schema.runtime, {
        localModules: { "local/issues": () => Promise.resolve(issues) },
      });
      await reader.local.ready;
      crossings.counts.clear();
      const answered = new Set<number>();
      const stops = Array.from({ length: watches }, (_, at) =>
        reader.watch(issues.top, { limit: limit + at }, () => answered.add(at)),
      );
      for (let turn = 0; turn < 200 && answered.size < watches; turn += 1)
        await new Promise((resolve) => setTimeout(resolve, 0));
      expect(answered.size).toBe(watches);
      const total = (of: Calls) =>
        [...of.counts]
          .filter(([at]) => !at.startsWith("schedule."))
          .reduce((sum, [, n]) => sum + n, 0);
      const first = total(crossings);
      crossings.counts.clear();
      await reader.mutation(issues.prioritize, { id, priority: 9 }, crossing(1));
      const write = total(crossings);
      for (const stop of stops) stop();
      return { first, write };
    });
  }, settings(3));
});

const replicatedSchema = defineSchema({ notes: defineTable({ title: v.string() }) });
const { mutation: replicatedMutation } =
  defineFunctions<DataModelFromSchemaDefinition<typeof replicatedSchema>>().replicated;
const notes = {
  insert: replicatedMutation({
    args: { count: v.number() },
    handler: async (ctx, { count }) => {
      for (let at = 0; at < count; at += 1) await ctx.db.insert("notes", { title: `n${at}` });
    },
  }),
};

/**
 * Law: a commit reports every write it makes: the rows, and beside a replicated row the mapping
 * its id takes, so `n` replicated inserts report `2n` writes.
 */
test("a replicated insert's commit reports its rows and their id mappings", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    const storeSchema = embedded(replicatedSchema).analysis.storeSchema;
    const native = await openNativeStore(nativeModule().Store, temporaryPath("work-notes"));
    opened.push(native);
    await native.setup(storeSchema);
    const runner = new LocalRunner({ notes }, native, storeSchema);
    const spans: Span[] = [];
    const stop = runner.trace.subscribe((span) => spans.push(span));
    try {
      await runner.mutation("notes:insert", { count });
      expect(
        spans
          .filter((span) => span.name === "store.commit" && span.end !== undefined)
          .map((span) => span.attributes.writes),
      ).toEqual([2 * count]);
    } finally {
      stop();
      runner.close();
    }
  }, settings(6));
});
