import { defineSchema, defineTable } from "convex/server";
import type { DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { expect, test, vi } from "vitest";

import { Change } from "../../src/runtime/change";
import { Core } from "../../src/runtime/core";
import { Queries } from "../../src/runtime/execute";
import { Watch } from "../../src/runtime/watch";
import type { StoredDoc } from "../../src/storage/types";
import { defineFunctions } from "../testkit/functions";
import { localIdForKey } from "../testkit/id";
import { RetainedResultStore } from "../testkit/result";
import { embedded } from "../testkit/schema";
import { until } from "../testkit/runtime";

/**
 * One write costs the watches it touches. With 1x and 10x open watches, each reading its own
 * channel through an index, a write to one channel reruns one watch and evaluates the bounds of
 * the watches that could hold the row, never every watch; a remote change re-derives only the
 * hosted subscriptions it moved; and opening or closing every watch costs work linear in the
 * watches, including the scope each publish lists, which is kept in order rather than sorted.
 */

const counted = vi.hoisted(() => ({ bounds: 0, hashes: 0, probe: "", sorted: 0 }));

vi.mock("../../src/schema/field", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../src/schema/field")>();
  return {
    ...original,
    fieldValue: (document: unknown, field: string) => {
      if (
        typeof document === "object" &&
        document !== null &&
        "_id" in document &&
        document._id === counted.probe
      ) {
        counted.bounds += 1;
      }
      return original.fieldValue(document, field);
    },
  };
});

vi.mock("../../src/lib/hash", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../src/lib/hash")>();
  return {
    ...original,
    hashValue: (value: unknown) => {
      counted.hashes += 1;
      return original.hashValue(value);
    },
  };
});

const appSchema = defineSchema({
  messages: defineTable({ channel: v.string(), title: v.string() }).index("by_channel", [
    "channel",
  ]),
});
type DataModel = DataModelFromSchemaDefinition<typeof appSchema>;
const runtimeSchema = embedded(appSchema).runtime;
const { query } = defineFunctions<DataModel>().replicated;

const functions = {
  list: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) =>
      await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .collect(),
  }),
};

function message(key: string, channel: string, time: number): StoredDoc {
  return { _id: localIdForKey("messages", key), _creationTime: time, channel, title: key };
}

function write(doc: StoredDoc): Change {
  return Change.batch({
    docWrites: [
      {
        table: "messages",
        id: doc._id,
        data: { channel: doc.channel, title: doc.title },
        cols: [],
        creationTime: doc._creationTime,
      },
    ],
    deletes: [],
  });
}

async function quiet(): Promise<void> {
  for (let turn = 0; turn < 8; turn += 1) await new Promise((resolve) => setTimeout(resolve, 0));
}

interface Cost {
  reruns: number;
  bounds: number;
  scopeScans: number;
  remoteHashes: number;
  openHashes: number;
  openScans: number;
  closeScans: number;
  openSorted: number;
  closeSorted: number;
}

/** Elements the runtime hands to `Array.prototype.sort`; the test store's own sorts are not its work. */
function sorting(): () => void {
  const sort = Array.prototype.sort;
  Array.prototype.sort = function (this: unknown[], compare?: (a: unknown, b: unknown) => number) {
    const caller = new Error().stack?.split("\n")[2] ?? "";
    if (!caller.includes("/tests/")) counted.sorted += this.length;
    return Reflect.apply(sort, this, compare === undefined ? [] : [compare]) as unknown[];
  };
  return () => {
    Array.prototype.sort = sort;
  };
}

const rows = (value: unknown): number => (Array.isArray(value) ? value.length : 0);

async function measure(watches: number): Promise<Cost> {
  const store = new RetainedResultStore(runtimeSchema, true);
  for (let channel = 0; channel < watches; channel += 1) {
    const doc = message(`seed${channel}`, `c${channel}`, channel + 1);
    store.docs.set(doc._id, doc);
  }
  const core = new Core({ reactivity: functions }, store, runtimeSchema, { remote: true });
  const watch = new Watch(core, new Queries(core));
  let reruns = 0;
  core.trace.subscribe((span) => {
    if (span.name === "watch.rerun" && span.end !== undefined) reruns += 1;
  });
  let scopeScans = 0;
  counted.hashes = 0;
  counted.sorted = 0;
  const values = new Map<string, unknown>();
  const stops = Array.from({ length: watches }, (_, channel) =>
    watch.open(
      "reactivity:list",
      { channel: `c${channel}` },
      (value) => values.set(`c${channel}`, value),
      undefined,
      {
        remoteScope: () => {
          scopeScans += 1;
          return true;
        },
      },
    ),
  );
  await until(() => values.size >= watches);
  expect(values.size).toBe(watches);
  await watch.publish();
  await quiet();
  const openScans = scopeScans;
  const openHashes = counted.hashes;
  const openSorted = counted.sorted;

  const probe = message("probe", "c0", watches + 1);
  counted.probe = probe._id;
  store.docs.set(probe._id, probe);
  reruns = 0;
  counted.bounds = 0;
  scopeScans = 0;
  watch.invalidate(write(probe));
  await until(() => rows(values.get("c0")) >= 2);
  expect(values.get("c0")).toHaveLength(2);
  await watch.publish();
  await quiet();
  const local = { reruns, bounds: counted.bounds, scopeScans };

  const pulled = message("pulled", "c0", watches + 2);
  store.docs.set(pulled._id, pulled);
  counted.hashes = 0;
  watch.invalidate(write(pulled), "remote");
  await until(() => rows(values.get("c0")) >= 3);
  expect(values.get("c0")).toHaveLength(3);
  await watch.publish();
  await quiet();
  const remoteHashes = counted.hashes;

  scopeScans = 0;
  counted.sorted = 0;
  for (const stop of stops) {
    stop();
    await quiet();
  }
  await watch.publish();
  return {
    ...local,
    remoteHashes,
    openHashes,
    openScans,
    closeScans: scopeScans,
    openSorted,
    closeSorted: counted.sorted,
  };
}

test("one write costs the watches it touches, not every open watch", async () => {
  const restore = sorting();
  let small: Cost;
  let large: Cost;
  try {
    small = await measure(10);
    large = await measure(100);
  } finally {
    restore();
  }
  const ratio = (key: keyof Cost) => (large[key] / Math.max(small[key], 1)).toFixed(1);
  const row = (key: keyof Cost) => `${key} ${small[key]}/${large[key]} (${ratio(key)}x)`;
  const keys: (keyof Cost)[] = [
    "reruns",
    "bounds",
    "scopeScans",
    "remoteHashes",
    "openHashes",
    "openScans",
    "closeScans",
    "openSorted",
    "closeSorted",
  ];
  console.log(`cost matrix: watches 10/100: ${keys.map(row).join(", ")}`);
  // Opening a watch forms its hosted subscription, so the hash counter is seen to count.
  expect(small.openHashes).toBeGreaterThan(0);
  expect(large).toMatchObject({
    reruns: small.reruns,
    bounds: small.bounds,
    scopeScans: small.scopeScans,
    remoteHashes: small.remoteHashes,
  });
  expect(small.reruns).toBe(1);
  for (const key of [
    "openHashes",
    "openScans",
    "closeScans",
    "openSorted",
    "closeSorted",
  ] as const) {
    expect(large[key], key).toBeLessThanOrEqual(small[key] * 10);
  }
});
