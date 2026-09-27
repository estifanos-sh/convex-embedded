import { EmbeddedDefinitionError } from "../lib/error";
import { sha256Text } from "../lib/sha";
import type { IndexDef, StoreSchema, TableDef } from "./types";

/**
 * The schema a setup action runs over: every target table with the source's projections kept
 * under private names, so the action can read rows the target no longer shapes the same way.
 */
export function setupWorkspaceSchema(source: StoreSchema, target: StoreSchema): StoreSchema {
  const tables = new Map<string, TableDef>();
  for (const schema of [source, target]) {
    for (const table of schema.tables) {
      const prior = tables.get(table.name);
      tables.set(table.name, prior === undefined ? table : mergeTable(prior, table));
    }
  }
  const materialized = [...tables.values()].sort((left, right) =>
    left.name.localeCompare(right.name),
  );
  return { ...target, hash: sha256Text(JSON.stringify(materialized)), tables: materialized };
}

function mergeTable(left: TableDef, right: TableDef): TableDef {
  if (left.placement !== right.placement) {
    throw new EmbeddedDefinitionError(
      `Setup workspace table conflict for ${left.name}: ${left.placement} and ${right.placement}`,
    );
  }
  const targetColumns = new Map(right.columns.map((column) => [column.name, column]));
  const renamedColumns = new Map<string, string>();
  const columnNames = new Set([...left.columns, ...right.columns].map((column) => column.name));
  const retainedColumns = left.columns.flatMap((column) => {
    const target = targetColumns.get(column.name);
    if (target === undefined) return [column];
    if ((target.field ?? target.name) === (column.field ?? column.name)) return [];
    const name = workspaceName("column", column.name, column, columnNames);
    renamedColumns.set(column.name, name);
    return [{ ...column, name }];
  });
  const targetIndexes = new Map(right.indexes.map((index) => [index.name, index]));
  const indexNames = new Set([...left.indexes, ...right.indexes].map((index) => index.name));
  const retainedIndexes = left.indexes.flatMap((index) => {
    const target = targetIndexes.get(index.name);
    if (target !== undefined && sameIndex(target, index)) return [];
    const retained = {
      ...index,
      columns: (index.columns ?? index.fields).map(
        (column) => renamedColumns.get(column) ?? column,
      ),
    };
    if (target === undefined) return [retained];
    return [{ ...retained, name: workspaceName("index", index.name, retained, indexNames) }];
  });
  return {
    ...left,
    ...right,
    document: right.document ?? left.document,
    columns: [...retainedColumns, ...right.columns],
    mergeFields: targetAuthority(left.mergeFields ?? [], right.mergeFields ?? []),
    localFields: targetAuthority(left.localFields ?? [], right.localFields ?? []),
    indexes: [...retainedIndexes, ...right.indexes],
  };
}

function sameIndex(left: IndexDef, right: IndexDef): boolean {
  return (
    JSON.stringify([left.fields, left.columns ?? []]) ===
    JSON.stringify([right.fields, right.columns ?? []])
  );
}

/** The target's declaration of every field both schemas declare; the source's for the rest. */
function targetAuthority<T extends { field: string }>(
  left: readonly T[],
  right: readonly T[],
): T[] {
  return [...new Map([...left, ...right].map((value) => [value.field, value])).values()];
}

function workspaceName(
  kind: "column" | "index",
  name: string,
  definition: unknown,
  reserved: Set<string>,
): string {
  for (let attempt = 0; ; attempt += 1) {
    const hash = sha256Text(JSON.stringify([kind, name, definition, attempt])).slice(0, 40);
    const candidate = `setup_${kind === "column" ? "c" : "i"}_${hash}`;
    if (!reserved.has(candidate)) {
      reserved.add(candidate);
      return candidate;
    }
  }
}
