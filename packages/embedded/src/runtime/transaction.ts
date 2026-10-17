import type { GenericDataModel } from "convex/server";
import type { Value as ConvexValue } from "convex/values";
import type {
  DeleteIn,
  DocWrite,
  FieldWrite,
  IdMapping,
  StoredDoc,
  WriteBatch,
} from "../storage/types";
import { Change } from "./change";
import type { Core } from "./core";
import { Writer } from "./database";
import { Creation } from "./creation";
import { Effects } from "./effects";
import { Journal } from "./journal";
import { Meter } from "./meter";
import { Overlay } from "./overlay";
import { Snapshot } from "./snapshot";
import type { ReadTracker } from "./query";
import { ROOT_INSTANCE, type RuntimeScope } from "./registry";

export interface FieldPatch {
  readonly table: string;
  readonly id: string;
  readonly field: string;
  readonly value: ConvexValue;
}

interface StagedWrite {
  mergeOnly: boolean;
  dataOnly: boolean;
  /** The row as the store keeps it: its plain fields alone. */
  input: DocWrite;
  /** The row as the mutation's own reads find it, its collaborative fields among the rest. */
  shown: DocWrite;
}

interface ScopedMutationBatch {
  batch: WriteBatch;
  change: Change | undefined;
  rootBatch: WriteBatch;
}

interface TransactionOptions {
  placement: "replicated" | "local";
  tracker?: ReadTracker;
}

const LISTS = [
  "fieldWrites",
  "mergeOnlyIds",
  "dataOnlyIds",
  "deletes",
  "freshIds",
  "idMappings",
  "docWrites",
] as const;

/** Everything one scope's writer has staged; the batch the store commits is read from it. */
export class Staged {
  readonly docWrites = new Map<string, Map<string, StagedWrite>>();
  readonly overlays = new Map<string, Overlay>();
  readonly deviceViews = new Map<string, Map<string, StoredDoc>>();
  readonly freshIds: DeleteIn[] = [];
  readonly idMappings: IdMapping[] = [];
  /** Each collaborative field this mutation wrote, with the last value written to it. */
  readonly patches = new Map<string, FieldPatch>();
  /** What the mutation left in each collaborative field it wrote, staged once its handler ends. */
  readonly fieldWrites: FieldWrite[] = [];
  private pendingCommitTs = 0;
  /** The rows `idMappings` names, so a mapping is looked up without scanning them. */
  private readonly mapped = new Set<string>();

  constructor(private readonly journal = new Journal()) {}

  overlay(table: string): Overlay {
    let overlay = this.overlays.get(table);
    if (!overlay) this.overlays.set(table, (overlay = new Overlay()));
    return overlay;
  }

  write(table: string, id: string, entry: StagedWrite | undefined): void {
    let writes = this.docWrites.get(table);
    if (!writes) this.docWrites.set(table, (writes = new Map()));
    const previous = writes.get(id);
    if (previous === entry) return;
    this.pendingCommitTs +=
      Number(entry?.input.pendingCommitTs === true) -
      Number(previous?.input.pendingCommitTs === true);
    if (entry === undefined) writes.delete(id);
    else writes.set(id, entry);
    this.journal.record(() => this.write(table, id, previous));
    this.refresh(table, id);
  }

  view(table: string, id: string, doc: StoredDoc | undefined): void {
    let views = this.deviceViews.get(table);
    if (!views) this.deviceViews.set(table, (views = new Map()));
    const previous = views.get(id);
    if (previous === doc) return;
    if (doc === undefined) views.delete(id);
    else views.set(id, doc);
    this.journal.record(() => this.view(table, id, previous));
    this.refresh(table, id);
  }

  remove(table: string, id: string, deleted: boolean): void {
    const overlay = this.overlay(table);
    if (overlay.deleted.has(id) === deleted) return;
    overlay.delete(id, deleted);
    this.journal.record(() => this.remove(table, id, !deleted));
    this.refresh(table, id);
  }

  /** Records a row this mutation created, which no stored row stands behind. */
  insert(table: string, id: string): void {
    this.overlay(table).insert(id, true);
    this.journal.record(() => this.overlay(table).insert(id, false));
  }

  /**
   * Records `localId` as the alias of hosted id `convexId`, as a pull records one for a reference
   * to a row the device does not hold yet: the row adopts it when it arrives, and a push binds it.
   */
  alias(table: string, localId: string, convexId: string, now: number): void {
    if (this.mapped.has(rowKey(table, localId))) return;
    const time = Math.trunc(now);
    this.map({
      table,
      localId,
      mapping: "mapped",
      convexId,
      createdTime: time,
      updatedTime: time,
    });
  }

  /** Records `mapping`, rolled back with the transaction. */
  map(mapping: IdMapping): void {
    this.push(this.idMappings, mapping);
    const key = rowKey(mapping.table, mapping.localId);
    if (this.mapped.has(key)) return;
    this.mapped.add(key);
    this.journal.record(() => this.mapped.delete(key));
  }

  /** Whether this mutation inserted the row `id`. */
  fresh(table: string, id: string): boolean {
    return this.overlays.get(table)?.fresh(id) === true;
  }

  push<T>(list: T[], item: T): void {
    list.push(item);
    this.journal.record(() => list.pop());
  }

  /** The value a write of one collaborative field leaves: the last one written wins. */
  patch(table: string, id: string, field: string, value: ConvexValue): void {
    const key = `${rowKey(table, id)}\u0000${field}`;
    const previous = this.patches.get(key);
    this.patches.set(key, { table, id, field, value });
    this.journal.record(() =>
      previous === undefined ? this.patches.delete(key) : this.patches.set(key, previous),
    );
  }

  /** The row a query sees: the device view laid over the staged write, absent once deleted. */
  private refresh(table: string, id: string): void {
    const overlay = this.overlay(table);
    const write = this.docWrites.get(table)?.get(id);
    overlay.write(
      id,
      overlay.deleted.has(id) ? undefined : (this.deviceViews.get(table)?.get(id) ?? write?.shown),
    );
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
    for (const [table, overlay] of this.overlays) {
      for (const id of overlay.deleted) deletes.push({ table, id });
    }
    return {
      fieldWrites: [...this.fieldWrites],
      mergeOnlyIds,
      dataOnlyIds,
      deletes,
      freshIds: [...this.freshIds],
      idMappings: [...this.idMappings],
      docWrites,
      ...(this.pendingCommitTs > 0 ? { pendingCommitTs: true } : {}),
    };
  }
}

/** One mutation's writes across every scope it touched, joined into a single commit. */
export class Transaction {
  private readonly writers = new Map<string, Writer<GenericDataModel>>();
  private readonly scopes = new Map<string, Staged>();
  private readonly journal = new Journal();
  readonly effects = new Effects(this.journal);
  private readonly creation: Creation;
  /** What the whole transaction reads, writes and schedules, across every scope and nested call. */
  readonly meter: Meter;
  /** The snapshot the transaction reads at, across every scope and nested call. */
  readonly snapshot: Snapshot;

  constructor(
    private readonly core: Pick<Core, "store" | "scope" | "registry">,
    private readonly options: TransactionOptions,
  ) {
    this.meter = new Meter(core.store, this.journal);
    this.creation = new Creation(core.store.clock);
    this.snapshot = new Snapshot(core.store.clock);
  }

  writer(scope: RuntimeScope): Writer<GenericDataModel> {
    let existing = this.writers.get(scope.instancePath);
    if (!existing) {
      const root = scope.instancePath === ROOT_INSTANCE;
      existing = new Writer<GenericDataModel>(
        this.core.store,
        scope.schema,
        this.core.registry.ids,
        this.creation,
        this.staged(scope),
        root ? this.options.tracker : undefined,
        this.options.placement === "local" ? "device" : "replicated",
        this.meter,
        this.effects,
      );
      this.writers.set(scope.instancePath, existing);
    }
    return existing;
  }

  staged(scope: RuntimeScope): Staged {
    let existing = this.scopes.get(scope.instancePath);
    if (!existing) this.scopes.set(scope.instancePath, (existing = new Staged(this.journal)));
    return existing;
  }

  /** Stages what the mutation left in each collaborative field: run once, after the handler returns. */
  async settle(): Promise<void> {
    for (const writer of this.writers.values()) await writer.settle();
  }

  /** A point a nested call can roll back to; marking copies nothing staged. */
  mark(): number {
    return this.journal.mark();
  }

  /** Undoes every staged change since `mark`, in every scope. */
  rewind(mark: number): void {
    this.journal.rewind(mark);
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
}

function rowKey(table: string, id: string): string {
  return `${table}\u0000${id}`;
}
