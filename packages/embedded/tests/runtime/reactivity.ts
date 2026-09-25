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

/**
 * One write costs the watches it touches. With 1x and 10x open watches, each reading its own
 * channel through an index, a write to one channel reruns one watch and evaluates the bounds of
 * the watches that could hold the row, never every watch; a remote change re-derives only the
 * hosted subscriptions it moved; and closing every watch costs linear work. Red until the
 * notify pass, the scope publish, the remote `forget` and `deleteResult` stop visiting every
 * watcher per event.
 */

const counted = vi.hoisted(() => ({ bounds: 0, hashes: 0, probe: "" }));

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
  openScans: number;
  closeScans: number;
}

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
  await vi.waitFor(() => expect(values.size).toBe(watches));
  await watch.publish();
  await quiet();
  const openScans = scopeScans;

  const probe = message("probe", "c0", watches + 1);
  counted.probe = probe._id;
  store.docs.set(probe._id, probe);
  reruns = 0;
  counted.bounds = 0;
  scopeScans = 0;
  watch.invalidate(write(probe));
  await vi.waitFor(() => expect(values.get("c0")).toHaveLength(2));
  await watch.publish();
  await quiet();
  const local = { reruns, bounds: counted.bounds, scopeScans };

  const pulled = message("pulled", "c0", watches + 2);
  store.docs.set(pulled._id, pulled);
  counted.hashes = 0;
  watch.invalidate(write(pulled), "remote");
  await vi.waitFor(() => expect(values.get("c0")).toHaveLength(3));
  await watch.publish();
  await quiet();
  const remoteHashes = counted.hashes;

  scopeScans = 0;
  for (const stop of stops) {
    stop();
    await quiet();
  }
  await watch.publish();
  return { ...local, remoteHashes, openScans, closeScans: scopeScans };
}

test("one write costs the watches it touches, not every open watch", async () => {
  const small = await measure(10);
  const large = await measure(100);
  const ratio = (key: keyof Cost) => (large[key] / Math.max(small[key], 1)).toFixed(1);
  console.log(
    `cost matrix: watches 10/100: reruns ${small.reruns}/${large.reruns}, ` +
      `bound checks ${small.bounds}/${large.bounds} (${ratio("bounds")}x), ` +
      `scope scans ${small.scopeScans}/${large.scopeScans} (${ratio("scopeScans")}x), ` +
      `remote hashes ${small.remoteHashes}/${large.remoteHashes} (${ratio("remoteHashes")}x), ` +
      `open scans ${small.openScans}/${large.openScans} (${ratio("openScans")}x), ` +
      `close scans ${small.closeScans}/${large.closeScans} (${ratio("closeScans")}x)`,
  );
  expect({ small: small.reruns, large: large.reruns }).toEqual({ small: 1, large: 1 });
  expect
    .soft(large.bounds, "a local write evaluates every watch's bounds (measured 8.5x)")
    .toBeLessThanOrEqual(small.bounds * 2);
  expect
    .soft(large.scopeScans, "a local write rescans every watch's remote scope (measured 9.6x)")
    .toBeLessThanOrEqual(small.scopeScans * 2);
  expect
    .soft(large.remoteHashes, "a remote change re-derives every subscription (measured 10x)")
    .toBeLessThanOrEqual(small.remoteHashes * 2);
  expect
    .soft(large.openScans, "opening every watch costs linear scope work")
    .toBeLessThanOrEqual(small.openScans * 20);
  expect
    .soft(large.closeScans, "closing every watch is quadratic in watches (measured 100x)")
    .toBeLessThanOrEqual(small.closeScans * 20);
});
