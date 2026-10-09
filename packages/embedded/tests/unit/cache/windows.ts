import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { Intervals } from "../../../src/runtime/intervals";
import { PageIndex } from "../../../src/storage/pages";
import { PENDING_COMMIT_TS, type Bound, type StoredDoc } from "../../../src/storage/types";
import { Window } from "../../../src/storage/window";
import { localIdForKey } from "../../testkit/id";
import { settings } from "../../testkit/merge/history";
import { embedded } from "../../testkit/schema";

const runtimeSchema = embedded(
  defineSchema({ events: defineTable({ at: v.optional(v.number()) }).index("by_at", ["at"]) }),
).runtime;
const table = runtimeSchema.tables.find((def) => def.name === "events");

const event = (key: string, at: number | "pending" | undefined, time: number): StoredDoc => ({
  _id: localIdForKey("events", key),
  _creationTime: time,
  ...(at === undefined ? {} : { at: at === "pending" ? PENDING_COMMIT_TS : at }),
});

/** A leading range bound as a model holds it. */
interface Range {
  lower?: number;
  lowerInclusive?: boolean;
  upper?: number;
  upperInclusive?: boolean;
}

/** A cached page as a model holds it: what its window was decoded from. */
interface Page {
  readonly index: "by_at" | undefined;
  readonly range: Range;
  /** A leading equality bound on `at`, which files the page by its value. */
  readonly point?: number;
  readonly order: "asc" | "desc";
  readonly last: StoredDoc | undefined;
  readonly resumed: readonly number[] | undefined;
}

/**
 * A row's key in a page's index: `at` then creation time, or creation time alone. A missing `at`
 * sorts before every number, and one the store has not stamped has no key yet.
 */
const keyOf = (page: Page, doc: StoredDoc): number[] | undefined => {
  if (page.index === undefined) return [doc._creationTime];
  const at = doc["at"];
  if (at === undefined) return [-1, doc._creationTime];
  return typeof at === "number" ? [at, doc._creationTime] : undefined;
};

/** Lexicographic order of two keys over the parts both hold. */
const compared = (left: readonly number[], right: readonly number[]): number => {
  for (const [at, part] of left.entries()) {
    const other = right[at];
    if (other === undefined) break;
    if (part !== other) return part < other ? -1 : 1;
  }
  return 0;
};

const above = ({ lower, lowerInclusive }: Range, value: number) =>
  lower === undefined || (lowerInclusive === false ? value > lower : value >= lower);
const below = ({ upper, upperInclusive }: Range, value: number) =>
  upper === undefined || (upperInclusive === false ? value < upper : value <= upper);

/**
 * Whether `doc` can appear in the page, by the page's own definition: inside its bound, at or
 * past the key it resumed after, and when it closed, at or before its last row, in its order. A
 * row whose key the page cannot read can always appear.
 */
const appears = (page: Page, doc: StoredDoc): boolean => {
  const key = keyOf(page, doc);
  if (key === undefined) return true;
  const [first = 0] = key;
  if (page.point !== undefined && first !== page.point) return false;
  if (!above(page.range, first) || !below(page.range, first)) return false;
  const sign = page.order === "asc" ? 1 : -1;
  if (page.resumed !== undefined && sign * compared(key, page.resumed) < 0) return false;
  const last = page.last === undefined ? undefined : keyOf(page, page.last);
  return last === undefined || sign * compared(key, last) <= 0;
};

/**
 * Whether `key` lies in the page's interval: from its resumed key, else its bound, on the side
 * its order starts, to its last row, else its bound, on the side it ends; ties at either key in.
 */
const inside = (page: Page, key: readonly number[]): boolean => {
  const [first = 0] = key;
  const last = page.last === undefined ? undefined : keyOf(page, page.last);
  const asc = page.order === "asc";
  const lower = asc ? page.resumed : last;
  const upper = asc ? last : page.resumed;
  const low = lower === undefined ? above(page.range, first) : compared(key, lower) >= 0;
  const high = upper === undefined ? below(page.range, first) : compared(key, upper) <= 0;
  return low && high;
};

/** A drawn page over `events` and its window, or `undefined` when no window can be decoded. */
function drawn(tc: hegel.TestCase, value: () => number, name: string) {
  if (table === undefined) throw new Error("schema has events");
  const index = tc.draw(gs.sampledFrom(["by_at", undefined] as const));
  const range: Range = {};
  if (index !== undefined && tc.draw(gs.booleans())) {
    range.lower = value();
    range.lowerInclusive = tc.draw(gs.booleans());
  }
  if (index !== undefined && tc.draw(gs.booleans())) {
    range.upper = value();
    range.upperInclusive = tc.draw(gs.booleans());
  }
  const last = tc.draw(gs.booleans()) ? event(`l${name}`, value(), value()) : undefined;
  const resumed = tc.draw(gs.booleans()) ? [value(), value()] : undefined;
  const point =
    index !== undefined &&
    range.lower === undefined &&
    range.upper === undefined &&
    tc.draw(gs.booleans())
      ? value()
      : undefined;
  const page: Page = {
    index,
    range,
    ...(point === undefined ? {} : { point }),
    order: tc.draw(gs.sampledFrom(["asc", "desc"] as const)),
    last,
    resumed: resumed?.slice(0, index === undefined ? 1 : 2),
  };
  const bound: Bound = { kind: "range", ...range };
  const window = Window.decode(
    table,
    index,
    point !== undefined
      ? [{ kind: "eq", value: point }]
      : range.lower === undefined && range.upper === undefined
        ? []
        : [bound],
    page.order,
    last !== undefined,
    last,
    resumed === undefined ? undefined : [...resumed, "x"],
  );
  return window === undefined ? undefined : { page, window };
}

const entry = (window: Window | undefined) => ({
  bytes: 1,
  shareable: true,
  table: "events",
  value: { cursor: null, docs: [] },
  window,
});

/**
 * A page's window proves a row absent exactly when the row cannot appear in the page, and its
 * interval holds exactly the keys between the ends its resumed key, last row and bound set,
 * whatever bound, order, resumed key and close each was cached with.
 */
test("a page's window and interval hold exactly the rows it can show", async () => {
  await hegel.testAsync((tc) => {
    const value = () => tc.draw(gs.integers({ minValue: 0, maxValue: 6 }));
    const held = drawn(tc, value, "p");
    if (held === undefined) return;
    const { page, window } = held;
    for (let probe = 0; probe < 8; probe += 1) {
      const doc = event(`w${probe}`, tc.draw(gs.booleans()) ? value() : undefined, value());
      const row = window.key(doc);
      expect(window.misses(row)).toBe(!appears(page, doc));
      const key = Window.text(row);
      const modelled = keyOf(page, doc);
      if (key === undefined || modelled === undefined) throw new Error("a stamped row has a key");
      if (page.point !== undefined) continue;
      expect(Intervals.holds(window.interval, key)).toBe(inside(page, modelled));
    }
  }, settings(400));
});

/**
 * A write reaches exactly the cached pages its row could appear in: every page without a window,
 * and of the pages with one, those whose window does not prove the row absent, through drawn
 * drops and clears.
 */
test("a write reaches exactly the cached pages whose window does not prove its row absent", async () => {
  await hegel.testAsync((tc) => {
    const index = new PageIndex();
    const pages = new Map<string, Page | undefined>();
    const value = () => tc.draw(gs.integers({ minValue: 0, maxValue: 10 }));
    const probe = (name: string) => {
      const at = tc.draw(gs.integers({ minValue: 0, maxValue: 5 }));
      const written = event(name, at === 0 ? undefined : at === 1 ? "pending" : value(), value());
      const reached = new Set<string>();
      index.reach("events", written._id, written, reached);
      const expected = [...pages]
        .filter(([, page]) => page === undefined || appears(page, written))
        .map(([key]) => key);
      expect([...reached].toSorted()).toEqual(expected.toSorted());
    };
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
    for (let step = 0; step < steps; step += 1) {
      const action = tc.draw(gs.integers({ minValue: 0, maxValue: 9 }));
      const key = `p${step}`;
      if (action <= 3) {
        const held = drawn(tc, value, key);
        if (held === undefined) continue;
        pages.set(key, held.page);
        index.add(key, entry(held.window));
      } else if (action === 4) {
        pages.set(key, undefined);
        index.add(key, entry(undefined));
      } else if (action <= 6) {
        const keys = [...pages.keys()];
        if (keys.length === 0) continue;
        const dropped = keys[tc.draw(gs.integers({ minValue: 0, maxValue: keys.length - 1 }))];
        if (dropped === undefined) continue;
        pages.delete(dropped);
        index.drop(dropped);
      } else if (action === 7) {
        pages.clear();
        index.clear();
      } else probe(`w${step}`);
      // Nothing is filed but under the pages held: an open table, and for pages with windows filed
      // by range or by point, a table and a group for each index.
      const held = [...pages.values()];
      const filed = (point: boolean) => {
        const indexes = new Set(
          held.flatMap((page) =>
            page === undefined || (page.point !== undefined) !== point ? [] : [page.index],
          ),
        );
        return indexes.size > 0 ? 1 + indexes.size : 0;
      };
      const expected = (held.includes(undefined) ? 1 : 0) + filed(false) + filed(true);
      expect(index.filed).toBe(expected);
    }
    probe("last");
  }, settings(300));
});

/** A resumed key holding a value the store has not stamped yet proves nothing: no window. */
test("a page resumed past a key it cannot order has no window", () => {
  if (table === undefined) throw new Error("schema has events");
  expect(Window.decode(table, "by_at", [], "asc", false, undefined, [1, PENDING_COMMIT_TS])).toBe(
    undefined,
  );
  expect(Window.decode(table, "by_at", [], "asc", false, undefined, [1, 2])).toBeDefined();
});
