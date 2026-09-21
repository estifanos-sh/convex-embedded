import { Value } from "./value";
import { record } from "../lib/record";
import { Pointer } from "../lib/pointer";
import { hashValue } from "../lib/hash";
import { canonicalResult } from "../contract/result";
import { validatorIdReferences, validatorIdValues, type ValidatorIdReference } from "../schema/id";
import type { RuntimeStorageWriter, TableDef, WriteBatch } from "../storage/types";
import type { BaseVersion, ReadRange, ReadTracker } from "./query";
import type { Runnable } from "./registry";

export async function resultHash(
  store: RuntimeStorageWriter,
  fn: Runnable,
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

function pointerRead(value: unknown, reference: ValidatorIdReference): string | undefined {
  const current = Pointer.read(value, reference.path);
  return typeof current === "string" ? current : undefined;
}

function wireAfterImage(table: TableDef | undefined, data: Record<string, unknown>): unknown {
  const omitted = [
    ...(table?.mergeFields ?? []).map(({ field }) => field),
    ...(table?.localFields ?? []).map(({ field }) => field),
  ];
  if (omitted.length === 0) return Value.json(data);
  const projected = { ...data };
  for (const field of omitted) deleteFieldPath(projected, field.split("."));
  return Value.json(projected);
}

function deleteFieldPath(value: Record<string, unknown>, [head, ...tail]: readonly string[]): void {
  if (head === undefined) return;
  if (tail.length === 0) {
    delete value[head];
    return;
  }
  const child = record(value[head]);
  if (child !== undefined) {
    const branch = { ...child };
    deleteFieldPath(branch, tail);
    value[head] = branch;
  }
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

/** The read set a pushed mutation witnessed: one base per point read, every range read. */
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
  witnesses(): unknown[] {
    return [
      ...[...this.points.values()].map(({ table, id, contentHash, merge }) => ({
        kind: "point",
        table,
        rowId: id,
        plainHash: contentHash,
        merge,
      })),
      ...this.ranges.map((range) => ({ kind: "range", ...range })),
    ];
  }
}
