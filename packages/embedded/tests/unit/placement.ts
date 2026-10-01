import { defineTable } from "convex/server";
import type { GenericValidator } from "convex/values";
import { v } from "convex/values";
import { describe, expect, expectTypeOf, test } from "vitest";

import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
  type ServerDataModel,
} from "../../src/schema/define";
import { embedded } from "../testkit/schema";
import { e } from "../../src/schema/values";
import type { DocFieldCapability } from "../../src/schema/document";
import { validateJson } from "../../src/runtime/validate";
import * as fn from "../testkit/registered";
import { at, fields, pluck } from "../testkit/value";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    title: v.string(),
  }).index("by_title", ["title"]),
  preferences: localTable({ compact: v.boolean() }).index("by_compact", ["compact"]),
  receipts: defineTable({ token: v.string() }),
});

describe("embedded schema placement", () => {
  test("carries structural document projection metadata into the storage contract", () => {
    const structural = defineEmbeddedSchema({
      docs: replicatedTable({ body: e.doc(v.record(v.string(), v.any())) }),
    });
    expect(embedded(structural).analysis.storeSchema.tables[0]?.mergeFields).toEqual([
      {
        field: "body",
        kind: "doc",
        projection: {
          keys: { type: "string" },
          type: "record",
          values: { fieldType: { type: "any" }, optional: false },
        },
      },
    ]);
  });

  test("stores paged field addresses on hosted rows while keeping them required on reads", () => {
    const paged = defineEmbeddedSchema({
      docs: replicatedTable({
        body: e.doc(v.object({ title: v.string().optional() }), { storage: "paged" }),
        title: v.string(),
      }),
    });
    type ServerDocument = ServerDataModel<typeof paged>["docs"]["document"];

    expectTypeOf<ServerDocument["body"]>().toMatchTypeOf<DocFieldCapability<{ title?: string }>>();
    expect(embedded(paged).analysis.storeSchema.tables[0]?.mergeFields).toEqual([
      expect.objectContaining({ field: "body", kind: "doc", paged: true }),
    ]);

    const exported: unknown = JSON.parse(fn.exported(paged));
    expect(at(exported, "tables", 0, "documentType", "value", "body", "optional")).toBe(true);
  });

  test("the empty-document guard agrees with the reader that would reject the row", () => {
    const admits: GenericValidator[] = [
      v.record(v.string(), v.any()),
      v.any(),
      v.object({}),
      v.object({ blocks: v.array(v.any()).optional() }),
    ];
    const refuses: GenericValidator[] = [
      v.object({ blocks: v.array(v.any()) }),
      v.object({ nested: v.object({ inner: v.string() }) }),
    ];
    const convert = (projection: GenericValidator) => () =>
      embedded(defineEmbeddedSchema({ docs: replicatedTable({ body: e.doc(projection) }) }))
        .analysis;
    // The schema zone cannot import the runtime validator, so the guard reimplements its question.
    // Both readings of every projection must agree or a row passes declaration and fails its read.
    for (const projection of admits) {
      expect(convert(projection)).not.toThrow();
      expect(() => validateJson({}, fn.json(projection), "body")).not.toThrow();
    }
    for (const projection of refuses) {
      expect(convert(projection)).toThrow(/an empty document does not satisfy/);
      expect(() => validateJson({}, fn.json(projection), "body")).toThrow(/is required but absent/);
    }
  });

  test("exports only server tables and fields to Convex", () => {
    const exported: unknown = JSON.parse(fn.exported(schema));
    expect(pluck(at(exported, "tables"), "tableName")).toEqual(["documents", "receipts"]);
    expect(Object.keys(fields(at(exported, "tables", 0, "documentType", "value")))).toEqual([
      "title",
    ]);
  });

  test("projects the local store and preserves placement validators", () => {
    const analysis = embedded(schema).analysis;
    expect(analysis.placements).toMatchObject({
      localTables: ["preferences"],
      merge: { documents: ["body"] },
      remoteTables: ["receipts"],
      replicatedTables: ["documents"],
    });
    expect(analysis.placements.validators.documents?.title).toEqual({ type: "string" });
    expect(analysis.storeSchema.tables.map((table) => table.name)).toEqual([
      "documents",
      "preferences",
    ]);
    expect(analysis.storeSchema.tables[0]).toMatchObject({
      document: { type: "object", value: { title: { fieldType: { type: "string" } } } },
      indexes: [{ name: "by_title" }, { name: "by_id" }, { name: "by_creation_time" }],
      placement: "replicated",
    });
    expect(analysis.storeSchema.tables[1]).toMatchObject({ placement: "device" });
  });

  test("rejects nested annotations", () => {
    expect(() => replicatedTable({ nested: v.object({ body: e.text() }) })).toThrow(
      expect.objectContaining({ code: "EMBEDDED_DEFINITION" }),
    );
  });

  test("preserves merge metadata through asOptional at type and runtime", () => {
    const optionalSchema = defineEmbeddedSchema({
      docs: replicatedTable({
        slug: v.string(),
        title: e.text().asOptional(),
      }),
    });
    type ServerDocument = ServerDataModel<typeof optionalSchema>["docs"]["document"];

    expectTypeOf<keyof ServerDocument>().not.toEqualTypeOf<"title">();
    expect(embedded(optionalSchema).analysis.placements.merge.docs).toEqual(["title"]);
  });

  test("includes table placement in the local schema identity", () => {
    const replicated = defineEmbeddedSchema({ docs: replicatedTable({ value: v.string() }) });
    const local = defineEmbeddedSchema({ docs: localTable({ value: v.string() }) });

    const hashes = [replicated, local].map((value) => embedded(value).analysis.storeSchema.hash);
    expect(new Set(hashes)).toHaveLength(2);
  });

  test("keeps hosted-only vector indexes out of the local contract", () => {
    const hostedIndexes = defineEmbeddedSchema({
      docs: replicatedTable({
        embedding: v.array(v.float64()),
        title: v.string(),
      }).vectorIndex("vector_embedding", { vectorField: "embedding", dimensions: 3 }),
    });

    const analysis = embedded(hostedIndexes).analysis;
    type ServerVectorIndexes = ServerDataModel<typeof hostedIndexes>["docs"]["vectorIndexes"];
    expectTypeOf<keyof ServerVectorIndexes>().toEqualTypeOf<"vector_embedding">();
    expect(analysis.placements.indexes.docs?.remote).toEqual(["vector_embedding"]);
    expect(analysis.storeSchema.tables[0]?.indexes.map((index) => index.name)).toEqual([
      "by_id",
      "by_creation_time",
    ]);
  });
});
