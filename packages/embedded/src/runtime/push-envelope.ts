import { Value } from "./value";
import { Pointer } from "../lib/pointer";
import type { JSONValue } from "convex/values";
import { hashDocument, hashFields, hashValue, omitFields } from "../lib/hash";
import { canonicalResult } from "../contract/result";
import {
  pointerPart,
  validatorIdReferences,
  validatorIdValues,
  type ValidatorIdReference,
} from "../schema/id";
import { record } from "../lib/record";
import { owner } from "./doc";
import type { RuntimeStorageWriter, StoredDoc, TableDef, WriteBatch } from "../storage/types";
import type { BaseVersion, ReadTracker } from "./query";
import type { Hosting } from "./hosting";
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
  const omitted = (table?.mergeFields ?? []).map(({ field }) => field);
  return Value.json(omitted.length === 0 ? data : omitFields(data, omitted));
}

type AfterImage =
  | {
      content: "value";
      table: string;
      rowId: string;
      value: unknown;
      collaborative?: Record<string, unknown>;
      creationTime: number;
    }
  | { content: "deleted"; table: string; rowId: string };

/**
 * Each row the batch writes as the write left it: its plain fields, and apart from them the
 * collaborative values the mutation wrote, which a refused write's revision restores.
 */
export function afterImages(
  batch: WriteBatch,
  tables: ReadonlyMap<string, TableDef>,
  written: Iterable<{ table: string; id: string; field: string; value: unknown }> = [],
): AfterImage[] {
  const key = (table: string, id: string) => `${table}\u0000${id}`;
  const collaborative = new Map<string, Record<string, unknown>>();
  for (const { table, id, field, value } of written) {
    const fields = collaborative.get(key(table, id)) ?? {};
    fields[field] = Value.json(value);
    collaborative.set(key(table, id), fields);
  }
  const candidates = new Map<string, AfterImage>();
  for (const docWrite of batch.docWrites) {
    const fields = collaborative.get(key(docWrite.table, docWrite.id));
    candidates.set(key(docWrite.table, docWrite.id), {
      content: "value",
      table: docWrite.table,
      rowId: docWrite.id,
      value: wireAfterImage(tables.get(docWrite.table), docWrite.data),
      ...(fields === undefined ? {} : { collaborative: fields }),
      creationTime: docWrite.creationTime,
    });
  }
  for (const deleted of batch.deletes) {
    candidates.set(key(deleted.table, deleted.id), {
      content: "deleted",
      table: deleted.table,
      rowId: deleted.id,
    });
  }
  return Array.from(candidates.values());
}

/**
 * The read set a pushed mutation witnessed: one base per point read, narrowed to the fields the
 * mutation read or wrote, and every range read, each as the deployment holds what it read.
 */
export class ReadSet implements ReadTracker {
  private readonly points = new Map<string, Extract<BaseVersion, { id: string }>>();
  private readonly ranges: Extract<BaseVersion, { members: readonly StoredDoc[] }>[] = [];
  /** Each collaborative field the mutation writes, which no merge witness names. */
  private readonly unwitnessed = new Set<string>();

  constructor(private readonly hosting: Hosting) {}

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

  range(range: Extract<BaseVersion, { members: readonly StoredDoc[] }>): void {
    this.ranges.push(range);
  }

  written(table: string, id: string, field: string): void {
    this.unwitnessed.add(`${table}\u0000${id}\u0000${field}`);
  }

  /** Every base as the push envelope carries it: one point per row, then every range. */
  async witnesses(): Promise<unknown[]> {
    const { hosting } = this;
    const points = await Promise.all(
      [...this.points.values()].map(async ({ table, id, row, omitted, fields, merge }) => {
        const read = fields === "row" ? undefined : [...fields].sort();
        return {
          kind: "point",
          table,
          rowId: id,
          plainHash: await hashFields(await hosting.row(table, row), read, omitted),
          ...(read === undefined ? {} : { fields: read }),
          merge: merge.filter(
            ({ field }) => !this.unwitnessed.has(`${table}\u0000${id}\u0000${field}`),
          ),
        };
      }),
    );
    const ranges = await Promise.all(
      this.ranges.map(async ({ version: _version, members, omitted, ...range }) => {
        const ids = members.map(({ _id }) => _id);
        const memberHashes = await Promise.all(
          members.map(async (member) =>
            hashDocument(await hosting.row(range.table, member), omitted),
          ),
        );
        const bound = async <B extends { field: string; value: JSONValue; commitTs?: true }>(
          edge: B,
        ): Promise<B> =>
          edge.commitTs === true
            ? edge
            : { ...edge, value: await hosting.value(range.table, edge.field, edge.value) };
        return {
          kind: "range",
          ...range,
          equality: await Promise.all(range.equality.map(bound)),
          ...(range.lower === undefined ? {} : { lower: await bound(range.lower) }),
          ...(range.upper === undefined ? {} : { upper: await bound(range.upper) }),
          members: ids,
          memberHashes,
          membersHash: await hashValue(ids.map((id, index) => ({ id, hash: memberHashes[index] }))),
        };
      }),
    );
    return [...points, ...ranges];
  }
}
