import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import { afterEach, expect, test, vi } from "vitest";

import * as encoding from "../../../src/lib/base64";
import { ReadCache } from "../../../src/storage/cache";
import { PENDING_COMMIT_TS } from "../../../src/storage/types";
import type { CountSpec, DocPage, ReadSpec, StoredDoc } from "../../../src/storage/types";
import { localIdForKey } from "../../testkit/id";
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

test("reads share a slot exactly when every part of them agrees", () => {
  const cache = new ReadCache();
  const base: ReadSpec = { table: "issues", order: "asc" };
  const specs: ReadSpec[] = [
    base,
    { ...base, order: "desc" },
    { ...base, table: "issue" },
    { ...base, index: "by_team" },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: "1" }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: 1 }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: 1n }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: -0 }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: null }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: undefined }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: true }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: "true" }] },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: PENDING_COMMIT_TS }] },
    {
      ...base,
      index: "by_team",
      bounds: [
        { kind: "eq", value: "a" },
        { kind: "eq", value: "b" },
      ],
    },
    { ...base, index: "by_team", bounds: [{ kind: "eq", value: "a;sb" }] },
    { ...base, index: "by_team", bounds: [{ kind: "range", lower: "a" }] },
    { ...base, index: "by_team", bounds: [{ kind: "range", upper: "a" }] },
    { ...base, index: "by_team", bounds: [{ kind: "range", lower: "a", lowerInclusive: true }] },
    { ...base, index: "by_team", bounds: [{ kind: "range", lower: "a", lowerInclusive: false }] },
    { ...base, index: "by_team", bounds: [{ kind: "range", lower: "a", upper: "b" }] },
    { ...base, pageSize: 1 },
    { ...base, pageSize: 11 },
    { ...base, cursor: "1" },
    { ...base, cursor: "" },
    { ...base, resumeAfterKey: [] },
    { ...base, resumeAfterKey: ["1"] },
    { ...base, resumeAfterKey: [1] },
    { ...base, merge: [] },
    { ...base, merge: ["body"] },
    { ...base, merge: ["bo", "dy"] },
    { ...base, cursor: "1", pageSize: 1 },
  ];
  const keys = specs.map((spec) => cache.pageSlot(spec).key);
  expect(new Set(keys).size).toBe(specs.length);
  expect(specs.map((spec) => cache.pageSlot(structuredClone(spec)).key)).toEqual(keys);
  const counts: CountSpec[] = [
    { table: "issues" },
    { table: "issues", index: "by_team" },
    { table: "issues", index: "by_team", bounds: [{ kind: "eq", value: "eng" }] },
    { table: "issues", index: "by_team", bounds: [{ kind: "eq", value: "en" }] },
  ];
  expect(new Set(counts.map((spec) => cache.countSlot(spec).key)).size).toBe(counts.length);
});
