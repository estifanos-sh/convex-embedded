import { sha256Text } from "../lib/sha";
import type { StoreSchema, TableDef } from "./types";

export function setupWorkspaceSchema(source: StoreSchema, target: StoreSchema): StoreSchema {
  const tables = new Map<string, TableDef>();
  for (const schema of [source, target]) {
    for (const table of schema.tables) {
      const prior = tables.get(table.name);
      tables.set(table.name, prior === undefined ? cloneTable(table) : mergeTable(prior, table));
    }
  }
  const materialized = [...tables.values()].sort((left, right) =>
    left.name.localeCompare(right.name),
  );
  return {
    ...target,
    hash: sha256Text(JSON.stringify(materialized)),
    tables: materialized,
  };
}

function sameIndex(left: TableDef["indexes"][number], right: TableDef["indexes"][number]): boolean {
  return (
    JSON.stringify([left.fields, left.columns ?? []]) ===
    JSON.stringify([right.fields, right.columns ?? []])
  );
}

function cloneTable(table: TableDef): TableDef {
  return {
    ...table,
    columns: [...table.columns],
    mergeFields: table.mergeFields === undefined ? undefined : [...table.mergeFields],
    localFields: table.localFields === undefined ? undefined : [...table.localFields],
    indexes: [...table.indexes],
  };
}

function mergeTable(left: TableDef, right: TableDef): TableDef {
  if (left.placement !== right.placement) {
    throw new Error(
      `Setup workspace table conflict for ${left.name}: ${left.placement} and ${right.placement}`,
    );
  }
  const targetColumns = new Map(right.columns.map((column) => [column.name, column]));
  const renamedColumns = new Map<string, string>();
  const columnNames = new Set([...left.columns, ...right.columns].map((column) => column.name));
  const retainedColumns = left.columns.flatMap((column) => {
    const target = targetColumns.get(column.name);
    if (
      target !== undefined &&
      JSON.stringify([target.field ?? target.name]) !==
        JSON.stringify([column.field ?? column.name])
    ) {
      const name = workspaceName("column", column.name, column, columnNames);
      renamedColumns.set(column.name, name);
      return [{ ...column, name }];
    }
    return target === undefined ? [column] : [];
  });
  const columns = [...retainedColumns, ...right.columns];
  const targetIndexes = new Map(right.indexes.map((index) => [index.name, index]));
  const indexNames = new Set([...left.indexes, ...right.indexes].map((index) => index.name));
  const indexes = [
    ...left.indexes.flatMap((index) => {
      const target = targetIndexes.get(index.name);
      const retained = {
        ...index,
        columns: (index.columns ?? index.fields).map(
          (column) => renamedColumns.get(column) ?? column,
        ),
      };
      if (target === undefined) return [retained];
      if (sameIndex(target, index)) {
        return [];
      }
      return [{ ...retained, name: workspaceName("index", index.name, retained, indexNames) }];
    }),
    ...right.indexes,
  ];
  return {
    ...left,
    ...right,
    document: right.document ?? left.document,
    columns,
    mergeFields: targetAuthority(
      left.name,
      "merge field",
      left.mergeFields ?? [],
      right.mergeFields ?? [],
    ),
    localFields: targetAuthority(
      left.name,
      "local field",
      left.localFields ?? [],
      right.localFields ?? [],
    ),
    indexes,
  };
}

function targetAuthority<T extends { name?: string; field?: string }>(
  table: string,
  kind: string,
  left: readonly T[],
  right: readonly T[],
): T[] {
  const entries = new Map<string, T>();
  for (const value of left) {
    const name = value.name ?? value.field;
    if (name === undefined) throw new Error(`Setup workspace ${kind} has no name in ${table}`);
    entries.set(name, value);
  }
  for (const value of right) {
    const name = value.name ?? value.field;
    if (name === undefined) throw new Error(`Setup workspace ${kind} has no name in ${table}`);
    entries.set(name, value);
  }
  return [...entries.values()];
}

function workspaceName(
  kind: "column" | "index",
  name: string,
  definition: unknown,
  reserved: Set<string>,
): string {
  let attempt = 0;
  while (true) {
    const hash = sha256Text(JSON.stringify([kind, name, definition, attempt])).slice(0, 40);
    const candidate = `setup_${kind === "column" ? "c" : "i"}_${hash}`;
    if (!reserved.has(candidate)) {
      reserved.add(candidate);
      return candidate;
    }
    attempt += 1;
  }
}
