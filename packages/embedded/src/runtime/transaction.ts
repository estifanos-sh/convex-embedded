import { EmbeddedInvalidArgumentError } from "../lib/error";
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
import { Editor, type EditorPort, type FieldKind } from "../merge/editor";
import { Value } from "./value";
import { Change } from "./change";
import type { Core } from "./core";
import { Writer } from "./database";
import { materialize } from "./doc";
import { Journal } from "./journal";
import { Overlay } from "./overlay";
import type { ReadTracker } from "./query";
import { ROOT_INSTANCE, type RuntimeScope } from "./registry";

export interface FieldEdit {
  readonly table: string;
  readonly id: string;
  readonly field: string;
  readonly editor: Editor;
}

interface StagedWrite {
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

interface ScopedMutationBatch {
  batch: WriteBatch;
  change: Change | undefined;
  rootBatch: WriteBatch;
}

interface TransactionOptions {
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
  readonly docWrites = new Map<string, Map<string, StagedWrite>>();
  readonly overlays = new Map<string, Overlay>();
  readonly deviceViews = new Map<string, Map<string, StoredDoc>>();
  readonly mergeRestores: MergeRestore[] = [];
  readonly freshIds: DeleteIn[] = [];
  readonly idMappings: IdMapping[] = [];
  readonly localFieldWrites = new Map<string, LocalFieldWrite>();
  readonly localFieldDeletes = new Map<string, { table: string; id: string; field: string }>();
  readonly revisionRestores = new Map<string, RevisionRestore>();
  /** Each field this mutation edits, in the order it first edited it, with its one editor. */
  readonly edits = new Map<string, FieldEdit>();
  private pendingCommitTs = 0;
  private readonly ops = new Map<number, MergeOp>();
  private readonly rowOps = new Map<string, Set<number>>();
  private opSeq = 0;
  private readonly freshKeys = new Set<string>();

  constructor(private readonly journal = new Journal()) {}

  get mergeOpCount(): number {
    return this.ops.size;
  }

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
  insert(table: string, id: string, replicated: boolean): void {
    this.overlay(table).insert(id, true);
    this.journal.record(() => this.overlay(table).insert(id, false));
    if (!replicated) return;
    const key = rowKey(table, id);
    this.push(this.freshIds, { table, id });
    this.freshKeys.add(key);
    this.journal.record(() => this.freshKeys.delete(key));
  }

  /** Whether this mutation inserted the replicated row `id`. */
  fresh(table: string, id: string): boolean {
    return this.freshKeys.has(rowKey(table, id));
  }

  push<T>(list: T[], item: T): void {
    list.push(item);
    this.journal.record(() => list.pop());
  }

  mergeOp(op: MergeOp): void {
    const seq = this.opSeq++;
    this.addOp(seq, op);
    this.journal.record(() => this.dropOp(seq, op));
  }

  /** The merge ops staged on one row, in the order they were authored. */
  mergeOpsOf(table: string, id: string): MergeOp[] {
    const out: MergeOp[] = [];
    for (const seq of this.rowOps.get(rowKey(table, id)) ?? []) {
      const op = this.ops.get(seq);
      if (op !== undefined) out.push(op);
    }
    return out;
  }

  dropMergeOps(table: string, id: string): void {
    for (const seq of [...(this.rowOps.get(rowKey(table, id)) ?? [])]) {
      const op = this.ops.get(seq);
      if (op === undefined) continue;
      this.dropOp(seq, op);
      this.journal.record(() => this.addOp(seq, op));
    }
  }

  localField(key: string, write: LocalFieldWrite | undefined): void {
    const previous = this.localFieldWrites.get(key);
    this.pendingCommitTs +=
      Number(write?.pendingCommitTs === true) - Number(previous?.pendingCommitTs === true);
    if (write === undefined) this.localFieldWrites.delete(key);
    else this.localFieldWrites.set(key, write);
    this.journal.record(() => this.localField(key, previous));
  }

  localFieldDelete(key: string, entry: { table: string; id: string; field: string } | undefined) {
    const previous = this.localFieldDeletes.get(key);
    if (entry === undefined) this.localFieldDeletes.delete(key);
    else this.localFieldDeletes.set(key, entry);
    this.journal.record(() => this.localFieldDelete(key, previous));
  }

  /** The editor of one field in this mutation: every `ctx.db.field` of it answers the same one. */
  editor(table: string, id: string, field: string, kind: FieldKind, port: EditorPort): Editor {
    const key = `${rowKey(table, id)}\u0000${field}`;
    const existing = this.edits.get(key);
    if (existing !== undefined) return existing.editor;
    const editor = new Editor(kind, port);
    this.edits.set(key, { table, id, field, editor });
    this.journal.record(() => this.edits.delete(key));
    return editor;
  }

  revision(id: string, restore: RevisionRestore | undefined): void {
    const previous = this.revisionRestores.get(id);
    if (restore === undefined) this.revisionRestores.delete(id);
    else this.revisionRestores.set(id, restore);
    this.journal.record(() => this.revision(id, previous));
  }

  /** The row a query sees: the device view laid over the staged write, absent once deleted. */
  private refresh(table: string, id: string): void {
    const overlay = this.overlay(table);
    const write = this.docWrites.get(table)?.get(id);
    overlay.write(
      id,
      overlay.deleted.has(id)
        ? undefined
        : (this.deviceViews.get(table)?.get(id) ?? (write && materialize(write.input))),
    );
  }

  private addOp(seq: number, op: MergeOp): void {
    this.ops.set(seq, op);
    const key = rowKey(op.table, op.id);
    let seqs = this.rowOps.get(key);
    if (!seqs) this.rowOps.set(key, (seqs = new Set()));
    seqs.add(seq);
  }

  private dropOp(seq: number, op: MergeOp): void {
    this.ops.delete(seq);
    const key = rowKey(op.table, op.id);
    const seqs = this.rowOps.get(key);
    seqs?.delete(seq);
    if (seqs?.size === 0) this.rowOps.delete(key);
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
      mergeOps: [...this.ops].sort(([left], [right]) => left - right).map(([, op]) => op),
      mergeOnlyIds,
      mergeRestores: [...this.mergeRestores],
      dataOnlyIds,
      deletes,
      freshIds: [...this.freshIds],
      idMappings: [...this.idMappings],
      localFieldDeletes: [...this.localFieldDeletes.values()],
      localFieldWrites: [...this.localFieldWrites.values()],
      docWrites,
      ...(this.pendingCommitTs > 0 ? { pendingCommitTs: true } : {}),
    };
  }

  oneDocWrite(): OneDocWriteCommit | undefined {
    if (
      this.ops.size > 0 ||
      this.mergeRestores.length > 0 ||
      this.idMappings.length > 0 ||
      this.localFieldWrites.size > 0 ||
      this.localFieldDeletes.size > 0 ||
      [...this.overlays.values()].some((overlay) => overlay.deleted.size > 0)
    ) {
      return undefined;
    }
    const tables = [...this.docWrites.values()].filter((entries) => entries.size > 0);
    if (tables.length !== 1) return undefined;
    const [entries] = tables;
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
  private readonly journal = new Journal();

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
    if (!existing) this.scopes.set(scope.instancePath, (existing = new Staged(this.journal)));
    return existing;
  }

  /** Stages every field's edits as the group it commits: run once, after the handler returns. */
  async settle(): Promise<void> {
    for (const writer of this.writers.values()) await writer.settle();
  }

  oneDocWrite(): OneDocWriteCommit | undefined {
    if (this.scopes.size !== 1) return undefined;
    return this.scopes.get(ROOT_INSTANCE)?.oneDocWrite();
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

  /** A restore commits only once the row was replaced or deleted to match the revision. */
  validateRevisionRestores(): void {
    for (const unmet of this.scopes.get(ROOT_INSTANCE)?.revisionRestores.values() ?? []) {
      throw new EmbeddedInvalidArgumentError(
        `rev.restore must be followed by the matching document ${unmet.deleted ? "delete" : "replace"}.`,
      );
    }
  }
}

function rowKey(table: string, id: string): string {
  return `${table}\u0000${id}`;
}
