import { v } from "convex/values";
import { beforeEach, describe, expect, test } from "vitest";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { Host } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { Job, jobComponent } from "../testkit/job";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";

const schema = defineEmbeddedSchema({
  counters: replicatedTable({ owner: v.string(), value: e.count(), members: e.set(v.string()) }),
});

const row = { _id: "counters:1", _creationTime: 1, owner: "o", value: 0, members: [] };
const counter = branded("counters", row._id);

describe("ctx.db.patch of a collaborative field from application server code", () => {
  const embedded = defineEmbedded({ component: jobComponent, schema });
  // A fresh deployment per test: the hosted writer's counter is the field's, so a sibling's edits
  // would move every counter this file asserts on.
  let hosted: Host;
  beforeEach(() => {
    hosted = new Host();
  });
  const run = (registered: unknown, args: unknown, job?: (ctx: Job) => void) =>
    hosted.convex.run(async (ctx) => {
      const context = new Job(ctx, [row]);
      job?.(context);
      return await fn.invoke(registered, context.context, args);
    });

  test("an internal job patches a count as the field's hosted writer, each run reading the last", async () => {
    await hegel.testAsync(async (tc) => {
      const deltas = tc.draw(
        gs.arrays(gs.integers({ minValue: -5, maxValue: 5 }), { minSize: 1, maxSize: 4 }),
      );
      const host = new Host();
      const tally = embedded.replicated.internalMutation({
        args: { delta: v.number() },
        handler: async (ctx, args) => {
          const read = await ctx.db.get(counter);
          if (read === null) throw new Error("missing");
          await ctx.db.patch(counter, { value: read.value + args.delta });
          return read.value;
        },
      });
      let expected = 0;
      for (const delta of deltas) {
        const read = await host.convex.run(async (ctx) =>
          fn.invoke(tally, new Job(ctx, [row]).context, { delta }),
        );
        expect(read).toBe(expected);
        expected += delta;
      }
      const settled = await host.convex.run(async (ctx) =>
        fn.invoke(tally, new Job(ctx, [row]).context, { delta: 0 }),
      );
      expect(settled).toBe(expected);
    }, settings(10));
  });

  test("a job's edit dirties the pages that hold its row, by id alone", async () => {
    const tally = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) => {
        await ctx.db.patch(counter, { value: 1 });
        return null;
      },
    });
    let changed: unknown[] = [];
    await run(tally, {}, (job) => {
      changed = job.changed;
    });
    expect(changed).toEqual([{ rows: [{ table: "counters", id: row._id, keys: [] }] }]);
  });

  test("a job patching a missing row is refused before the component", async () => {
    const tally = embedded.replicated.internalMutation({
      args: { id: v.string() },
      handler: async (ctx, args) => {
        await ctx.db.patch(branded("counters", args.id), { value: 1 });
        return null;
      },
    });
    await expect(run(tally, { id: "counters:404" })).rejects.toBeDefined();
  });
});
