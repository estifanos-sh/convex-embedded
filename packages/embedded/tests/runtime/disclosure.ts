import { defineSchema, defineTable, type DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { LocalRunner } from "../../src/runtime/runner";
import { e } from "../../src/schema/values";
import type { ReadSpec } from "../../src/storage/types";
import { defineFunctions } from "../testkit/functions";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { embedded } from "../testkit/schema";

const schema = defineSchema({
  docs: defineTable({ owner: v.string(), title: e.text(), body: e.text() }),
});
const { mutation, query } =
  defineFunctions<DataModelFromSchemaDefinition<typeof schema>>().replicated;
const docs = {
  seed: mutation({
    args: { count: v.number(), body: v.string() },
    handler: async (ctx, args) => {
      for (let index = 0; index < args.count; index++)
        await ctx.db.insert("docs", { owner: "o", title: `T${index}`, body: args.body });
    },
  }),
  owners: query({
    args: {},
    handler: async (ctx) => (await ctx.db.query("docs").take(16)).map((doc) => doc.owner),
  }),
  titles: query({
    args: {},
    handler: async (ctx) => (await ctx.db.query("docs").take(16)).map((doc) => doc.title),
  }),
  whole: query({ args: {}, handler: async (ctx) => await ctx.db.query("docs").first() }),
};

/**
 * A device whose rows each hold a body of `scalars`, counting what its store builds for a page:
 * the collaborative fields each page read asks for, and the scalars the rows it answers carry.
 */
async function device(name: string, scalars: number) {
  const store = await openNativeStore(nativeModule().Store, temporaryPath(name));
  const storeSchema = embedded(schema).analysis.storeSchema;
  await store.setup(storeSchema);
  const runner = new LocalRunner({ docs }, store, storeSchema);
  await runner.mutation("docs:seed", { count: 16, body: "b".repeat(scalars) });
  const work = { fields: [] as string[], scalars: 0 };
  const read = store.doc.page.read;
  store.doc.page.read = async (spec: ReadSpec) => {
    const page = await read(spec);
    work.fields.push(...(spec.merge ?? ["title", "body"]));
    for (const doc of page.docs) {
      for (const field of ["title", "body"]) {
        const value = doc[field];
        if (typeof value === "string") work.scalars += value.length;
      }
    }
    return page;
  };
  return { runner, store, work };
}

test("a device query that never reads a collaborative field builds none", async () => {
  const { runner, store, work } = await device("disclosure-none.db", 8);
  expect(await runner.query("docs:owners", {})).toHaveLength(16);
  expect(work).toEqual({ fields: [], scalars: 0 });
  await store.close();
});

test("a device query that reads the title builds the title alone", async () => {
  const { runner, store, work } = await device("disclosure-title.db", 8);
  const titles = await runner.query("docs:titles", {});
  expect(titles).toEqual(Array.from({ length: 16 }, (_unused, index) => `T${index}`));
  expect(new Set(work.fields)).toEqual(new Set(["title"]));
  await store.close();
});

test("a device query that returns a whole row builds every field it carries", async () => {
  const { runner, store } = await device("disclosure-whole.db", 3);
  expect(await runner.query("docs:whole", {})).toMatchObject({ title: "T0", body: "bbb" });
  await store.close();
});

test("a device list page's work does not grow with the bodies it never reads", async () => {
  const small = await device("disclosure-small.db", 64);
  const large = await device("disclosure-large.db", 640);
  expect(await large.runner.query("docs:titles", {})).toEqual(
    await small.runner.query("docs:titles", {}),
  );
  expect(large.work).toEqual(small.work);
  await small.store.close();
  await large.store.close();
});
