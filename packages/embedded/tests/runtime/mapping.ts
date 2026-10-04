import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable, type DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { LocalRunner } from "../../src/runtime/runner";
import { defineFunctions } from "../testkit/functions";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { embedded } from "../testkit/schema";

/**
 * A device's delete of a row keeps the hosted id the row is mapped to, whenever its insert's
 * settlement maps it. The mutation reads the row's mapping when it deletes it and commits later;
 * a settlement that maps the row in between must not be erased by the delete's commit, or a later
 * replay naming the row finds no hosted id, settles rejected as a row no replay inserted, and the
 * deployment's copy of the row reaches the device with no mapping to land under.
 */
const schema = defineSchema({ blocks: defineTable({ text: v.string() }) });
const storeSchema = embedded(schema).analysis.storeSchema;

test("a delete keeps the hosted id its row's settlement maps it to, before or while it runs", async () => {
  await hegel.testAsync(async (tc) => {
    const rows = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    const during = tc.draw(gs.booleans());
    let opened: () => void = () => undefined;
    let gate = Promise.resolve();
    const { mutation } = defineFunctions<DataModelFromSchemaDefinition<typeof schema>>().replicated;
    const blocks = {
      add: mutation({
        args: { text: v.string() },
        handler: async (ctx, { text }) => await ctx.db.insert("blocks", { text }),
      }),
      remove: mutation({
        args: { ids: v.array(v.id("blocks")) },
        handler: async (ctx, { ids }) => {
          for (const id of ids) await ctx.db.delete(id);
          opened();
          await gate;
        },
      }),
    };
    const store = await openNativeStore(nativeModule().Store, temporaryPath("mapping"));
    try {
      await store.setup(storeSchema);
      const runner = new LocalRunner({ blocks }, store, storeSchema);
      const ids: string[] = [];
      for (let row = 0; row < rows; row += 1)
        ids.push(String(await runner.mutation("blocks:add", { text: `b${row}` })));
      const settle = async (): Promise<void> => {
        await store.commit(
          {
            docWrites: [],
            deletes: [],
            idMappings: ids.map((localId, row) => ({
              table: "blocks",
              localId,
              convexId: `hosted${row}`,
              mapping: "mapped" as const,
              createdTime: 1,
              updatedTime: 1,
            })),
          },
          { changes: "include", source: "remote" },
        );
      };
      if (!during) await settle();
      let release: () => void = () => undefined;
      gate = new Promise((resolve) => (release = resolve));
      const running = new Promise<void>((resolve) => (opened = resolve));
      const removed = runner.mutation("blocks:remove", { ids });
      await running;
      if (during) await settle();
      release();
      await removed;
      for (const [row, localId] of ids.entries())
        expect(await store.id.read("blocks", localId), `during=${String(during)}`).toMatchObject({
          mapping: "deleted",
          convexId: `hosted${row}`,
        });
      runner.close();
    } finally {
      await store.close();
    }
  }, settings(20));
}, 300_000);
