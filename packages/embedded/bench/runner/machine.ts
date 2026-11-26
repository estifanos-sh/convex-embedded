import { existsSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";

import { record } from "./json.ts";

const hex = (value: unknown): string =>
  value instanceof Uint8Array ? Buffer.from(value).toString("hex") : String(value);
const bytes = (value: unknown): string =>
  value instanceof Uint8Array ? Buffer.from(value).toString("utf8") : String(value);

/** A part of a run, between two wall-clock instants in nanoseconds since the epoch. */
export interface Span {
  readonly name: string;
  readonly from: bigint;
  readonly to: bigint;
}

/**
 * The document revisions a local backend persisted in each span, by table name, the busiest
 * first: every write of a document appends a revision to the backend's SQLite `documents` log at
 * its commit timestamp, keyed by the table's own document in `_tables`, so the counts are what the
 * deployment wrote, system tables included. The log is read once the backend has stopped: the
 * backend's SQLite keeps a rollback journal, so a reader beside it takes a lock its writes then
 * refuse (`database is locked`).
 */
export const revisions = (
  database: string,
  spans: readonly Span[],
): Map<string, Record<string, number>> => {
  const out = new Map<string, Record<string, number>>();
  if (!existsSync(database)) return out;
  const connection = new DatabaseSync(database);
  try {
    const names = new Map<string, string>();
    const statement = connection.prepare(
      "SELECT id, json_value FROM documents WHERE id IN (SELECT DISTINCT table_id FROM documents)",
    );
    for (const row of statement.all()) {
      let name = "?";
      try {
        const decoded: unknown = JSON.parse(bytes(row.json_value));
        if (record(decoded) && typeof decoded.name === "string") name = decoded.name;
      } catch {}
      names.set(hex(row.id), name);
    }
    const counts = connection.prepare(
      "SELECT table_id, COUNT(*) AS count FROM documents WHERE ts >= ? AND ts <= ? GROUP BY table_id",
    );
    for (const { name, from, to } of spans) {
      const tables = new Map<string, number>();
      for (const row of counts.all(from, to)) {
        const table = names.get(hex(row.table_id)) ?? "?";
        tables.set(table, (tables.get(table) ?? 0) + Number(row.count));
      }
      out.set(name, Object.fromEntries([...tables].sort(([, a], [, b]) => b - a)));
    }
  } finally {
    connection.close();
  }
  return out;
};

/** An int64 as Convex's JSON spells it (`{"$integer": base64 of its 8 little-endian bytes}`). */
const integer = (value: unknown): bigint | undefined =>
  record(value) && typeof value.$integer === "string"
    ? Buffer.from(value.$integer, "base64").readBigInt64LE(0)
    : undefined;

/**
 * Every search mark the backend ever committed, read from
 * its log once it stopped, deleted marks included: how many there were, and how many committed with
 * another mark of their field inside their gap `(snap, ts)`. The rules hold every gap empty, since
 * every version writer reads the head and the row validated; a mark in a gap is the history a
 * floor's fixpoint (G1) would guard.
 */
export const gaps = (database: string): { marks: number; fields: number; gapped: number } => {
  const empty = { marks: 0, fields: 0, gapped: 0 };
  if (!existsSync(database)) return empty;
  const connection = new DatabaseSync(database);
  try {
    const tables: string[] = [];
    const statement = connection.prepare(
      "SELECT id, json_value FROM documents WHERE id IN (SELECT DISTINCT table_id FROM documents)",
    );
    for (const row of statement.all()) {
      try {
        const decoded: unknown = JSON.parse(bytes(row.json_value));
        if (record(decoded) && decoded.name === "searchMarks") tables.push(hex(row.id));
      } catch {}
    }
    const fields = new Map<string, Map<string, { ts: bigint; snap: bigint }>>();
    const revisions = connection.prepare(
      "SELECT id, json_value FROM documents WHERE hex(table_id) = upper(?) ORDER BY ts",
    );
    for (const table of tables)
      for (const row of revisions.all(table)) {
        if (row.json_value === null) continue;
        const decoded: unknown = JSON.parse(bytes(row.json_value));
        if (!record(decoded) || typeof decoded.field !== "string") continue;
        const snap = integer(decoded.snap);
        const ts = integer(decoded.ts);
        if (snap === undefined || ts === undefined) continue;
        const marks = fields.get(decoded.field) ?? new Map();
        marks.set(hex(row.id), { ts, snap });
        fields.set(decoded.field, marks);
      }
    let marks = 0;
    let gapped = 0;
    for (const held of fields.values()) {
      const sorted = [...held.values()].sort((a, b) => (a.ts < b.ts ? -1 : a.ts > b.ts ? 1 : 0));
      marks += sorted.length;
      for (const [at, mark] of sorted.entries()) {
        const before = sorted[at - 1];
        if (before !== undefined && before.ts > mark.snap) gapped += 1;
      }
    }
    return { marks, fields: fields.size, gapped };
  } finally {
    connection.close();
  }
};
