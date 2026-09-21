import { defineTable } from "convex/server";
import type { GenericValidator } from "convex/values";
import { v } from "convex/values";
import { describe, expect, expectTypeOf, test } from "vitest";

import {
  defineEmbeddedSchema,
  type DeviceDataModel,
  localTable,
  type ReplicatedDataModel,
  replicatedTable,
  type ServerDataModel,
} from "../../src/schema/define";
import { embedded } from "../testkit/schema";
import { e } from "../../src/schema/values";
import { validateJson } from "../../src/runtime/validate";
import { branded } from "../testkit/id";
import * as fn from "../testkit/registered";
import { at, fields, pluck } from "../testkit/value";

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

  test("the empty-document guard agrees with the reader that would reject the row", () => {
    const admits: GenericValidator[] = [
      v.record(v.string(), v.any()),
      v.any(),
      v.object({}),
      v.object({ blocks: v.optional(v.array(v.any())) }),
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

  test("refuses a storage id inside a collaborative field, where nothing would count it", () => {
    // `WriteCapture.files()` diffs storage ids across a plain row's before and after images, and a
    // collaborative field has no hosted-row representation — so a reference declared inside one is
    // never counted, `files.references` stays at zero, and `file.remove` deletes bytes the document
    // still points at. Refusal at declaration is the only place this is catchable.
    const refuses: Record<string, () => unknown> = {
      "doc projection": () =>
        embedded(
          defineEmbeddedSchema({
            docs: replicatedTable({
              body: e.doc(v.object({ image: v.optional(v.id("_storage")) })),
            }),
          }),
        ).analysis,
      "doc projection nested under a key": () =>
        embedded(
          defineEmbeddedSchema({
            docs: replicatedTable({
              body: e.doc(v.object({ cover: v.optional(v.object({ file: v.id("_storage") })) })),
            }),
          }),
        ).analysis,
      "set member": () =>
        embedded(
          defineEmbeddedSchema({ docs: replicatedTable({ attachments: e.set(v.id("_storage")) }) }),
        ).analysis,
    };
    for (const [name, declare] of Object.entries(refuses)) {
      expect(declare, name).toThrow(/declares a storage id at/);
    }

    // The supported route is the same id in a plain replicated field, and it must still be counted —
    // otherwise this guard would be refusing the only shape that works.
    const supported = embedded(
      defineEmbeddedSchema({
        docs: replicatedTable({
          body: e.doc(v.record(v.string(), v.any())),
          image: v.id("_storage"),
        }),
      }),
    ).analysis;
    expect(supported.storageIdPaths).toEqual({ docs: ["image"] });
  });

  test("exports only server tables and fields to Convex", () => {
    const exported: unknown = JSON.parse(fn.exported(schema));
    expect(pluck(at(exported, "tables"), "tableName")).toEqual(["documents", "receipts"]);
    expect(Object.keys(fields(at(exported, "tables", 0, "documentType", "value")))).toEqual([
      "secret",
      "title",
    ]);
  });

  test("projects the local store and preserves placement validators", () => {
    const analysis = embedded(schema).analysis;
    expect(analysis.placements).toMatchObject({
      localTables: ["preferences"],
      remoteTables: ["receipts"],
      replicatedTables: ["documents"],
      fields: {
        documents: {
          merge: ["body"],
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
    type ServerDataDocument = ServerDataModel<typeof schema>["documents"]["document"];
    type ReplicatedDataDocument = ReplicatedDataModel<typeof schema>["documents"]["document"];
    type DeviceDataDocument = DeviceDataModel<typeof schema>["documents"]["document"];
    type ReplicatedIndexes = ReplicatedDataModel<typeof schema>["documents"]["indexes"];
    type DeviceIndexes = DeviceDataModel<typeof schema>["documents"]["indexes"];

    expectTypeOf<keyof ServerDataDocument>().not.toEqualTypeOf<"expanded">();
    expectTypeOf<DeviceDataDocument["body"]>().toEqualTypeOf<string>();
    expectTypeOf<ServerDataDocument["secret"]>().toEqualTypeOf<string>();
    expectTypeOf<keyof ServerDataDocument>().not.toEqualTypeOf<"body">();
    expectTypeOf<ReplicatedDataDocument["body"]>().toEqualTypeOf<string>();
    expectTypeOf<keyof ReplicatedDataDocument>().not.toEqualTypeOf<"secret">();
    expectTypeOf<DeviceDataDocument["expanded"]>().toEqualTypeOf<boolean | undefined>();
    // Every declared index types on the device; the one over a remote field is refused at runtime.
    expectTypeOf<keyof ReplicatedIndexes>().toEqualTypeOf<
      "by_creation_time" | "by_id" | "by_secret" | "by_title"
    >();
    expectTypeOf<keyof DeviceIndexes>().toEqualTypeOf<
      "by_creation_time" | "by_id" | "by_secret" | "by_title"
    >();

    const deviceWithoutOverlay: DeviceDataDocument = {
      _creationTime: 1,
      _id: branded("documents", "documents:1"),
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
    type ServerDocument = ServerDataModel<typeof optionalSchema>["docs"]["document"];

    expectTypeOf<ServerDocument["secret"]>().toEqualTypeOf<string | undefined>();
    expectTypeOf<keyof ServerDocument>().not.toEqualTypeOf<"title">();
    expect(embedded(optionalSchema).analysis.placements.fields.docs).toEqual({
      merge: ["title"],
      local: [],
      remote: ["secret"],
      replicated: [],
    });
  });

  test("a search index over replicated fields stays hosted-only beside a collaborative field", () => {
    const searched = defineEmbeddedSchema({
      docs: replicatedTable({ title: v.string(), body: e.text() }).searchIndex("search_title", {
        searchField: "title",
      }),
    });
    expect(searched.placements.indexes.docs).toEqual({
      local: [],
      remote: ["search_title"],
      replicated: [],
    });
    expect(searched.store.tables[0]?.indexes.map((index) => index.name)).toEqual([
      "by_id",
      "by_creation_time",
    ]);
    expect(() =>
      defineEmbeddedSchema({
        docs: replicatedTable({ title: v.string(), body: e.text() }).searchIndex("search_body", {
          searchField: "body",
        }),
      }),
    ).toThrow("index an explicit derived field instead");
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
      (value) => embedded(value).analysis.storeSchema.hash,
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

    const analysis = embedded(hostedIndexes).analysis;
    type ServerSearchIndexes = ServerDataModel<typeof hostedIndexes>["docs"]["searchIndexes"];
    type ServerVectorIndexes = ServerDataModel<typeof hostedIndexes>["docs"]["vectorIndexes"];
    expectTypeOf<keyof ServerSearchIndexes>().toEqualTypeOf<"search_text">();
    expectTypeOf<keyof ServerVectorIndexes>().toEqualTypeOf<"vector_embedding">();
    expect(analysis.placements.indexes.docs?.remote).toEqual(["search_text", "vector_embedding"]);
    expect(analysis.storeSchema.tables[0]?.indexes.map((index) => index.name)).toEqual([
      "by_id",
      "by_creation_time",
    ]);
  });
});
