import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import schema from "../../src/kernel/schema.js";

/**
 * Binds the executed component schema to the contract it claims to implement.
 *
 * `law:crdt-native-schema-v1` calls the 15-table, 26-index shape an exact contract and says a
 * handwritten approximation earns no evidence credit. The reference corpus holds that shape as
 * notation and hashes it; nothing until now compared it to a schema Convex can actually build. This
 * reads both and fails on any drift in either direction, so the contract cannot be edited without
 * the component following and the component cannot be edited without the contract following.
 */
const contract = JSON.parse(
  readFileSync(new URL("../../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url), "utf8"),
) as {
  schema: {
    tables: { name: string; fields: [string, string][]; indexes: { name: string; fields: string[] }[] }[];
    expected: { tableCount: number; indexCount: number };
  };
};

const tables = schema.tables as unknown as Record<
  string,
  { validator: { fields: Record<string, unknown> }; indexes: { indexDescriptor: string; fields: string[] }[] }
>;

describe("native component schema", () => {
  it("declares exactly the contract's tables, in its order", () => {
    expect(Object.keys(tables)).toEqual(contract.schema.tables.map((table) => table.name));
    expect(Object.keys(tables)).toHaveLength(contract.schema.expected.tableCount);
  });

  it("declares exactly the contract's fields for every table", () => {
    for (const table of contract.schema.tables) {
      // Sorted: the contract fixes which columns exist, not the order they are written in.
      expect(Object.keys(tables[table.name]!.validator.fields).sort(), table.name).toEqual(
        table.fields.map(([field]) => field).sort(),
      );
    }
  });

  it("declares exactly the contract's indexes, with the same fields in the same order", () => {
    let total = 0;
    for (const table of contract.schema.tables) {
      const declared = tables[table.name]!.indexes;
      expect(
        declared.map((index) => index.indexDescriptor),
        `${table.name} index names`,
      ).toEqual(table.indexes.map((index) => index.name));
      for (const [position, index] of table.indexes.entries()) {
        // Field order is the index, so it is compared as a sequence rather than a set.
        expect(declared[position]!.fields, `${table.name}.${index.name}`).toEqual(index.fields);
      }
      total += declared.length;
    }
    expect(total).toBe(contract.schema.expected.indexCount);
  });
});
