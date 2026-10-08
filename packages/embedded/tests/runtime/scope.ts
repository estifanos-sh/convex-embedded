import { messages as messageFunctions } from "../testkit/messages";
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

import type { Span } from "../../src/runtime/trace";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { defineFunctions } from "../testkit/functions";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import { localIdForIndex } from "../testkit/id";
import { nativeModule, openBinding } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { Scaling } from "../testkit/scaling";
import { Folded, type HeldScope } from "../testkit/scope";
import type { RemoteScope } from "../../src/storage/types";

const schema = defineEmbeddedSchema({
  messages: replicatedTable({
    channel: v.string(),
    body: v.string(),
  }).index("by_channel", ["channel"]),
});
type DataModel = DataModelFromSchemaDefinition<typeof schema>;
const runtimeSchema = schema.runtime;
const { query } = defineFunctions<DataModel>().replicated;

const modules = {
  send: messageFunctions.send,
  list: messageFunctions.list,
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

/**
 * The binding with every call tallied by `receiver.method`; a receiver the binding hands out is
 * counted through, so `identity.read` names the identity receiver's read.
 */
function counted<T extends object>(target: T, calls: Map<string, number>, prefix = ""): T {
  return new Proxy(target, {
    get(target, property, receiver) {
      const value = Reflect.get(target, property, receiver) as unknown;
      if (typeof value !== "function" || typeof property !== "string") return value;
      return (...args: unknown[]) => {
        const name = `${prefix}${property}`;
        calls.set(name, (calls.get(name) ?? 0) + 1);
        const result = (value as (this: unknown, ...rest: unknown[]) => unknown).apply(
          target,
          args,
        );
        return prefix === "" && typeof result === "object" && result !== null && !("then" in result)
          ? counted(result, calls, `${name}.`)
          : result;
      };
    },
  });
}

async function openCountedStore(
  path: string,
): Promise<{ store: Store; calls: Map<string, number> }> {
  const inner = await openBinding(nativeModule().Store, path);
  const calls = new Map<string, number>();
  return { store: new Store(new NativeStore(counted(inner, calls))), calls };
}

function runnerWithEvents(store: Store) {
  const events: Span[] = [];
  const runner = new LocalRunner({ messages: modules }, store, runtimeSchema, {});
  runner.trace.subscribe((span) => events.push(span));
  return { events, runner };
}

interface TurnCost {
  identityRead: number;
  idRead: number;
  total: number;
  remoteEvents: number;
  close: number;
}

async function turnCost(
  watcherCount: number,
  options: { hosted?: boolean; mapped?: boolean } = {},
): Promise<TurnCost> {
  const path = temporaryPath("scope");
  const { store, calls } = await openCountedStore(path);
  try {
    await store.setup(runtimeSchema);
    if (options.mapped === true) {
      for (let index = 0; index < watcherCount; index += 1) {
        await store.id.write({
          table: "messages",
          localId: localIdForIndex("messages", index),
          mapping: "mapped",
          convexId: `hosted${index}`,
          createdTime: 1,
          updatedTime: 1,
        });
      }
    }
    const { events, runner } = runnerWithEvents(store);
    const stops = Array.from({ length: watcherCount }, (_unused, index) =>
      options.hosted === true
        ? runner.watch(
            countFor,
            { channel: "c0", id: localIdForIndex("messages", index) },
            () => undefined,
            () => undefined,
            { remoteScope: () => true },
          )
        : runner.watch(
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
      await runner.mutation(send, { channel: "c0", body: `b${turn}` });
      await drain(calls);
    }
    const total = (map: Map<string, number>) =>
      [...map.values()].reduce((sum, count) => sum + count, 0);
    const turned = {
      identityRead: (calls.get("identity.read") ?? 0) / turns,
      idRead: (calls.get("id.read") ?? 0) / turns,
      total: total(calls) / turns,
      remoteEvents: events.filter((event) => event.name.startsWith("remote.")).length / turns,
    };
    calls.clear();
    for (const stop of stops) stop();
    await drain(calls);
    return { ...turned, close: total(calls) };
  } finally {
    await store.close();
    for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
  }
}

describe("local-only watch scope", () => {
  test("a turn costs the watches it touches, and closing costs each watch once, as it scales", async () => {
    // A send to one channel reruns the one watch reading it, whatever else is open; closing costs
    // each watch once.
    await new Scaling([Scaling.linear("watchers", 4, 8)], { steady: ["total"] }).run(
      3,
      async (shape) => {
        const { identityRead, total, close } = await turnCost(shape["watchers"] ?? 0);
        // A local-only runtime has no server subscription to describe, so it forms no cache key
        // and therefore reads no identity partition at all.
        expect(identityRead).toBe(0);
        return { total, close };
      },
    );
  }, 120_000);

  test("a local turn re-describes no watcher whose subscription it cannot change", async () => {
    // Each descriptor resolves its `v.id` argument through the id map, so id reads count the
    // descriptors formed. A local commit changes no id mapping and no identity, so a turn that
    // reruns watchers must not re-describe the ones it left unchanged: the cost of a keystroke
    // cannot grow with how many hosted queries are open.
    await new Scaling([Scaling.constant("watchers", 4, 8)], { slack: { idRead: 1 } }).run(
      3,
      async (shape) => {
        const { idRead } = await turnCost(shape["watchers"] ?? 0, { hosted: true, mapped: true });
        expect(idRead).toBeLessThanOrEqual(1);
        return { idRead };
      },
    );
  }, 120_000);

  /**
   * A page a scroll opens adds one hosted subscription: the scope write it costs carries that one,
   * whatever the device already holds, and the actor hears every subscription held in all.
   */
  test("a watch that holds one more subscription writes only it, whatever is held, as it scales", async () => {
    await new Scaling([Scaling.constant("held", 2, 6)], { slack: { bytes: 16 } }).run(
      3,
      async (shape) => {
        const held = shape["held"] ?? 0;
        const path = temporaryPath("scope-hold");
        const inner = await openBinding(nativeModule().Store, path);
        const written: string[] = [];
        const remote = inner.remote();
        Object.defineProperty(remote, "scopeWrite", {
          configurable: true,
          value: (json: string): Promise<void> => {
            written.push(json);
            return Promise.resolve();
          },
          writable: true,
        });
        Object.defineProperty(inner, "remote", {
          configurable: true,
          value: () => remote,
          writable: true,
        });
        const store = new Store(new NativeStore(inner));
        try {
          await store.setup(runtimeSchema);
          for (let index = 0; index <= held; index += 1) {
            await store.id.write({
              table: "messages",
              localId: localIdForIndex("messages", index),
              mapping: "mapped",
              convexId: `hosted${index}`,
              createdTime: 1,
              updatedTime: 1,
            });
          }
          const { runner } = runnerWithEvents(store);
          const watch = (index: number) =>
            runner.watch(
              countFor,
              { channel: "c0", id: localIdForIndex("messages", index) },
              () => undefined,
              () => undefined,
              { remoteScope: () => true },
            );
          const stops = Array.from({ length: held }, (_, index) => watch(index));
          await drain(new Map());
          const before = written.length;
          stops.push(watch(held));
          await drain(new Map());
          const folded = new Folded();
          let scope: HeldScope = { subscriptions: [] };
          for (const json of written) scope = folded.take(JSON.parse(json) as RemoteScope);
          expect(scope.subscriptions).toHaveLength(held + 1);
          for (const stop of stops) stop();
          const added = written.slice(before);
          return {
            writes: added.length,
            bytes: added.reduce((sum, json) => sum + json.length, 0),
          };
        } finally {
          await store.close();
          for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
        }
      },
    );
  }, 120_000);

  test("publishes a subscription once its id is mapped, whichever change follows", async () => {
    const path = temporaryPath("scope-mapping");
    const inner = await openBinding(nativeModule().Store, path);
    const published: HeldScope[] = [];
    const folded = new Folded();
    const remote = inner.remote();
    Object.defineProperty(remote, "scopeWrite", {
      configurable: true,
      value: (json: string): Promise<void> => {
        published.push(folded.take(JSON.parse(json) as RemoteScope));
        return Promise.resolve();
      },
      writable: true,
    });
    Object.defineProperty(inner, "remote", {
      configurable: true,
      value: () => remote,
      writable: true,
    });
    const store = new Store(new NativeStore(inner));
    const ids = () =>
      published.at(-1)?.subscriptions.map((entry) => (entry.args as { id: string }).id) ?? [];
    const map = (convexId: string) =>
      store.id.write({
        table: "messages",
        localId: localIdForIndex("messages", 0),
        mapping: "mapped",
        convexId,
        createdTime: 1,
        updatedTime: 1,
      });
    try {
      await store.setup(runtimeSchema);
      const { runner } = runnerWithEvents(store);
      const stop = runner.watch(
        countFor,
        { channel: "c0", id: localIdForIndex("messages", 0) },
        () => undefined,
        () => undefined,
        { remoteScope: () => true },
      );
      const calls = new Map<string, number>();
      await drain(calls);
      expect(ids()).toEqual([]);

      // A push acknowledgement maps the id without any change reaching the watchers; the next
      // local turn must still carry the subscription to the deployment.
      await map("hosted0");
      await runner.mutation(send, { channel: "c0", body: "after-ack" });
      for (let attempt = 0; attempt < 50 && ids().length === 0; attempt += 1) await tick();
      expect(ids()).toEqual(["hosted0"]);

      // A remote change may remap an id already published; the scope follows it.
      await map("hosted1");
      runner.invalidate(["messages"], "remote");
      for (let attempt = 0; attempt < 50 && ids()[0] !== "hosted1"; attempt += 1) await tick();
      expect(ids()).toEqual(["hosted1"]);
      stop();
    } finally {
      await store.close();
      for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
    }
  });

  test("replays the same scope after an actor start while a publish is in flight", async () => {
    const path = temporaryPath("scope-replay");
    const inner = await openBinding(nativeModule().Store, path);
    const published: string[] = [];
    let releaseFirst: (() => void) | undefined;
    const remote = inner.remote();
    Object.defineProperty(remote, "scopeWrite", {
      configurable: true,
      value: (json: string): Promise<void> => {
        published.push(json);
        if (published.length !== 1) return Promise.resolve();
        return new Promise<void>((resolve) => {
          releaseFirst = resolve;
        });
      },
      writable: true,
    });
    Object.defineProperty(inner, "remote", {
      configurable: true,
      value: () => remote,
      writable: true,
    });
    const store = new Store(new NativeStore(inner));
    try {
      await store.setup(runtimeSchema);
      const { runner } = runnerWithEvents(store);
      const stop = runner.watch(
        list,
        { channel: "c0" },
        () => undefined,
        () => undefined,
        { remoteScope: () => true },
      );
      for (let attempt = 0; attempt < 50 && published.length === 0; attempt += 1) await tick();
      expect(published).toHaveLength(1);
      const replay = runner.remote.scope.write();
      releaseFirst?.();
      await replay;
      expect(published).toEqual([published[0], published[0]]);

      await runner.remote.scope.write();
      expect(published).toEqual([published[0], published[0], published[0]]);
      stop();
    } finally {
      releaseFirst?.();
      await store.close();
      for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
    }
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
    const inner = await openBinding(nativeModule().Store, path);
    const published: HeldScope[] = [];
    const folded = new Folded();
    const remote = inner.remote();
    Object.defineProperty(remote, "scopeWrite", {
      configurable: true,
      value: (json: string): Promise<void> => {
        published.push(folded.take(JSON.parse(json) as RemoteScope));
        return Promise.resolve();
      },
      writable: true,
    });
    Object.defineProperty(inner, "remote", {
      configurable: true,
      value: () => remote,
      writable: true,
    });
    const store = new Store(new NativeStore(inner));
    try {
      await store.setup(runtimeSchema);
      const { events, runner } = runnerWithEvents(store);
      const missing = makeFunctionReference<"query", { channel: string }, unknown>(
        "messages:missing",
      );
      const stops = [
        runner.watch(
          missing,
          { channel: "c0" },
          () => undefined,
          () => undefined,
          { remoteScope: () => true },
        ),
        runner.watch(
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
            event.name === "remote.scope" &&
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
    });
    const events: Span[] = [];
    const unsubscribe = client.trace.subscribe((span) => events.push(span));
    try {
      await client.open();
      const watch = client.watch(list, { channel: "general" });
      const stop = watch.onUpdate(() => undefined);
      for (let turn = 0; turn < 3; turn += 1) {
        await client.mutation(send, { channel: "general", body: `b${turn}` });
        await tick();
      }
      stop();
      await tick();
      expect(events.filter((event) => event.name.startsWith("remote."))).toEqual([]);
      expect(events.length).toBeGreaterThan(0);
    } finally {
      unsubscribe();
      await client.close();
      for (const suffix of ["", "-wal", "-shm"]) rmSync(`${path}${suffix}`, { force: true });
    }
  });
});
