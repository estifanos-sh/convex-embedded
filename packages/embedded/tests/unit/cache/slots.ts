import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, expect, test, vi } from "vitest";

import * as encoding from "../../../src/lib/base64";
import { ReadCache } from "../../../src/storage/cache";
import { PENDING_COMMIT_TS } from "../../../src/storage/types";
import type {
  Bound,
  ColValue,
  CountSpec,
  DocPage,
  ReadSpec,
  StoredDoc,
} from "../../../src/storage/types";
import { localIdForKey } from "../../testkit/id";
import { settings } from "../../testkit/merge/history";
import { embedded } from "../../testkit/schema";

vi.mock("../../../src/lib/base64", async (original) => {
  const actual = await original<typeof import("../../../src/lib/base64")>();
  return { ...actual, base64: vi.fn(actual.base64) };
});

/**
 * A read's cache slot and a cached page's window are bookkeeping on every cold read: they are
 * keyed without serializing the read as JSON or encoding its index values as base64, and two
 * reads share a slot only when every part that shapes their answer is the same.
 */

const runtimeSchema = embedded(
  defineSchema({
    issues: defineTable({ team: v.string(), priority: v.number() }).index("by_team", ["team"]),
  }),
).runtime;

afterEach(() => {
  vi.restoreAllMocks();
});

function issue(key: string, team: string, time: number): StoredDoc {
  return { _id: localIdForKey("issues", key), _creationTime: time, team, priority: 0 };
}

test("a page read is slotted, cached and reached by a write without JSON or base64", () => {
  const cache = new ReadCache();
  cache.adoptSchema(runtimeSchema);
  const json = vi.spyOn(JSON, "stringify");
  vi.mocked(encoding.base64).mockClear();
  const spec: ReadSpec = {
    table: "issues",
    index: "by_team",
    bounds: [{ kind: "eq", value: "eng" }],
    order: "asc",
    pageSize: 50,
  };
  const page: DocPage = { cursor: null, docs: [issue("a", "eng", 1), issue("b", "eng", 2)] };
  cache.writePage(cache.pageSlot(spec), page, spec);
  expect(cache.readPage(cache.pageSlot(spec))).toBe(page);
  cache.countSlot({ table: "issues", index: "by_team", bounds: [{ kind: "eq", value: "eng" }] });
  expect(json).not.toHaveBeenCalled();
  expect(encoding.base64).not.toHaveBeenCalled();
});

const columns: readonly ColValue[] = [
  "1",
  1,
  1n,
  0,
  -0,
  null,
  undefined,
  true,
  false,
  "true",
  "a",
  "a;sb",
  "",
  PENDING_COMMIT_TS,
];

function absent<T>(drawn: T): (tc: hegel.TestCase) => T | undefined {
  return (tc) => (tc.draw(gs.booleans()) ? drawn : undefined);
}

/** A drawn read, or `from` with one of its parts drawn again, so near misses are drawn often. */
function spec(tc: hegel.TestCase, from?: ReadSpec): ReadSpec {
  const column = () => tc.draw(gs.sampledFrom([...columns]));
  const flag = () => tc.draw(gs.sampledFrom([undefined, true, false]));
  const bound = (): Bound =>
    tc.draw(gs.booleans())
      ? { kind: "eq", value: column() }
      : {
          kind: "range",
          lower: column(),
          lowerInclusive: flag(),
          upper: column(),
          upperInclusive: flag(),
        };
  const count = (most: number) => tc.draw(gs.integers({ minValue: 0, maxValue: most }));
  const parts = {
    table: () => tc.draw(gs.sampledFrom(["issues", "issue"])),
    order: () => tc.draw(gs.sampledFrom(["asc", "desc"] as const)),
    index: () => absent(tc.draw(gs.sampledFrom(["by_team", "by_tea"])))(tc),
    bounds: () => absent(Array.from({ length: count(2) }, bound))(tc),
    pageSize: () => absent(tc.draw(gs.sampledFrom([1, 11])))(tc),
    cursor: () => absent(tc.draw(gs.sampledFrom(["", "1", "u"])))(tc),
    resumeAfterKey: () => absent(Array.from({ length: count(2) }, column))(tc),
    merge: () =>
      absent(Array.from({ length: count(2) }, () => tc.draw(gs.sampledFrom(["body", "bo", "dy"]))))(
        tc,
      ),
  };
  if (from === undefined) {
    return {
      table: parts.table(),
      order: parts.order(),
      index: parts.index(),
      bounds: parts.bounds(),
      pageSize: parts.pageSize(),
      cursor: parts.cursor(),
      resumeAfterKey: parts.resumeAfterKey(),
      merge: parts.merge(),
    };
  }
  const near = copy(from);
  switch (tc.draw(gs.sampledFrom(Object.keys(parts)))) {
    case "table":
      return { ...near, table: parts.table() };
    case "order":
      return { ...near, order: parts.order() };
    case "index":
      return { ...near, index: parts.index() };
    case "bounds":
      return { ...near, bounds: parts.bounds() };
    case "pageSize":
      return { ...near, pageSize: parts.pageSize() };
    case "cursor":
      return { ...near, cursor: parts.cursor() };
    case "resumeAfterKey":
      return { ...near, resumeAfterKey: parts.resumeAfterKey() };
    default:
      return { ...near, merge: parts.merge() };
  }
}

/** Whether two parts agree: each leaf the same value (`-0` apart from `0`), a missing key as `undefined`. */
function agree(left: unknown, right: unknown): boolean {
  if (Object.is(left, right)) return true;
  if (Array.isArray(left) && Array.isArray(right))
    return left.length === right.length && left.every((part, at) => agree(part, right[at]));
  if (
    typeof left !== "object" ||
    typeof right !== "object" ||
    left === null ||
    right === null ||
    left === PENDING_COMMIT_TS ||
    right === PENDING_COMMIT_TS ||
    Array.isArray(left) ||
    Array.isArray(right)
  )
    return false;
  const keys = new Set([...Object.keys(left), ...Object.keys(right)]);
  return [...keys].every((key) => agree(Reflect.get(left, key), Reflect.get(right, key)));
}

/** A copy of every part, each value left as it is: the commit timestamp placeholder is one instance. */
function copy(read: ReadSpec): ReadSpec {
  return {
    ...read,
    bounds: read.bounds?.map((bound) => ({ ...bound })),
    resumeAfterKey: read.resumeAfterKey && [...read.resumeAfterKey],
    merge: read.merge && [...read.merge],
  };
}

test("reads share a slot exactly when every part of them agrees", () => {
  const cache = new ReadCache();
  hegel.test((tc) => {
    const left = spec(tc);
    const relation = tc.draw(gs.sampledFrom(["same", "near", "apart"] as const));
    const right =
      relation === "same" ? copy(left) : relation === "near" ? spec(tc, left) : spec(tc);
    expect(cache.pageSlot(left).key === cache.pageSlot(right).key).toBe(agree(left, right));
    const counted = (read: ReadSpec): CountSpec => ({
      table: read.table,
      index: read.index,
      bounds: read.bounds,
    });
    expect(cache.countSlot(counted(left)).key === cache.countSlot(counted(right)).key).toBe(
      agree(counted(left), counted(right)),
    );
  }, settings(400));
});

/**
 * Every index value a read names keys it apart: two values share a key exactly when they are the
 * same value, `-0` apart from `0`, a number apart from the string spelling it, and the commit
 * timestamp placeholder the one instance, wherever the value stands in the read.
 */
test("two index values share a slot exactly when they are the same value", () => {
  const cache = new ReadCache();
  const value = gs.oneOf(
    gs.sampledFrom([...columns]),
    gs.text({ maxSize: 3 }),
    gs.integers({ minValue: -2, maxValue: 2 }),
    gs.floats(),
    gs.bigIntegers({ minValue: -2n, maxValue: 2n }),
  );
  const placed = (at: ColValue): ReadSpec[] => [
    { table: "issues", order: "asc", bounds: [{ kind: "eq", value: at }] },
    { table: "issues", order: "asc", bounds: [{ kind: "range", lower: at }] },
    { table: "issues", order: "asc", bounds: [{ kind: "range", upper: at }] },
    { table: "issues", order: "asc", resumeAfterKey: [at] },
  ];
  const keyed = (left: ColValue, right: ColValue): void => {
    const rights = placed(right);
    for (const [at, read] of placed(left).entries()) {
      const other = rights[at];
      if (other === undefined) continue;
      expect(cache.pageSlot(read).key === cache.pageSlot(other).key).toBe(Object.is(left, right));
    }
  };
  for (const left of columns) for (const right of columns) keyed(left, right);
  hegel.test((tc) => {
    const left: ColValue = tc.draw(value);
    keyed(left, tc.draw(gs.booleans()) ? tc.draw(value) : left);
  }, settings(400));
});
