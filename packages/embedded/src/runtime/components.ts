import type {
  FieldRef,
  MergeFieldPort,
  RuntimeStorageWriter,
  ReadSpec,
  WriteBatch,
} from "../storage/types";

export type ComponentInstancePath = string;

export const ROOT_INSTANCE: ComponentInstancePath = "";

export function invalidationKey(instancePath: ComponentInstancePath, table: string): string {
  return instancePath === ROOT_INSTANCE ? table : `${instancePath}:${table}`;
}

function physicalTable(instancePath: ComponentInstancePath, table: string): string {
  if (instancePath === ROOT_INSTANCE) return table;
  return `__e_${table}`;
}

export function namespaceStore(
  store: RuntimeStorageWriter,
  instancePath: ComponentInstancePath,
): RuntimeStorageWriter {
  if (instancePath === ROOT_INSTANCE) return store;
  // A store class carries `commit`, `setup`, `clear`, and `close` on its prototype, so the scope
  // delegates through the prototype chain: a spread would drop them and leave the type claiming
  // methods the scoped object does not have.
  const mapScan = (spec: ReadSpec): ReadSpec => ({
    ...spec,
    table: physicalTable(instancePath, spec.table),
  });
  const physical = <T extends FieldRef>(at: T): T => ({
    ...at,
    table: physicalTable(instancePath, at.table),
  });
  const fieldOf =
    (field: MergeFieldPort["field"]): MergeFieldPort["field"] =>
    (at) =>
      field(physical(at));
  const changeOf = (change: MergeFieldPort["change"]): MergeFieldPort["change"] => ({
    list: (at, page) => change.list(physical(at), page),
    cursor: (at) => change.cursor(physical(at)),
  });
  const scoped: Pick<RuntimeStorageWriter, "merge" | "doc" | "key" | "local"> = {
    doc: {
      count: {
        read: (spec) =>
          store.doc.count.read({
            ...spec,
            table: physicalTable(instancePath, spec.table),
          }),
      },
      read: (table, id) => store.doc.read(physicalTable(instancePath, table), id),
      version: {
        read: (table, id) => store.doc.version.read(physicalTable(instancePath, table), id),
      },
      page: {
        read: (spec) => store.doc.page.read(mapScan(spec)),
      },
    },
    merge: {
      manifest: { read: (at) => store.merge.manifest.read(physical(at)) },
      checkpoint: { read: (at, epoch) => store.merge.checkpoint.read(physical(at), epoch) },
      effect: {
        read: (at, effectId) => store.merge.effect.read(physical(at), effectId),
        page: { read: (request) => store.merge.effect.page.read(physical(request)) },
      },
      materialize: {
        read: (table, rowId, ops) =>
          store.merge.materialize.read(physicalTable(instancePath, table), rowId, ops),
      },
      observation: { read: (at) => store.merge.observation.read(physical(at)) },
      value: { read: (at, ops) => store.merge.value.read(physical(at), ops) },
      ...(store.merge.field && store.merge.change
        ? {
            field: fieldOf(store.merge.field),
            change: changeOf(store.merge.change),
          }
        : {}),
    },
    local: undefined,
    key: {
      page: {
        read: (spec) => store.key.page.read(mapScan(spec)),
      },
    },
  };
  return Object.assign(Object.create(store) as RuntimeStorageWriter, scoped);
}

export function namespaceBatch(instancePath: ComponentInstancePath, batch: WriteBatch): WriteBatch {
  if (instancePath === ROOT_INSTANCE) return batch;
  return {
    mergeOps: batch.mergeOps?.map((op) => ({
      ...op,
      table: physicalTable(instancePath, op.table),
    })),
    mergeOnlyIds: batch.mergeOnlyIds?.map((row) => ({
      ...row,
      table: physicalTable(instancePath, row.table),
    })),
    mergeRestores: batch.mergeRestores?.map((restore) => ({
      ...restore,
      table: physicalTable(instancePath, restore.table),
    })),
    deletes: batch.deletes.map((deleted) => ({
      ...deleted,
      table: physicalTable(instancePath, deleted.table),
    })),
    freshIds: batch.freshIds?.map((fresh) => ({
      ...fresh,
      table: physicalTable(instancePath, fresh.table),
    })),
    dataOnlyIds: batch.dataOnlyIds?.map((dataOnly) => ({
      ...dataOnly,
      table: physicalTable(instancePath, dataOnly.table),
    })),
    idMappings: batch.idMappings?.map((mapping) => ({
      ...mapping,
      table: physicalTable(instancePath, mapping.table),
    })),
    localFieldWrites: batch.localFieldWrites?.map((write) => ({
      ...write,
      table: physicalTable(instancePath, write.table),
    })),
    localFieldDeletes: batch.localFieldDeletes?.map((deleted) => ({
      ...deleted,
      table: physicalTable(instancePath, deleted.table),
    })),
    docWrites: batch.docWrites.map((docWrite) => ({
      ...docWrite,
      table: physicalTable(instancePath, docWrite.table),
    })),
    pendingCommitTs: batch.pendingCommitTs,
    schedules: batch.schedules,
  };
}
