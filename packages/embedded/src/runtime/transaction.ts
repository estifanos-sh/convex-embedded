import type { GenericDataModel } from "convex/server";
import type { OneDocWriteCommit, WriteBatch } from "../storage/types";
import type { DisclosureMap } from "../schema/disclosure";
import { equals } from "./codec";
import { Change } from "./change";
import {
  namespaceBatch,
  namespaceStore,
  ROOT_INSTANCE,
  type ComponentInstancePath,
} from "./components";
import type { Core } from "./core";
import { Writer, type WriterSnapshot } from "./database";
import type { ReadTracker } from "./query";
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

export interface TransactionSnapshot {
  revisionRestores: number;
  writers: Map<ComponentInstancePath, WriterSnapshot>;
}

export interface TransactionOptions {
  placement: "replicated" | "local";
  tracker?: ReadTracker;
  disclosure?: DisclosureMap;
}

/** One mutation's writes across every scope it touched, joined into a single commit. */
export class Transaction {
  private readonly writers = new Map<ComponentInstancePath, Writer<GenericDataModel>>();
  private readonly revisionRestores: RevisionRestoreExpectation[] = [];

  constructor(
    private readonly core: Pick<Core, "store" | "scope">,
    private readonly options: TransactionOptions,
  ) {}

  writer(scope: RuntimeScope): Writer<GenericDataModel> {
    let existing = this.writers.get(scope.instancePath);
    if (!existing) {
      const root = scope.instancePath === ROOT_INSTANCE;
      existing = new Writer<GenericDataModel>(
        namespaceStore(this.core.store, scope.instancePath),
        scope.schema,
        root ? this.options.tracker : undefined,
        this.options.placement === "local" ? "device" : "replicated",
        root ? this.options.disclosure : undefined,
      );
      this.writers.set(scope.instancePath, existing);
    }
    return existing;
  }

  oneDocWrite(): OneDocWriteCommit | undefined {
    if (this.writers.size !== 1) return undefined;
    return this.writers.get(ROOT_INSTANCE)?.oneDocWrite();
  }

  revisionRestore(expectation: RevisionRestoreExpectation): void {
    this.revisionRestores.push(expectation);
  }

  restore(snapshot: TransactionSnapshot): void {
    for (const instancePath of this.writers.keys()) {
      if (!snapshot.writers.has(instancePath)) this.writers.delete(instancePath);
    }
    for (const [instancePath, writerSnapshot] of snapshot.writers) {
      this.writers.get(instancePath)?.restore(writerSnapshot);
    }
    this.revisionRestores.length = snapshot.revisionRestores;
  }

  snapshot(): TransactionSnapshot {
    return {
      revisionRestores: this.revisionRestores.length,
      writers: new Map([...this.writers].map(([instancePath, w]) => [instancePath, w.snapshot()])),
    };
  }

  batch(watching = false): ScopedMutationBatch {
    if (this.writers.size === 1) {
      const rootWriter = this.writers.get(ROOT_INSTANCE);
      if (rootWriter) {
        const batch = rootWriter.batch();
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
    for (const [instancePath, w] of this.writers) {
      const batch = w.batch();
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
  }

  async validateRevisionRestores(): Promise<void> {
    if (this.revisionRestores.length === 0) return;
    const rows = this.writer(this.core.scope).rows;
    for (const expectation of this.revisionRestores) {
      const current = await rows.get(expectation.rowId);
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
  }
}

function documentValue(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}
