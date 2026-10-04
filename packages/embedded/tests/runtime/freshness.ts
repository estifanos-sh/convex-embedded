import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test, vi } from "vitest";

import { Leader, type RunnerState } from "../../src/browser/coordinator/leader";
import { BundleIdentity } from "../../src/browser/identity";
import type { WorkerRequest, WorkerResponse } from "../../src/browser/protocol";
import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import { functionName } from "../../src/runtime/service";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath, withRemote, workerPage } from "../testkit/runtime";

/**
 * A watch's answers and its writer's mutations interleave as the runtime schedules them, but a
 * watch never answers with a value its own runtime's mutation, already resolved, has replaced:
 * an application that takes a read once its write resolved must never read the write undone.
 */

const schema = defineEmbeddedSchema({
  counters: localTable({ n: v.number(), note: v.number() }),
  others: localTable({ n: v.number() }),
});
const local = defineLocal(schema);

const counters = {
  create: local.mutation({
    args: {},
    handler: async (ctx) => await ctx.db.insert("counters", { n: 0, note: 0 }),
  }),
  bump: local.mutation({
    args: { id: v.id("counters") },
    handler: async (ctx, { id }) => {
      const row = await ctx.db.get(id);
      if (row === null) throw new Error("missing");
      await ctx.db.patch(id, { n: row.n + 1 });
      return row.n + 1;
    },
  }),
  note: local.mutation({
    args: { id: v.id("counters"), note: v.number() },
    handler: async (ctx, { id, note }) => {
      await ctx.db.patch(id, { note });
    },
  }),
  get: local.query({
    args: { id: v.id("counters") },
    handler: async (ctx, { id }) => (await ctx.db.get(id))?.n ?? -1,
  }),
  /** Reads another table, then waits for the test to open its gate. */
  held: local.query({
    args: {},
    handler: async (ctx) => {
      const count = (await ctx.db.query("others").collect()).length;
      await gate.promise;
      return count;
    },
  }),
};

let gate = Promise.withResolvers<void>();

type Defer = "now" | "microtask" | "timeout";
const defers: Record<Defer, (run: () => void) => void> = {
  now: (run) => run(),
  microtask: (run) => queueMicrotask(run),
  timeout: (run) => setTimeout(run, 0),
};

type Step = "bump" | "note" | "query" | "turn" | "settle";

const turn = () => new Promise<void>((resolve) => setImmediate(resolve));

test("a watch never answers with a value a resolved mutation of its runtime replaced", async () => {
  await hegel.testAsync(async (tc) => {
    const defer = tc.draw(gs.sampledFrom<Defer>(["now", "microtask", "timeout"]));
    const store = await openNativeStore(nativeModule().Store, temporaryPath("freshness"));
    try {
      await store.setup(schema.runtime);
      const runner = new LocalRunner({}, store, schema.runtime, {
        deferNotify: defers[defer],
        localModules: { "local/counters": () => Promise.resolve(counters) },
      });
      await runner.local.ready;
      try {
        const id = (await runner.mutation(counters.create, {})) as string;
        let resolved = 0;
        let latest = -1;
        const answered: { value: number; resolved: number }[] = [];
        const unanswered: { value: number; resolved: number }[] = [];
        const stop = runner.watch(counters.get, { id }, (value) => {
          latest = value as number;
          answered.push({ value: latest, resolved });
        });
        const writes: Promise<unknown>[] = [];
        const steps = tc.draw(
          gs.arrays(gs.sampledFrom<Step>(["bump", "bump", "note", "query", "turn", "settle"]), {
            maxSize: 40,
          }),
        );
        for (const step of steps) {
          switch (step) {
            case "bump":
              writes.push(
                runner.mutation(counters.bump, { id }).then((n) => {
                  resolved = Math.max(resolved, n as number);
                  // The watch the write changed has already answered at or after it.
                  if (latest >= 0 && latest < (n as number))
                    unanswered.push({ value: latest, resolved: n as number });
                }),
              );
              break;
            case "note":
              writes.push(runner.mutation(counters.note, { id, note: writes.length }));
              break;
            case "query":
              writes.push(runner.query(counters.get, { id }));
              break;
            case "turn":
              await turn();
              break;
            case "settle":
              await Promise.all(writes);
              break;
          }
        }
        await Promise.all(writes);
        for (let index = 0; index < 100 && latest !== resolved; index += 1) await turn();
        stop();
        expect(answered.filter(({ value, resolved }) => value < resolved)).toEqual([]);
        expect(unanswered).toEqual([]);
        expect(latest).toBe(resolved);
      } finally {
        runner.close();
      }
    } finally {
      await store.close();
    }
  }, settings(100));
}, 300_000);

/**
 * A page behind the worker: the leader answers its mutations and shares its watches across the
 * worker hop, each frame in the order the leader posts it. Once a mutation's result reaches the
 * page, no watch answer the page receives after it may be older than that write.
 */
test("across the worker hop, a page never receives a watch answer a resolved mutation replaced", async () => {
  // Every delay the leader and the runtime take is a timer the property fires, in an order it
  // draws: no draw depends on the wall clock or the machine's load.
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    await hegel.testAsync(async (tc) => {
      const defer = tc.draw(gs.sampledFrom<Defer>(["now", "microtask", "timeout"]));
      const store = await openNativeStore(nativeModule().Store, temporaryPath("freshness-hop"));
      try {
        await store.setup(schema.runtime);
        const runner = new LocalRunner({}, store, schema.runtime, {
          deferNotify: defers[defer],
          localModules: { "local/counters": () => Promise.resolve(counters) },
        });
        await runner.local.ready;
        const leader = new Leader(
          withRemote({
            page: workerPage(),
            runner: {
              local: { configured: true },
              watch: (...args) => runner.watch(...args),
              mutation: (...args) => runner.mutation(...args),
              fresh: () => runner.fresh(),
            },
            store: { close: async () => undefined },
          }),
          { fence: "1", leaderId: "owner" },
          { identity: new BundleIdentity("modules", "schema").runtime("hop"), storagePath: "hop" },
          () => undefined,
        );
        try {
          const id = (await runner.mutation(counters.create, {})) as string;
          // The page: every frame in post order, the latest answer, and the newest write resolved.
          let resolved = 0;
          let latest = -1;
          const stale: { value: number; resolved: number }[] = [];
          const unanswered: { value: number; resolved: number }[] = [];
          const results = new Map<number, (value: unknown) => void>();
          const page: RunnerState = {
            activeMutations: 0,
            id: "page",
            observed: false,
            remoteConfigured: false,
            watches: new Map(),
            post: (response: WorkerResponse) => {
              if (response.op === "watch.value") {
                latest = response.value as number;
                if (latest < resolved) stale.push({ value: latest, resolved });
              }
              if (response.op === "result") {
                const n = response.result;
                // A write's result reaches the page only after every watch it changed answered.
                if (typeof n === "number" && latest >= 0 && latest < n)
                  unanswered.push({ value: latest, resolved: n });
                results.get(response.id)?.(response.result);
              }
            },
          };
          leader.attach(page);
          let request = 0;
          const call = (op: Omit<Extract<WorkerRequest, { op: "call" }>, "id" | "runnerId">) => {
            const at = (request += 1);
            const answered = new Promise<unknown>((resolve) => results.set(at, resolve));
            void leader.handle(page, { ...op, id: at, runnerId: page.id });
            return answered;
          };
          await leader.handle(page, {
            args: { id },
            id: (request += 1),
            name: functionName(counters.get),
            op: "watch.open",
            runnerId: page.id,
            watchId: 1,
          });
          const writes: Promise<unknown>[] = [];
          let mutation = 0;
          const steps = tc.draw(
            gs.arrays(
              gs.sampledFrom<Hop>(["bump", "bump", "note", "query", "tick", "turn", "settle"]),
              { maxSize: 40 },
            ),
          );
          for (const step of steps) {
            switch (step) {
              case "bump":
                writes.push(
                  call({
                    op: "call",
                    path: "mutation",
                    args: [
                      functionName(counters.bump),
                      { id },
                      { mutationId: `m${(mutation += 1)}` },
                    ],
                  }).then((n) => {
                    resolved = Math.max(resolved, n as number);
                  }),
                );
                break;
              case "note":
                writes.push(
                  call({
                    op: "call",
                    path: "mutation",
                    args: [
                      functionName(counters.note),
                      { id, note: writes.length },
                      { mutationId: `m${(mutation += 1)}` },
                    ],
                  }),
                );
                break;
              case "query":
                writes.push(
                  call({ op: "call", path: "query", args: [functionName(counters.get), { id }] }),
                );
                break;
              case "tick":
                vi.advanceTimersToNextTimer();
                break;
              case "turn":
                await turn();
                break;
              case "settle":
                await drained(Promise.all(writes));
                break;
            }
          }
          await drained(Promise.all(writes));
          // The runtime is quiet once every answer read before its last commit is delivered and no
          // timer of the leader's is left to post one.
          for (let guard = 0; guard < 10_000; guard += 1) {
            await drained(runner.fresh());
            if (vi.getTimerCount() === 0) break;
            vi.runOnlyPendingTimers();
          }
          expect(stale).toEqual([]);
          expect(unanswered).toEqual([]);
          expect(latest).toBe(resolved);
        } finally {
          await leader.close();
          runner.close();
        }
      } finally {
        await store.close();
      }
    }, settings(100));
  } finally {
    vi.useRealTimers();
  }
}, 300_000);

type Hop = Step | "tick";

/** Settles `pending`, firing each timer it waits behind; the store's own work runs between. */
async function drained<T>(pending: Promise<T>): Promise<T> {
  let done = false;
  const settled = pending.finally(() => {
    done = true;
  });
  while (!done) {
    vi.runOnlyPendingTimers();
    await turn();
  }
  return await settled;
}

/**
 * A write waits only for the watches it changed: a watch whose run is still in flight over rows
 * the write never touched answers current through the write, so `fresh` never waits on it, and a
 * page switching to a new watch is never starved by one still running.
 */
test("a write's freshness never waits on a watch the write did not change", async () => {
  gate = Promise.withResolvers<void>();
  const store = await openNativeStore(nativeModule().Store, temporaryPath("freshness-held"));
  try {
    await store.setup(schema.runtime);
    const runner = new LocalRunner({}, store, schema.runtime, {
      localModules: { "local/counters": () => Promise.resolve(counters) },
    });
    await runner.local.ready;
    try {
      const answers: { value: unknown; seq: number | undefined }[] = [];
      const stop = runner.watch(counters.held, {}, (value, info) => {
        answers.push({ value, seq: info?.at?.seq });
      });
      const id = (await runner.mutation(counters.create, {})) as string;
      await runner.mutation(counters.bump, { id });
      let fresh: number | undefined;
      void runner.fresh().then((at) => {
        fresh = at.seq;
      });
      // A hang guard only: the property is that `fresh` resolves while the gate stays shut.
      for (let guard = 0; guard < 1_000 && fresh === undefined; guard += 1) await turn();
      expect(fresh).toBeDefined();
      gate.resolve();
      for (let guard = 0; guard < 1_000 && answers.length === 0; guard += 1) await turn();
      expect(answers).toEqual([{ value: 0, seq: fresh }]);
      stop();
    } finally {
      runner.close();
    }
  } finally {
    await store.close();
  }
}, 60_000);
