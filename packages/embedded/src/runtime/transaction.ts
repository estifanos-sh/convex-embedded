import type { GenericDataModel } from "convex/server";
import type {
  DeleteIn,
  DocWrite,
  IdMapping,
  MergeOp,
  MergeRestore,
  OneDocWriteCommit,
  StoredDoc,
  WriteBatch,
} from "../storage/types";
import type { DisclosureMap } from "../schema/disclosure";
import { Value } from "./value";
import { Change } from "./change";
import type { Core } from "./core";
import { Writer } from "./database";
import type { ReadTracker } from "./query";
import { ROOT_INSTANCE, type RuntimeScope } from "./registry";

export interface StagedWrite {
  mergeOnly: boolean;
  dataOnly: boolean;
  input: DocWrite;
}

export interface LocalFieldWrite {
  table: string;
  id: string;
  field: string;
  value: unknown;
  pendingCommitTs?: true;
}

export interface RevisionRestore {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
}

export interface ScopedMutationBatch {
  batch: WriteBatch;
  change: Change | undefined;
  rootBatch: WriteBatch;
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

/** Everything one scope's writer has staged; the batch the store commits is read from it. */
export class Staged {
  docWrites = new Map<string, Map<string, StagedWrite>>();
  deletes = new Map<string, Set<string>>();
  mergeOps: MergeOp[] = [];
  mergeRestores: MergeRestore[] = [];
  freshIds: DeleteIn[] = [];
  idMappings: IdMapping[] = [];
  localFieldWrites = new Map<string, LocalFieldWrite>();
  localFieldDeletes = new Map<string, { table: string; id: string; field: string }>();
  deviceViews = new Map<string, Map<string, StoredDoc>>();
  revisionRestores = new Map<string, RevisionRestore>();
  pendingCommitTsCount = 0;

  clone(): Staged {
    const copy = new Staged();
    copy.docWrites = new Map([...this.docWrites].map(([table, map]) => [table, new Map(map)]));
    copy.deletes = new Map([...this.deletes].map(([table, ids]) => [table, new Set(ids)]));
    copy.mergeOps = [...this.mergeOps];
    copy.mergeRestores = [...this.mergeRestores];
    copy.freshIds = [...this.freshIds];
    copy.idMappings = [...this.idMappings];
    copy.localFieldWrites = new Map(this.localFieldWrites);
    copy.localFieldDeletes = new Map(this.localFieldDeletes);
    copy.deviceViews = new Map(
      [...this.deviceViews].map(([table, docs]) => [table, new Map(docs)]),
    );
    copy.revisionRestores = new Map(this.revisionRestores);
    copy.pendingCommitTsCount = this.pendingCommitTsCount;
    return copy;
  }

  batch(): WriteBatch {
    const docWrites: DocWrite[] = [];
    const mergeOnlyIds: DeleteIn[] = [];
    const dataOnlyIds: DeleteIn[] = [];
    for (const map of this.docWrites.values()) {
      for (const entry of map.values()) {
        docWrites.push(entry.input);
        const row = { table: entry.input.table, id: entry.input.id };
        if (entry.mergeOnly) mergeOnlyIds.push(row);
        if (entry.dataOnly) dataOnlyIds.push(row);
      }
    }
    const deletes: DeleteIn[] = [];
    for (const [table, ids] of this.deletes) {
      for (const id of ids) deletes.push({ table, id });
    }
    return {
      mergeOps: [...this.mergeOps],
      mergeOnlyIds,
      mergeRestores: [...this.mergeRestores],
      dataOnlyIds,
      deletes,
      freshIds: [...this.freshIds],
      idMappings: [...this.idMappings],
      localFieldDeletes: [...this.localFieldDeletes.values()],
      localFieldWrites: [...this.localFieldWrites.values()],
      docWrites,
      ...(this.pendingCommitTsCount > 0 ? { pendingCommitTs: true } : {}),
    };
  }

  oneDocWrite(): OneDocWriteCommit | undefined {
    if (
      this.mergeOps.length > 0 ||
      this.mergeRestores.length > 0 ||
      this.idMappings.length > 0 ||
      this.localFieldWrites.size > 0 ||
      this.localFieldDeletes.size > 0 ||
      this.deletes.size > 0 ||
      this.docWrites.size !== 1
    ) {
      return undefined;
    }
    const [entries] = this.docWrites.values();
    if (entries?.size !== 1) return undefined;
    const [entry] = entries.values();
    if (!entry || entry.input.pendingCommitTs === true) return undefined;
    const { freshIds } = this;
    const fresh =
      freshIds.length === 0
        ? false
        : freshIds.length === 1 &&
            freshIds[0]?.table === entry.input.table &&
            freshIds[0].id === entry.input.id
          ? true
          : undefined;
    if (fresh === undefined) return undefined;
    return { dataOnly: entry.dataOnly, fresh, docWrite: entry.input };
  }
}

/** One mutation's writes across every scope it touched, joined into a single commit. */
export class Transaction {
  private readonly writers = new Map<string, Writer<GenericDataModel>>();
  private readonly scopes = new Map<string, Staged>();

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
        this.staged(scope),
        root ? this.options.tracker : undefined,
        this.options.placement === "local" ? "device" : "replicated",
        root ? this.options.disclosure : undefined,
      );
      this.writers.set(scope.instancePath, existing);
    }
    return existing;
  }

  staged(scope: RuntimeScope): Staged {
    let existing = this.scopes.get(scope.instancePath);
    if (!existing) this.scopes.set(scope.instancePath, (existing = new Staged()));
    return existing;
  }

  oneDocWrite(): OneDocWriteCommit | undefined {
    if (this.scopes.size !== 1) return undefined;
    return this.scopes.get(ROOT_INSTANCE)?.oneDocWrite();
  }

  restore(snapshot: Map<string, Staged>): void {
    for (const [instancePath, staged] of this.scopes) {
      Object.assign(staged, (snapshot.get(instancePath) ?? new Staged()).clone());
    }
  }

  snapshot(): Map<string, Staged> {
    return new Map(
      [...this.scopes].map(([instancePath, staged]) => [instancePath, staged.clone()]),
    );
  }

  /** Every scope's writes as one batch; the store's table names already tell the scopes apart. */
  batch(watching = false): ScopedMutationBatch {
    const change = watching ? new Change() : undefined;
    const batch: WriteBatch = { deletes: [], docWrites: [] };
    let rootBatch = batch;
    for (const [instancePath, staged] of this.scopes) {
      const scoped = staged.batch();
      if (instancePath === ROOT_INSTANCE) rootBatch = scoped;
      change?.add(Change.batch(scoped));
      if (scoped.pendingCommitTs === true) batch.pendingCommitTs = true;
      for (const list of LISTS) {
        const rows: readonly object[] | undefined = scoped[list];
        if (rows?.length) {
          const joined: object[] = (batch[list] ??= []);
          joined.push(...rows);
        }
      }
    }
    return { batch, change, rootBatch };
  }

  /** A restore commits only once the row was replaced or deleted to match the revision. */
  validateRevisionRestores(): void {
    for (const unmet of this.scopes.get(ROOT_INSTANCE)?.revisionRestores.values() ?? []) {
      throw new Error(
        `rev.restore must be followed by the matching document ${unmet.deleted ? "delete" : "replace"}.`,
      );
    }
  }
}
