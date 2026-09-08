import { defineTable } from "convex/server";
import type { GenericId, Validator, ValidatorJSON } from "convex/values";
import { v } from "convex/values";
import { describe, expect, expectTypeOf, test } from "vitest";

import {
  analyzeEmbeddedSchema,
  defineEmbeddedSchema,
  type DeviceModel,
  type DeviceDataModel,
  localTable,
  type ReplicatedDataModel,
  replicatedTable,
  type ServerDataModel,
  type ServerModel,
  type WireModel,
} from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { validateJson } from "../../src/runtime/validate";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    expanded: e.local(v.boolean()),
    secret: e.remote(v.string()),
    title: v.string(),
  })
    .index("by_title", ["title"])
    .index("by_secret", ["secret"]),
  preferences: localTable({ compact: v.boolean() }).index("by_compact", ["compact"]),
  receipts: defineTable({ token: v.string() }),
});

describe("embedded schema placement", () => {
  test("carries structural document projection metadata into the storage contract", () => {
    const structural = defineEmbeddedSchema({
      docs: replicatedTable({ body: e.doc(v.record(v.string(), v.any())) }),
    });
    expect(analyzeEmbeddedSchema(structural).storeSchema.tables[0]?.crdtFields).toEqual([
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

  test("law:doc-empty-projection — the empty-document guard agrees with the reader that would reject the row", () => {
    const admits: Validator<any, "required", any>[] = [
      v.record(v.string(), v.any()),
      v.any(),
      v.object({}),
      v.object({ blocks: v.optional(v.array(v.any())) }),
    ];
    const refuses: Validator<any, "required", any>[] = [
      v.object({ blocks: v.array(v.any()) }),
      v.object({ nested: v.object({ inner: v.string() }) }),
    ];
    const convert = (projection: Validator<any, "required", any>) => () =>
      analyzeEmbeddedSchema(
        defineEmbeddedSchema({ docs: replicatedTable({ body: e.doc(projection) }) }),
      );
    // The schema zone cannot import the runtime validator, so the guard reimplements its question.
    // Both readings of every projection must agree or a row passes declaration and fails its read.
    for (const projection of admits) {
      expect(convert(projection)).not.toThrow();
      expect(() =>
        validateJson({}, (projection as unknown as { json: ValidatorJSON }).json, "body"),
      ).not.toThrow();
    }
    for (const projection of refuses) {
      expect(convert(projection)).toThrow(/an empty document does not satisfy/);
      expect(() =>
        validateJson({}, (projection as unknown as { json: ValidatorJSON }).json, "body"),
      ).toThrow(/is required but absent/);
    }
  });

  test("refuses a storage id inside a collaborative field, where nothing would count it", () => {
    // `WriteCapture.files()` diffs storage ids across a plain row's before and after images, and a
    // collaborative field has no hosted-row representation — so a reference declared inside one is
    // never counted, `files.references` stays at zero, and `file.remove` deletes bytes the document
    // still points at. Refusal at declaration is the only place this is catchable.
    const refuses: Record<string, () => unknown> = {
      "doc projection": () =>
        analyzeEmbeddedSchema(
          defineEmbeddedSchema({
            docs: replicatedTable({
              body: e.doc(v.object({ image: v.optional(v.id("_storage")) })),
            }),
          }),
        ),
      "doc projection nested under a key": () =>
        analyzeEmbeddedSchema(
          defineEmbeddedSchema({
            docs: replicatedTable({
              body: e.doc(v.object({ cover: v.optional(v.object({ file: v.id("_storage") })) })),
            }),
          }),
        ),
      "set member": () =>
        analyzeEmbeddedSchema(
          defineEmbeddedSchema({ docs: replicatedTable({ attachments: e.set(v.id("_storage")) }) }),
        ),
    };
    for (const [name, declare] of Object.entries(refuses)) {
      expect(declare, name).toThrow(/declares a storage id at/);
    }

    // The supported route is the same id in a plain replicated field, and it must still be counted —
    // otherwise this guard would be refusing the only shape that works.
    const supported = analyzeEmbeddedSchema(
      defineEmbeddedSchema({
        docs: replicatedTable({
          body: e.doc(v.record(v.string(), v.any())),
          image: v.id("_storage"),
        }),
      }),
    );
    expect(supported.storageIdPaths).toEqual({ docs: ["image"] });
  });

  test("exports only server tables and fields to Convex", () => {
    const exported = JSON.parse((schema as unknown as { export(): string }).export()) as {
      tables: { tableName: string; documentType: { value: Record<string, unknown> } }[];
    };
    expect(exported.tables.map((table) => table.tableName)).toEqual(["documents", "receipts"]);
    expect(Object.keys(exported.tables[0]!.documentType.value)).toEqual(["secret", "title"]);
  });

  test("projects the local store and preserves placement validators", () => {
    const analysis = analyzeEmbeddedSchema(schema);
    expect(analysis.placements).toMatchObject({
      localTables: ["preferences"],
      remoteTables: ["receipts"],
      replicatedTables: ["documents"],
      fields: {
        documents: {
          crdt: ["body"],
          local: ["expanded"],
          remote: ["secret"],
          replicated: ["title"],
        },
      },
    });
    expect(analysis.placements.validators.documents?.expanded).toEqual({ type: "boolean" });
    expect(analysis.storeSchema.tables.map((table) => table.name)).toEqual([
      "documents",
      "preferences",
    ]);
    expect(analysis.storeSchema.tables[0]).toMatchObject({
      document: { type: "object", value: { title: { fieldType: { type: "string" } } } },
      indexes: [{ name: "by_title" }, { name: "by_id" }, { name: "by_creation_time" }],
      localFields: [{ field: "expanded", validator: { type: "boolean" } }],
      placement: "replicated",
    });
    expect(analysis.storeSchema.tables[1]).toMatchObject({ placement: "device" });
  });

  test("rejects local-field indexes and nested annotations", () => {
    expect(() =>
      defineEmbeddedSchema({
        docs: replicatedTable({ expanded: e.local(v.boolean()) }).index("by_expanded", [
          "expanded",
        ]),
      }),
    ).toThrow("cannot contain local field");
    expect(() => replicatedTable({ nested: v.object({ secret: e.remote(v.string()) }) })).toThrow(
      "must be top-level",
    );
  });

  test("derives distinct server, wire, and device document types", () => {
    type ServerDocument = ServerModel<typeof schema>["documents"];
    type WireDocument = WireModel<typeof schema>["documents"];
    type DeviceDocument = DeviceModel<typeof schema>["documents"];
    type ServerDataDocument = ServerDataModel<typeof schema>["documents"]["document"];
    type ReplicatedDataDocument = ReplicatedDataModel<typeof schema>["documents"]["document"];
    type DeviceDataDocument = DeviceDataModel<typeof schema>["documents"]["document"];
    type ReplicatedIndexes = ReplicatedDataModel<typeof schema>["documents"]["indexes"];
    type DeviceIndexes = DeviceDataModel<typeof schema>["documents"]["indexes"];

    expectTypeOf<ServerDocument["secret"]>().toEqualTypeOf<string>();
    expectTypeOf<keyof ServerDocument>().not.toEqualTypeOf<"body">();
    expectTypeOf<keyof ServerDocument>().not.toEqualTypeOf<"expanded">();
    expectTypeOf<keyof WireDocument>().not.toEqualTypeOf<"body">();
    expectTypeOf<keyof WireDocument>().not.toEqualTypeOf<"secret">();
    expectTypeOf<DeviceDocument["body"]>().toEqualTypeOf<string>();
    expectTypeOf<DeviceDocument["expanded"]>().toEqualTypeOf<boolean | undefined>();
    expectTypeOf<ServerDataDocument["secret"]>().toEqualTypeOf<string>();
    expectTypeOf<keyof ServerDataDocument>().not.toEqualTypeOf<"body">();
    expectTypeOf<ReplicatedDataDocument["body"]>().toEqualTypeOf<string>();
    expectTypeOf<keyof ReplicatedDataDocument>().not.toEqualTypeOf<"secret">();
    expectTypeOf<DeviceDataDocument["expanded"]>().toEqualTypeOf<boolean | undefined>();
    expectTypeOf<keyof ReplicatedIndexes>().toEqualTypeOf<
      "by_creation_time" | "by_id" | "by_title"
    >();
    expectTypeOf<keyof DeviceIndexes>().toEqualTypeOf<"by_creation_time" | "by_id" | "by_title">();

    const deviceWithoutOverlay: DeviceDocument = {
      _creationTime: 1,
      _id: "documents:1" as GenericId<"documents">,
      body: "",
      title: "hello",
    };
    expect(deviceWithoutOverlay.expanded).toBeUndefined();
  });

  test("preserves placement metadata through asOptional at type and runtime", () => {
    const optionalSchema = defineEmbeddedSchema({
      docs: replicatedTable({
        secret: e.remote(v.string()).asOptional(),
        title: e.text().asOptional(),
      }),
    });
    type ServerDocument = ServerModel<typeof optionalSchema>["docs"];
    type WireDocument = WireModel<typeof optionalSchema>["docs"];

    expectTypeOf<ServerDocument["secret"]>().toEqualTypeOf<string | undefined>();
    expectTypeOf<keyof ServerDocument>().not.toEqualTypeOf<"title">();
    expectTypeOf<keyof WireDocument>().not.toEqualTypeOf<"title">();
    expect(analyzeEmbeddedSchema(optionalSchema).placements.fields.docs).toEqual({
      crdt: ["title"],
      local: [],
      remote: ["secret"],
      replicated: [],
    });
  });

  test("rejects indexes over collaborative values", () => {
    expect(() =>
      defineEmbeddedSchema({
        docs: replicatedTable({ body: e.text() }).index("by_body", ["body"]),
      }),
    ).toThrow("index an explicit derived field instead");
  });

  test("includes placement metadata in the local schema identity", () => {
    const replicated = defineEmbeddedSchema({ docs: replicatedTable({ value: v.string() }) });
    const remote = defineEmbeddedSchema({
      docs: replicatedTable({ value: e.remote(v.string()) }),
    });
    const local = defineEmbeddedSchema({
      docs: replicatedTable({ value: e.local(v.string()) }),
    });

    const hashes = [replicated, remote, local].map(
      (value) => analyzeEmbeddedSchema(value).storeSchema.hash,
    );
    expect(new Set(hashes)).toHaveLength(3);
  });

  test("keeps hosted-only search and vector indexes out of the local contract", () => {
    const hostedIndexes = defineEmbeddedSchema({
      docs: replicatedTable({
        embedding: e.remote(v.array(v.float64())),
        text: e.remote(v.string()),
        title: v.string(),
      })
        .searchIndex("search_text", { searchField: "text" })
        .vectorIndex("vector_embedding", { vectorField: "embedding", dimensions: 3 }),
    });

    const analysis = analyzeEmbeddedSchema(hostedIndexes);
    type ReplicatedSearchIndexes = ReplicatedDataModel<
      typeof hostedIndexes
    >["docs"]["searchIndexes"];
    type ReplicatedVectorIndexes = ReplicatedDataModel<
      typeof hostedIndexes
    >["docs"]["vectorIndexes"];
    type ServerSearchIndexes = ServerDataModel<typeof hostedIndexes>["docs"]["searchIndexes"];
    type ServerVectorIndexes = ServerDataModel<typeof hostedIndexes>["docs"]["vectorIndexes"];
    expectTypeOf<keyof ReplicatedSearchIndexes>().toEqualTypeOf<never>();
    expectTypeOf<keyof ReplicatedVectorIndexes>().toEqualTypeOf<never>();
    expectTypeOf<keyof ServerSearchIndexes>().toEqualTypeOf<"search_text">();
    expectTypeOf<keyof ServerVectorIndexes>().toEqualTypeOf<"vector_embedding">();
    expect(analysis.placements.indexes.docs?.remote).toEqual(["search_text", "vector_embedding"]);
    expect(analysis.storeSchema.tables[0]?.indexes.map((index) => index.name)).toEqual([
      "by_id",
      "by_creation_time",
    ]);
  });
});
