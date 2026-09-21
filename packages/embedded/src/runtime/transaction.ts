import type { GenericDataModel } from "convex/server";
import type { OneDocWriteCommit, WriteBatch } from "../storage/types";
import type { DisclosureMap } from "../schema/disclosure";
import { Value } from "./value";
import { Change } from "./change";
import type { Core } from "./core";
import { Writer, type RevisionRestore, type WriterSnapshot } from "./database";
import type { ReadTracker } from "./query";
import { ROOT_INSTANCE, type RuntimeScope } from "./registry";

export interface ScopedMutationBatch {
  batch: WriteBatch;
  change: Change | undefined;
  rootBatch: WriteBatch;
}

export interface TransactionSnapshot {
  revisionRestores: number;
  writers: Map<string, WriterSnapshot>;
}

export interface TransactionOptions {
  placement: "replicated" | "local";
  tracker?: ReadTracker;
  disclosure?: DisclosureMap;
}

const LISTS = [
  "mergeOps",
  "mergeOnlyIds",
  "mergeRestores",
  "dataOnlyIds",
  "deletes",
  "freshIds",
  "idMappings",
  "localFieldWrites",
  "localFieldDeletes",
  "docWrites",
] as const;

function joined(batch: WriteBatch, list: (typeof LISTS)[number]): object[] {
  const rows: object[] = (batch[list] ??= []);
  return rows;
}

/** One mutation's writes across every scope it touched, joined into a single commit. */
export class Transaction {
  private readonly writers = new Map<string, Writer<GenericDataModel>>();
  private readonly revisionRestores: RevisionRestore[] = [];

  constructor(
    private readonly core: Pick<Core, "store" | "scope" | "registry">,
    private readonly options: TransactionOptions,
  ) {}

  /** The batch with every pending commit timestamp settled to the one the commit assigned. */
  static resolve(batch: WriteBatch, timestamp: bigint): void {
    for (const write of batch.docWrites) write.data = Value.resolve(write.data, timestamp);
    for (const write of batch.localFieldWrites ?? []) {
      write.value = Value.resolve(write.value, timestamp);
    }
  }

  writer(scope: RuntimeScope): Writer<GenericDataModel> {
    let existing = this.writers.get(scope.instancePath);
    if (!existing) {
      const root = scope.instancePath === ROOT_INSTANCE;
      existing = new Writer<GenericDataModel>(
        this.core.store,
        scope.schema,
        this.core.registry.ids,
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

  revisionRestore(expectation: RevisionRestore): void {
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

  /** Every scope's writes as one batch; the store's table names already tell the scopes apart. */
  batch(watching = false): ScopedMutationBatch {
    const change = watching ? new Change() : undefined;
    const batch: WriteBatch = { deletes: [], docWrites: [] };
    let rootBatch = batch;
    for (const [instancePath, w] of this.writers) {
      const scoped = w.batch();
      if (instancePath === ROOT_INSTANCE) rootBatch = scoped;
      change?.add(Change.batch(scoped));
      if (scoped.pendingCommitTs === true) batch.pendingCommitTs = true;
      for (const list of LISTS) {
        const rows: readonly object[] | undefined = scoped[list];
        if (rows?.length) joined(batch, list).push(...rows);
      }
    }
    return { batch, change, rootBatch };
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
      if (current === null) {
        throw new Error("rev.restore must be followed by the matching document replace.");
      }
      const { _id, _creationTime, ...value } = current;
      if (!Value.equal(value, expectation.value)) {
        throw new Error("rev.restore must be followed by the matching document replace.");
      }
    }
  }
}
