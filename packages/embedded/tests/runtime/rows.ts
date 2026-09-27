import { type DataModelFromSchemaDefinition, defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { LocalRunner } from "../../src/runtime/runner";
import type { Span } from "../../src/runtime/trace";
import { defineFunctions } from "../testkit/functions";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { embedded } from "../testkit/schema";
import { text } from "../testkit/value";

const schema = defineSchema({
  notes: defineTable({
    title: v.string(),
    draft: v.string().optional(),
    count: v.int64().optional(),
  }).index("by_title", ["title"]),
});
const { mutation, query } =
  defineFunctions<DataModelFromSchemaDefinition<typeof schema>>().replicated;
const notes = {
  add: mutation({
    args: { title: v.string(), draft: v.string().optional() },
    handler: (ctx, args) => ctx.db.insert("notes", args),
  }),
  get: query({
    args: { id: v.id("notes") },
    handler: (ctx, args) => ctx.db.get(args.id),
  }),
};

async function runner() {
  const storeSchema = embedded(schema).runtime;
  const store = await openNativeStore(nativeModule().Store, temporaryPath("rows"));
  await store.setup(storeSchema);
  const r = new LocalRunner({ notes }, store, storeSchema);
  const spans: Span[] = [];
  r.trace.subscribe((span) => {
    if (span.end !== undefined) spans.push(span);
  });
  return { r, spans, store };
}

describe("the devtools rows port", () => {
  test("pages an app table and every system table, and names the app tables", async () => {
    const { r, store } = await runner();
    const id = text(await r.mutation("notes:add", { title: "one" }));

    expect((await r.schema.read()).map((table) => [table.name, table.indexes[0]?.fields])).toEqual([
      ["notes", ["title", "_creationTime"]],
    ]);
    expect(await r.rows.read("notes", null)).toMatchObject({
      cursor: null,
      rows: [{ _id: id, title: "one" }],
    });
    for (const table of ["_storage", "_pending_uploads", "_id_mappings", "_scheduled_jobs"]) {
      expect((await r.rows.read(table, null)).cursor).toBeNull();
    }
    expect((await r.rows.read("_id_mappings", null)).rows).toMatchObject([
      { table: "notes", localId: id },
    ]);
    await expect(r.rows.read("nope", null)).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
    );
    await store.close();
  });

  test("a saved document replaces the stored one: a dropped field is gone, not merged back", async () => {
    const { r, spans, store } = await runner();
    const id = text(await r.mutation("notes:add", { title: "one", draft: "keep?" }));

    await r.rows.write("notes", id, { title: "two", count: 3n });
    expect(await r.query("notes:get", { id })).toEqual({
      _id: id,
      _creationTime: expect.any(Number),
      count: 3n,
      title: "two",
    });
    expect(spans.find((span) => span.name === "store.commit")?.attributes).toMatchObject({
      source: "local",
      tables: ["notes"],
    });
    await expect(r.rows.write("notes", id, { title: "x", _id: "notes|other" })).rejects.toThrow(
      "does not match the document id",
    );
    await expect(r.rows.write("_storage", "notes|x", {})).rejects.toThrow(
      "may only write app table rows",
    );
    await store.close();
  });

  test("erases a row once and tolerates a row already gone", async () => {
    const { r, store } = await runner();
    const id = text(await r.mutation("notes:add", { title: "one" }));

    await r.rows.delete("notes", id);
    await r.rows.delete("notes", id);
    expect(await r.query("notes:get", { id })).toBeNull();
    expect((await r.rows.read("notes", null)).rows).toEqual([]);
    await store.close();
  });
});
