import { type DataModelFromSchemaDefinition, defineSchema, defineTable } from "convex/server";
import { convexToJson, v } from "convex/values";
import type { GenericId } from "convex/values";
import type { Value } from "convex/values";
import { compareValues } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import type { DiagnosticEvent as EmbeddedEvent } from "../../src/runtime/events";
import { isEmbeddedError } from "../../src/lib/error";
import type {
  CountSpec,
  DocPage,
  IdMapping,
  KeyPage,
  ReadSpec,
  RemoteScope,
  RemoteSurface,
  RemoteTick,
  ResultEntry,
  RuntimeStorage,
  StoredDoc,
  WriteBatch,
} from "../../src/storage/types";
import { docField, type DocFieldCapability } from "../../src/crdt/capability";
import { defineFunctions } from "../../src/runtime/functions";
import { consumeRemoteTick } from "../../src/runtime/rev";
import { createReader, toSchema } from "../../src/runtime/database";
import type { ReadAuthority } from "../../src/runtime/cache";
import type { ReadTracker } from "../../src/runtime/query";
import { createRunner, type Runner } from "../../src/runtime/runner";
import { toRuntimeStoreSchema } from "../../src/schema/define";
import { hostedId, localIdForKey } from "../testkit/id";
import { resultCacheKey } from "../../src/lib/hash";
import { getTimerTime } from "../../src/lib/time";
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
  // Aggregates over the whole table: the `count()` is never covered by one watch's member set, so
  // the evaluation is foreign and the read path must cache-serve (§4.5).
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
  // A partial list omits `body`: complete-document matching encodes nothing, so the entry references
  // no rows and a body edit produces no list re-emit (§5 benchmark invariant). The `returns` shape
  // mirrors the demo's `documents:read`, whose declared `v.id` is the only thing that names a table
  // for an `_id` the skeleton carries inline.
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
  // A whole-document filtered list: rows are captured verbatim, so the entry is member-based and the
  // authority reaches clause B (the projected `list` above defers at clause C first).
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
  // A typed `v.id` argument: the third disclosure seam. A hosted id in this slot must not throw at
  // argument validation — the runtime resolves it to its local twin, or admits it verbatim so the
  // handler runs foreign and the watch discloses the row.
  point: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => ctx.db.get("messages", id),
  }),
  // Single-argument `db.get(id)`: the production point-query shape. An undisclosed hosted id has no
  // derivable table, so the read must resolve foreign+null instead of throwing `unknown table`.
  whole: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => ctx.db.get(id),
  }),
  // Authorization by scan: the `count()` makes every evaluation foreign, so the watch defers to its
  // retained entry and the capability the application receives is the one the skeleton carries.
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
      return docField("messages", latest._id, "body", {});
    },
  }),
  // An id-shaped string the handler authored and never read. It carries no `_creationTime`, so the
  // server never weighed it as a row, and the deployment never disclosed one under it.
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
  // The demo's attachment list: a projected row beside a `v.id` naming a table no replica holds.
  // `_storage` has no id map, so that position can never have a local twin, and the hosted id it
  // carries is what the application already spends at the argument seam (`convex/files.ts` takes
  // `v.id("_storage")` as an argument). A cold store returns `[]`, which the local `returns` check
  // accepts, so the watch reaches its entry and the read seam sees the declared `_storage` id.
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

/**
 * A slim remote-capable runtime store for the retained-result read path: docs, id mappings, retained
 * bases, and the results table are directly seedable, and the published remote scope is captured so
 * a test can read the TS-authoritative `resultCacheKey` the runtime formed.
 */
class CacheStore implements RuntimeStorage {
  private time = 1;
  readonly docs = new Map<string, StoredDoc>();
  readonly bases = new Map<string, StoredDoc>();
  readonly ids = new Map<string, IdMapping>();
  readonly results = new Map<string, ResultEntry>();
  scope: RemoteScope | undefined;
  resultReads = 0;

  constructor(private readonly withRemote = true) {}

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

  // The pull that delivers a projection also ships every row the query read, so each id the skeleton
  // carries has a local twin by the time the entry is readable. A projection reads only that map —
  // never the document — so a mapping alone is the faithful seed for one.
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

  readonly capabilities = { hasExactBounds: false };

  readonly doc = {
    read: (_table: string, id: string): Promise<StoredDoc | undefined> =>
      Promise.resolve(this.docs.get(id)),
    version: {
      read: (_table: string, _id: string): Promise<number | undefined> => Promise.resolve(1),
    },
    page: {
      read: (spec: ReadSpec): Promise<DocPage> =>
        Promise.resolve({ cursor: null, docs: this.rows(spec) }),
    },
    count: {
      read: (_spec: CountSpec): Promise<number | null> => Promise.resolve(null),
    },
    base: {
      read: (_table: string, id: string): Promise<StoredDoc | undefined> =>
        Promise.resolve(this.bases.get(id)),
    },
  };

  readonly crdt = {
    manifest: { read: () => Promise.resolve(undefined) },
    checkpoint: { read: () => Promise.resolve(undefined) },
    effect: {
      read: () => Promise.resolve(undefined),
      page: { read: () => Promise.resolve({ entries: [], isDone: true }) },
    },
    materialize: { read: () => Promise.resolve([]) },
    value: { read: () => Promise.resolve(undefined) },
  };

  readonly key = {
    page: {
      read: (spec: ReadSpec): Promise<KeyPage> => {
        const rows = this.rows(spec);
        return Promise.resolve({
          cursor: null,
          ids: rows.map((row) => row._id),
          creationTimes: rows.map((row) => row._creationTime),
        });
      },
    },
  };

  readonly clock = { read: (): number => this.time++ };

  readonly id = {
    write: (mapping: IdMapping): Promise<void> => {
      this.ids.set(`${mapping.table}\0${mapping.localId}`, { ...mapping });
      return Promise.resolve();
    },
    read: (table: string, localId: string): Promise<IdMapping | undefined> =>
      Promise.resolve(this.ids.get(`${table}\0${localId}`)),
    page: {
      read: (table: string): Promise<IdMapping[]> =>
        Promise.resolve([...this.ids.values()].filter((mapping) => mapping.table === table)),
    },
    delete: (table: string, localId: string): Promise<void> => {
      this.ids.delete(`${table}\0${localId}`);
      return Promise.resolve();
    },
  };

  readonly result = {
    read: (key: string): Promise<ResultEntry | undefined> => {
      this.resultReads += 1;
      return Promise.resolve(this.results.get(key));
    },
    write: (entry: ResultEntry): Promise<boolean> => {
      this.results.set(entry.key, entry);
      return Promise.resolve(true);
    },
    delete: (key: string): Promise<void> => {
      this.results.delete(key);
      return Promise.resolve();
    },
  };

  get remote(): RemoteSurface | undefined {
    if (!this.withRemote) return undefined;
    return {
      scope: {
        write: (scope: RemoteScope): Promise<void> => {
          this.scope = scope;
          return Promise.resolve();
        },
      },
    } as unknown as RemoteSurface;
  }

  commit(_batch: WriteBatch): Promise<never> {
    return Promise.reject(new Error("CacheStore does not commit; seed directly"));
  }

  private rows(spec: ReadSpec): StoredDoc[] {
    const index = spec.index
      ? storeSchema.tables
          .find((t) => t.name === spec.table)
          ?.indexes.find((i) => i.name === spec.index)
      : undefined;
    const fields = [...(index?.fields ?? [])];
    for (const field of ["_creationTime", "_id"]) if (!fields.includes(field)) fields.push(field);
    const dir = spec.order === "desc" ? -1 : 1;
    const at = (doc: StoredDoc, field: string): unknown =>
      field.split(".").reduce<unknown>((cur, seg) => (cur as Record<string, unknown>)?.[seg], doc);
    return [...this.docs.values()]
      .filter((doc) => doc._id.startsWith(`${spec.table}|`))
      .sort((a, b) => {
        for (const field of fields) {
          const c = compareValues(at(a, field) as Value, at(b, field) as Value);
          if (c !== 0) return dir * c;
        }
        return 0;
      });
  }
}

function encodeSkeleton(value: unknown): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(convexToJson(value as Value)));
}

type Member = { table: string; rowId: string };

// The blob the pull page writes: the rows the skeleton splices by address, and the membership the
// entry owns — every row the query read (`result_paths_encode`, `crates/storage/src/store/mod.rs`).
// A projecting query addresses none of its rows, so membership is the only place their ids appear.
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

// A pull page carrying only a rewritten result skeleton (no member/projection row): the tick reports
// the membership-free change through `changedResults`, and nothing through `changedTables`.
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
    receiptsPushed: 0,
    storeJobs: 0,
  };
}

// Drive the REAL consumeRemoteTick path for a result-only pull — the production trigger, with no
// hand-rolled `r.invalidate`. This is the reactive proof the membership-free re-emit works.
function pullResultSkeleton(r: Runner, keys: string[]): void {
  consumeRemoteTick(resultTick(keys), r, () => undefined);
}

// A whole-doc point disclosure tick: the encoded root skeleton ships alongside its member row, so the
// pull reports the applied member (changedTables) and the rewritten entry (changedResults) together.
function memberTick(changedTables: string[], changedResults: string[]): RemoteTick {
  return { ...resultTick(changedResults), changedTables, rowsApplied: changedTables.length };
}
function pullDisclosure(r: Runner, changedTables: string[], changedResults: string[]): void {
  consumeRemoteTick(memberTick(changedTables, changedResults), r, () => undefined);
}

async function nextUpdate<T>(updates: T[], seen: number): Promise<T> {
  const started = getTimerTime();
  while (updates.length <= seen) {
    if (getTimerTime() - started > 1_000)
      throw new Error(`timed out waiting for update ${seen + 1}`);
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
  return updates[seen] as T;
}

async function waitFor(check: () => boolean, message: string): Promise<void> {
  await vi.waitFor(
    () => {
      if (!check()) throw new Error(message);
    },
    { timeout: 1_000 },
  );
}

function runner(store: CacheStore, events?: EmbeddedEvent[]): Runner {
  return createRunner({ cache: functions }, store, storeSchema, {
    remote: true,
    ...(events ? { emit: (event) => events.push(event) } : {}),
  });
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

  // The demo sees three to six evaluations of one page, so a single re-serve would not distinguish
  // "reported once" from "reported every time".
  for (let evaluation = 0; evaluation < 4; evaluation += 1) {
    pullResultSkeleton(r, [key]);
    r.invalidate(["messages"], "remote");
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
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

    // First eval is foreign (count) with no entry -> local compute, and publishes the scope.
    await nextUpdate(updates, 0);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    expect(typeof key).toBe("string");

    // Simulate the S3 pull apply: write the entry under the SAME published key, then drive the real
    // result-only tick — the membership-free change re-emits with no manual invalidate.
    await store.result.write(makeEntry(key, { total: 42, label: "server" }));
    pullResultSkeleton(r, [key]);

    const served = await nextUpdate(updates, 1);
    expect(served).toEqual({ total: 42, label: "server" });
    off();
  });

  test("a membership-free result change re-emits the new value through the real tick path", async () => {
    // The class the cache exists for: an aggregate/scalar whose value changes server-side with NO
    // change to any member/projection row this device holds. The stale-serve bug served the old
    // reconstruction forever; the fix reruns the foreign watch purely from `changedResults`.
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));

    // Foreign first eval, no entry: local compute over the empty table (total 0).
    expect(await nextUpdate(updates, 0)).toEqual({ total: 0, label: "local" });
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    // A pull writes a result skeleton (empty members). The reactive path re-emits — no r.invalidate.
    await store.result.write(makeEntry(key, { total: 42, label: "server" }));
    pullResultSkeleton(r, [key]);
    expect(await nextUpdate(updates, 1)).toEqual({ total: 42, label: "server" });

    // The result changes AGAIN with no member/projection row touched: still re-emits by key alone.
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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:stats", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    await store.result.write(
      makeEntry(key, { latest: null, total: 7 }, [
        { path: "/latest", table: "messages", rowId: "hostedA" },
      ]),
    );
    pullResultSkeleton(r, [key]);
    const served = (await nextUpdate(updates, 1)) as { latest: StoredDoc; total: number };
    expect(served.total).toBe(7);
    expect(served.latest.title).toBe("clean");

    // A local dirty edit to the referenced row's title is spliced (§4.3 optimistic).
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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:stats", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    await store.result.write(
      makeEntry(key, { latest: null, total: 3 }, [
        { path: "/latest", table: "messages", rowId: "hostedB" },
      ]),
    );

    // Locally dirty-delete the row: doc.read misses, but its retained base still reconstructs.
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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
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
    // Wait for the list to settle (foreign-first-eval then a covered rerun may both fire).
    await nextUpdate(updates, 0);
    await new Promise((resolve) => setTimeout(resolve, 40));
    const before = updates.length;

    // Editing only `body` — a field the partial list omits — must not re-emit the list.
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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    // A server-authoritative projection: the skeleton carries the row under the HOSTED id the server
    // sends and captures no member path, so clause C defers to the entry. What the watch publishes is
    // the local twin — the skeleton's wire id never reaches the application.
    const local = localId("messages", "s1");
    store.seedMapping(local, "hostedS1");
    await store.result.write(
      makeEntry(key, [{ _id: "hostedS1", channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([
      { _id: local, channel: "live", title: "server" },
    ]);
    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { foreignEvaluations?: number; cacheServes?: number };
    };
    expect(snapshot.runtime.foreignEvaluations).toBe(0);
    expect(snapshot.runtime.cacheServes).toBe(1);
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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "local" }]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    await store.result.write(
      makeEntry(key, [{ _id: "hostedL1", channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    expect(await nextUpdate(updates, 1)).toEqual([{ _id: id, channel: "live", title: "server" }]);
    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { foreignEvaluations?: number; cacheServes?: number };
    };
    // The disclosure never validates its own answer, so the local compute is no longer spuriously
    // foreign; clause C alone drives the deferral to the projection entry.
    expect(snapshot.runtime.foreignEvaluations).toBe(0);
    expect(snapshot.runtime.cacheServes).toBe(1);
    off();
  });

  // The defect this pins: `documents:read` projects each row, so the server matches no row whole and
  // the entry's only copy of each identity is the hosted `_id` in its skeleton. Serving that verbatim
  // handed the application a wire id, and every replicated write it addressed was then rejected by
  // `v.id("documents")` — the title edit reverted on every keystroke.
  test("a served projection publishes local ids, so a replicated mutation accepts what it read", async () => {
    const store = new CacheStore();
    const id = localId("messages", "w1");
    store.seedDoc(
      { _id: id, _creationTime: 1, channel: "live", title: "local" } as StoredDoc,
      "hostedW1",
    );
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    await nextUpdate(updates, 0);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    await store.result.write(
      makeEntry(key, [{ _id: "hostedW1", channel: "live", title: "server" }]),
    );
    pullResultSkeleton(r, [key]);

    const served = (await nextUpdate(updates, 1)) as Array<{ _id: string }>;
    expect(served[0]!._id).toBe(id);
    // The application spends exactly the id the watch published; `v.id` admits it and the handler runs.
    mutationProbe.id = undefined;
    await r.runMutation("cache:touch", { id: served[0]!._id }).catch(() => undefined);
    expect(mutationProbe.id).toBe(id);
    off();
  });

  test("a projection entry addressing a row the pull never localized is refused, not published", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    await store.result.write(
      makeEntry(
        key,
        [{ _id: "hostedGone", channel: "live", title: "s" }],
        [],
        [member("hostedGone")],
      ),
    );
    // The read path's report gate withholds the first failure, so the report is what the repeat on
    // the same page earns. Nothing is recovered between the two.
    for (let evaluation = 0; evaluation < 2; evaluation += 1) {
      pullResultSkeleton(r, [key]);
      r.invalidate(["messages"], "remote");
      await new Promise((resolve) => setTimeout(resolve, 25));
    }

    // The local compute stands rather than the entry's wire ids reaching the application, and the
    // unresolvable disclosure is reported on the stream that owns it.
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
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    const desyncs = (): string[] =>
      events.flatMap((e) =>
        e.type === "remote" && String(e.error).includes("EMBEDDED_DESYNC") ? [String(e.error)] : [],
      );
    const evaluate = async (entry: ResultEntry, times: number): Promise<void> => {
      await store.result.write(entry);
      for (let evaluation = 0; evaluation < times; evaluation += 1) {
        pullResultSkeleton(r, [key]);
        r.invalidate(["messages"], "remote");
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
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

  test("law:id-no-widening — a cache-served docField capability publishes the row's local id", async () => {
    // The capability addresses its row at `rowId`, under a `v.string()`: the skeleton walk looks for
    // `_id` and the validator walk looks for `v.id`, so neither seam sees it. The capability's own
    // `table` is what names the map its twin lives in.
    const store = new CacheStore();
    const id = localId("messages", "cap");
    const hosted = hostedId();
    store.seedDoc({ _id: id, _creationTime: 1, channel: "live", title: "t" } as StoredDoc, hosted);
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:capability", { channel: "live" }, (value) => updates.push(value));

    await nextUpdate(updates, 0);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    // The hosted run mints the capability against the deployment's own id.
    await store.result.write(
      makeEntry(key, {
        digest: "server",
        empty: true,
        field: "body",
        rowId: hosted,
        table: "messages",
      }),
    );
    pullResultSkeleton(r, [key]);

    const served = (await nextUpdate(updates, 1)) as DocFieldCapability<unknown>;
    expect(served.digest).toBe("server");
    expect(served.rowId).toBeLocalId("messages");
    expect(served.rowId).toBe(id);
    off();
  });

  test("law:id-seam-reads — a `v.id` naming a non-replicated table is served, not reported as a desync", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const row = localId("messages", "att");
    const hosted = hostedId();
    store.seedMapping(row, hosted);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:stored", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    await store.result.write(
      makeEntry(key, [{ _id: hosted, storageId: storageRef, title: "one" }], [], [member(hosted)]),
    );
    for (let evaluation = 0; evaluation < 4; evaluation += 1) {
      pullResultSkeleton(r, [key]);
      r.invalidate(["messages"], "remote");
      await new Promise((resolve) => setTimeout(resolve, 25));
    }

    // The replicated `_id` is published local; the `_storage` id crosses in the currency the
    // application already holds, and no twin was ever owed for it, so nothing claims a desync.
    expect(
      events.filter((e) => e.type === "remote" && String(e.error).includes("EMBEDDED_DESYNC")),
    ).toEqual([]);
    expect(updates[1]).toEqual([{ _id: row, storageId: storageRef, title: "one" }]);
    off();
  });

  test("law:id-seam-reads — an id the seam cannot attribute to a row refuses the entry without claiming a desync", async () => {
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:authored", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual({ mark: "local", ref: { _id: authoredRef } });
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    await store.result.write(makeEntry(key, { mark: "server", ref: { _id: authoredRef } }));
    // Well past the report gate's first-failure withhold: a repeat on the same page is what earns a
    // report, so a run this long distinguishes "withheld once" from "never claimed".
    for (let evaluation = 0; evaluation < 4; evaluation += 1) {
      pullResultSkeleton(r, [key]);
      r.invalidate(["messages"], "remote");
      await new Promise((resolve) => setTimeout(resolve, 25));
    }

    // The entry is refused, so the hosted id never crosses; and no row was disclosed under it, so
    // nothing was lost that `EMBEDDED_DESYNC` could name.
    expect(updates).toEqual([{ mark: "local", ref: { _id: authoredRef } }]);
    expect(
      events.filter((e) => e.type === "remote" && String(e.error).includes("EMBEDDED_DESYNC")),
    ).toEqual([]);
    off();
  });

  test("law:id-seam-reads — a row-shaped inline id with no local twin leaves the local compute to answer", async () => {
    // `cache:agg` declares no `returns`, so nothing about the position names a table. The page
    // membership does: the deployment shipped this row, so its missing twin is a page-commit
    // violation, and the report spells the table membership named rather than inventing one.
    const store = new CacheStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const gone = hostedId();
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual({ total: 0, label: "local" });
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;
    await store.result.write(
      makeEntry(
        key,
        { total: 42, label: "server", row: { _id: gone, _creationTime: 1 } },
        [],
        [member(gone)],
      ),
    );
    for (let evaluation = 0; evaluation < 2; evaluation += 1) {
      pullResultSkeleton(r, [key]);
      r.invalidate(["messages"], "remote");
      await new Promise((resolve) => setTimeout(resolve, 25));
    }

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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "local" }]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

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
    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { cacheServes?: number };
    };
    expect(snapshot.runtime.cacheServes).toBe(0);
    off();
  });

  test("a genuinely-empty list answers [] locally and a local create appears at once", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    // The server confirms the list is genuinely empty: an empty skeleton with no captured rows. The
    // new rule serves this from the local compute, never the entry, so optimistic state is not masked.
    await store.result.write(makeEntry(key, []));
    pullResultSkeleton(r, [key]);
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(updates.length).toBe(1);
    expect(updates[0]).toEqual([]);

    // A purely local create (no hosted mapping) appears immediately, with no server round-trip.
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

    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { cacheServes?: number };
    };
    expect(snapshot.runtime.cacheServes).toBe(0);
    off();
  });

  test("a projection watch defers to the entry on a cold store", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    // A cold store computes an empty indexed range. The old rule read that as "fully covered" and
    // served [] forever; the new rule sees the uncovered projected rows and defers to the entry.
    expect(await nextUpdate(updates, 0)).toEqual([]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    // First answer is the local compute (no entry yet). Under the old circular rule this output became
    // the watch's own member set and it self-certified forever; the newer entry never showed.
    expect(await nextUpdate(updates, 0)).toEqual([
      { _id: seeded, channel: "live", title: "stale-local" },
    ]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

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
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([{ _id: id, channel: "live", title: "original" }]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    // The server discloses the projection with the row's pre-edit title (a hosted id in the skeleton).
    await store.result.write(
      makeEntry(key, [{ _id: "hostedE1", channel: "live", title: "original" }]),
    );

    // A pending local edit to the projected `title`: the uncovered projection now carries optimism the
    // server entry would erase, so the watch serves the LOCAL edit instead of deferring to the entry.
    store.docs.set(id, {
      _id: id,
      _creationTime: 1,
      channel: "live",
      title: "edited",
    } as StoredDoc);
    r.invalidate(["messages"], "local");

    expect(await nextUpdate(updates, 1)).toEqual([{ _id: id, channel: "live", title: "edited" }]);
    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { cacheServes?: number };
    };
    expect(snapshot.runtime.cacheServes).toBe(0);
    off();
  });

  test("an optimistic local create surfaces over an uncovered projection entry", async () => {
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:list", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual([]);
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    // A server projection carrying a row this device does not hold (hosted id, no local twin):
    // uncovered, so a fully-clean compute would defer to it.
    await store.result.write(
      makeEntry(key, [{ _id: "hostedNew", channel: "live", title: "server" }]),
    );

    // A purely local create (no hosted mapping) makes the compute optimistic, so the uncovered
    // projection serves the LOCAL list and the create is visible at once, not the server entry.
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
    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { cacheServes?: number };
    };
    expect(snapshot.runtime.cacheServes).toBe(0);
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
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    // The server discloses this row as the whole-document member (root skeleton null).
    await store.result.write(
      makeEntry(key, null, [{ path: "", table: "messages", rowId: "hostedD4" }]),
    );
    pullResultSkeleton(r, [key]);
    await new Promise((resolve) => setTimeout(resolve, 40));

    // A local dirty-delete makes the point read miss. The entry still discloses the member and its
    // retained base could resurrect it — the deleted-member exemption keeps the local null authoritative.
    store.dirtyDelete(
      id,
      { _id: id, _creationTime: 1, channel: "live", title: "present" } as StoredDoc,
      "hostedD4",
    );
    r.invalidate(["messages"], "local");
    expect(await nextUpdate(updates, 1)).toBeNull();

    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { cacheServes?: number };
    };
    expect(snapshot.runtime.cacheServes).toBe(0);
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
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

    // The server discloses the row as a member of the "live" list (covered, non-empty paths).
    await store.result.write(
      makeEntry(key, [null], [{ path: "/0", table: "messages", rowId: "hostedMv" }]),
    );

    // A pending local edit moves the row OUT of the "live" filter before the entry is ever read: the
    // last accepted base still says "live", the optimistic current says "other". Completeness must
    // exempt this dirty member exactly as soundness exempts a dirty member that moved into range, so
    // the watch serves the local list WITHOUT the row instead of deferring to the stale entry.
    store.bases.set(id, { _id: id, _creationTime: 1, channel: "live", title: "here" } as StoredDoc);
    store.docs.set(id, { _id: id, _creationTime: 1, channel: "other", title: "here" } as StoredDoc);
    pullResultSkeleton(r, [key]);

    const moved = (await nextUpdate(updates, 1)) as StoredDoc[];
    expect(moved.map((row) => row._id)).toEqual([]);
    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { cacheServes?: number };
    };
    expect(snapshot.runtime.cacheServes).toBe(0);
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
    // Same skeletonhash -> zero-write fast path.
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

  // The witness that a stored entry outlives the id map it was written against: `__embedded_results`
  // carries an `IDENTITY` column, but `READ_RESULT` filters on `KEY` alone while
  // `READ_RESULT_PATHS`, `READ_RESULT_STALE`, and `READ_ID_MAPPINGS` are identity-scoped. What this
  // pins is retention residue — rows no identity-scoped sweep will ever enumerate — and not a read
  // the runtime can serve: the next test shows the read path cannot address them. The last
  // assertion is the only one that can fail, so scoping the read starts failing this test rather
  // than silently passing it.
  test.fails("a retained entry is scoped to the identity that wrote it, as its id mappings are", async () => {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("rt_cache_identity"));
    await store.setup(storeSchema);
    const [own, foreign] = [hostedId(), hostedId()];
    for (const [index, convexId] of [own, foreign].entries()) {
      await store.id.write({
        table: "messages",
        localId: localId("messages", `partition${index}`),
        mapping: "mapped",
        convexId,
        createdTime: 1,
        updatedTime: 1,
      });
    }
    const key = "identity-scoped-key";
    await store.result!.write({
      key,
      function: "cache:list",
      args: '{"channel":"live"}',
      schemaHash: "local",
      moduleHash: "local",
      skeleton: encodeSkeleton([
        { _id: own, channel: "live", title: "mine" },
        { _id: foreign, channel: "live", title: "theirs" },
      ]),
      paths: encodePaths([]),
      skeletonHash: "hash-identity",
      clock: 1,
    });
    expect(await store.result!.read(key)).toBeDefined();

    await store.identity.write("other-identity");
    expect(await store.id.page.read("messages")).toEqual([]);
    expect(await store.result!.read(key)).toBeUndefined();
    await store.close();
  });

  // Why the residue above is unreachable rather than latent: `resultCacheKey` hashes the identity
  // into the key, and `subscriptionDescriptor` is the single site that computes it for both the
  // published scope (the S4a write key) and the cache-serve lookup. A key the read path can form
  // under one identity is therefore never a key an entry was written under another, so filtering
  // `READ_RESULT` on `KEY` alone is already the `(KEY, IDENTITY)` filter for every key the runtime
  // can construct.
  test("a cache-serve lookup after an identity change misses, because the key carries the identity", async () => {
    const store = await openNativeStore(
      nativeModule().Store,
      temporaryPath("rt_cache_identity_key"),
    );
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
    await store.close();
  });

  test("a local-only runtime never marks a query foreign", async () => {
    const store = new CacheStore(false);
    const r = runner(store);
    const updates: unknown[] = [];
    // A local-only agg entry would be ignored; the value is the LOCAL compute (empty table => 0).
    await store.result.write(makeEntry("unused", { total: 999, label: "server" }));
    const off = r.onUpdate("cache:agg", { channel: "live" }, (value) => updates.push(value));
    const value = (await nextUpdate(updates, 0)) as { total: number; label: string };
    expect(value).toEqual({ total: 0, label: "local" });
    const snapshot = (await r.devtools({ kind: "snapshot" })) as {
      runtime: { foreignEvaluations?: number; cacheServes?: number };
    };
    expect(snapshot.runtime.foreignEvaluations).toBe(0);
    expect(snapshot.runtime.cacheServes).toBe(0);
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
    // The Cut 7 benchmark flow: an observer subscribes documents:read{hostedId} for a row it does not
    // hold. The server encodes the complete-document result as a root skeleton (`null`) and ships the
    // row as a member. The pull reports the applied member (changedTables) AND the rewritten entry
    // (changedResults). No manual invalidate — this is the production trigger the earlier tests faked.
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:byId", { id: "hostedW" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toBeNull();
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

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
    // The adversarial variant: if the server's root-match pruning ever shipped the row ONLY through
    // the result channel (no member, changedTables empty), the watch must still resolve — the row and
    // its mapping are present locally and the reconstruction splices at the root pointer.
    const store = new CacheStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const off = r.onUpdate("cache:byId", { id: "hostedV" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toBeNull();
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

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
    await waitFor(() => store.scope !== undefined, "scope not published");
    const key = store.scope!.subscriptions[0]!.resultCacheKey;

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
    // The Cut 7 seed gate: the client consults route() before wiring the watch, so the route probe
    // must share resolveQueryArgs' hosted-id admission or the point subscription dies at validation.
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

    // No throw at validation: the handler ran and db.get returned foreign+null.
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
    // hostedPullArgs maps local->hosted, so both canonicalize to the hosted form and key identically.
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
    // The seed-only CacheStore rejects the commit; the handler runs (and records the id it saw)
    // first, which is all this asserts: admission substituted the mapped local id.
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
