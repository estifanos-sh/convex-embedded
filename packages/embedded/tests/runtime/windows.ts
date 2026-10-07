import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable } from "convex/server";
import type { DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { Core } from "../../src/runtime/core";
import { Queries } from "../../src/runtime/execute";
import { type Interval, Intervals } from "../../src/runtime/intervals";
import { Value } from "../../src/runtime/value";
import type { StoredDoc } from "../../src/storage/types";
import { defineFunctions } from "../testkit/functions";
import { localIdForKey } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { RetainedResultStore } from "../testkit/result";
import { embedded } from "../testkit/schema";

const appSchema = defineSchema({
  events: defineTable({ at: v.optional(v.number()), tag: v.number() }).index("by_at", ["at"]),
});
type DataModel = DataModelFromSchemaDefinition<typeof appSchema>;
const runtimeSchema = embedded(appSchema).runtime;
const { query } = defineFunctions<DataModel>().replicated;

const spec = v.object({
  eq: v.optional(v.number()),
  lo: v.optional(v.number()),
  loInclusive: v.boolean(),
  hi: v.optional(v.number()),
  hiInclusive: v.boolean(),
  order: v.union(v.literal("asc"), v.literal("desc")),
  page: v.optional(v.object({ numItems: v.number(), cursor: v.union(v.string(), v.null()) })),
});

const functions = {
  read: query({
    args: { spec },
    handler: async (ctx, { spec: { eq, lo, loInclusive, hi, hiInclusive, order, page } }) => {
      const scan = ctx.db.query("events").withIndex("by_at", (range) => {
        if (eq !== undefined) return range.eq("at", eq);
        const low =
          lo === undefined ? range : loInclusive ? range.gte("at", lo) : range.gt("at", lo);
        return hi === undefined ? low : hiInclusive ? low.lte("at", hi) : low.lt("at", hi);
      });
      const ordered = scan.order(order);
      return page === undefined ? await ordered.collect() : await ordered.paginate(page);
    },
  }),
};

/** What one run tracked of its read: the interval of keys and the rows it may hold. */
interface Tracked {
  intervals: Interval[];
  matches: ((doc: StoredDoc) => boolean)[];
  whole: boolean;
}

async function run(
  store: RetainedResultStore,
  args: Record<string, unknown>,
): Promise<{ answer: unknown; tracked: Tracked }> {
  const core = new Core({ windows: functions }, store, runtimeSchema, {});
  const tracked: Tracked = { intervals: [], matches: [], whole: false };
  const answer = await new Queries(core).run("windows:read", args, {
    tracker: {
      table: () => {
        tracked.whole = true;
      },
      scan: (_table, match) => {
        tracked.matches.push(match);
      },
      range: (_table, _index, _fields, interval, match) => {
        tracked.intervals.push(interval);
        tracked.matches.push(match);
      },
    },
  });
  return { answer, tracked };
}

const row = (key: string, at: number | undefined, time: number, tag = 0): StoredDoc => ({
  _id: localIdForKey("events", key),
  _creationTime: time,
  ...(at === undefined ? {} : { at }),
  tag,
});

/**
 * A range read or a page tracks exactly the keys a row could change its answer at: for every
 * drawn read (bounds open or closed on either side, either order, a first page or the next) and
 * every place a new row could land, the answer changes exactly when the tracked interval holds the
 * row's key and its match takes the row.
 */
test("a range or a page tracks exactly the keys a written row changes its answer at", async () => {
  await hegel.testAsync(async (tc) => {
    const rows = tc.draw(gs.integers({ minValue: 0, maxValue: 6 }));
    const store = new RetainedResultStore(runtimeSchema, true);
    for (let at = 0; at < rows; at += 1) {
      const doc = row(`r${at}`, 2 * at, at + 1);
      store.docs.set(doc._id, doc);
    }
    const bound = () =>
      tc.draw(gs.booleans()) ? undefined : tc.draw(gs.integers({ minValue: -1, maxValue: 12 }));
    const paged = tc.draw(gs.booleans());
    const shape = {
      ...(tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) === 0
        ? { eq: tc.draw(gs.integers({ minValue: -1, maxValue: 12 })) }
        : {}),
      lo: bound(),
      loInclusive: tc.draw(gs.booleans()),
      hi: bound(),
      hiInclusive: tc.draw(gs.booleans()),
      order: tc.draw(gs.sampledFrom(["asc", "desc"] as const)),
    };
    const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
    let args: Record<string, unknown> = { spec: shape };
    if (paged) {
      const first = { spec: { ...shape, page: { numItems, cursor: null } } };
      args = first;
      if (tc.draw(gs.booleans())) {
        const { answer } = await run(store, first);
        const { continueCursor, isDone } = answer as { continueCursor: string; isDone: boolean };
        if (!isDone) args = { spec: { ...shape, page: { numItems, cursor: continueCursor } } };
      }
    }
    const before = await run(store, args);
    // A read with no bound reads its table whole, unless it is a page, which reads its window; a
    // leading equality is tracked by its value, never as a window.
    const ranged =
      shape.eq === undefined && (paged || shape.lo !== undefined || shape.hi !== undefined);
    expect(before.tracked.whole).toBe(!ranged && shape.eq === undefined);
    expect(before.tracked.intervals).toHaveLength(ranged ? 1 : 0);
    expect(before.tracked.matches).toHaveLength(ranged || shape.eq !== undefined ? 1 : 0);
    const [interval] = before.tracked.intervals;
    const [match] = before.tracked.matches;
    if (match === undefined) return;
    // A new row in every gap between the rows, one with no `at`, which sorts before every number,
    // and every row rewritten where it stands.
    const probes = [
      row("missing", undefined, 100),
      ...Array.from({ length: rows + 1 }, (_, gap) => row("probe", 2 * gap - 1, 100)),
      ...Array.from({ length: rows }, (_, at) => row(`r${at}`, 2 * at, at + 1, 1)),
    ];
    for (const written of probes) {
      const held = store.docs.get(written._id);
      const key = [written["at"], written._creationTime, written._id];
      store.docs.set(written._id, written);
      const after = await run(store, args);
      if (held === undefined) store.docs.delete(written._id);
      else store.docs.set(written._id, held);
      const changed = !Value.equal(Value.json(before.answer), Value.json(after.answer));
      if (interval !== undefined) expect(Intervals.holds(interval, key), written._id).toBe(changed);
      expect(match(written), written._id).toBe(changed);
    }
  }, settings(150));
});
