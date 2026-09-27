import { defineSchema, defineTable, type DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { fieldMeta } from "../../src/schema/meta";
import type { DocFieldCapability } from "../../src/schema/document";
import type { EmbeddedMutationCtx } from "../../src/server/replicated";
import { e } from "../../src/schema/values";

const capability = () => e.doc(v.object({ title: v.string().optional() }), { storage: "paged" });

const insertSchema = defineSchema({
  docs: defineTable({
    body: capability(),
    profile: v.object({ body: capability(), title: v.string() }),
  }),
});

type InsertDataModel = DataModelFromSchemaDefinition<typeof insertSchema>;

function insertContract(ctx: EmbeddedMutationCtx<InsertDataModel>): void {
  void ctx.db.insert("docs", { profile: { title: "nested" } });
  void ctx.db.insert("docs", {
    // @ts-expect-error Generated capabilities are not accepted on insert.
    body: { field: "body", kind: "docField", rowId: "forged", table: "docs" },
    profile: { title: "nested" },
  });
  void ctx.db.insert("docs", {
    profile: {
      // @ts-expect-error Nested generated capabilities are not accepted on insert.
      body: { field: "profile.body", kind: "docField", rowId: "forged", table: "docs" },
      title: "nested",
    },
  });
  // @ts-expect-error Ordinary required fields remain required after recursive projection.
  void ctx.db.insert("docs", { profile: {} });
}

void insertContract;

function optionalPagedContract(): void {
  // @ts-expect-error A generated paged address is required on every stored row.
  capability().asOptional();
}

void optionalPagedContract;

function capabilityContract(value: DocFieldCapability): void {
  // @ts-expect-error Capabilities do not admit arbitrary public properties.
  void value.foo;
}

void capabilityContract;

function json(value: unknown) {
  return (value as { json: unknown }).json;
}

describe("embedded values", () => {
  test("named merge validators remain normal Convex validators", () => {
    expect(json(e.text())).toEqual(json(v.string()));
    expect(json(e.count())).toEqual(json(v.number()));
    expect(json(e.doc(v.object({ blocks: v.array(v.any()) })))).toEqual(
      json(v.object({ blocks: v.array(v.any()) })),
    );
    expect(json(e.set(v.string()))).toEqual(json(v.array(v.string())));
    expect(json(e.remote(v.string()))).toEqual(json(v.string()));
    expect(json(e.local(v.boolean()))).toEqual(json(v.boolean()));
  });

  test("named validators carry private runtime metadata", () => {
    const body = e.text();
    const votes = e.count();
    const document = e.doc(v.object({ blocks: v.array(v.any()) }));
    const tags = e.set(v.string());

    expect(fieldMeta.decode(body)).toEqual({
      merge: { kind: "text" },
      placement: "replicated",
    });
    expect(fieldMeta.decode(votes)).toEqual({
      merge: { kind: "count" },
      placement: "replicated",
    });
    expect(fieldMeta.decode(document)).toEqual({
      merge: {
        kind: "doc",
        projection: {
          type: "object",
          value: {
            blocks: { fieldType: { type: "array", value: { type: "any" } }, optional: false },
          },
        },
      },
      placement: "replicated",
    });
    expect(fieldMeta.decode(tags)).toEqual({
      merge: { kind: "set", member: { type: "string" } },
      placement: "replicated",
    });
    expect(fieldMeta.decode(e.remote(v.string()))).toEqual({ placement: "remote" });
    expect(fieldMeta.decode(e.local(v.boolean()))).toEqual({ placement: "local" });
    expect(fieldMeta.decode(v.string())).toBeUndefined();
  });

  test("paged documents expose a capability while retaining their field projection", () => {
    const document = e.doc(v.object({ body: v.string().optional() }), {
      storage: "paged",
    });

    expect(json(document)).toEqual(
      json(
        v.object({
          field: v.string(),
          kind: v.literal("docField"),
          rowId: v.string(),
          table: v.string(),
        }),
      ),
    );
    expect(fieldMeta.decode(document)).toEqual({
      merge: {
        paged: true,
        kind: "doc",
        projection: {
          type: "object",
          value: {
            body: { fieldType: { type: "string" }, optional: true },
          },
        },
      },
      placement: "replicated",
    });
  });

  test("paged document fields cannot be optional", () => {
    expect(() => v.optional(capability())).toThrow(
      expect.objectContaining({ code: "EMBEDDED_DEFINITION" }),
    );
  });

  test("annotations cannot be combined", () => {
    expect(() => e.local(e.text())).toThrow(
      expect.objectContaining({ code: "EMBEDDED_DEFINITION" }),
    );
    expect(() => e.remote(e.set(v.string()))).toThrow(
      expect.objectContaining({ code: "EMBEDDED_DEFINITION" }),
    );
  });
});
