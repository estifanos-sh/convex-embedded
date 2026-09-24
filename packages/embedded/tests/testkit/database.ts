/** An in-memory Convex database for component handlers, honouring the component schema's indexes. */

import { convexToJson, type Value } from "convex/values";

import schema from "../../src/component/schema";
import { commitTsPlaceholder } from "../../src/runtime/value";
import { at, forged, rows as listed, text } from "./value";

export type Row = Record<string, unknown> & { _id: string };
type BoundOperator = "gt" | "gte" | "lt" | "lte";
type Bound = { name: string; operator: BoundOperator; value: unknown };
type Range = { eq: (name: string, value: unknown) => Range } & {
  [K in BoundOperator]: (name: string, value: unknown) => Range;
};
// Convex sorts a missing indexed field below every present value.
function rank(left: unknown, right: unknown) {
  if (left === right) return 0;
  if (left === undefined) return -1;
  if (right === undefined) return 1;
  if (typeof left === "bigint" && typeof right === "bigint") return left < right ? -1 : 1;
  if (typeof left === "number" && typeof right === "number") return left < right ? -1 : 1;
  if (typeof left === "string" && typeof right === "string") return left < right ? -1 : 1;
  throw new Error(`rank cannot order ${typeof left} against ${typeof right}`);
}

function within(value: unknown, bound: Bound) {
  const order = rank(value, bound.value);
  if (bound.operator === "gt") return order > 0;
  if (bound.operator === "gte") return order >= 0;
  if (bound.operator === "lt") return order < 0;
  return order <= 0;
}

// Index constraints are positional in Convex, so the fake rejects a range that skips or reorders the
// indexed fields instead of silently ignoring the scope a handler asked for.
function constraints(table: string, index: string, range?: (q: unknown) => unknown) {
  const definition = listed(at(schema.tables, table, "indexes")).find(
    (entry) => at(entry, "indexDescriptor") === index,
  );
  if (!definition) throw new Error(`Unknown index ${table}.${index}`);
  const indexed = listed(at(definition, "fields")).map(text);
  const values: Array<[string, unknown]> = [];
  const bounds: Bound[] = [];
  // A bound applies to the one field after the equality prefix and closes the prefix.
  const bound = (operator: BoundOperator) => (name: string, value: unknown) => {
    if (indexed[values.length] !== name)
      throw new Error(`Index ${table}.${index} cannot bound ${name}.`);
    bounds.push({ name, operator, value });
    return q;
  };
  const q: Range = {
    eq: (name, value) => {
      if (bounds.length > 0)
        throw new Error(`Index ${table}.${index} cannot constrain ${name} after a bound.`);
      if (indexed[values.length] !== name)
        throw new Error(`Index ${table}.${index} cannot constrain ${name}.`);
      values.push([name, value]);
      return q;
    },
    gt: bound("gt"),
    gte: bound("gte"),
    lt: bound("lt"),
    lte: bound("lte"),
  };
  range?.(q);
  return { fields: indexed, values, bounds };
}

function ordered(rows: Row[], fields: string[]) {
  return [...rows].sort((left, right) => {
    for (const field of fields) {
      const order = rank(left[field], right[field]);
      if (order !== 0) return order;
    }
    return 0;
  });
}

type DatabaseOptions = {
  beforeFieldsTake?: (rowId: string) => Promise<void> | void;
  transactionBytes?: number;
};

const databaseTextEncoder = new TextEncoder();
/** The clock a checkpoint folded from nothing carries, as a fake engine exports it. */
export const EMPTY_CLOCK = databaseTextEncoder.encode(
  JSON.stringify({ epoch: "0", usable: true, root: "", leaves: [], withheld: [] }),
).buffer;

function databaseRowBytes(row: Row): number {
  const { bytes, ...metadata } = row;
  return (
    (bytes instanceof ArrayBuffer ? bytes.byteLength : 0) +
    databaseTextEncoder.encode(JSON.stringify(convexToJson(forged<Value>(metadata)))).byteLength
  );
}

export function database(seed: Record<string, Row[]>, options: DatabaseOptions = {}) {
  const tables = new Map<string, Row[]>();
  for (const [table, rows] of Object.entries(seed)) {
    tables.set(
      table,
      rows.map((row) => (table === "checkpoints" ? { clock: EMPTY_CLOCK, ...row } : row)),
    );
  }
  const deleted: Array<{ table: string; id: string }> = [];
  const inserted: Array<{ table: string; value: Record<string, unknown> }> = [];
  const patched: Array<{ table: string; id: string; value: Record<string, unknown> }> = [];
  let sequence = 0;
  let transactionBytes = 0;
  const queried = new Map<string, number>();
  // Every write in one fake transaction resolves `db.vars.commitTs` to the same timestamp; a test
  // that commits again calls `beginCommit` so the next writes land later in the log.
  let commitTs = 1_000n;
  const resolved = (value: Record<string, unknown>) =>
    Object.fromEntries(
      Object.entries(value).map(([key, entry]) => [
        key,
        entry === commitTsPlaceholder ? commitTs : entry,
      ]),
    );
  const charge = (values: Row[]) => {
    if (options.transactionBytes === undefined) return;
    transactionBytes += values.reduce((total, row) => total + databaseRowBytes(row), 0);
    if (transactionBytes > options.transactionBytes)
      throw new Error("Simulated transaction byte limit.");
  };
  const rows = (table: string) => {
    const values = tables.get(table) ?? [];
    tables.set(table, values);
    return values;
  };
  // Reads hand back copies: a Convex handler never sees a later patch through a row it already read.
  const copy = (row?: Row) => (row ? { ...row } : null);
  const db = {
    get: async (tableOrId: string, id?: string) => {
      if (id !== undefined) return copy(rows(tableOrId).find((row) => row._id === id));
      for (const values of tables.values()) {
        const row = values.find((value) => value._id === tableOrId);
        if (row) return copy(row);
      }
      return null;
    },
    insert: async (table: string, value: Record<string, unknown>) => {
      sequence += 1;
      const _id = `${table}:${sequence}`;
      rows(table).push({ ...resolved(value), _id, _creationTime: sequence });
      inserted.push({ table, value });
      return _id;
    },
    patch: async (table: string, id: string, value: Record<string, unknown>) => {
      const row = rows(table).find((entry) => entry._id === id);
      if (!row) throw new Error(`Missing ${table} row ${id}.`);
      Object.assign(row, resolved(value));
      patched.push({ table, id, value });
    },
    delete: async (table: string, id: string) => {
      const values = rows(table);
      const index = values.findIndex((row) => row._id === id);
      if (index >= 0) values.splice(index, 1);
      deleted.push({ table, id });
    },
    query: (table: string) => ({
      withIndex: (index: string, range?: (q: unknown) => unknown) => {
        queried.set(table, (queried.get(table) ?? 0) + 1);
        const { fields, values, bounds } = constraints(table, index, range);
        const matched = ordered(
          rows(table).filter(
            (row) =>
              values.every(([name, value]) => row[name] === value) &&
              bounds.every((entry) => within(row[entry.name], entry)),
          ),
          fields,
        );
        let selection = matched;
        const page = {
          order: (direction: string) => {
            selection = direction === "desc" ? [...matched].reverse() : matched;
            return page;
          },
          take: async (limit: number) => {
            if (
              table === "fields" &&
              index === "by_table_and_rowid_and_field" &&
              typeof values[1]?.[1] === "string"
            ) {
              await options.beforeFieldsTake?.(values[1][1]);
            }
            const page = selection.slice(0, limit);
            charge(page);
            return page.map((row) => ({ ...row }));
          },
          [Symbol.asyncIterator]: async function* () {
            for (const row of selection) {
              charge([row]);
              yield { ...row };
            }
          },
          collect: async () => {
            charge(selection);
            return selection.map((row) => ({ ...row }));
          },
          first: async () => copy(selection[0]),
          unique: async () => {
            if (selection.length > 1) throw new Error(`Multiple ${table} rows matched ${index}.`);
            return copy(selection[0]);
          },
        };
        return page;
      },
    }),
  };
  return {
    db,
    deleted,
    inserted,
    patched,
    queries: (table: string) => queried.get(table) ?? 0,
    beginCommit: () => {
      commitTs += 1n;
    },
    commitTs: () => commitTs,
    table: (name: string) => rows(name),
    transaction: async <T>(run: () => Promise<T>): Promise<T> => {
      const before = structuredClone(tables);
      try {
        return await run();
      } catch (error) {
        tables.clear();
        for (const [name, values] of before) tables.set(name, values);
        throw error;
      }
    },
  };
}
