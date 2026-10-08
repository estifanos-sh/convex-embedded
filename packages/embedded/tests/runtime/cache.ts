import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { nextUpdate, settled, until } from "../testkit/runtime";
import { emptyRemoteTick, FakeRemote } from "../testkit/fake/remote";
import {
  entry,
  type Member,
  member,
  pathBytes,
  RetainedResultStore,
  type Row,
  skeletonBytes,
} from "../testkit/result";
import { type DataModelFromSchemaDefinition, defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import type { Value } from "convex/values";
import { describe, expect, test } from "vitest";

import type { Span } from "../../src/runtime/trace";
import { EmbeddedError, errorMessage } from "../../src/lib/error";
import type { RemoteTick, ResultEntry, StoredDoc } from "../../src/storage/types";
import { defineFunctions } from "../testkit/functions";
import { consumeRemoteTick } from "../../src/runtime/rev";
import { LocalRunner, type Runner } from "../../src/runtime/runner";
import type { EmbeddedReplicationConnectionState } from "../../src/runtime/connection";
import { Replication } from "../../src/runtime/replicate";
import { branded, hostedId, hostedIdNamed, localIdForKey } from "../testkit/id";
import { at, pluck, text } from "../testkit/value";
import { hashValue as resultCacheKey } from "../../src/lib/hash";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { settings } from "../testkit/merge/history";
import { embedded } from "../testkit/schema";

const appSchema = defineSchema({
  messages: defineTable({
    channel: v.string(),
    title: v.string(),
    body: v.string().optional(),
  }).index("by_channel", ["channel"]),
});
type DataModel = DataModelFromSchemaDefinition<typeof appSchema>;
const runtimeSchema = embedded(appSchema).runtime;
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
    handler: async (ctx, { id }) => ctx.db.get("messages", branded("messages", id)),
  }),
  point: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => ctx.db.get("messages", id),
  }),
  whole: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => ctx.db.get(id),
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
        storageId: branded("_storage", storageRef),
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
    super(runtimeSchema, withRemote);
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

const makeEntry = (key: string, skeleton: Value, rows: Row[] = [], members: Member[] = []) =>
  entry(key, "cache:test", skeleton, rows, members);

const localId = localIdForKey;

function resultTick(changedResults: string[]): RemoteTick {
  return { ...emptyRemoteTick(), changedResults, pullAttempted: 1 };
}

function pullResultSkeleton(r: Runner, keys: string[]): void {
  consumeRemoteTick(resultTick(keys), r);
}

function memberTick(ids: string[], changedResults: string[]): RemoteTick {
  return {
    ...resultTick(changedResults),
    changedRows: ids.map((id) => ({ table: "messages", id, fields: [] })),
    rowsApplied: ids.length,
  };
}
function pullDisclosure(r: Runner, ids: string[], changedResults: string[]): void {
  consumeRemoteTick(memberTick(ids, changedResults), r);
}

const watching = (span: Span) => span.name === "watch.notify" || span.name === "watch.rerun";

/** Whether every watch notification and rerun the runner opened has closed. */
function quiet(r: Runner): boolean {
  const open = new Set<string>();
  for (const span of traces.get(r) ?? []) {
    if (!watching(span)) continue;
    if (span.end === undefined) open.add(span.id);
    else open.delete(span.id);
  }
  return open.size === 0;
}

async function repeatResultPull(r: Runner, key: string, evaluations: number): Promise<void> {
  for (let evaluation = 0; evaluation < evaluations; evaluation += 1) {
    await settled(r.trace, () => {
      pullResultSkeleton(r, [key]);
      r.invalidate(["messages"], "remote");
    });
  }
}

async function firstResultKey(store: CacheStore): Promise<string> {
  await until(() => store.scope !== undefined);
  return store.subscription.resultCacheKey;
}

const traces = new WeakMap<Runner, Span[]>();

// A served result is the closed `store.commit` span with source `cache`.
async function cacheStats(r: Runner) {
  const spans = traces.get(r) ?? [];
  const cacheServes = spans.filter(
    (span) =>
      span.name === "store.commit" && span.end !== undefined && span.attributes.source === "cache",
  ).length;
  return { cacheServes };
}

function runner(store: CacheStore, spans?: Span[]): Runner {
  const r = new LocalRunner({ cache: functions }, store, runtimeSchema, { remote: true });
  const all: Span[] = [];
  r.trace.subscribe((span) => {
    all.push(span);
    spans?.push(span);
  });
  traces.set(r, all);
  return r;
}

async function watchChannel(
  store: CacheStore,
  r: Runner,
  functionName: string,
): Promise<{ key: string; off: () => void; updates: unknown[] }> {
  const updates: unknown[] = [];
  const off = r.watch(functionName, { channel: "live" }, (value) => updates.push(value));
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
  const events: Span[] = [];
  const r = runner(store, events);
  const [own, foreign] = [hostedId(), hostedId()];
  const mine = localId("messages", "own");
  store.seedDoc({ _id: mine, _creationTime: 1, channel: "live", title: "mine" }, own);

  const updates: unknown[] = [];
  const off = r.watch("cache:list", { channel: "live" }, (value) => updates.push(value));
  await nextUpdate(updates, 0);
  await until(() => store.scope !== undefined);
  const key = store.subscription.resultCacheKey;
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
      e.name === "cache.serve" && String(e.error).includes("EMBEDDED_DESYNC")
        ? [String(e.error)]
        : [],
    ),
    foreign,
    mine,
    updates,
  };
}

describe("a refused query is its own watch's, never the connection's", () => {
  const EMPTY = { inflight: 0, mutations: 0, refused: 1, scope: 0, settlements: 0, uploads: 0 };

  test("a refused page leaves replication online and answers its refusal on that query alone", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const frames: EmbeddedReplicationConnectionState[] = [];
    const loop = new Replication(
      new FakeRemote(),
      r,
      async () => undefined,
      (frame) => {
        if (frame.replication) frames.push(frame.replication);
      },
      { paused: () => true },
    );
    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.watch(
      "cache:agg",
      { channel: "live" },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );
    const others: unknown[] = [];
    const offOther = r.watch("cache:list", { channel: "live" }, (value) => others.push(value));
    try {
      expect(await nextUpdate(updates, 0)).toEqual({ total: 0, label: "local" });
      await nextUpdate(others, 0);
      const key = await firstResultKey(store);
      const cause = "EMBEDDED_REPLICATION: embedded:page refused: not a member";
      loop.tick({
        ...emptyRemoteTick(),
        connected: true,
        pending: EMPTY,
        refusals: [{ resultCacheKey: key, message: cause }],
      });
      expect(frames.at(-1)).toEqual({ status: "online", sync: "idle" });
      const refusal = await nextUpdate(errors, 0);
      expect(refusal).toBeInstanceOf(EmbeddedError);
      expect(refusal).toMatchObject({ code: "EMBEDDED_REPLICATION", message: cause });
      await settled(r.trace, () => r.invalidate(["messages"], "remote"));
      expect(errors.length).toBeGreaterThan(1);
      expect(updates).toHaveLength(1);
      // Connected, the other query loads until the deployment's copy lands; it is never refused.
      expect(others.at(-1)).toBeUndefined();

      loop.tick({
        ...emptyRemoteTick(),
        pending: { ...EMPTY, refused: 0 },
        refusals: [{ resultCacheKey: key }],
      });
      await until(() => updates.length > 1);
      expect(updates.at(-1)).toBeUndefined();
      expect(frames.every((frame) => frame.status !== "error")).toBe(true);
    } finally {
      off();
      offOther();
      await loop.stop();
    }
  });
});

describe("retained-result cache read path", () => {
  test("a membership-free result change re-emits the new value through the real tick path", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.watch("cache:agg", { channel: "live" }, (value) => updates.push(value));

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
      { _id: id, _creationTime: 1, channel: "live", title: "clean" },
      hostedIdNamed("A"),
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:stats");

    await store.result.write(
      makeEntry(key, { latest: null, total: 7 }, [
        { path: "/latest", table: "messages", rowId: hostedIdNamed("A") },
      ]),
    );
    pullResultSkeleton(r, [key]);
    const served = await nextUpdate(updates, 1);
    expect(at(served, "total")).toBe(7);
    expect(at(served, "latest", "title")).toBe("clean");

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "edited",
    });
    r.invalidate(["messages"], "local");
    const edited = await nextUpdate(updates, 2);
    expect(at(edited, "latest", "title")).toBe("edited");
    expect(at(edited, "total")).toBe(7);
    off();
  });

  test("a dirty-deleted referenced row reconstructs from its last accepted base", async () => {
    const store = new CacheStore();
    const id = localId("messages", "b");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "before" },
      hostedIdNamed("B"),
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:stats");
    await store.result.write(
      makeEntry(key, { latest: null, total: 3 }, [
        { path: "/latest", table: "messages", rowId: hostedIdNamed("B") },
      ]),
    );

    store.dirtyDelete(
      id,
      { _id: id, _creationTime: 1, channel: "live", title: "before" },
      hostedIdNamed("B"),
    );
    pullResultSkeleton(r, [key]);
    const served = await nextUpdate(updates, 1);
    expect(at(served, "latest", "title")).toBe("before");
    expect(at(served, "total")).toBe(3);
    off();
  });

  test("partial list + body edit produces zero list re-emits", async () => {
    const store = new CacheStore();
    const id = localId("messages", "c");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "t", body: "one" },
      hostedIdNamed("C"),
    );
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.watch("cache:list", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    await until(() => quiet(r));
    const before = updates.length;

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "t",
      body: "two",
    });
    await settled(r.trace, () => r.invalidate(["messages"], "local"));
    expect(updates.length).toBe(before);
    off();
  });

  test("a projection entry serves over a non-foreign local compute on a cold store", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([]);

    const local = localId("messages", "s1");
    store.seedMapping(local, hostedIdNamed("S1"));
    await store.result.write(
      makeEntry(key, [{ _id: hostedIdNamed("S1"), channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: local, channel: "live", title: "server" },
    ]);
    const snapshot = await cacheStats(r);
    expect(snapshot.cacheServes).toBe(1);
    off();
  });

  test("a projection entry is served even when a local row shares its id", async () => {
    const store = new CacheStore();
    const id = localId("messages", "l1");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "local" },
      hostedIdNamed("L1"),
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "local" }]);

    await store.result.write(
      makeEntry(key, [{ _id: hostedIdNamed("L1"), channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([{ _id: id, channel: "live", title: "server" }]);
    const snapshot = await cacheStats(r);
    expect(snapshot.cacheServes).toBe(1);
    off();
  });

  test("a served projection publishes local ids, so a replicated mutation accepts what it read", async () => {
    const store = new CacheStore();
    const id = localId("messages", "w1");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "local" },
      hostedIdNamed("W1"),
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");
    await store.result.write(
      makeEntry(key, [{ _id: hostedIdNamed("W1"), channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    const servedId = text(at(await nextUpdate(updates, 1), 0, "_id"));
    expect(servedId).toBe(id);
    mutationProbe.id = undefined;
    await r.mutation("cache:touch", { id: servedId }).catch(() => undefined);
    expect(mutationProbe.id).toBe(id);
    off();
  });

  test("a projection entry addressing a row the pull never localized is refused, not published", async () => {
    const store = new CacheStore();
    const events: Span[] = [];
    const r = runner(store, events);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await store.result.write(
      makeEntry(
        key,
        [{ _id: hostedIdNamed("Gone"), channel: "live", title: "s" }],
        [],
        [member(hostedIdNamed("Gone"))],
      ),
    );
    await repeatResultPull(r, key, 2);

    await until(() =>
      events.some(
        (e) =>
          e.name === "cache.serve" &&
          e.error ===
            `EMBEDDED_DESYNC: retained result references unmapped id messages/${hostedIdNamed("Gone")} at /0/_id: storage invariant`,
      ),
    );
    expect(updates).toEqual([[]]);
    off();
  });

  /**
   * Law: a watch answers from one source. While connected, a deployment's copy the store cannot
   * read back (it names a row the pull never localized) is no answer, and the device's own run
   * never stands in for it: the watch loads until a copy it can read lands, then answers that;
   * offline, it answers from the store; and no answer is reported as the deployment's copy.
   */
  test("an unreadable copy loads a connected watch until a readable one lands, and offline answers the store", async () => {
    await hegel.testAsync(async (tc) => {
      const connected = tc.draw(gs.booleans());
      const store = new CacheStore();
      const spans: Span[] = [];
      const r = runner(store, spans);
      const { key, off, updates } = await watchChannel(store, r, "cache:list");
      try {
        if (connected) await settled(r.trace, () => r.remote?.connected?.(true));
        const gone = [{ _id: hostedIdNamed("Gone"), channel: "live", title: "s" }];
        await store.result.write(makeEntry(key, gone, [], [member(hostedIdNamed("Gone"))]));
        await repeatResultPull(r, key, tc.draw(gs.integers({ minValue: 1, maxValue: 3 })));
        expect(updates.at(-1), JSON.stringify({ connected })).toEqual(connected ? undefined : []);
        // Nothing was answered from the deployment's copy, so no cache answer is reported.
        expect(
          spans.filter(
            (span) => span.name === "store.commit" && span.attributes.source === "cache",
          ),
        ).toEqual([]);
        await store.result.write(makeEntry(key, []));
        await repeatResultPull(r, key, 1);
        expect(updates.at(-1), JSON.stringify({ connected })).toEqual([]);
      } finally {
        off();
      }
    }, settings(8));
  }, 120_000);

  test("a projected page names the table, the id, and the position it could not resolve", async () => {
    const probe = await inlineIdProbe();
    expect(probe.desyncs[0]).toBe(
      `EMBEDDED_DESYNC: retained result references unmapped id messages/${probe.foreign} at /1/_id: storage invariant`,
    );
    expect(probe.updates).toEqual([[{ _id: probe.mine, channel: "live", title: "mine" }]]);
  });

  test("the report gate reopens for a fresh page once a resolvable entry has intervened", async () => {
    const store = new CacheStore();
    const events: Span[] = [];
    const r = runner(store, events);
    const [own, foreign] = [hostedId(), hostedId()];
    const mine = localId("messages", "own");
    store.seedDoc({ _id: mine, _creationTime: 1, channel: "live", title: "mine" }, own);

    const updates: unknown[] = [];
    const off = r.watch("cache:list", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    const key = await firstResultKey(store);

    const desyncs = (): string[] =>
      events.flatMap((e) =>
        e.name === "cache.serve" && String(e.error).includes("EMBEDDED_DESYNC")
          ? [String(e.error)]
          : [],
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

  test("a cache-served ordinary address-shaped result preserves its row id", async () => {
    const store = new CacheStore();
    const id = localId("messages", "ordinary-address");
    const hosted = hostedId();
    store.seedDoc({ _id: id, _creationTime: 1, channel: "live", title: "t" }, hosted);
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
    const events: Span[] = [];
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
      events.filter((e) => e.name === "cache.serve" && String(e.error).includes("EMBEDDED_DESYNC")),
    ).toEqual([]);
    expect(updates[1]).toEqual([{ _id: row, storageId: storageRef, title: "one" }]);
    off();
  });

  test("an id the seam cannot attribute to a row refuses the entry without claiming a desync", async () => {
    const store = new CacheStore();
    const events: Span[] = [];
    const r = runner(store, events);
    const updates: unknown[] = [];
    const off = r.watch("cache:authored", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual({ mark: "local", ref: { _id: authoredRef } });
    const key = await firstResultKey(store);
    await store.result.write(makeEntry(key, { mark: "server", ref: { _id: authoredRef } }));
    await repeatResultPull(r, key, 4);

    expect(updates).toEqual([{ mark: "local", ref: { _id: authoredRef } }]);
    expect(
      events.filter((e) => e.name === "cache.serve" && String(e.error).includes("EMBEDDED_DESYNC")),
    ).toEqual([]);
    off();
  });

  test("a row-shaped inline id with no local twin leaves the local compute to answer", async () => {
    const store = new CacheStore();
    const events: Span[] = [];
    const r = runner(store, events);
    const gone = hostedId();
    const updates: unknown[] = [];
    const off = r.watch("cache:agg", { channel: "live" }, (value) => updates.push(value));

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

    await until(() =>
      events.some(
        (e) =>
          e.name === "cache.serve" &&
          e.error ===
            `EMBEDDED_DESYNC: retained result references unmapped id messages/${gone} at /row/_id: storage invariant`,
      ),
    );
    expect(updates).toEqual([{ total: 0, label: "local" }]);
    off();
  });

  test("a member-based entry never displaces the local compute of a non-foreign evaluation", async () => {
    const store = new CacheStore();
    const id = localId("messages", "l2");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "local", body: "hidden" },
      hostedIdNamed("L2"),
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "local" }]);

    await store.result.write(
      makeEntry(key, [null], [{ path: "/0", table: "messages", rowId: hostedIdNamed("L2") }]),
    );
    await settled(r.trace, () => pullResultSkeleton(r, [key]));
    expect(updates.length).toBe(1);
    const reads = store.resultReads;

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "edited",
      body: "hidden",
    });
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
    await settled(r.trace, () => pullResultSkeleton(r, [key]));
    expect(updates.length).toBe(1);
    expect(updates[0]).toEqual([]);

    const created = localId("messages", "fresh");
    store.docs.set(created, {
      _id: created,
      _creationTime: 2,
      channel: "live",
      title: "fresh",
    });
    r.invalidate(["messages"], "local");
    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: created, channel: "live", title: "fresh" },
    ]);

    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("a draft edit to a mapped row surfaces in an uncovered projection list", async () => {
    const store = new CacheStore();
    const id = localId("messages", "e1");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "original" },
      hostedIdNamed("E1"),
    );
    const r = runner(store);
    const { key, off, updates } = await watchChannel(store, r, "cache:list");

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "original" }]);

    await store.result.write(
      makeEntry(key, [{ _id: hostedIdNamed("E1"), channel: "live", title: "original" }]),
    );

    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "edited",
    });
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
      makeEntry(key, [{ _id: hostedIdNamed("New"), channel: "live", title: "server" }]),
    );

    const created = localId("messages", "opt");
    store.docs.set(created, {
      _id: created,
      _creationTime: 2,
      channel: "live",
      title: "fresh",
    });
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
      { _id: id, _creationTime: 1, channel: "live", title: "present" },
      hostedIdNamed("D4"),
    );
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.watch("cache:byId", { id: hostedIdNamed("D4") }, (value) => updates.push(value));

    const first = await nextUpdate(updates, 0);
    expect(at(first, "_id")).toBe(id);
    const key = await firstResultKey(store);

    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: hostedIdNamed("D4") }]),
    );
    await settled(r.trace, () => pullResultSkeleton(r, [key]));

    store.dirtyDelete(
      id,
      { _id: id, _creationTime: 1, channel: "live", title: "present" },
      hostedIdNamed("D4"),
    );
    r.invalidate(["messages"], "local");
    expect(await nextUpdate(updates, 1)).toBeNull();

    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("a draft-edited member that moved out of range drops locally without deferring", async () => {
    const store = new CacheStore();
    const id = localId("messages", "mv");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "here" },
      hostedIdNamed("Mv"),
    );
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.watch("cache:docs", { channel: "live" }, (value) => updates.push(value));

    expect(pluck(await nextUpdate(updates, 0), "_id")).toEqual([id]);
    const key = await firstResultKey(store);

    await store.result.write(
      makeEntry(key, [null], [{ path: "/0", table: "messages", rowId: hostedIdNamed("Mv") }]),
    );

    store.bases.set(id, { _id: id, _creationTime: 1, channel: "live", title: "here" });
    store.docs.set(id, { _id: id, _creationTime: 1, channel: "other", title: "here" });
    pullResultSkeleton(r, [key]);

    expect(pluck(await nextUpdate(updates, 1), "_id")).toEqual([]);
    expect((await cacheStats(r)).cacheServes).toBe(0);
    off();
  });

  test("stopping one of two watches that share a result key leaves the entry for the survivor", async () => {
    const store = new CacheStore();
    const id = localId("messages", "shared");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "shared" },
      hostedIdNamed("Shared"),
    );
    const r = runner(store);
    const hosted = r.watch("cache:point", { id: hostedIdNamed("Shared") }, () => {});
    const local = r.watch("cache:point", { id }, () => {});
    await until(() => store.scope !== undefined);
    expect(store.scope?.subscriptions.length).toBe(1);
    const key = store.subscription.resultCacheKey;
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: hostedIdNamed("Shared") }]),
    );

    hosted();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(store.results.has(key)).toBe(true);

    local();
    await until(() => !store.results.has(key));
  });

  test("the native result binding round-trips an Int64/Bytes skeleton (S3 FFI)", async () => {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("rt_cache_native"));
    await store.setup(runtimeSchema);
    const skeleton = { count: 9_007_199_254_740_993n, digest: new Uint8Array([7, 8, 9]).buffer };
    const rows = [{ path: "/latest", table: "messages", rowId: hostedIdNamed("X") }];
    const members = [member(hostedIdNamed("X"))];
    const entry: ResultEntry = {
      key: "native-key",
      function: "cache:agg",
      args: '{"channel":"live"}',
      schemaHash: "local",
      moduleHash: "local",
      skeleton: skeletonBytes(skeleton),
      paths: pathBytes(rows, members),
      skeletonHash: "hash-1",
      clock: 3,
    };
    expect(await store.result.write(entry)).toBe(true);
    expect(await store.result.write(entry)).toBe(false);
    const read = await store.result.read("native-key");
    expect(read).toBeDefined();
    if (!read) throw new Error("the entry did not read back");
    expect(new TextDecoder().decode(read.skeleton)).toBe(new TextDecoder().decode(entry.skeleton));
    expect(new TextDecoder().decode(read.paths)).toBe(new TextDecoder().decode(entry.paths));
    expect(read.clock).toBe(3);
    await store.result.delete("native-key");
    expect(await store.result.read("native-key")).toBeUndefined();
    await store.close();
  });

  test("a cache-serve lookup after an identity change misses, because the key carries the identity", async () => {
    const store = await openNativeStore(
      nativeModule().Store,
      temporaryPath("rt_cache_identity_key"),
    );
    try {
      await store.setup(runtimeSchema);
      const inputs = {
        functionPath: "cache:list",
        argsKey: '{"channel":"live"}',
        schemaHash: runtimeSchema.hash ?? "local",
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
      await store.result.write({
        key: first,
        function: inputs.functionPath,
        args: inputs.argsKey,
        schemaHash: inputs.schemaHash,
        moduleHash: inputs.moduleGraphHash,
        skeleton: skeletonBytes([{ _id: own, channel: "live", title: "mine" }]),
        paths: pathBytes([]),
        skeletonHash: "hash-one",
        clock: 1,
      });
      expect(await store.result.read(first)).toBeDefined();

      await store.identity.write("identity-two");
      expect(await store.id.page.read("messages", null, 0xffff_ffff)).toEqual([]);
      const second = await resultCacheKey({ ...inputs, identity: "identity-two" });
      expect(second).not.toBe(first);
      expect(await store.result.read(second)).toBeUndefined();
    } finally {
      await store.close();
    }
  });

  test("a local-only runtime never marks a query foreign", async () => {
    const store = new CacheStore(false);
    const r = runner(store);
    const updates: unknown[] = [];
    await store.result.write(makeEntry("unused", { total: 999, label: "server" }));
    const off = r.watch("cache:agg", { channel: "live" }, (value) => updates.push(value));
    expect(await nextUpdate(updates, 0)).toEqual({ total: 0, label: "local" });
    const snapshot = await cacheStats(r);
    expect(snapshot.cacheServes).toBe(0);
    off();
  });

  test("real tick: whole-doc point disclosure reruns a get watch on an unmapped hosted id", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.watch("cache:byId", { id: hostedIdNamed("W") }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toBeNull();
    const key = await firstResultKey(store);

    const id = localId("messages", "w");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "t", body: "seed" },
      hostedIdNamed("W"),
    );
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: hostedIdNamed("W") }]),
    );
    pullDisclosure(r, [id], [key]);

    const served = await nextUpdate(updates, 1);
    expect(at(served, "_id")).toBe(id);
    expect(at(served, "body")).toBe("seed");
    off();
  });

  test("real tick: point disclosure that ships no member (result channel only) still resolves the row", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.watch("cache:byId", { id: hostedIdNamed("V") }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toBeNull();
    const key = await firstResultKey(store);

    const id = localId("messages", "v");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "t", body: "seed" },
      hostedIdNamed("V"),
    );
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: hostedIdNamed("V") }]),
    );
    pullDisclosure(r, [], [key]);

    const served = await nextUpdate(updates, 1);
    expect(at(served, "_id")).toBe(id);
    expect(at(served, "body")).toBe("seed");
    off();
  });
});

describe("hosted ids in typed v.id arguments", () => {
  const message = (id: string, title: string): StoredDoc => ({
    _id: id,
    _creationTime: 1,
    channel: "live",
    title,
  });

  test("route admits an undisclosed hosted id at a typed v.id query position", async () => {
    const store = new CacheStore();
    const r = runner(store);
    await expect(r.route("cache:point", { id: hostedIdNamed("R") }, "query")).resolves.toEqual({
      execution: "local",
      placement: "replicated",
    });
  });

  test("a local-only runtime still rejects a hosted id at route validation", async () => {
    const store = new CacheStore(false);
    const r = runner(store);
    await expect(r.route("cache:point", { id: hostedIdNamed("R") }, "query")).rejects.toThrow(
      /must be an id for table/,
    );
  });

  test("an unmapped hosted id runs foreign without throwing, then substitutes on disclosure", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.watch(
      "cache:point",
      { id: hostedIdNamed("P") },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );

    expect(await nextUpdate(updates, 0)).toBeNull();
    expect(errors).toEqual([]);
    await until(() => store.scope !== undefined);
    expect(at(store.subscription.args, "id")).toBe(hostedIdNamed("P"));

    const id = localId("messages", "fa");
    store.seedDoc(message(id, "disclosed"), hostedIdNamed("P"));
    r.invalidate(["messages"], "remote");
    const served = await nextUpdate(updates, 1);
    expect(at(served, "_id")).toBe(id);
    expect(at(served, "title")).toBe("disclosed");
    off();
  });

  test("a mapped hosted id is substituted immediately and reads the local row", async () => {
    const store = new CacheStore();
    const id = localId("messages", "b");
    store.seedDoc(message(id, "mapped"), hostedIdNamed("B"));
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.watch("cache:point", { id: hostedIdNamed("B") }, (value) => updates.push(value));
    const served = await nextUpdate(updates, 0);
    expect(at(served, "_id")).toBe(id);
    expect(at(served, "title")).toBe("mapped");
    off();
  });

  test("the watch keys identically whether the app passes the local id or its hosted twin", async () => {
    const subscribe = async (
      appArgs: Record<string, unknown>,
    ): Promise<{ key: string; args: unknown }> => {
      const store = new CacheStore();
      const id = localId("messages", "c");
      store.seedDoc(message(id, "twin"), hostedIdNamed("C"));
      const r = runner(store);
      const off = r.watch("cache:point", appArgs, () => {});
      await until(() => store.scope !== undefined);
      const subscription = store.subscription;
      off();
      return { key: subscription.resultCacheKey, args: subscription.args };
    };

    const hosted = await subscribe({ id: hostedIdNamed("C") });
    const local = await subscribe({ id: localId("messages", "c") });
    expect(at(hosted.args, "id")).toBe(hostedIdNamed("C"));
    expect(local.args).toEqual(hosted.args);
    expect(local.key).toBe(hosted.key);
  });

  test("a mutation rejects an unmapped hosted id at admission and never runs the handler", async () => {
    const store = new CacheStore();
    const r = runner(store);
    mutationProbe.id = undefined;
    let caught: unknown;
    await r.mutation("cache:touch", { id: hostedIdNamed("X") }).catch((error) => (caught = error));
    expect(caught).toBeInstanceOf(EmbeddedError);
    expect(caught).toHaveProperty("code", "EMBEDDED_UNSUPPORTED");
    expect(errorMessage(caught)).toMatch(/not disclosed locally/);
    expect(mutationProbe.id).toBeUndefined();
  });

  test("a mutation substitutes a mapped hosted id before the handler runs", async () => {
    const store = new CacheStore();
    const id = localId("messages", "d");
    store.seedDoc(message(id, "mapped"), hostedIdNamed("D"));
    const r = runner(store);
    mutationProbe.id = undefined;
    await r.mutation("cache:touch", { id: hostedIdNamed("D") }).catch(() => undefined);
    expect(mutationProbe.id).toBe(id);
  });

  test("a local id for the wrong table still fails validation", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const errors: unknown[] = [];
    const off = r.watch(
      "cache:point",
      { id: localId("other", "e") },
      () => {},
      (error) => errors.push(error),
    );
    await until(() => errors.length > 0);
    expect(errorMessage(errors[0])).toMatch(/must be an id for table messages/);
    off();
  });
});
