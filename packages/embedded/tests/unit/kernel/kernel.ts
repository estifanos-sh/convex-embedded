import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import schema from "../../../src/kernel/schema.js";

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
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as {
  schema: {
    tables: {
      name: string;
      fields: [string, string][];
      indexes: { name: string; fields: string[] }[];
    }[];
    validators: Record<string, string>;
    expected: { tableCount: number; indexCount: number };
  };
};

/**
 * The Convex validator kind a contract type must store through.
 *
 * Comparing field names alone would let a column flip from `v.string()` to `v.int64()` unnoticed,
 * which is the whole reason the projection is written down. Refinements deliberately collapse here
 * — every hex width, `u64Hex16`, and bounded string is one `string` — because that is exactly what
 * the projection says, and what `law:crdt-native-schema-v1` warns the column does not prove.
 */
const expectedKind = (type: string): { kind: string; optional: boolean } => {
  const optional = type.startsWith("optional(");
  const inner = optional ? type.slice("optional(".length, -1) : type;
  const named = contract.schema.validators[inner];
  if (named !== undefined) return { kind: expectedKind(named).kind, optional };
  const head = (prefix: string): boolean => inner.startsWith(prefix);
  const kind =
    head("union(") || head("enum(")
      ? "union"
      : head("object(")
        ? "object"
        : head("array(") || head("boundedArray(")
          ? "array"
          : head("id(")
            ? "id"
            : head("int64(") || head("u32(")
              ? "int64"
              : inner === "commitTs"
                ? "commitTs"
                : inner === "bytes"
                  ? "bytes"
                  : inner === "number"
                    ? "float64"
                    : inner === "any"
                      ? "any"
                      : "string";
  return { kind, optional };
};

const tables = schema.tables as unknown as Record<
  string,
  {
    validator: { fields: Record<string, { kind: string; isOptional: string }> };
    indexes: { indexDescriptor: string; fields: string[] }[];
  }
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

  it("stores every field through the validator its contract type projects to", () => {
    for (const table of contract.schema.tables) {
      for (const [field, type] of table.fields) {
        const declared = tables[table.name]!.validator.fields[field]!;
        expect(
          { kind: declared.kind, optional: declared.isOptional === "optional" },
          `${table.name}.${field} (${type})`,
        ).toEqual(expectedKind(type));
      }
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
