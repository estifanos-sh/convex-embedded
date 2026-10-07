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
import { hostedIdNamed, localIdForKey } from "../testkit/id";
import { RetainedResultStore } from "../testkit/result";
import { embedded } from "../testkit/schema";
import { until } from "../testkit/runtime";
import { Scaling } from "../testkit/scaling";

/**
 * One write costs the watches it touches. However many watches are open, each reading its own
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
  channels: defineTable({ name: v.string() }),
  people: defineTable({ name: v.string() }),
  posts: defineTable({ owner: v.id("people") }).index("by_owner", ["owner"]),
  events: defineTable({ at: v.number() }).index("by_at", ["at"]),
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
  between: query({
    args: { lo: v.number(), hi: v.number() },
    handler: async (ctx, { lo, hi }) =>
      await ctx.db
        .query("events")
        .withIndex("by_at", (q) => q.gte("at", lo).lt("at", hi))
        .collect(),
  }),
  page: query({
    args: { lo: v.number(), hi: v.number() },
    handler: async (ctx, { lo, hi }) =>
      (
        await ctx.db
          .query("events")
          .withIndex("by_at", (q) => q.gte("at", lo).lt("at", hi))
          .paginate({ numItems: 2, cursor: null })
      ).page,
  }),
  posts: query({
    args: { page: v.object({ numItems: v.number(), cursor: v.union(v.string(), v.null()) }) },
    handler: async (ctx, { page }) =>
      await ctx.db.query("posts").withIndex("by_owner").paginate(page),
  }),
  one: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => await ctx.db.get(id),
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

test("one write costs the watches it touches, not every open watch, as it scales", async () => {
  const restore = sorting();
  try {
    await new Scaling([Scaling.linear("watches", 10, 20)], {
      steady: ["reruns", "bounds", "scopeScans", "remoteHashes"],
    }).run(3, async (shape) => {
      const cost = await measure(shape["watches"] ?? 0);
      // Opening a watch forms its hosted subscription, so the hash counter is seen to count.
      expect(cost.openHashes).toBeGreaterThan(0);
      expect(cost.reruns).toBe(1);
      return { ...cost };
    });
  } finally {
    restore();
  }
});

/**
 * A hosted subscription formed from ids the device had mapped moves only with a remote change to
 * their table: a remote change to another table re-derives none of the subscriptions whose
 * arguments name rows, however many are open.
 */
test("a remote change re-derives no subscription whose mapped ids it cannot move, as it scales", async () => {
  await new Scaling([Scaling.linear("watches", 10, 20)], { steady: ["remoteHashes"] }).run(
    3,
    async (shape) => {
      const watches = shape["watches"] ?? 0;
      const store = new RetainedResultStore(runtimeSchema, true);
      const ids = Array.from({ length: watches }, (_, at) => {
        const doc = message(`row${at}`, "c", at + 1);
        store.docs.set(doc._id, doc);
        store.ids.set(`messages\0${doc._id}`, {
          table: "messages",
          localId: doc._id,
          mapping: "mapped",
          convexId: hostedIdNamed(`row${at}`),
          createdTime: 1,
          updatedTime: 1,
        });
        return doc._id;
      });
      const core = new Core({ reactivity: functions }, store, runtimeSchema, { remote: true });
      const watch = new Watch(core, new Queries(core));
      const values = new Map<string, unknown>();
      const stops = ids.map((id) =>
        watch.open("reactivity:one", { id }, (value) => values.set(id, value), undefined, {
          remoteScope: () => true,
        }),
      );
      await until(() => values.size >= watches);
      await watch.publish();
      await quiet();
      const channel: StoredDoc = {
        _id: localIdForKey("channels", "pulled"),
        _creationTime: watches + 1,
        name: "pulled",
      };
      store.docs.set(channel._id, channel);
      counted.hashes = 0;
      watch.invalidate(
        Change.batch({
          docWrites: [
            {
              table: "channels",
              id: channel._id,
              data: { name: channel.name },
              cols: [],
              creationTime: channel._creationTime,
            },
          ],
          deletes: [],
        }),
        "remote",
      );
      await watch.publish();
      await quiet();
      const remoteHashes = counted.hashes;
      // A remote change to the rows' table re-forms every one of them under its new mapping.
      for (const [at, id] of ids.entries())
        store.ids.set(`messages\0${id}`, {
          table: "messages",
          localId: id,
          mapping: "mapped",
          convexId: hostedIdNamed(`moved${at}q`),
          createdTime: 1,
          updatedTime: 1,
        });
      watch.invalidate(Change.wholesale(["messages"]), "remote");
      await watch.publish();
      await quiet();
      expect(
        store.scope?.subscriptions.map((entry) => (entry.args as { id: string }).id).toSorted(),
      ).toEqual(ids.map((_, at) => hostedIdNamed(`moved${at}q`)).toSorted());
      expect(watch.idle).toBe(false);
      for (const stop of stops) stop();
      await quiet();
      expect(watch.idle).toBe(true);
      return { remoteHashes };
    },
  );
});

/**
 * A write reaches the range reads and pages whose window of index keys holds it, never every
 * range read or page of its table: each watch reads its own stretch of a time index, and a write
 * inside one stretch evaluates one watch's bounds however many are open.
 */
test("a write reaches the ranges and pages whose window holds it, as it scales", async () => {
  for (const name of ["between", "page"] as const)
    await new Scaling([Scaling.linear("watches", 10, 20)], { steady: ["bounds", "reruns"] }).run(
      3,
      async (shape) => {
        const watches = shape["watches"] ?? 0;
        const store = new RetainedResultStore(runtimeSchema, true);
        const event = (key: string, at: number, time: number): StoredDoc => ({
          _id: localIdForKey("events", key),
          _creationTime: time,
          at,
        });
        for (let stretch = 0; stretch < watches; stretch += 1)
          for (let row = 0; row < 4; row += 1) {
            const doc = event(`e${stretch}.${row}`, stretch * 10 + row * 2, stretch * 4 + row + 1);
            store.docs.set(doc._id, doc);
          }
        const core = new Core({ reactivity: functions }, store, runtimeSchema, { remote: true });
        const watch = new Watch(core, new Queries(core));
        let reruns = 0;
        core.trace.subscribe((span) => {
          if (span.name === "watch.rerun" && span.end !== undefined) reruns += 1;
        });
        const values = new Map<number, unknown>();
        const stops = Array.from({ length: watches }, (_, stretch) =>
          watch.open(`reactivity:${name}`, { lo: stretch * 10, hi: stretch * 10 + 10 }, (value) =>
            values.set(stretch, value),
          ),
        );
        await until(() => values.size >= watches);
        await quiet();
        const probe = event("probe", 1, watches * 4 + 1);
        counted.probe = probe._id;
        store.docs.set(probe._id, probe);
        reruns = 0;
        counted.bounds = 0;
        watch.invalidate(
          Change.batch({
            docWrites: [
              {
                table: "events",
                id: probe._id,
                data: { at: probe.at },
                cols: [],
                creationTime: probe._creationTime,
              },
            ],
            deletes: [],
          }),
        );
        await until(() => rows(values.get(0)) >= (name === "page" ? 2 : 5));
        await quiet();
        expect(reruns).toBe(1);
        const cost = { bounds: counted.bounds, reruns };
        expect(watch.idle).toBe(false);
        for (const stop of stops) stop();
        await quiet();
        expect(watch.idle).toBe(true);
        return cost;
      },
    );
});

/**
 * A page's hosted subscription names its cursor's boundary row and the ids among the index values
 * it stands at by their hosted twins: a remote change to the table of either, which may map it
 * anew, forms the subscription again, and the scope names the new twin.
 */
test("a page past a cursor is formed again when a remote change moves its boundary's ids", async () => {
  const store = new RetainedResultStore(runtimeSchema, true);
  const mapped = (table: string, localId: string, convexId: string) =>
    store.ids.set(`${table}\0${localId}`, {
      table,
      localId,
      mapping: "mapped",
      convexId,
      createdTime: 1,
      updatedTime: 1,
    });
  const people = Array.from({ length: 4 }, (_, at) => localIdForKey("people", `p${at}`));
  for (const [at, id] of people.entries()) {
    store.docs.set(id, { _id: id, _creationTime: at + 1, name: `p${at}` });
    mapped("people", id, hostedIdNamed(`person${at}`));
  }
  const posts = people.map((owner, at) => {
    const id = localIdForKey("posts", `post${at}`);
    store.docs.set(id, { _id: id, _creationTime: at + 10, owner });
    mapped("posts", id, hostedIdNamed(`post${at}`));
    return id;
  });
  const core = new Core({ reactivity: functions }, store, runtimeSchema, { remote: true });
  const watch = new Watch(core, new Queries(core));
  let first: { continueCursor: string } | undefined;
  const stop = watch.open("reactivity:posts", { page: { numItems: 2, cursor: null } }, (value) => {
    first = value as { continueCursor: string };
  });
  await until(() => first !== undefined);
  let second: unknown;
  const next = watch.open(
    "reactivity:posts",
    { page: { numItems: 2, cursor: first?.continueCursor ?? null } },
    (value) => {
      second = value;
    },
    undefined,
    { remoteScope: () => true },
  );
  await until(() => second !== undefined);
  const boundary = async () => {
    await watch.publish();
    await quiet();
    return store.scope?.subscriptions.find((entry) => entry.cursor !== undefined)?.cursor?.boundary;
  };
  expect((await boundary())?.rowId).toBe(hostedIdNamed("post1"));

  mapped("posts", posts[1] ?? "", hostedIdNamed("moved"));
  watch.invalidate(Change.wholesale(["posts"]), "remote");
  expect((await boundary())?.rowId).toBe(hostedIdNamed("moved"));

  mapped("people", people[1] ?? "", hostedIdNamed("owner"));
  watch.invalidate(Change.wholesale(["people"]), "remote");
  expect((await boundary())?.values).toContainEqual({
    field: "owner",
    value: hostedIdNamed("owner"),
  });
  next();
  stop();
});
