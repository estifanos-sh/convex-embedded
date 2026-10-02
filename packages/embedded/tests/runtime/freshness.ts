import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

/**
 * A watch's answers and its writer's mutations interleave as the runtime schedules them, but a
 * watch never answers with a value its own runtime's mutation, already resolved, has replaced:
 * an application that takes a read once its write resolved must never read the write undone.
 */

const schema = defineEmbeddedSchema({
  counters: localTable({ n: v.number(), note: v.number() }),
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
};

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
        expect(latest).toBe(resolved);
      } finally {
        runner.close();
      }
    } finally {
      await store.close();
    }
  }, settings(100));
}, 300_000);
