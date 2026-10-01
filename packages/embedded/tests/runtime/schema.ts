import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test } from "vitest";

import { defineEmbeddedSchema, localTable, projectWireDoc } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { settings } from "../testkit/merge/history";
import { embedded } from "../testkit/schema";

describe("Convex schema storage conversion", () => {
  test("keeps a search index on the device store beside the deployment", () => {
    const schema = defineSchema({
      articles: defineTable({
        body: v.string(),
        category: v.string(),
      }).searchIndex("by_body", { searchField: "body", filterFields: ["category"] }),
    });
    const analysis = embedded(schema).analysis;
    expect(analysis.placements.indexes.articles?.replicated).toContain("by_body");
    expect(analysis.storeSchema.tables[0]?.searchIndexes).toEqual([
      { name: "by_body", fields: ["body", "category"] },
    ]);
    const local = defineEmbeddedSchema({
      articles: localTable({ body: v.string() }).searchIndex("by_body", { searchField: "body" }),
    });
    expect(local.analysis.storeSchema.tables[0]?.searchIndexes).toEqual([
      { name: "by_body", fields: ["body"] },
    ]);
    expect(() =>
      defineEmbeddedSchema({
        articles: localTable({ title: e.text() }).searchIndex("by_title", { searchField: "title" }),
      }),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_DEFINITION" }));
  });

  test("rejects user indexes with reserved system names", () => {
    const schema = defineSchema({
      users: defineTable({ email: v.string() }).index("by_id", ["email"]),
    });

    expect(() => embedded(schema).analysis.storeSchema).toThrow(
      expect.objectContaining({ code: "EMBEDDED_DEFINITION" }),
    );
  });

  test("rejects indexes whose generated storage identifier is too long", () => {
    const schema = defineSchema({
      documents: defineTable({ value: v.string() }).index(
        "by_value_with_a_name_that_exceeds_the_physical_storage_limit",
        ["value"],
      ),
    });

    expect(() => embedded(schema).analysis.storeSchema).toThrow(
      "embedded storage physical identifier must be valid and at most 64 bytes",
    );
  });

  test("keeps every package-owned physical identifier within the storage limit", () => {
    const schema = defineSchema({ documents: defineTable({ value: v.string() }) });

    expect(() => embedded(schema).runtime).not.toThrow();
  });

  test("hashes validators and package-owned physical tables into the runtime contract", () => {
    const strings = defineSchema({ documents: defineTable({ value: v.string() }) });
    const numbers = defineSchema({ documents: defineTable({ value: v.number() }) });
    const app = embedded(strings).analysis.storeSchema;
    const runtime = embedded(strings).runtime;

    expect(embedded(numbers).analysis.storeSchema.hash).not.toBe(app.hash);
    expect(runtime.hash).not.toBe(app.hash);
    expect(runtime.hash).toMatch(/^[0-9a-f]{64}$/);
    expect(embedded(strings).runtime.hash).toBe(runtime.hash);
  });

  test("extracts embedded merge field metadata without changing Convex validators", () => {
    const schema = defineSchema({
      docs: defineTable({
        title: v.string(),
        body: e.text(),
        votes: e.count(),
        tags: e.set(v.string()),
      }),
    });

    const analysis = embedded(schema).analysis;
    expect(analysis.storeSchema.tables[0]).toMatchObject({
      mergeFields: [
        { field: "body", kind: "text" },
        { field: "votes", kind: "count" },
        { field: "tags", kind: "set", member: { type: "string" } },
      ],
      document: {
        type: "object",
        value: {
          body: { fieldType: { type: "string" }, optional: false },
          tags: { fieldType: { type: "array", value: { type: "string" } }, optional: false },
          title: { fieldType: { type: "string" }, optional: false },
          votes: { fieldType: { type: "number" }, optional: false },
        },
      },
    });
    const logical = { body: "causal only", votes: 3, tags: ["one"], title: "plain" };
    expect(projectWireDoc(analysis.placements, "docs", logical)).toEqual({ title: "plain" });
    expect(logical).toEqual({ body: "causal only", votes: 3, tags: ["one"], title: "plain" });
  });

  test("rejects an index over a path under a collaborative field", () => {
    const schema = defineSchema({
      docs: defineTable({ stats: e.doc(v.object({ votes: v.number().optional() })) }).index(
        "by_votes",
        ["stats.votes"],
      ),
    });

    expect(() => embedded(schema).analysis.storeSchema).toThrow(
      "index an explicit derived field instead",
    );
  });

  test("analyzes the store schema from one schema pass", () => {
    const schema = defineSchema({
      docs: defineTable({
        body: e.text(),
        file: v.id("_storage"),
        slug: v.string(),
      }).index("by_slug", ["slug"]),
    });

    expect(embedded(schema).analysis).toMatchObject({
      storeSchema: {
        tables: [
          {
            mergeFields: [{ field: "body", kind: "text" }],
            indexes: [
              { columns: ["idx_slug", "creation_time_ms"], fields: ["slug", "_creationTime"] },
              { columns: ["id"], fields: ["_id"] },
              { columns: ["creation_time_ms"], fields: ["_creationTime"] },
            ],
            name: "docs",
          },
        ],
      },
    });
  });
});

describe("Convex schema storage conversion — generated", () => {
  const RESERVED_COLUMNS = ["id", "identity_key", "creation_time_ms", "data"];
  const IDENTIFIER = /^[A-Za-z_][A-Za-z0-9_]*$/;

  const validatorFor = {
    string: () => v.string(),
    number: () => v.number(),
    boolean: () => v.boolean(),
    int64: () => v.int64(),
  };
  type FieldKind = keyof typeof validatorFor;

  interface TableSpec {
    fields: (readonly [string, FieldKind])[];
    indexes: { name: string; fields: string[] }[];
  }
  type SchemaSpec = (readonly [string, TableSpec])[];

  const fieldName = gs.oneOf(
    gs.sampledFrom([...RESERVED_COLUMNS, "idx_id", "status", "name"]),
    gs.fromRegex("[a-z][a-z0-9_]{0,9}"),
  );
  const fieldKind = gs.sampledFrom<FieldKind>(["string", "number", "boolean", "int64"]);
  const indexName = gs
    .fromRegex("by_[a-z][a-z0-9_]{0,9}")
    .filter((name) => name !== "by_id" && name !== "by_creation_time");
  const identifier = gs.fromRegex("[a-z][a-z0-9_]{0,9}");

  const tableSpec = gs.composite((tc): TableSpec => {
    const names = tc.draw(gs.arrays(fieldName, { minSize: 1, maxSize: 6, unique: true }));
    const fields = names.map((name) => [name, tc.draw(fieldKind)] as const);
    const indexes = tc.draw(gs.arrays(indexName, { maxSize: 4, unique: true })).map((name) => ({
      name,
      fields: tc.draw(
        gs.arrays(gs.sampledFrom(names), {
          minSize: 1,
          maxSize: Math.min(3, names.length),
          unique: true,
        }),
      ),
    }));
    return { fields, indexes };
  });

  const schemaSpec = gs.composite((tc): SchemaSpec =>
    tc
      .draw(gs.arrays(identifier, { minSize: 1, maxSize: 3, unique: true }))
      .map((name) => [name, tc.draw(tableSpec)] as const),
  );

  interface LooseTableBuilder {
    index(name: string, fields: readonly string[]): LooseTableBuilder;
  }

  function build(spec: SchemaSpec) {
    const tables: Record<string, ReturnType<typeof defineTable>> = {};
    for (const [name, table] of spec) {
      const fields = Object.fromEntries(
        table.fields.map(([field, kind]) => [field, validatorFor[kind]()]),
      );
      let builder = defineTable(fields) as unknown as LooseTableBuilder;
      for (const index of table.indexes) {
        builder = builder.index(index.name, index.fields);
      }
      tables[name] = builder as unknown as ReturnType<typeof defineTable>;
    }
    return embedded(defineSchema(tables)).analysis.storeSchema;
  }

  test("every table carries the reserved by_id and by_creation_time indexes", () => {
    hegel.test((tc) => {
      const spec = tc.draw(schemaSpec);
      for (const table of build(spec).tables) {
        expect(table.indexes).toContainEqual({ name: "by_id", fields: ["_id"], columns: ["id"] });
        expect(table.indexes).toContainEqual({
          name: "by_creation_time",
          fields: ["_creationTime"],
          columns: ["creation_time_ms"],
        });
      }
    }, settings(100));
  });

  test("every non-id index ends with the _creationTime tiebreaker and resolves all columns", () => {
    hegel.test((tc) => {
      const spec = tc.draw(schemaSpec);
      for (const table of build(spec).tables) {
        const declared = new Set(table.columns.map((column) => column.name));
        for (const index of table.indexes) {
          if (index.name === "by_id") continue;
          const columns = index.columns;
          if (!columns) throw new Error(`index ${index.name} has no storage columns`);
          expect(index.fields.at(-1)).toBe("_creationTime");
          expect(columns.at(-1)).toBe("creation_time_ms");
          expect(columns).toHaveLength(index.fields.length);
          for (const column of columns) {
            const resolved =
              column === "id" || column === "creation_time_ms" || declared.has(column);
            expect(resolved).toBe(true);
          }
        }
      }
    }, settings(100));
  });

  test("storage columns are unique, valid identifiers that avoid reserved names", () => {
    hegel.test((tc) => {
      const spec = tc.draw(schemaSpec);
      for (const table of build(spec).tables) {
        const names = table.columns.map((column) => column.name);
        expect(new Set(names).size).toBe(names.length);
        for (const name of names) {
          expect(name).toMatch(IDENTIFIER);
          expect(name.length).toBeLessThanOrEqual(64);
          expect(RESERVED_COLUMNS).not.toContain(name);
        }
      }
    }, settings(100));
  });
});
