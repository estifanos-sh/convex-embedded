import { convexToJson } from "convex/values";
import type { Value } from "convex/values";
import { readPointer } from "../lib/pointer";
import { hashValue } from "../lib/hash";
import { normalizeMutationResult } from "../contract/result";
import { validatorIdReferences, validatorIdValues, type ValidatorIdReference } from "../schema/id";
import type { RuntimeStorageWriter, TableDef, WriteBatch } from "../storage/types";
import type { BaseVersion, ReadBound, ReadTracker } from "./query";
import type { RunnableFunction } from "./registry";

export type ReadWitness =
  | {
      kind: "point";
      table: string;
      rowId: string;
      plainHash: string;
      merge: Extract<BaseVersion, { id: string }>["merge"];
    }
  | {
      kind: "range";
      table: string;
      index: string;
      equality: Extract<BaseVersion, { index: string }>["equality"];
      limit?: number;
      lower?: ReadBound;
      upper?: ReadBound;
      order: "asc" | "desc";
      membersHash: string;
      members: string[];
      memberHashes: string[];
    };

export function readWitness(base: BaseVersion): ReadWitness {
  if ("id" in base) {
    return {
      kind: "point",
      table: base.table,
      rowId: base.id,
      plainHash: base.contentHash,
      merge: base.merge,
    };
  }
  return {
    kind: "range",
    table: base.table,
    index: base.index,
    equality: base.equality,
    limit: base.limit,
    lower: base.lower,
    upper: base.upper,
    order: base.order,
    membersHash: base.membersHash,
    members: base.members,
    memberHashes: base.memberHashes,
  };
}

export async function resultHash(
  store: RuntimeStorageWriter,
  fn: RunnableFunction,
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
  const references = validatorIdReferences(fn.returns ?? fn.returnsJson, value);
  const hostedIds: Record<string, string> = {};
  for (const reference of references) {
    const id = pointerRead(value, reference);
    if (id === undefined || inserted.has(id)) continue;
    const mapping = await store.id.read(reference.table, id);
    if (mapping?.mapping === "mapped") hostedIds[reference.path] = mapping.convexId;
  }
  return await hashValue(
    normalizeMutationResult(
      value,
      mutationId,
      inserts,
      schedules,
      uploads,
      references,
      hostedIds,
      mergeFields,
      validatorIdValues(fn.args ?? fn.argsJson, args),
    ),
  );
}

function pointerRead(value: unknown, reference: ValidatorIdReference): string | undefined {
  const current = readPointer(value, reference.path);
  return typeof current === "string" ? current : undefined;
}

function wireAfterImage(table: TableDef | undefined, data: Record<string, unknown>): unknown {
  const omitted = [
    ...(table?.mergeFields ?? []).map(({ field }) => field),
    ...(table?.localFields ?? []).map(({ field }) => field),
  ];
  if (omitted.length === 0) return convexToJson(data as Value);
  const projected = { ...data };
  for (const field of omitted) deleteFieldPath(projected, field.split("."));
  return convexToJson(projected as Value);
}

function deleteFieldPath(value: Record<string, unknown>, [head, ...tail]: readonly string[]): void {
  if (head === undefined) return;
  if (tail.length === 0) {
    delete value[head];
    return;
  }
  const child = value[head];
  if (typeof child === "object" && child !== null && !Array.isArray(child)) {
    const branch = { ...(child as Record<string, unknown>) };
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

export function createReadSetCollector(): { tracker: ReadTracker; readSet(): BaseVersion[] } {
  const points = new Map<string, Extract<BaseVersion, { id: string }>>();
  const ranges: Extract<BaseVersion, { members: string[] }>[] = [];
  return {
    tracker: {
      table: () => {},
      point: (base) => {
        const key = `${base.table}\u0000${base.id}`;
        const prior = points.get(key);
        if (prior === undefined || base.version > prior.version) {
          points.set(key, base);
          return;
        }
        if (base.version !== prior.version) return;
        for (const witness of base.merge) {
          if (!prior.merge.some(({ field }) => field === witness.field)) prior.merge.push(witness);
        }
      },
      range: (range, members, memberHashes, membersHash, version) => {
        ranges.push({ ...range, members, memberHashes, membersHash, version });
      },
    },
    readSet: () => [...points.values(), ...ranges],
  };
}
