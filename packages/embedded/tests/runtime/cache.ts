import { nextUpdate } from "../testkit/runtime";
import { RetainedResultStore } from "../testkit/result";
import { type DataModelFromSchemaDefinition, defineSchema, defineTable } from "convex/server";
import { convexToJson, v } from "convex/values";
import type { GenericId } from "convex/values";
import type { Value } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import type { DiagnosticEvent as EmbeddedEvent } from "../../src/runtime/events";
import { isEmbeddedError } from "../../src/lib/error";
import type { RemoteTick, ResultEntry, StoredDoc } from "../../src/storage/types";
import { docField, type DocFieldCapability } from "../../src/schema/document";
import { defineFunctions } from "../testkit/functions";
import { consumeRemoteTick } from "../../src/runtime/rev";
import { createReader, toSchema } from "../../src/runtime/database";
import type { ReadAuthority } from "../../src/runtime/cache";
import type { ReadTracker } from "../../src/runtime/query";
import { createRunner, type Runner } from "../../src/runtime/runner";
import { toRuntimeStoreSchema } from "../../src/schema/define";
import { hostedId, localIdForKey } from "../testkit/id";
import { resultCacheKey } from "../../src/lib/hash";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

const appSchema = defineSchema({
  messages: defineTable({
    channel: v.string(),
    title: v.string(),
    body: v.optional(v.string()),
  }).index("by_channel", ["channel"]),
});
type DataModel = DataModelFromSchemaDefinition<typeof appSchema>;
const storeSchema = toRuntimeStoreSchema(appSchema);
const { mutation, query } = defineFunctions<DataModel>().replicated;

const mutationProbe: { id?: string } = {};

/** An id-shaped string the `authored` handler returns without ever reading a row under it. */
const authoredRef = hostedId();

/** A hosted `_storage` id: the application's own currency, since `_storage` is not replicated. */
const storageRef = hostedId();

const functions = {
  stats: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) => {
      const latest = await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .order("desc")
        .first();
      const total = await ctx.db.query("messages").count();
      return { latest, total };
    },
  }),
  agg: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) => {
      return {
        total: await ctx.db
          .query("messages")
          .withIndex("by_channel", (q) => q.eq("channel", channel))
          .count(),
        label: "local",
      };
    },
  }),
  list: query({
    args: { channel: v.string() },
    returns: v.array(v.object({ _id: v.id("messages"), channel: v.string(), title: v.string() })),
    handler: async (ctx, { channel }) => {
      const rows = await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .collect();
      return rows.map((row) => ({ _id: row._id, channel: row.channel, title: row.title }));
    },
  }),
  docs: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) =>
      await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .collect(),
  }),
  byId: query({
    args: { id: v.string() },
    handler: async (ctx, { id }) => ctx.db.get("messages", id as never),
  }),
  point: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => ctx.db.get("messages", id),
  }),
  whole: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => ctx.db.get(id),
  }),
  capability: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) => {
      const latest = await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .order("desc")
        .first();
      if (latest === null) throw new Error("no row to authorize");
      await ctx.db.query("messages").count();
      return docField<Record<string, never>>("messages", latest._id, "body");
    },
  }),
  ordinaryAddress: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) => {
      const latest = await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .order("desc")
        .first();
      if (latest === null) throw new Error("no row to describe");
      await ctx.db.query("messages").count();
      return { field: "body", rowId: latest._id, table: "messages" };
    },
  }),
  authored: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) => {
      await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .count();
      return { mark: "local", ref: { _id: authoredRef } };
    },
  }),
  stored: query({
    args: { channel: v.string() },
    returns: v.array(
      v.object({ _id: v.id("messages"), storageId: v.id("_storage"), title: v.string() }),
    ),
    handler: async (ctx, { channel }) => {
      const rows = await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .collect();
      return rows.map((row) => ({
        _id: row._id,
        storageId: storageRef as GenericId<"_storage">,
        title: row.title,
      }));
    },
  }),
  touch: mutation({
    args: { id: v.id("messages") },
    handler: async (_ctx, { id }) => {
      mutationProbe.id = id;
      return id;
    },
  }),
};

class CacheStore extends RetainedResultStore {
  constructor(withRemote = true) {
    super(storeSchema, withRemote);
  }

  // The retained base mirrors production's `server_row`: keyed by the LOCAL id but carrying the
  // HOSTED `_id` in its body (`crates/remote/src/codec.rs` inserts the hosted id, and there is no
  // hosted->local translation of the base). Seeding it with the local id would mask the id-strip.
  seedDoc(doc: StoredDoc, hostedId: string): void {
    this.docs.set(doc._id, doc);
    this.bases.set(doc._id, { ...doc, _id: hostedId });
    this.ids.set(`messages\0${doc._id}`, {
      table: "messages",
      localId: doc._id,
      mapping: "mapped",
      convexId: hostedId,
      createdTime: 1,
      updatedTime: 1,
    });
  }

  seedMapping(localId: string, hostedId: string): void {
    this.ids.set(`messages\0${localId}`, {
      table: "messages",
      localId,
      mapping: "mapped",
      convexId: hostedId,
      createdTime: 1,
      updatedTime: 1,
    });
  }

  dirtyDelete(localId: string, base: StoredDoc, hostedId: string): void {
    this.docs.delete(localId);
    this.bases.set(localId, { ...base, _id: hostedId });
    this.ids.set(`messages\0${localId}`, {
      table: "messages",
      localId,
      mapping: "deleted",
      convexId: hostedId,
      createdTime: 1,
      updatedTime: 2,
    });
  }
}

function encodeSkeleton(value: unknown): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(convexToJson(value as Value)));
}

type Member = { table: string; rowId: string };

function encodePaths(
  rows: Array<{ path: string; table: string; rowId: string }>,
  members: Member[] = [],
): Uint8Array {
  return new TextEncoder().encode(JSON.stringify({ rows, members }));
}

function makeEntry(
  key: string,
  skeleton: unknown,
  rows: Array<{ path: string; table: string; rowId: string }> = [],
  members: Member[] = [],
): ResultEntry {
  return {
    key,
    function: "cache:test",
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: encodeSkeleton(skeleton),
    paths: encodePaths(rows, members),
    skeletonHash: "test",
    clock: 1,
  };
}

const localId = localIdForKey;

const member = (rowId: string): Member => ({ table: "messages", rowId });

function resultTick(changedResults: string[]): RemoteTick {
  return {
    changedResults,
    changedTables: [],
    pullAttempted: 1,
    pullDiagnostics: 0,
    pullChangesApplied: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushRebases: 0,
    pushed: 0,
    pushFailed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: [],
    settlements: [],
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
    storeWaitMs: 0,
    turnMs: 0,
    pushHostedMsMax: 0,
    receiveMs: 0,
    settleMs: 0,
    dispatchMs: 0,
    planMs: 0,
    pageWriteMs: 0,
    hostedWaitMs: 0,
  };
}

function pullResultSkeleton(r: Runner, keys: string[]): void {
  consumeRemoteTick(resultTick(keys), r, () => undefined);
}

function memberTick(changedTables: string[], changedResults: string[]): RemoteTick {
  return { ...resultTick(changedResults), changedTables, rowsApplied: changedTables.length };
}
function pullDisclosure(r: Runner, changedTables: string[], changedResults: string[]): void {
  consumeRemoteTick(memberTick(changedTables, changedResults), r, () => undefined);
}

async function repeatResultPull(r: Runner, key: string, evaluations: number): Promise<void> {
  for (let evaluation = 0; evaluation < evaluations; evaluation += 1) {
    pullResultSkeleton(r, [key]);
    r.invalidate(["messages"], "remote");
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
}

async function waitFor(check: () => boolean, message: string): Promise<void> {
  await vi.waitFor(
    () => {
      if (!check()) throw new Error(message);
    },
    { timeout: 1_000 },
  );
}

async function firstResultKey(store: CacheStore): Promise<string> {
  await waitFor(() => store.scope !== undefined, "scope not published");
  return store.scope!.subscriptions[0]!.resultCacheKey;
}

async function cacheStats(r: Runner) {
  const snapshot = (await r.devtools({ kind: "snapshot" })) as {
    runtime: { foreignEvaluations?: number; cacheServes?: number };
  };
  return snapshot.runtime;
}

function runner(store: CacheStore, events?: EmbeddedEvent[]): Runner {
  return createRunner({ cache: functions }, store, storeSchema, {
    remote: true,
    ...(events ? { emit: (event) => events.push(event) } : {}),
  });
}

async function watchChannel(
  store: CacheStore,
  r: Runner,
  functionName: string,
): Promise<{ key: string; off: () => void; updates: unknown[] }> {
  const updates: unknown[] = [];
  const off = r.onUpdate(functionName, { channel: "live" }, (value) => updates.push(value));
  await nextUpdate(updates, 0);
  return { key: await firstResultKey(store), off, updates };
}

/**
 * The demo's page, reproduced. `documents:read` projects each row, so `matchResult` matches none of
 * them whole: `resultRows` is empty and every element sits inline in the skeleton under its HOSTED
 * `_id`. One id is the page's own push settlement, which minted that twin; the other names a row
 * this replica never localized, and an inline id is in none of the disclosure, verification, or
 * retention sets that would have guaranteed one. Each call builds its own store and stops its own
 * watch, so the tests that share it stay independent under a shuffled lane.
 */
async function inlineIdProbe(): Promise<{
  desyncs: string[];
  foreign: string;
  mine: string;
  updates: unknown[];
}> {
  const store = new CacheStore();
  const events: EmbeddedEvent[] = [];
  const r = runner(store, events);
  const [own, foreign] = [hostedId(), hostedId()];
  const mine = localId("messages", "own");
  store.seedDoc({ _id: mine, _creationTime: 1, channel: "live", title: "mine" } as StoredDoc, own);

  const updates: unknown[] = [];
  const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));
  await nextUpdate(updates, 0);
  await waitFor(() => store.scope !== undefined, "scope not published");
  const key = store.scope!.subscriptions[0]!.resultCacheKey;
  await store.result.write(
    makeEntry(
      key,
      [
        { _id: own, channel: "live", title: "mine" },
        { _id: foreign, channel: "live", title: "theirs" },
      ],
      [],
      [member(own), member(foreign)],
    ),
  );

  await repeatResultPull(r, key, 4);
  off();

  return {
    desyncs: events.flatMap((e) =>
      e.type === "remote" && String(e.error).includes("EMBEDDED_DESYNC") ? [String(e.error)] : [],
    ),
    foreign,
    mine,
    updates,
  };
}

describe("retained-result cache read path", () => {
  test("no-drift: the published scope key is the key the read path cache-serves", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));

    await nextUpdate(updates, 0);
    const key = await firstResultKey(store);
    expect(typeof key).toBe("string");

    await store.result.write(makeEntry(key, { total: 42, label: "server" }));
    pullResultSkeleton(r, [key]);

    const served = await nextUpdate(updates, 1);
    expect(served).toEqual({ total: 42, label: "server" });
    off();
  });

  test("a membership-free result change re-emits the new value through the real tick path", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual({ total: 0, label: "local" });
    const key = await firstResultKey(store);

    await store.result.write(makeEntry(key, { total: 42, label: "server" }));
    pullResultSkeleton(r, [key]);
    expect(await nextUpdate(updates, 1)).toEqual({ total: 42, label: "server" });

    await store.result.write(makeEntry(key, { total: 99, label: "server" }));
    pullResultSkeleton(r, [key]);
    expect(await nextUpdate(updates, 2)).toEqual({ total: 99, label: "server" });
    off();
  });

  test("transformed result splices the current local projection of a referenced row", async () => {
    const store = new CacheStore();
    const id = localId("messages", "a");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "clean" } as StoredDoc,
      "hostedA",
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:stats");

    await store.result.write(
      makeEntry(key, { latest: null, total: 7 }, [
        { path: "/latest", table: "messages", rowId: "hostedA" },
      ]),
    );
    pullResultSkeleton(r, [key]);
    const served = (await nextUpdate(updates, 1)) as { latest: StoredDoc; total: number };
    expect(served.total).toBe(7);
    expect(served.latest.title).toBe("clean");

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "edited",
    } as StoredDoc);
    r.invalidate(["messages"], "local");
    const edited = (await nextUpdate(updates, 2)) as { latest: StoredDoc; total: number };
    expect(edited.latest.title).toBe("edited");
    expect(edited.total).toBe(7);
    off();
  });

  test("a dirty-deleted referenced row reconstructs from its last accepted base", async () => {
    const store = new CacheStore();
    const id = localId("messages", "b");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "before" } as StoredDoc,
      "hostedB",
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:stats");
    await store.result.write(
      makeEntry(key, { latest: null, total: 3 }, [
        { path: "/latest", table: "messages", rowId: "hostedB" },
      ]),
    );

    store.dirtyDelete(
      id,
      { _id: id, _creationTime: 1, channel: "live", title: "before" } as StoredDoc,
      "hostedB",
    );
    pullResultSkeleton(r, [key]);
    const served = (await nextUpdate(updates, 1)) as { latest: StoredDoc; total: number };
    expect(served.latest.title).toBe("before");
    expect(served.total).toBe(3);
    off();
  });

  test("cache-serve emits an internal data event with source 'cache'", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const { key, off, updates } = await watchChannel(store, r, "cache:agg");
    await store.result.write(makeEntry(key, { total: 9, label: "server" }));
    pullResultSkeleton(r, [key]);
    await nextUpdate(updates, 1);
    expect(events.some((e) => e.type === "data" && e.source === "cache")).toBe(true);
    off();
  });

  test("partial list + body edit produces zero list re-emits", async () => {
    const store = new CacheStore();
    const id = localId("messages", "c");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "t", body: "one" } as StoredDoc,
      "hostedC",
    );
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    await new Promise((resolve) => setTimeout(resolve, 40));
    const before = updates.length;

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "t",
      body: "two",
    } as StoredDoc);
    r.invalidate(["messages"], "local");
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(updates.length).toBe(before);
    off();
  });

  test("a projection entry serves over a non-foreign local compute on a cold store", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([]);

    const local = localId("messages", "s1");
    store.seedMapping(local, "hostedS1");
    await store.result.write(
      makeEntry(key, [{ _id: "hostedS1", channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: local, channel: "live", title: "server" },
    ]);
    const snapshot = await cacheStats(r);
    expect(snapshot.foreignEvaluations).toBe(0);
    expect(snapshot.cacheServes).toBe(1);
    off();
  });

  test("a projection entry is served even when a local row shares its id", async () => {
    const store = new CacheStore();
    const id = localId("messages", "l1");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "local" } as StoredDoc,
      "hostedL1",
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "local" }]);

    await store.result.write(
      makeEntry(key, [{ _id: "hostedL1", channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([{ _id: id, channel: "live", title: "server" }]);
    const snapshot = await cacheStats(r);
    expect(snapshot.foreignEvaluations).toBe(0);
    expect(snapshot.cacheServes).toBe(1);
    off();
  });

  test("a served projection publishes local ids, so a replicated mutation accepts what it read", async () => {
    const store = new CacheStore();
    const id = localId("messages", "w1");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "local" } as StoredDoc,
      "hostedW1",
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");
    await store.result.write(
      makeEntry(key, [{ _id: "hostedW1", channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    const served = (await nextUpdate(updates, 1)) as Array<{ _id: string }>;
    expect(served[0]!._id).toBe(id);
    mutationProbe.id = undefined;
    await r.runMutation("cache:touch", { id: served[0]!._id }).catch(() => undefined);
    expect(mutationProbe.id).toBe(id);
    off();
  });

  test("a projection entry addressing a row the pull never localized is refused, not published", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await store.result.write(
      makeEntry(
        key,
        [{ _id: "hostedGone", channel: "live", title: "s" }],
        [],
        [member("hostedGone")],
      ),
    );
    await repeatResultPull(r, key, 2);

    await waitFor(
      () =>
        events.some(
          (e) =>
            e.type === "remote" &&
            e.error ===
              "EMBEDDED_DESYNC: retained result references unmapped id messages/hostedGone at /0/_id: storage invariant",
        ),
      "expected a desync report",
    );
    expect(updates).toEqual([[]]);
    off();
  });

  test("a projected page names the table, the id, and the position it could not resolve", async () => {
    const probe = await inlineIdProbe();
    expect(probe.desyncs[0]).toBe(
      `EMBEDDED_DESYNC: retained result references unmapped id messages/${probe.foreign} at /1/_id: storage invariant`,
    );
    expect(probe.updates).toEqual([[{ _id: probe.mine, channel: "live", title: "mine" }]]);
  });

  test("the read path's desync report gate withholds a first failure and reports only a repeat", async () => {
    const probe = await inlineIdProbe();
    expect(probe.desyncs.length).toBe(1);
  });

  test("the report gate reopens for a fresh page once a resolvable entry has intervened", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const [own, foreign] = [hostedId(), hostedId()];
    const mine = localId("messages", "own");
    store.seedDoc(
      { _id: mine, _creationTime: 1, channel: "live", title: "mine" } as StoredDoc,
      own,
    );

    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    const key = await firstResultKey(store);

    const desyncs = (): string[] =>
      events.flatMap((e) =>
        e.type === "remote" && String(e.error).includes("EMBEDDED_DESYNC") ? [String(e.error)] : [],
      );
    const evaluate = async (entry: ResultEntry, times: number): Promise<void> => {
      await store.result.write(entry);
      await repeatResultPull(r, key, times);
    };
    const unresolvable = (skeletonHash: string): ResultEntry => ({
      ...makeEntry(
        key,
        [
          { _id: own, channel: "live", title: "mine" },
          { _id: foreign, channel: "live", title: "theirs" },
        ],
        [],
        [member(own), member(foreign)],
      ),
      skeletonHash,
    });

    await evaluate(unresolvable("hash-a"), 3);
    expect(desyncs().length).toBe(1);

    await evaluate(
      {
        ...makeEntry(key, [{ _id: own, channel: "live", title: "server" }]),
        skeletonHash: "hash-b",
      },
      2,
    );
    expect(desyncs().length).toBe(1);

    await evaluate(unresolvable("hash-c"), 3);
    expect(desyncs().length).toBe(2);
    off();
  });

  test("a cache-served docField capability recognizes the row's local id", async () => {
    const store = new CacheStore();
    const id = localId("messages", "cap");
    const hosted = hostedId();
    store.seedDoc({ _id: id, _creationTime: 1, channel: "live", title: "t" } as StoredDoc, hosted);
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:capability");
    await store.result.write(
      makeEntry(key, {
        field: "body",
        kind: "docField",
        rowId: hosted,
        table: "messages",
      }),
    );
    pullResultSkeleton(r, [key]);

    await vi.waitFor(async () => {
      expect((await cacheStats(r)).cacheServes).toBe(1);
    });
    const served = updates[0] as DocFieldCapability<unknown>;
    expect(served.rowId).toBeLocalId("messages");
    expect(served.rowId).toBe(id);
    off();
  });

  test("a cache-served ordinary address-shaped result preserves its row id", async () => {
    const store = new CacheStore();
    const id = localId("messages", "ordinary-address");
    const hosted = hostedId();
    store.seedDoc({ _id: id, _creationTime: 1, channel: "live", title: "t" } as StoredDoc, hosted);
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:ordinaryAddress");
    await store.result.write(
      makeEntry(key, {
        field: "body",
        rowId: hosted,
        table: "messages",
      }),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual({
      field: "body",
      rowId: hosted,
      table: "messages",
    });
    expect((await cacheStats(r)).cacheServes).toBe(1);
    off();
  });

  test("a `v.id` naming a non-replicated table is served, not reported as a desync", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const row = localId("messages", "att");
    const hosted = hostedId();
    store.seedMapping(row, hosted);
    const { key, off, updates } = await watchChannel(store, r, "cache:stored");

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await store.result.write(
      makeEntry(key, [{ _id: hosted, storageId: storageRef, title: "one" }], [], [member(hosted)]),
    );
    await repeatResultPull(r, key, 4);

    expect(
      events.filter((e) => e.type === "remote" && String(e.error).includes("EMBEDDED_DESYNC")),
    ).toEqual([]);
    expect(updates[1]).toEqual([{ _id: row, storageId: storageRef, title: "one" }]);
    off();
  });

  test("an id the seam cannot attribute to a row refuses the entry without claiming a desync", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:authored", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual({ mark: "local", ref: { _id: authoredRef } });
    const key = await firstResultKey(store);
    await store.result.write(makeEntry(key, { mark: "server", ref: { _id: authoredRef } }));
    await repeatResultPull(r, key, 4);

    expect(updates).toEqual([{ mark: "local", ref: { _id: authoredRef } }]);
    expect(
      events.filter((e) => e.type === "remote" && String(e.error).includes("EMBEDDED_DESYNC")),
    ).toEqual([]);
    off();
  });

  test("a row-shaped inline id with no local twin leaves the local compute to answer", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const gone = hostedId();
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual({ total: 0, label: "local" });
    const key = await firstResultKey(store);
    await store.result.write(
      makeEntry(
        key,
        { total: 42, label: "server", row: { _id: gone, _creationTime: 1 } },
        [],
        [member(gone)],
      ),
    );
    await repeatResultPull(r, key, 2);

    await waitFor(
      () =>
        events.some(
          (e) =>
            e.type === "remote" &&
            e.error ===
              `EMBEDDED_DESYNC: retained result references unmapped id messages/${gone} at /row/_id: storage invariant`,
        ),
      "expected a desync report",
    );
    expect(updates).toEqual([{ total: 0, label: "local" }]);
    off();
  });

  test("a member-based entry never displaces the local compute of a non-foreign evaluation", async () => {
    const store = new CacheStore();
    const id = localId("messages", "l2");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "local", body: "hidden" } as StoredDoc,
      "hostedL2",
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "local" }]);

    await store.result.write(
      makeEntry(key, [null], [{ path: "/0", table: "messages", rowId: "hostedL2" }]),
    );
    pullResultSkeleton(r, [key]);
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(updates.length).toBe(1);
    const reads = store.resultReads;

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "edited",
      body: "hidden",
    } as StoredDoc);
    r.invalidate(["messages"], "local");
    expect(await nextUpdate(updates, 1)).toEqual([{ _id: id, channel: "live", title: "edited" }]);
    expect(store.resultReads).toBe(reads);
    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("a genuinely-empty list answers [] locally and a local create appears at once", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([]);

    await store.result.write(makeEntry(key, []));
    pullResultSkeleton(r, [key]);
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(updates.length).toBe(1);
    expect(updates[0]).toEqual([]);

    const created = localId("messages", "fresh");
    store.docs.set(created, {
      _id: created,
      _creationTime: 2,
      channel: "live",
      title: "fresh",
    } as StoredDoc);
    r.invalidate(["messages"], "local");
    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: created, channel: "live", title: "fresh" },
    ]);

    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("a projection watch defers to the entry on a cold store", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([]);

    const first = localId("messages", "p2a");
    const second = localId("messages", "p2b");
    store.seedMapping(first, "hostedP2a");
    store.seedMapping(second, "hostedP2b");
    await store.result.write(
      makeEntry(key, [
        { _id: "hostedP2a", channel: "live", title: "one" },
        { _id: "hostedP2b", channel: "live", title: "two" },
      ]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: first, channel: "live", title: "one" },
      { _id: second, channel: "live", title: "two" },
    ]);
    off();
  });

  test("a projection watch that served a local compute still serves the newer entry", async () => {
    const store = new CacheStore();
    const seeded = localId("messages", "self");
    store.seedDoc(
      { _id: seeded, _creationTime: 1, channel: "live", title: "stale-local" } as StoredDoc,
      "hostedSelf",
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([
      { _id: seeded, channel: "live", title: "stale-local" },
    ]);

    await store.result.write(
      makeEntry(key, [{ _id: "hostedSelf", channel: "live", title: "server-fresh" }]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: seeded, channel: "live", title: "server-fresh" },
    ]);
    off();
  });

  test("a dirty edit to a mapped row surfaces in an uncovered projection list", async () => {
    const store = new CacheStore();
    const id = localId("messages", "e1");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "original" } as StoredDoc,
      "hostedE1",
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "original" }]);

    await store.result.write(
      makeEntry(key, [{ _id: "hostedE1", channel: "live", title: "original" }]),
    );

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "edited",
    } as StoredDoc);
    r.invalidate(["messages"], "local");

    expect(await nextUpdate(updates, 1)).toEqual([{ _id: id, channel: "live", title: "edited" }]);
    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("an optimistic local create surfaces over an uncovered projection entry", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([]);

    await store.result.write(
      makeEntry(key, [{ _id: "hostedNew", channel: "live", title: "server" }]),
    );

    const created = localId("messages", "opt");
    store.docs.set(created, {
      _id: created,
      _creationTime: 2,
      channel: "live",
      title: "fresh",
    } as StoredDoc);
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: created, channel: "live", title: "fresh" },
    ]);
    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("a local delete of a disclosed member is not resurrected by a cache-serve", async () => {
    const store = new CacheStore();
    const id = localId("messages", "d4");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "present" } as StoredDoc,
      "hostedD4",
    );
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:byId", { id: "hostedD4" }, (value) => updates.push(value));

    const first = (await nextUpdate(updates, 0)) as StoredDoc;
    expect(first._id).toBe(id);
    const key = await firstResultKey(store);

    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: "hostedD4" }]),
    );
    pullResultSkeleton(r, [key]);
    await new Promise((resolve) => setTimeout(resolve, 40));

    store.dirtyDelete(
      id,
      { _id: id, _creationTime: 1, channel: "live", title: "present" } as StoredDoc,
      "hostedD4",
    );
    r.invalidate(["messages"], "local");
    expect(await nextUpdate(updates, 1)).toBeNull();

    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("a dirty-edited member that moved out of range drops locally without deferring", async () => {
    const store = new CacheStore();
    const id = localId("messages", "mv");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "here" } as StoredDoc,
      "hostedMv",
    );
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:docs", { channel: "live" }, (value) => updates.push(value));

    const first = (await nextUpdate(updates, 0)) as StoredDoc[];
    expect(first.map((row) => row._id)).toEqual([id]);
    const key = await firstResultKey(store);

    await store.result.write(
      makeEntry(key, [null], [{ path: "/0", table: "messages", rowId: "hostedMv" }]),
    );

    store.bases.set(id, { _id: id, _creationTime: 1, channel: "live", title: "here" } as StoredDoc);
    store.docs.set(id, { _id: id, _creationTime: 1, channel: "other", title: "here" } as StoredDoc);
    pullResultSkeleton(r, [key]);

    const moved = (await nextUpdate(updates, 1)) as StoredDoc[];
    expect(moved.map((row) => row._id)).toEqual([]);
    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("stopping one of two watches that share a result key leaves the entry for the survivor", async () => {
    const store = new CacheStore();
    const id = localId("messages", "shared");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "shared" } as StoredDoc,
      "hostedShared",
    );
    const r = runner(store);
    const hosted = r.onUpdate("cache:point", { id: "hostedShared" }, () => {});
    const local = r.onUpdate("cache:point", { id }, () => {});
    await waitFor(() => store.scope !== undefined, "scope not published");
    expect(store.scope!.subscriptions.length).toBe(1);
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: "hostedShared" }]),
    );

    hosted();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(store.results.has(key)).toBe(true);

    local();
    await waitFor(() => !store.results.has(key), "the last watch never dropped the shared entry");
  });

  test("the native result binding round-trips an Int64/Bytes skeleton (S3 FFI)", async () => {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("rt_cache_native"));
    await store.setup(storeSchema);
    const skeleton = { count: 9_007_199_254_740_993n, digest: new Uint8Array([7, 8, 9]).buffer };
    const rows = [{ path: "/latest", table: "messages", rowId: "hostedX" }];
    const members = [member("hostedX")];
    const entry: ResultEntry = {
      key: "native-key",
      function: "cache:agg",
      args: '{"channel":"live"}',
      schemaHash: "local",
      moduleHash: "local",
      skeleton: new TextEncoder().encode(JSON.stringify(convexToJson(skeleton as Value))),
      paths: encodePaths(rows, members),
      skeletonHash: "hash-1",
      clock: 3,
    };
    expect(await store.result!.write(entry)).toBe(true);
    expect(await store.result!.write(entry)).toBe(false);
    const read = await store.result!.read("native-key");
    expect(read).toBeDefined();
    expect(new TextDecoder().decode(read!.skeleton)).toBe(new TextDecoder().decode(entry.skeleton));
    expect(new TextDecoder().decode(read!.paths)).toBe(new TextDecoder().decode(entry.paths));
    expect(read!.clock).toBe(3);
    await store.result!.delete("native-key");
    expect(await store.result!.read("native-key")).toBeUndefined();
    await store.close();
  });

  test("a cache-serve lookup after an identity change misses, because the key carries the identity", async () => {
    const store = await openNativeStore(
      nativeModule().Store,
      temporaryPath("rt_cache_identity_key"),
    );
    try {
      await store.setup(storeSchema);
      const inputs = {
        functionPath: "cache:list",
        argsKey: '{"channel":"live"}',
        schemaHash: storeSchema.hash ?? "local",
        moduleGraphHash: "local",
      };
      const own = hostedId();
      await store.identity.write("identity-one");
      await store.id.write({
        table: "messages",
        localId: localId("messages", "own"),
        mapping: "mapped",
        convexId: own,
        createdTime: 1,
        updatedTime: 1,
      });
      const first = await resultCacheKey({ ...inputs, identity: "identity-one" });
      await store.result!.write({
        key: first,
        function: inputs.functionPath,
        args: inputs.argsKey,
        schemaHash: inputs.schemaHash,
        moduleHash: inputs.moduleGraphHash,
        skeleton: encodeSkeleton([{ _id: own, channel: "live", title: "mine" }]),
        paths: encodePaths([]),
        skeletonHash: "hash-one",
        clock: 1,
      });
      expect(await store.result!.read(first)).toBeDefined();

      await store.identity.write("identity-two");
      expect(await store.id.page.read("messages")).toEqual([]);
      const second = await resultCacheKey({ ...inputs, identity: "identity-two" });
      expect(second).not.toBe(first);
      expect(await store.result!.read(second)).toBeUndefined();
    } finally {
      await store.close();
    }
  });

  test("a local-only runtime never marks a query foreign", async () => {
    const store = new CacheStore(false);
    const r = runner(store);
    const updates: unknown[] = [];
    await store.result.write(makeEntry("unused", { total: 999, label: "server" }));
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));
    const value = (await nextUpdate(updates, 0)) as { total: number; label: string };
    expect(value).toEqual({ total: 0, label: "local" });
    const snapshot = await cacheStats(r);
    expect(snapshot.foreignEvaluations).toBe(0);
    expect(snapshot.cacheServes).toBe(0);
    off();
  });

  test("a get watch on an unmapped hosted id publishes it verbatim, then reruns on disclosure", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:byId", { id: "hostedZ" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toBeNull();
    await waitFor(() => store.scope !== undefined, "scope not published");
    const subscription = store.scope!.subscriptions[0]!;
    expect((subscription.args as { id: string }).id).toBe("hostedZ");

    const id = localId("messages", "z");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "disclosed" } as StoredDoc,
      "hostedZ",
    );
    r.invalidate(["messages"], "remote");
    const served = (await nextUpdate(updates, 1)) as StoredDoc;
    expect(served._id).toBe(id);
    expect(served.title).toBe("disclosed");
    off();
  });

  test("real tick: whole-doc point disclosure reruns a get watch on an unmapped hosted id", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:byId", { id: "hostedW" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toBeNull();
    const key = await firstResultKey(store);

    const id = localId("messages", "w");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "t", body: "seed" } as StoredDoc,
      "hostedW",
    );
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: "hostedW" }]),
    );
    pullDisclosure(r, ["messages"], [key]);

    const served = (await nextUpdate(updates, 1)) as StoredDoc;
    expect(served._id).toBe(id);
    expect((served as unknown as { body: string }).body).toBe("seed");
    off();
  });

  test("real tick: point disclosure that ships no member (result channel only) still resolves the row", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:byId", { id: "hostedV" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toBeNull();
    const key = await firstResultKey(store);

    const id = localId("messages", "v");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "t", body: "seed" } as StoredDoc,
      "hostedV",
    );
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: "hostedV" }]),
    );
    pullDisclosure(r, [], [key]);

    const served = (await nextUpdate(updates, 1)) as StoredDoc;
    expect(served._id).toBe(id);
    expect((served as unknown as { body: string }).body).toBe("seed");
    off();
  });

  test("db.get resolves a mapped hosted id to its local row; unmapped stays foreign+null", async () => {
    const schema = toSchema(storeSchema);
    const probe = (): { authority: ReadAuthority; points: string[]; tracker: ReadTracker } => {
      const points: string[] = [];
      const authority: ReadAuthority = {
        foreign: false,
        misses: new Set<string>(),
        readPoint(present) {
          if (!present) authority.foreign = true;
        },
        readRange() {},
        readCount() {},
      };
      return {
        authority,
        points,
        tracker: { table() {}, point: (base) => points.push(base.id), authority },
      };
    };

    const mapped = new CacheStore();
    const id = localId("messages", "m");
    mapped.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "hit" } as StoredDoc,
      "hostedM",
    );
    const hit = probe();
    const doc = (await createReader<DataModel>(mapped, schema, hit.tracker).get(
      "messages",
      "hostedM" as never,
    )) as StoredDoc | null;
    expect(doc?._id).toBe(id);
    expect(doc?.title).toBe("hit");
    expect(hit.authority.foreign).toBe(false);
    expect(hit.points).toEqual([id]);

    const pendingId = localId("messages", "pending");
    await mapped.id.write({
      table: "messages",
      localId: pendingId,
      mapping: "mapped",
      convexId: "hostedPending",
      createdTime: 1,
      updatedTime: 1,
    });
    const pending = probe();
    const notMaterialized = await createReader<DataModel>(mapped, schema, pending.tracker).get(
      "messages",
      "hostedPending" as never,
    );
    expect(notMaterialized).toBeNull();
    expect(pending.authority.foreign).toBe(true);
    expect(pending.points).toEqual([pendingId]);

    const miss = probe();
    const absent = await createReader<DataModel>(mapped, schema, miss.tracker).get(
      "messages",
      "hostedUnknown" as never,
    );
    expect(absent).toBeNull();
    expect(miss.authority.foreign).toBe(true);
    expect(miss.points).toEqual([]);
  });
});

describe("hosted ids in typed v.id arguments", () => {
  const message = (id: string, title: string): StoredDoc =>
    ({ _id: id, _creationTime: 1, channel: "live", title }) as StoredDoc;

  test("a single-argument db.get on an undisclosed hosted id runs foreign+null, then serves on disclosure", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.onUpdate(
      "cache:whole",
      { id: "hostedS" },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );

    expect(await nextUpdate(updates, 0)).toBeNull();
    expect(errors).toEqual([]);
    const key = await firstResultKey(store);

    const id = localId("messages", "s");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "t", body: "seed" } as StoredDoc,
      "hostedS",
    );
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: "hostedS" }]),
    );
    pullDisclosure(r, ["messages"], [key]);

    const served = (await nextUpdate(updates, 1)) as StoredDoc;
    expect(served._id).toBe(id);
    expect(errors).toEqual([]);
    off();
  });

  test("route admits an undisclosed hosted id at a typed v.id query position", async () => {
    const store = new CacheStore();
    const r = runner(store);
    await expect(r.route("cache:point", { id: "hostedR" }, "query")).resolves.toEqual({
      execution: "local",
      placement: "replicated",
    });
  });

  test("a local-only runtime still rejects a hosted id at route validation", async () => {
    const store = new CacheStore(false);
    const r = runner(store);
    await expect(r.route("cache:point", { id: "hostedR" }, "query")).rejects.toThrow(
      /must be an id for table/,
    );
  });

  test("an unmapped hosted id runs foreign without throwing, then substitutes on disclosure", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.onUpdate(
      "cache:point",
      { id: "hostedP" },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );

    expect(await nextUpdate(updates, 0)).toBeNull();
    expect(errors).toEqual([]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    expect((store.scope!.subscriptions[0]!.args as { id: string }).id).toBe("hostedP");

    const id = localId("messages", "fa");
    store.seedDoc(message(id, "disclosed"), "hostedP");
    r.invalidate(["messages"], "remote");
    const served = (await nextUpdate(updates, 1)) as StoredDoc;
    expect(served._id).toBe(id);
    expect(served.title).toBe("disclosed");
    off();
  });

  test("a mapped hosted id is substituted immediately and reads the local row", async () => {
    const store = new CacheStore();
    const id = localId("messages", "b");
    store.seedDoc(message(id, "mapped"), "hostedB");
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:point", { id: "hostedB" }, (value) => updates.push(value));
    const served = (await nextUpdate(updates, 0)) as StoredDoc;
    expect(served._id).toBe(id);
    expect(served.title).toBe("mapped");
    off();
  });

  test("the watch keys identically whether the app passes the local id or its hosted twin", async () => {
    const subscribe = async (
      appArgs: Record<string, unknown>,
    ): Promise<{ key: string; args: unknown }> => {
      const store = new CacheStore();
      const id = localId("messages", "c");
      store.seedDoc(message(id, "twin"), "hostedC");
      const r = runner(store);
      const off = r.onUpdate("cache:point", appArgs, () => {});
      await waitFor(() => store.scope !== undefined, "scope not published");
      const subscription = store.scope!.subscriptions[0]!;
      off();
      return { key: subscription.resultCacheKey, args: subscription.args };
    };

    const hosted = await subscribe({ id: "hostedC" });
    const local = await subscribe({ id: localId("messages", "c") });
    expect((hosted.args as { id: string }).id).toBe("hostedC");
    expect(local.args).toEqual(hosted.args);
    expect(local.key).toBe(hosted.key);
  });

  test("a mutation rejects an unmapped hosted id at admission and never runs the handler", async () => {
    const store = new CacheStore();
    const r = runner(store);
    mutationProbe.id = undefined;
    let caught: unknown;
    await r.runMutation("cache:touch", { id: "hostedX" }).catch((error) => (caught = error));
    expect(isEmbeddedError(caught, "EMBEDDED_UNSUPPORTED")).toBe(true);
    expect(String((caught as Error).message)).toMatch(/not disclosed locally/);
    expect(mutationProbe.id).toBeUndefined();
  });

  test("a mutation substitutes a mapped hosted id before the handler runs", async () => {
    const store = new CacheStore();
    const id = localId("messages", "d");
    store.seedDoc(message(id, "mapped"), "hostedD");
    const r = runner(store);
    mutationProbe.id = undefined;
    await r.runMutation("cache:touch", { id: "hostedD" }).catch(() => undefined);
    expect(mutationProbe.id).toBe(id);
  });

  test("a local id for the wrong table still fails validation", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const errors: unknown[] = [];
    const off = r.onUpdate(
      "cache:point",
      { id: localId("other", "e") },
      () => {},
      (error) => errors.push(error),
    );
    await waitFor(() => errors.length > 0, "expected a wrong-table validation error");
    expect(String((errors[0] as Error).message)).toMatch(/must be an id for table messages/);
    off();
  });
});
