import { describe, expect, test } from "vitest";

import { setupWorkspaceSchema } from "../../src/storage/workspace";
import type { StoreSchema } from "../../src/storage/types";

const source: StoreSchema = {
  hash: "source",
  tables: [
    {
      name: "docs",
      placement: "device",
      columns: [{ name: "status", field: "state" }],
      mergeFields: [{ field: "body", kind: "text" }],
      document: { type: "string" } as never,
      indexes: [{ name: "by_status", fields: ["state"], columns: ["status"] }],
    },
  ],
};

const target: StoreSchema = {
  hash: "target",
  tables: [
    {
      name: "docs",
      placement: "device",
      columns: [{ name: "status", field: "phase" }],
      mergeFields: [{ field: "body", kind: "count" }],
      document: { type: "number" } as never,
      indexes: [{ name: "by_status", fields: ["phase"], columns: ["status"] }],
    },
  ],
};

describe("candidate setup workspace", () => {
  test("keeps source projections privately while target semantics own public names", () => {
    const workspace = setupWorkspaceSchema(source, target);
    const table = workspace.tables[0]!;
    const sourceColumn = table.columns.find((column) => column.field === "state")!;
    const sourceIndex = table.indexes.find((index) => index.fields[0] === "state")!;

    expect(table.document).toEqual(target.tables[0]!.document);
    expect(sourceColumn.name).toMatch(/^setup_c_[0-9a-f]{40}$/);
    expect(table.columns).toContainEqual({ name: "status", field: "phase" });
    expect(sourceIndex.name).toMatch(/^setup_i_[0-9a-f]{40}$/);
    expect(sourceIndex.columns).toEqual([sourceColumn.name]);
    expect(table.indexes).toContainEqual({
      name: "by_status",
      fields: ["phase"],
      columns: ["status"],
    });
    expect(table.mergeFields).toEqual([{ field: "body", kind: "count" }]);
  });

  test("allocates collision-safe bounded aliases across three skipped shapes", () => {
    const compatibility: StoreSchema = {
      ...target,
      hash: "compatibility",
      tables: [
        {
          ...target.tables[0]!,
          columns: [{ name: "status", field: "stage" }],
          indexes: [{ name: "by_status", fields: ["stage"], columns: ["status"] }],
        },
      ],
    };
    const sourceToCompatibility = setupWorkspaceSchema(source, compatibility);
    const workspace = setupWorkspaceSchema(sourceToCompatibility, target);
    const table = workspace.tables[0]!;
    const columnNames = table.columns.map((column) => column.name);
    const indexNames = table.indexes.map((index) => index.name);

    expect(new Set(columnNames).size).toBe(columnNames.length);
    expect(new Set(indexNames).size).toBe(indexNames.length);
    expect(columnNames.every((name) => new TextEncoder().encode(name).length <= 64)).toBe(true);
    expect(indexNames.every((name) => new TextEncoder().encode(name).length <= 64)).toBe(true);
    expect(
      table.columns.map((column) => column.field).sort((a, b) => a!.localeCompare(b!)),
    ).toEqual(["phase", "stage", "state"]);
  });

  test("a table both schemas place differently is a definition error", () => {
    const moved: StoreSchema = {
      hash: "moved",
      tables: target.tables.map((table) => ({ ...table, placement: "replicated" })),
    };
    expect(() => setupWorkspaceSchema(source, moved)).toThrow(
      expect.objectContaining({ code: "EMBEDDED_DEFINITION" }),
    );
  });
});
