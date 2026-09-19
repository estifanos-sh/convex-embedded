import type { GenericDataModel } from "convex/server";
import type { OneDocWriteCommit, WriteBatch } from "../storage/types";
import { equals } from "./codec";
import { Change } from "./change";
import {
  namespaceBatch,
  namespaceStore,
  ROOT_INSTANCE,
  type ComponentInstancePath,
} from "./components";
import type { Core } from "./core";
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
  change: Change | undefined;
  rootBatch: WriteBatch;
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

export interface MutationTransactionOptions {
  placement: "replicated" | "local";
  tracker?: Parameters<typeof createWriter>[2];
  disclosure?: Parameters<typeof createWriter>[4];
}

export function createMutationTransaction(
  core: Pick<Core, "store" | "scope">,
  options: MutationTransactionOptions,
): ScopedMutationTransaction {
  const { store } = core;
  const writers = new Map<ComponentInstancePath, ReturnType<typeof createWriter>>();
  const revisionRestores: RevisionRestoreExpectation[] = [];
  const writer = (scope: RuntimeScope): ReturnType<typeof createWriter> => {
    let existing = writers.get(scope.instancePath);
    if (!existing) {
      existing = createWriter<GenericDataModel>(
        namespaceStore(store, scope.instancePath),
        scope.schema,
        scope.instancePath === ROOT_INSTANCE ? options.tracker : undefined,
        options.placement === "local" ? "device" : "replicated",
        scope.instancePath === ROOT_INSTANCE ? options.disclosure : undefined,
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
            change: watching ? Change.batch(ROOT_INSTANCE, batch) : undefined,
            rootBatch: batch,
          };
        }
      }
      const change = watching ? new Change() : undefined;
      const mergeOps: NonNullable<WriteBatch["mergeOps"]> = [];
      const mergeOnlyIds: NonNullable<WriteBatch["mergeOnlyIds"]> = [];
      const mergeRestores: NonNullable<WriteBatch["mergeRestores"]> = [];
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
        change?.add(Change.batch(instancePath, batch));
        const namespaced = namespaceBatch(instancePath, batch);
        docWrites.push(...namespaced.docWrites);
        deletes.push(...namespaced.deletes);
        mergeOps.push(...(namespaced.mergeOps ?? []));
        mergeOnlyIds.push(...(namespaced.mergeOnlyIds ?? []));
        mergeRestores.push(...(namespaced.mergeRestores ?? []));
        freshIds.push(...(namespaced.freshIds ?? []));
        dataOnlyIds.push(...(namespaced.dataOnlyIds ?? []));
        idMappings.push(...(namespaced.idMappings ?? []));
        localFieldWrites.push(...(namespaced.localFieldWrites ?? []));
        localFieldDeletes.push(...(namespaced.localFieldDeletes ?? []));
      }
      return {
        batch: {
          mergeOnlyIds,
          mergeOps,
          mergeRestores,
          dataOnlyIds,
          deletes,
          freshIds,
          idMappings,
          localFieldWrites,
          localFieldDeletes,
          docWrites,
          pendingCommitTs,
        },
        change,
        rootBatch,
      };
    },
    async validateRevisionRestores() {
      if (revisionRestores.length === 0) return;
      const db = writer(core.scope).db;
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

function documentValue(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}
