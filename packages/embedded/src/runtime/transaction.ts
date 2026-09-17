import type { GenericDataModel } from "convex/server";
import type { OneDocWriteCommit, RuntimeStorageWriter, WriteBatch } from "../storage/types";
import { equals } from "./codec";
import {
  batchInvalidationKeys,
  namespaceBatch,
  namespaceStore,
  ROOT_INSTANCE,
  type ComponentInstancePath,
} from "./components";
import { createWriter } from "./database";
import type { RuntimeScope } from "./registry";

export interface RevisionRestoreExpectation {
  deleted: boolean;
  rowId: string;
  table: string;
  value?: Record<string, unknown>;
}

export interface ScopedMutationBatch {
  batch: WriteBatch;
  dataOnlyDocIds?: Map<string, Set<string>>;
  rootBatch: WriteBatch;
  touchedKeys: string[];
}

interface ScopedMutationSnapshot {
  revisionRestores: number;
  writers: Map<ComponentInstancePath, ReturnType<ReturnType<typeof createWriter>["snapshot"]>>;
}

export interface ScopedMutationTransaction {
  oneDocWrite(): OneDocWriteCommit | undefined;
  revisionRestore(expectation: RevisionRestoreExpectation): void;
  restore(snapshot: ScopedMutationSnapshot): void;
  snapshot(): ScopedMutationSnapshot;
  toBatch(watching?: boolean): ScopedMutationBatch;
  validateRevisionRestores(): Promise<void>;
  writer(scope: RuntimeScope): ReturnType<typeof createWriter>;
}

export function createMutationTransaction(
  store: RuntimeStorageWriter,
  rootScope: RuntimeScope,
  placement: "replicated" | "local",
  readSetTracker?: Parameters<typeof createWriter>[2],
  disclosure?: Parameters<typeof createWriter>[4],
): ScopedMutationTransaction {
  const writers = new Map<ComponentInstancePath, ReturnType<typeof createWriter>>();
  const revisionRestores: RevisionRestoreExpectation[] = [];
  const writer = (scope: RuntimeScope): ReturnType<typeof createWriter> => {
    let existing = writers.get(scope.instancePath);
    if (!existing) {
      existing = createWriter<GenericDataModel>(
        namespaceStore(store, scope.instancePath),
        scope.schema,
        scope.instancePath === ROOT_INSTANCE ? readSetTracker : undefined,
        placement === "local" ? "device" : "replicated",
        scope.instancePath === ROOT_INSTANCE ? disclosure : undefined,
      );
      writers.set(scope.instancePath, existing);
    }
    return existing;
  };
  return {
    oneDocWrite() {
      if (writers.size !== 1) return undefined;
      return writers.get(ROOT_INSTANCE)?.oneDocWrite();
    },
    revisionRestore(expectation) {
      revisionRestores.push(expectation);
    },
    restore(snapshot) {
      for (const instancePath of writers.keys()) {
        if (!snapshot.writers.has(instancePath)) writers.delete(instancePath);
      }
      for (const [instancePath, writerSnapshot] of snapshot.writers) {
        writers.get(instancePath)?.restore(writerSnapshot);
      }
      revisionRestores.length = snapshot.revisionRestores;
    },
    snapshot() {
      return {
        revisionRestores: revisionRestores.length,
        writers: new Map([...writers].map(([instancePath, w]) => [instancePath, w.snapshot()])),
      };
    },
    toBatch(watching = false) {
      if (writers.size === 1) {
        const rootWriter = writers.get(ROOT_INSTANCE);
        if (rootWriter) {
          const batch = rootWriter.toBatch();
          return {
            batch,
            dataOnlyDocIds: watching ? rootBatchDataOnlyDocIds(batch) : undefined,
            rootBatch: batch,
            touchedKeys: watching ? rootBatchInvalidationKeys(batch) : [],
          };
        }
      }
      const touchedKeys = new Set<string>();
      const crdtOps: NonNullable<WriteBatch["crdtOps"]> = [];
      const crdtOnlyIds: NonNullable<WriteBatch["crdtOnlyIds"]> = [];
      const crdtRestores: NonNullable<WriteBatch["crdtRestores"]> = [];
      const docWrites: WriteBatch["docWrites"] = [];
      const deletes: WriteBatch["deletes"] = [];
      const freshIds: NonNullable<WriteBatch["freshIds"]> = [];
      const dataOnlyIds: NonNullable<WriteBatch["dataOnlyIds"]> = [];
      const idMappings: NonNullable<WriteBatch["idMappings"]> = [];
      const localFieldWrites: NonNullable<WriteBatch["localFieldWrites"]> = [];
      const localFieldDeletes: NonNullable<WriteBatch["localFieldDeletes"]> = [];
      let pendingCommitTs = false;
      let rootBatch: WriteBatch = { deletes: [], docWrites: [] };
      for (const [instancePath, w] of writers) {
        const batch = w.toBatch();
        pendingCommitTs ||= batch.pendingCommitTs === true;
        if (instancePath === ROOT_INSTANCE) rootBatch = batch;
        if (watching) {
          for (const key of batchInvalidationKeys(instancePath, batch)) touchedKeys.add(key);
        }
        const namespaced = namespaceBatch(instancePath, batch);
        docWrites.push(...namespaced.docWrites);
        deletes.push(...namespaced.deletes);
        crdtOps.push(...(namespaced.crdtOps ?? []));
        crdtOnlyIds.push(...(namespaced.crdtOnlyIds ?? []));
        crdtRestores.push(...(namespaced.crdtRestores ?? []));
        freshIds.push(...(namespaced.freshIds ?? []));
        dataOnlyIds.push(...(namespaced.dataOnlyIds ?? []));
        idMappings.push(...(namespaced.idMappings ?? []));
        localFieldWrites.push(...(namespaced.localFieldWrites ?? []));
        localFieldDeletes.push(...(namespaced.localFieldDeletes ?? []));
      }
      return {
        batch: {
          crdtOnlyIds,
          crdtOps,
          crdtRestores,
          dataOnlyIds,
          deletes,
          freshIds,
          idMappings,
          localFieldWrites,
          localFieldDeletes,
          docWrites,
          pendingCommitTs,
        },
        rootBatch,
        touchedKeys: watching ? [...touchedKeys] : [],
      };
    },
    async validateRevisionRestores() {
      if (revisionRestores.length === 0) return;
      const db = writer(rootScope).db;
      for (const expectation of revisionRestores) {
        const current = (await db.get(
          expectation.table as never,
          expectation.rowId as never,
        )) as Record<string, unknown> | null;
        if (expectation.deleted) {
          if (current !== null) {
            throw new Error("rev.restore must be followed by the matching document delete.");
          }
          continue;
        }
        if (current === null || !equals(documentValue(current), expectation.value)) {
          throw new Error("rev.restore must be followed by the matching document replace.");
        }
      }
    },
    writer,
  };
}

export function rootBatchInvalidationKeys(batch: WriteBatch): string[] {
  const keys: string[] = [];
  const seen = new Set<string>();
  const add = (table: string): void => {
    if (seen.has(table)) return;
    seen.add(table);
    keys.push(table);
  };
  for (const docWrite of batch.docWrites) add(docWrite.table);
  for (const deleted of batch.deletes) add(deleted.table);
  for (const write of batch.localFieldWrites ?? []) add(write.table);
  for (const deleted of batch.localFieldDeletes ?? []) add(deleted.table);
  return keys;
}

export function rootBatchDataOnlyDocIds(batch: WriteBatch): Map<string, Set<string>> | undefined {
  if (batch.docWrites.length === 0 || batch.deletes.length > 0) return undefined;
  if ((batch.crdtOps?.length ?? 0) > 0) return undefined;
  if ((batch.freshIds?.length ?? 0) > 0) return undefined;
  if ((batch.localFieldWrites?.length ?? 0) > 0) return undefined;
  if ((batch.localFieldDeletes?.length ?? 0) > 0) return undefined;
  const dataOnlyIds = batch.dataOnlyIds ?? [];
  if (dataOnlyIds.length !== batch.docWrites.length) return undefined;
  const marked = new Set(dataOnlyIds.map((row) => `${row.table}\0${row.id}`));
  const byTable = new Map<string, Set<string>>();
  for (const docWrite of batch.docWrites) {
    if (!marked.has(`${docWrite.table}\0${docWrite.id}`)) return undefined;
    let ids = byTable.get(docWrite.table);
    if (!ids) {
      ids = new Set<string>();
      byTable.set(docWrite.table, ids);
    }
    ids.add(docWrite.id);
  }
  return byTable;
}

function documentValue(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}
