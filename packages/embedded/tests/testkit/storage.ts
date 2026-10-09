import { compareValues, type Value } from "convex/values";
import type {
  CommitResult,
  WriteBatch,
  IdMapping,
  MutationCall,
  MutationRecord,
  ReadSpec,
  StoredDoc,
  StoreSchema,
} from "../../src/storage/types";

export function committedBatch(batch: WriteBatch, commitSeq: number): CommitResult {
  return {
    changedTables: [...new Set([...batch.docWrites, ...batch.deletes].map((write) => write.table))],
    changes: [
      ...batch.docWrites.map((write) => ({
        id: write.id,
        op: "write" as const,
        row: { ...write.data, _id: write.id, _creationTime: write.creationTime },
        table: write.table,
      })),
      ...batch.deletes.map((deleted) => ({
        id: deleted.id,
        op: "delete" as const,
        table: deleted.table,
      })),
    ],
    commitSeq,
  };
}

export function mutationStorage(records: Map<string, MutationRecord & MutationCall>) {
  return {
    commit(mutationId: string, commitSeq: number, result: MutationRecord["result"]): void {
      const record = records.get(mutationId);
      if (!record) throw new Error(`mutation disappeared during commit: ${mutationId}`);
      record.commitSeq = commitSeq;
      record.result = result;
      record.status = "committed";
    },
    write: (call: MutationCall): Promise<MutationRecord> => {
      const existing = records.get(call.mutationId);
      if (existing) {
        if (compareValues(existing.args, call.args) !== 0 || existing.name !== call.name) {
          throw new Error(`mutation id reused with different call: ${call.mutationId}`);
        }
        return Promise.resolve(existing);
      }
      const record: MutationRecord & MutationCall = {
        args: call.args,
        mutationId: call.mutationId,
        name: call.name,
        status: "accepted",
      };
      records.set(call.mutationId, record);
      return Promise.resolve(record);
    },
    fail: (mutationId: string, error: string): Promise<void> => {
      const record = records.get(mutationId);
      if (record) {
        record.error = error;
        record.status = "failed";
      }
      return Promise.resolve();
    },
  };
}

export function emptyMergeStorage() {
  return {
    manifest: { read: () => Promise.resolve(undefined) },
    materialize: { read: () => Promise.resolve([]) },
    value: { read: () => Promise.resolve(undefined) },
    writer: {
      read: (): Promise<never> => Promise.reject(new Error("this store holds no merge field")),
    },
  };
}

export function idStorage(mappings: Map<string, IdMapping>) {
  return {
    write: (mapping: IdMapping): Promise<void> => {
      mappings.set(`${mapping.table}\0${mapping.localId}`, { ...mapping });
      return Promise.resolve();
    },
    read: (table: string, localId: string): Promise<IdMapping | undefined> => {
      const mapping = mappings.get(`${table}\0${localId}`);
      return Promise.resolve(mapping ? { ...mapping } : undefined);
    },
    hosted: {
      read: (table: string, convexId: string): Promise<IdMapping | undefined> =>
        Promise.resolve(hostedMapping(mappings.values(), table, convexId)),
    },
    page: {
      read: (table: string): Promise<IdMapping[]> =>
        Promise.resolve(
          [...mappings.values()]
            .filter((mapping) => mapping.table === table)
            .map((item) => ({
              ...item,
            })),
        ),
    },
    delete: (table: string, localId: string): Promise<void> => {
      mappings.delete(`${table}\0${localId}`);
      return Promise.resolve();
    },
  };
}

/** The table's rows within the read's bounds, in its index order, as the store answers them. */
export function orderedRows(
  schema: StoreSchema,
  docs: Iterable<StoredDoc>,
  spec: ReadSpec,
): StoredDoc[] {
  const index = spec.index
    ? schema.tables.find((t) => t.name === spec.table)?.indexes.find((i) => i.name === spec.index)
    : undefined;
  const fields = [...(index?.fields ?? [])];
  for (const field of ["_creationTime", "_id"]) if (!fields.includes(field)) fields.push(field);
  const dir = spec.order === "desc" ? -1 : 1;
  const at = (doc: StoredDoc, field: string): unknown =>
    field.split(".").reduce<unknown>((cur, seg) => (cur as Record<string, unknown>)?.[seg], doc);
  const holds = (doc: StoredDoc): boolean =>
    (spec.bounds ?? []).every((bound, position) => {
      const value = at(doc, fields[position] ?? "") as Value;
      if (bound.kind === "eq") return compareValues(value, bound.value as Value) === 0;
      const low =
        bound.lowerInclusive === undefined ? 1 : compareValues(value, bound.lower as Value);
      const high =
        bound.upperInclusive === undefined ? -1 : compareValues(value, bound.upper as Value);
      return (
        (bound.lowerInclusive === true ? low >= 0 : low > 0) &&
        (bound.upperInclusive === true ? high <= 0 : high < 0)
      );
    });
  return [...docs]
    .filter((doc) => doc._id.startsWith(`${spec.table}|`) && holds(doc))
    .sort((a, b) => {
      for (const field of fields) {
        const c = compareValues(at(a, field) as Value, at(b, field) as Value);
        if (c !== 0) return dir * c;
      }
      return 0;
    });
}

/** The mapping `convexId` names among `mappings`: its live one, else the deleted one created last. */
export function hostedMapping(
  mappings: Iterable<IdMapping>,
  table: string,
  convexId: string,
): IdMapping | undefined {
  let deleted: IdMapping | undefined;
  for (const mapping of mappings) {
    if (mapping.mapping === "local") continue;
    if (mapping.table !== table || mapping.convexId !== convexId) continue;
    if (mapping.mapping === "mapped") return { ...mapping };
    const later =
      deleted === undefined ||
      mapping.createdTime > deleted.createdTime ||
      (mapping.createdTime === deleted.createdTime && mapping.localId > deleted.localId);
    if (later) deleted = mapping;
  }
  return deleted === undefined ? undefined : { ...deleted };
}
