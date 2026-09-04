/**
 * What a client with no deployment URL is allowed to spend on replication it is not doing.
 *
 * @remarks
 * These are count assertions, not timing assertions. The defect they pin — every watch defaulting
 * to remote-scoped, and the scope republished once per watcher rerun rather than once per turn —
 * was a quadratic in store round trips that reads as ordinary code and shows up only on a
 * stopwatch. A stopwatch assertion rots on faster hardware; the call count does not.
 *
 * @internal
 */
import { rmSync } from "node:fs";

import type { DataModelFromSchemaDefinition } from "convex/server";
import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import type { DiagnosticEvent } from "../../src/runtime/events";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { readDevtoolsBridge } from "../../src/runtime/bridge";
import { defineFunctions } from "../../src/runtime/functions";
import { createRunner } from "../../src/runtime/runner";
import {
  defineEmbeddedSchema,
  replicatedTable,
  toRuntimeStoreSchema,
} from "../../src/schema/define";
import { StoreAdapter, type StoreBinding } from "../../src/storage/binding";
import { localIdForIndex } from "../testkit/id";
import { nativeModule } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

const schema = defineEmbeddedSchema({
  messages: replicatedTable({
    channel: v.string(),
    body: v.string(),
  }).index("by_channel", ["channel"]),
});
type DataModel = DataModelFromSchemaDefinition<typeof schema>;
const storeSchema = toRuntimeStoreSchema(schema);
const { query, mutation } = defineFunctions<DataModel>().replicated;

const modules = {
  send: mutation({
    args: { channel: v.string(), body: v.string() },
    handler: (ctx, args) => ctx.db.insert("messages", args),
  }),
  list: query({
    args: { channel: v.string() },
    handler: (ctx, args) =>
      ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", args.channel))
        .collect(),
  }),
  // The `v.id` argument is what makes each watcher's hosted subscription cost a store round trip:
  // pull-args translation resolves it through the id map every time a descriptor is formed. Without
  // it a descriptor is pure CPU and a call counter cannot see how many were formed.
  countFor: query({
    args: { channel: v.string(), id: v.id("messages") },
    handler: async (ctx, args) =>
      (
        await ctx.db
          .query("messages")
          .withIndex("by_channel", (q) => q.eq("channel", args.channel))
          .collect()
      ).length,
  }),
};

const send = makeFunctionReference<"mutation", { channel: string; body: string }, string>(
  "messages:send",
);
const list = makeFunctionReference<"query", { channel: string }, Array<{ body: string }>>(
  "messages:list",
);
const countFor = makeFunctionReference<"query", { channel: string; id: string }, number>(
  "messages:countFor",
);

const tick = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

/**
 * A turn ends when the runtime stops touching the store. Watch reruns are fired and forgotten, so
 * there is no promise to await; quiescence of the call tally is the observable end of the cascade.
 */
async function drain(calls: Map<string, number>): Promise<void> {
  let signature = "";
  for (let idle = 0; idle < 12;) {
    await tick();
    const next = [...calls].flat().join();
    if (next === signature) {
      idle += 1;
    } else {
      idle = 0;
      signature = next;
    }
  }
}

async function openCountedStore(
  path: string,
): Promise<{ store: StoreAdapter; calls: Map<string, number> }> {
  const inner = (await nativeModule().Store.open(path, undefined, undefined)) as StoreBinding;
  const calls = new Map<string, number>();
  const counted = new Proxy(inner, {
    get(target, property, receiver) {
      const value = Reflect.get(target, property, receiver) as unknown;
      if (typeof value !== "function" || typeof property !== "string") return value;
      return (...args: unknown[]) => {
        calls.set(property, (calls.get(property) ?? 0) + 1);
        return (value as (this: unknown, ...rest: unknown[]) => unknown).apply(target, args);
      };
    },
  }) as StoreBinding;
  return { store: new StoreAdapter(counted), calls };
}

interface TurnCost {
  identityRead: number;
  idRead: number;
  total: number;
  remoteEvents: number;
}

async function turnCost(
  watcherCount: number,
  options: { hosted?: boolean } = {},
): Promise<TurnCost> {
  const path = temporaryPath("scope");
  const { store, calls } = await openCountedStore(path);
  try {
    await store.setup(storeSchema);
    const events: DiagnosticEvent[] = [];
    const runner = createRunner({ messages: modules }, store, storeSchema, {
      emit: (event) => events.push(event),
      hasEventListeners: () => true,
    });
    const stops = Array.from({ length: watcherCount }, (_unused, index) =>
      options.hosted === true
        ? runner.onUpdate(
            countFor,
            { channel: "c0", id: localIdForIndex("messages", index) },
            () => undefined,
            () => undefined,
            { remoteScope: () => true },
          )
        : runner.onUpdate(
            list,
            { channel: `c${index}` },
            () => undefined,
            () => undefined,
            {},
          ),
    );
    await drain(calls);
    calls.clear();
    events.length = 0;
    const turns = 3;
    for (let turn = 0; turn < turns; turn += 1) {
      await runner.runMutation(send, { channel: "c0", body: `b${turn}` });
      await drain(calls);
    }
    for (const stop of stops) stop();
    await drain(calls);
    return {
      identityRead: (calls.get("identityRead") ?? 0) / turns,
      idRead: (calls.get("idRead") ?? 0) / turns,
      total: [...calls.values()].reduce((sum, count) => sum + count, 0) / turns,
      remoteEvents: events.filter((event) => event.type === "remote").length / turns,
    };
  } finally {
    await store.close();
    for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
  }
}

describe("local-only watch scope", () => {
  test("keeps per-turn store traffic linear in the watch count", async () => {
    const small = await turnCost(8);
    const large = await turnCost(32);

    // A local-only runtime has no server subscription to describe, so it forms no cache key and
    // therefore reads no identity partition at all.
    expect(small.identityRead).toBe(0);
    expect(large.identityRead).toBe(0);

    // Quadratic growth over a 4x watch count is 16x. Linear is 4x; the bound leaves room for the
    // per-turn constants without leaving room for the defect.
    expect(large.total).toBeLessThan(small.total * 8);
  });

  test("publishes one remote scope per turn rather than one per watcher rerun", async () => {
    const watcherCount = 32;
    const cost = await turnCost(watcherCount, { hosted: true });

    // Each subscription descriptor resolves its `v.id` argument through the id map, so the id
    // reads count the descriptors formed. A bounded number of passes over the watchers costs a
    // small multiple of W; republishing the whole scope once per watcher rerun costs W * W.
    expect(cost.idRead).toBeGreaterThan(0);
    expect(cost.idRead).toBeLessThan(watcherCount * 8);
  });

  /**
   * The published scope is one `Promise.all` over every remote-scoped watcher, so before the fix a
   * single watcher whose descriptor threw rejected the whole array: `remoteScopeKey` kept its
   * previous value and every healthy watcher silently stopped being replicated. Converting the throw
   * to `undefined` would have been the wrong repair — an unknown embedded function is a genuine
   * fault, and a watcher dropped from replication without a word is worse than a loud failure. Both
   * halves are pinned here: the neighbours reach the deployment, and the broken watcher still says
   * so.
   */
  test("publishes every healthy watcher when one watcher's descriptor throws", async () => {
    const path = temporaryPath("scope-isolation");
    const inner = (await nativeModule().Store.open(path, undefined, undefined)) as StoreBinding;
    const published: Array<{ subscriptions: Array<{ fn: string }> }> = [];
    const binding = new Proxy(inner, {
      get(target, property, receiver) {
        if (property === "remoteScopeWrite") {
          return (json: string): Promise<void> => {
            published.push(JSON.parse(json) as (typeof published)[number]);
            return Promise.resolve();
          };
        }
        const value = Reflect.get(target, property, receiver) as unknown;
        if (typeof value !== "function") return value;
        return (...args: unknown[]) =>
          (value as (this: unknown, ...rest: unknown[]) => unknown).apply(target, args);
      },
    }) as StoreBinding;
    const store = new StoreAdapter(binding);
    try {
      await store.setup(storeSchema);
      const events: DiagnosticEvent[] = [];
      const runner = createRunner({ messages: modules }, store, storeSchema, {
        emit: (event) => events.push(event),
        hasEventListeners: () => true,
      });
      const missing = makeFunctionReference<"query", { channel: string }, unknown>(
        "messages:missing",
      );
      const stops = [
        runner.onUpdate(
          missing,
          { channel: "c0" },
          () => undefined,
          () => undefined,
          { remoteScope: () => true },
        ),
        runner.onUpdate(
          list,
          { channel: "c0" },
          () => undefined,
          () => undefined,
          { remoteScope: () => true },
        ),
      ];
      await drain(new Map());

      const scope = published.at(-1);
      expect(scope?.subscriptions.map((subscription) => subscription.fn)).toEqual([
        "messages:list",
      ]);
      expect(
        events.some(
          (event) =>
            event.type === "remote" &&
            event.status === "error" &&
            event.error?.includes("not a registered function: messages:missing") === true,
        ),
      ).toBe(true);

      for (const stop of stops) stop();
    } finally {
      await store.close();
      for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
    }
  });

  test("emits no remote diagnostic", async () => {
    const path = temporaryPath("scope-client");
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
      native: nativeModule(),
    });
    const events: DiagnosticEvent[] = [];
    const unsubscribe = readDevtoolsBridge(client).subscribe((event) => events.push(event));
    try {
      await client.open();
      const watch = client.watchQuery(list, { channel: "general" });
      const stop = watch.onUpdate(() => undefined);
      for (let turn = 0; turn < 3; turn += 1) {
        await client.mutation(send, { channel: "general", body: `b${turn}` });
        await tick();
      }
      stop();
      await tick();
      expect(events.filter((event) => event.type === "remote")).toEqual([]);
      expect(events.length).toBeGreaterThan(0);
    } finally {
      unsubscribe();
      await client.close();
      for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
    }
  });
});
