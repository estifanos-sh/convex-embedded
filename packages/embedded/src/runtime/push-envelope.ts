import { Value } from "./value";
import { Pointer } from "../lib/pointer";
import { hashFields, hashValue, omitFields } from "../lib/hash";
import { canonicalResult } from "../contract/result";
import {
  pointerPart,
  validatorIdReferences,
  validatorIdValues,
  type ValidatorIdReference,
} from "../schema/id";
import { record } from "../lib/record";
import { owner } from "./doc";
import type { RuntimeStorageWriter, TableDef, WriteBatch } from "../storage/types";
import type { BaseVersion, ReadRange, ReadTracker } from "./query";
import type { Runnable } from "./registry";

export async function resultHash(
  store: RuntimeStorageWriter,
  fn: Pick<Runnable, "argsJson" | "returnsJson">,
  args: unknown,
  value: unknown,
  mutationId: string,
  freshIds: Array<{ table: string; id: string }>,
  schedules: string[],
  uploads: string[],
  mergeFields: ReadonlyMap<string, ReadonlySet<string>>,
): Promise<string> {
  const inserts = freshIds.map((fresh, ordinal) => ({ ...fresh, ordinal }));
  const inserted = new Set(freshIds.map((fresh) => fresh.id));
  const references = validatorIdReferences(fn.returnsJson, value);
  const hostedIds: Record<string, string> = {};
  for (const reference of references) {
    const id = pointerRead(value, reference);
    if (id === undefined || inserted.has(id)) continue;
    const mapping = await store.id.read(reference.table, id);
    if (mapping?.mapping === "mapped") hostedIds[reference.path] = mapping.convexId;
  }
  const typed = new Set(references.map((reference) => reference.path));
  for (const { path, id, table } of untypedIds(value, "")) {
    if (typed.has(path) || inserted.has(id)) continue;
    const mapping = await store.id.read(table, id);
    if (mapping?.mapping === "mapped") hostedIds[path] = mapping.convexId;
  }
  return await hashValue(
    canonicalResult(
      value,
      mutationId,
      inserts,
      schedules,
      uploads,
      references,
      hostedIds,
      mergeFields,
      validatorIdValues(fn.argsJson, args),
    ),
  );
}

/**
 * Every local id a result names by pointer path, whether or not its validator types it: the
 * deployment answers each with the hosted id it maps to.
 */
function* untypedIds(
  value: unknown,
  path: string,
): Generator<{ path: string; id: string; table: string }> {
  if (typeof value === "string") {
    const table = owner(value);
    if (table !== undefined) yield { path, id: value, table };
    return;
  }
  if (Array.isArray(value)) {
    for (const [index, item] of value.entries()) yield* untypedIds(item, `${path}/${index}`);
    return;
  }
  const fields = record(value);
  if (fields === undefined || value instanceof ArrayBuffer) return;
  for (const [key, child] of Object.entries(fields)) {
    yield* untypedIds(child, `${path}/${pointerPart(key)}`);
  }
}

function pointerRead(value: unknown, reference: ValidatorIdReference): string | undefined {
  const current = Pointer.read(value, reference.path);
  return typeof current === "string" ? current : undefined;
}

function wireAfterImage(table: TableDef | undefined, data: Record<string, unknown>): unknown {
  const omitted = [
    ...(table?.mergeFields ?? []).map(({ field }) => field),
    ...(table?.localFields ?? []).map(({ field }) => field),
  ];
  return Value.json(omitted.length === 0 ? data : omitFields(data, omitted));
}

export function afterImages(
  batch: WriteBatch,
  tables: ReadonlyMap<string, TableDef>,
): Array<
  | { content: "value"; table: string; rowId: string; value: unknown; creationTime: number }
  | { content: "deleted"; table: string; rowId: string }
> {
  const candidates = new Map<
    string,
    | { content: "value"; table: string; rowId: string; value: unknown; creationTime: number }
    | { content: "deleted"; table: string; rowId: string }
  >();
  const mergeOnly = new Set((batch.mergeOnlyIds ?? []).map((row) => `${row.table}\u0000${row.id}`));
  for (const docWrite of batch.docWrites) {
    if (mergeOnly.has(`${docWrite.table}\u0000${docWrite.id}`)) continue;
    candidates.set(`${docWrite.table}\u0000${docWrite.id}`, {
      content: "value",
      table: docWrite.table,
      rowId: docWrite.id,
      value: wireAfterImage(tables.get(docWrite.table), docWrite.data),
      creationTime: docWrite.creationTime,
    });
  }
  for (const deleted of batch.deletes) {
    candidates.set(`${deleted.table}\u0000${deleted.id}`, {
      content: "deleted",
      table: deleted.table,
      rowId: deleted.id,
    });
  }
  return Array.from(candidates.values());
}

/**
 * The read set a pushed mutation witnessed: one base per point read, narrowed to the fields the
 * mutation read or wrote, and every range read.
 */
export class ReadSet implements ReadTracker {
  private readonly points = new Map<string, Extract<BaseVersion, { id: string }>>();
  private readonly ranges: Extract<BaseVersion, { members: string[] }>[] = [];

  table(): void {}

  point(base: Extract<BaseVersion, { id: string }>): void {
    const key = `${base.table}\u0000${base.id}`;
    const prior = this.points.get(key);
    if (prior === undefined || base.version > prior.version) {
      this.points.set(key, base);
      return;
    }
    if (base.version !== prior.version) return;
    for (const witness of base.merge) {
      if (!prior.merge.some(({ field }) => field === witness.field)) prior.merge.push(witness);
    }
  }

  field(table: string, id: string, field: string | undefined): void {
    const point = this.points.get(`${table}\u0000${id}`);
    if (point === undefined || point.fields === "row") return;
    if (field === undefined) point.fields = "row";
    else point.fields.add(field);
  }

  range(
    range: ReadRange,
    members: string[],
    memberHashes: string[],
    membersHash: string,
    version: number,
  ): void {
    this.ranges.push({ ...range, members, memberHashes, membersHash, version });
  }

  /** Every base as the push envelope carries it: one point per row, then every range. */
  async witnesses(): Promise<unknown[]> {
    const points = await Promise.all(
      [...this.points.values()].map(async ({ table, id, row, omitted, fields, merge }) => {
        const read = fields === "row" ? undefined : [...fields].sort();
        return {
          kind: "point",
          table,
          rowId: id,
          plainHash: await hashFields(row, read, omitted),
          ...(read === undefined ? {} : { fields: read }),
          merge,
        };
      }),
    );
    return [
      ...points,
      ...this.ranges.map(({ version: _version, ...range }) => ({ kind: "range", ...range })),
    ];
  }
}
