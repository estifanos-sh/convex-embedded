import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedUnsupportedError,
  storageError,
} from "../lib/error";
import { fits } from "../merge/limits";
import type {
  DocumentByName as Doc,
  GenericDatabaseReader,
  GenericDataModel,
  SystemDataModel,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { GenericId as Id, ValidatorJSON } from "convex/values";
import type {
  ColEntries,
  MergeOp,
  FileSurface,
  RuntimeStorage,
  RuntimeStorageReader,
  StoreSchema,
  StoredDoc,
  TableDef,
} from "../storage/types";
import { fileMetadata } from "../storage/file";
import { record } from "../lib/record";
import { disclosedFields, type DisclosureMap } from "../schema/disclosure";
import {
  type EmbeddedDatabaseWriter,
  type EmbeddedInsertDocument,
  emptyMergeValue,
  fieldValue,
  hasUnpairedSurrogate,
} from "../schema/field";
import * as wire from "../merge/wire";
import { Query, type QueryOverlay, type ReadTracker, shown, typed } from "./query";
import { admitted, validateJson } from "./validate";
import {
  assertNoSystemFieldConflict,
  data,
  extractColEntries,
  type Ids,
  known,
  hosted,
  owner,
} from "./doc";
import { Staged } from "./transaction";
import { Pointer } from "../lib/pointer";
import { hex } from "../merge/identity";
import { validatorIdReferences } from "../schema/id";
import { Editor, type EditorPort } from "../merge/editor";
import { Diff } from "../merge/diff";
import { Patch as FieldPatch } from "../merge/patch";
import { Nested } from "../merge/nested";
import { Reads } from "../merge/reads";
import { documentShape } from "../schema/shape";
import type { ContainerKind } from "../merge/operation";
import { commitTsPlaceholder, Value } from "./value";

export type Schema = Map<string, TableDef>;

export function tables(schema: StoreSchema): Schema {
  return new Map(schema.tables.map((t) => [t.name, t]));
}

type StoreView = "replicated" | "device";
type ReaderStore = RuntimeStorageReader & Partial<{ file: FileSurface }>;
type WriterStore = ReaderStore & Pick<RuntimeStorage, "clock">;
type MergeKind = "count" | "doc" | "set" | "text";
type Intent = MergeOp extends infer Op
  ? Op extends MergeOp
    ? Omit<Op, "table" | "id" | "field" | "seed">
    : never
  : never;
type Patch<D> = { [P in keyof D]?: undefined extends D[P] ? D[P] | undefined : D[P] };

function tableDef(schema: Schema, table: string, view: StoreView): TableDef {
  const def = schema.get(table);
  if (!def) throw new EmbeddedInvalidArgumentError(`unknown table: ${table}`);
  if (view === "replicated" && def.placement !== "replicated") {
    throw new EmbeddedUnsupportedError(
      `Replicated functions cannot access device table ${def.name}.`,
    );
  }
  return def;
}

/**
 * Whether `id` names a row of `table`: a component table's rows are minted under its name or, by
 * the store, under the prefixed name it holds them as.
 */
function belongs(schema: Schema, table: string, id: string): boolean {
  const minted = owner(id);
  return minted !== undefined && (minted === table || minted === schema.get(table)?.name);
}

function mergeFields(def: TableDef): string[] {
  return (def.mergeFields ?? []).map(({ field }) => field);
}

/** The top-level field a dotted path starts at. */
function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}

interface MergeReadWitness {
  field: string;
  epoch: number;
  cursor?: string;
}

/**
 * What one read commits the mutation to on the document's merge fields.
 *
 * A witness is the hosted replay's proof that the mutation's outcome was computed against the
 * same field state, so a read records one exactly when the outcome depends on it: the handler's
 * own view records whatever it touches, an index-based intent records the field it is derived
 * against, and an already-authored update records nothing because it merges wherever the field
 * has moved. A seed read loads the field's plain value for a group that merges the same way, and
 * records nothing either.
 */
type MergeWitnessing = "observed" | "none" | { readonly field: string } | { readonly seed: string };

/**
 * The document as the handler reads it, recording what it touches: each merge field it reads as
 * a witness, and each plain field through `plain` (`undefined` once it enumerates the row).
 */
function observeReads(
  document: StoredDoc,
  available: MergeReadWitness[],
  observed: MergeReadWitness[],
  plain?: (field: string | undefined) => void,
): StoredDoc {
  const observedFields = new Set(observed.map(({ field }) => field));
  const mark = (property: PropertyKey, target: StoredDoc): void => {
    if (typeof property !== "string") return;
    // Resolving a promise of the document probes `then`, which no document field answers.
    if (property !== "then" || Object.hasOwn(target, property)) plain?.(property);
    for (const witness of available) {
      if (root(witness.field) !== property || observedFields.has(witness.field)) continue;
      observedFields.add(witness.field);
      observed.push(witness);
    }
  };
  return new Proxy(document, {
    get(target, property, receiver) {
      if (property === Value.view) return true;
      mark(property, target);
      return Reflect.get(target, property, receiver);
    },
    getOwnPropertyDescriptor(target, property) {
      mark(property, target);
      return Reflect.getOwnPropertyDescriptor(target, property);
    },
    has(target, property) {
      mark(property, target);
      return Reflect.has(target, property);
    },
    ownKeys(target) {
      plain?.(undefined);
      return Reflect.ownKeys(target);
    },
  });
}

const SEP = "\u0000";

/** `ctx.db` for a query: reads through the store, recording each read with the tracker. */
export class Reader<DM extends GenericDataModel> implements GenericDatabaseReader<DM> {
  private readonly bases = new Map<string, Promise<StoredDoc | undefined>>();
  private readonly versions = new Map<string, Promise<{ version: number }>>();

  constructor(
    protected readonly store: ReaderStore,
    protected readonly schema: Schema,
    protected readonly tracker?: ReadTracker,
    protected readonly view: StoreView = "replicated",
    protected readonly disclosure?: DisclosureMap,
  ) {}

  /** Whether this function edited a field of the row: a query edits nothing. */
  protected editing(_table: string, _id: string): boolean {
    return false;
  }

  /** A row as the handler reads it: a query edits nothing, so it reads as stored. */
  protected edited(_def: TableDef, document: StoredDoc): Promise<StoredDoc> {
    return Promise.resolve(document);
  }

  /** One read of a collaborative field as it stands. */
  protected async fieldRead<K extends ContainerKind, M extends wire.Method<K>>(
    table: string,
    id: string,
    field: string,
    request: wire.Request<unknown, K, M>,
  ): Promise<wire.Result<unknown, K, M>> {
    const port = this.store.merge.field;
    if (port === undefined)
      throw new EmbeddedUnsupportedError("This store reads no collaborative field");
    // The function's outcome now depends on the field as it stands: a replay that finds it moved
    // runs the function again rather than keep what it located against another text. A written
    // field's diff locates against the cut its group names, which the replay reads too.
    if (!this.patched(table, id, field)) await this.read(table, id, { field }, false);
    const [answer] = await port({ table, rowId: id, field }).read([
      JSON.stringify(wire.request(request)),
    ]);
    if (answer === undefined || "error" in answer) throw storageError(answer?.error);
    return wire.result(request, JSON.parse(answer.value));
  }

  /** Whether this function wrote the collaborative field: a query writes nothing. */
  protected patched(_table: string, _id: string, _field: string): boolean {
    return false;
  }

  /** Only `_storage` is answered, from the store's file metadata. */
  get system(): Reader<SystemDataModel> {
    return new Reader<SystemDataModel>(
      this.store,
      this.schema,
      this.tracker,
      this.view,
      this.disclosure,
    );
  }

  get<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    maybeId?: Id<T>,
  ): Promise<Doc<DM, T> | null> {
    const { table, id } = getArgs(tableOrId, maybeId);
    if (table === "_storage") return this.metadata(id);
    return typed<DM, T>(this.read(table, id));
  }

  normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
    return known(table, id);
  }

  query<T extends TableNamesInDataModel<DM>>(table: T): Query<DM, T> {
    const def = tableDef(this.schema, table, this.view);
    return new Query<DM, T>(
      this.store,
      def,
      () => this.overlay(def),
      this.tracker,
      this.view,
      this.disclosure,
    );
  }

  /** The rows a writer has staged over the store; a reader has none. */
  protected overlay(_def: TableDef): QueryOverlay | undefined {
    return undefined;
  }

  /** A staged row (`null` once deleted), or `undefined` when the store's row stands. */
  protected staged(_table: string, _id: string): StoredDoc | null | undefined {
    return undefined;
  }

  // `disclosed` is the handler's view: the writer's own patch, replace, and merge paths read the
  // row with every staged value, only `db.get` hides what the function did not disclose. `plain`
  // records each plain field the handler touches; a write records the fields it writes instead.
  protected async read(
    table: string,
    id: string,
    witness: MergeWitnessing = "observed",
    disclosed = true,
    plain = true,
  ): Promise<StoredDoc | null> {
    const { store, tracker, view } = this;
    const minted = owner(id);
    // A string this store never minted may still be a hosted id, resolvable only through a
    // mapping or a later disclosure; anything else is no id at all.
    if (minted === undefined && (store.remote === undefined || hosted(id) === undefined)) {
      throw invalidId(id);
    }
    if (table === "" && minted === undefined) {
      tracker?.authority?.readPoint(false);
      return null;
    }
    const def = tableDef(this.schema, table, view);
    const staged = this.staged(def.name, id);
    if (staged === null) return null;
    const witnessed = typeof witness === "object" && "field" in witness ? witness.field : undefined;
    const edited = witness === "observed" && disclosed && this.editing(def.name, id);
    if (staged !== undefined && (tracker === undefined || witnessed === undefined)) {
      const current = edited ? await this.edited(def, staged) : staged;
      return plain && witness === "observed"
        ? this.observed(current, def.name, id, [], [])
        : current;
    }
    let localId = id;
    if (minted === undefined) {
      const found = store.remote === undefined ? undefined : await mapped(store, def.name, id);
      if (found === undefined) {
        // An unmapped hosted id can only be resolved by a later disclosure of the table.
        tracker?.table(def.name);
        tracker?.authority?.readPoint(false);
        return null;
      }
      localId = found;
    } else if (!belongs(this.schema, table, id)) {
      throw new EmbeddedInvalidArgumentError(`get: id does not belong to table ${table}`);
    }
    tracker?.doc?.(def.name, localId);
    const field =
      typeof witness === "object" ? ("field" in witness ? witness.field : witness.seed) : undefined;
    const stored = await this.base(def, localId, field);
    tracker?.authority?.readPoint(stored !== undefined, localId);
    const available =
      witness === "none" ||
      (field !== undefined && witnessed === undefined) ||
      !def.mergeFields?.length
        ? []
        : await this.witnesses(def, stored, field === undefined ? undefined : [field]);
    const observed = witnessed === undefined ? [] : available;
    if (tracker?.point !== undefined) {
      tracker.point({
        table: def.name,
        id: localId,
        ...(await this.version(def, localId, stored, field)),
        row: stored ?? null,
        omitted: mergeFields(def),
        fields: new Set(),
        merge: observed,
      });
    }
    if (staged !== undefined) return edited ? await this.edited(def, staged) : staged;
    if (!stored) return null;
    const shownDocument = disclosed ? shown(def, stored, this.disclosure) : stored;
    const document = edited ? await this.edited(def, shownDocument) : shownDocument;
    return witness === "observed"
      ? this.observed(document, def.name, localId, available, observed, plain)
      : document;
  }

  /** `document` recording what the handler reads of it, when a tracker witnesses any of it. */
  private observed(
    document: StoredDoc,
    table: string,
    id: string,
    available: MergeReadWitness[],
    observed: MergeReadWitness[],
    plain = true,
  ): StoredDoc {
    const { tracker } = this;
    if (tracker === undefined) return document;
    const mark =
      plain && tracker.field !== undefined
        ? (field: string | undefined) => tracker.field?.(table, id, field)
        : undefined;
    return mark === undefined && available.length === 0
      ? document
      : observeReads(document, available, observed, mark);
  }

  /**
   * The stored row with the merge fields the function disclosed, plus `field` when a merge intent
   * reads it. An undisclosed merge field is never materialized: its value can be the size of the
   * field's whole history, and nothing the function can observe depends on it.
   */
  protected base(def: TableDef, id: string, field?: string) {
    const key = `${def.name}${SEP}${id}${field === undefined ? "" : `${SEP}${field}`}`;
    let pending = this.bases.get(key);
    if (pending) return pending;
    const { store } = this;
    const all = mergeFields(def);
    const selected =
      this.disclosure === undefined ? undefined : disclosedFields(this.disclosure, def.name, all);
    if (field !== undefined && selected !== undefined && !selected.includes(field))
      selected.push(field);
    pending = store.doc.read(def.name, id, selected);
    this.bases.set(key, pending);
    return pending;
  }

  /**
   * The row's causality metadata for a push envelope, read only when one witnesses the get:
   * witnesses cover every declared field regardless of disclosure, or a push for an undisclosed
   * field has no base to rebase on.
   */
  private version(def: TableDef, id: string, stored: StoredDoc | undefined, field?: string) {
    const key = `${def.name}${SEP}${id}${field === undefined ? "" : `${SEP}${field}`}`;
    let pending = this.versions.get(key);
    if (pending) return pending;
    const { store } = this;
    pending = (async () => ({
      version: stored ? ((await store.doc.version.read(def.name, id)) ?? 0) : 0,
    }))();
    this.versions.set(key, pending);
    return pending;
  }

  private async witnesses(
    def: TableDef,
    document: StoredDoc | undefined,
    fields?: readonly string[],
  ): Promise<MergeReadWitness[]> {
    if (document === undefined) return [];
    return await Promise.all(
      mergeFields(def)
        .filter((field) => fields === undefined || fields.includes(field))
        .map(async (field) => {
          const manifest = await this.store.merge.manifest.read({
            table: def.name,
            rowId: document._id,
            field,
          });
          return {
            field,
            epoch: manifest?.epoch ?? 0,
            ...(manifest?.acceptedCursor === undefined ? {} : { cursor: manifest.acceptedCursor }),
          };
        }),
    );
  }

  private async metadata<T extends TableNamesInDataModel<DM>>(
    id: string,
  ): Promise<Doc<DM, T> | null> {
    if (!this.store.file) {
      throw new EmbeddedUnsupportedError(
        "Convex embedded runtime storage backend does not support file metadata.",
      );
    }
    this.tracker?.table("_storage");
    const local = owner(id) === undefined ? await mapped(this.store, "_storage", id) : id;
    const metadata = await this.store.file.read(local ?? id);
    if (!metadata) return null;
    const { storageId: _id, ...file } = fileMetadata(metadata);
    return typed<DM, T>({ _id, _creationTime: metadata.createdTime, ...file });
  }
}

/**
 * `ctx.db` inside a mutation: Convex's writer with the merge intents the hosted side accepts. Every
 * write lands in the staged set the transaction turns into the batch the store commits.
 */
export class Writer<DM extends GenericDataModel>
  extends Reader<DM>
  implements EmbeddedDatabaseWriter<DM>
{
  declare protected readonly store: WriterStore;
  readonly vars = { commitTs: commitTsPlaceholder };
  constructor(
    store: WriterStore,
    schema: Schema,
    private readonly ids: Ids,
    private readonly writes: Staged = new Staged(),
    tracker?: ReadTracker,
    view: StoreView = "replicated",
    disclosure?: DisclosureMap,
  ) {
    super(store, schema, tracker, view, disclosure);
  }

  protected override staged(table: string, id: string): StoredDoc | null | undefined {
    const overlay = this.writes.overlays.get(table);
    if (overlay?.deleted.has(id)) return null;
    const row = overlay?.row(id);
    return row && Value.clone(row);
  }

  protected override patched(table: string, id: string, field: string): boolean {
    return this.writes.patches.has(`${table}\u0000${id}\u0000${field}`);
  }

  protected override overlay(def: TableDef): QueryOverlay {
    return this.writes.overlay(def.name);
  }

  insert<T extends TableNamesInDataModel<DM>>(
    table: T,
    value: EmbeddedInsertDocument<WithoutSystemFields<Doc<DM, T>>>,
  ): Promise<Id<T>> {
    const { view, writes } = this;
    const id = this.ids.fresh(table);
    const def = tableDef(this.schema, table, view);
    const fields = { ...record(value) };
    assertNoSystemFieldConflict("insert", fields);
    if (view === "device" && def.placement !== "device") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot insert replicated table ${String(table)}.`,
      );
    }
    assertMergeInitialValues(def, fields);
    const creationTime = this.store.clock.read();
    writes.insert(def.name, id, view === "replicated");
    if (view === "replicated") {
      writes.push(writes.idMappings, {
        table: def.name,
        localId: id,
        mapping: "local",
        createdTime: Math.trunc(creationTime),
        updatedTime: Math.trunc(creationTime),
      });
    }
    this.stage(def, id, data(fields), creationTime);
    return Promise.resolve(id);
  }

  async patch<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    idOrPartial: Id<T> | Patch<Doc<DM, T>>,
    maybePartial?: Patch<Doc<DM, T>>,
  ): Promise<void> {
    const { table, id, value: partial } = writeArgs(tableOrId, idOrPartial, maybePartial);
    if (!belongs(this.schema, table, id))
      throw new EmbeddedInvalidArgumentError(`patch: id does not belong to table ${table}`);
    // A patch witnesses the plain fields it writes, never a collaborative field it copies over.
    const current = await this.read(table, id, "none", false, false);
    if (!current) throw new EmbeddedInvalidArgumentError(`Update on nonexistent document ID ${id}`);
    for (const field of Object.keys(partial)) this.tracker?.field?.(table, id, root(field));
    assertNoSystemFieldConflict("patch", partial, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      const [field] = Object.keys(partial);
      throw new EmbeddedUnsupportedError(
        `Local functions cannot write replicated field ${def.name}.${field}.`,
      );
    }
    const written = this.collaborative(def, current._id, partial);
    const mergeOnly = written > 0 && written === Object.keys(partial).length;
    const mergedData = data({ ...current, ...partial });
    const patched = new Set(Object.keys(partial));
    if (!def.columns.some((column) => patched.has(root(column.field ?? column.name)))) {
      const previous = this.writes.docWrites.get(def.name)?.get(id);
      const fresh = this.writes.fresh(def.name, id);
      const previousCols =
        previous && !previous.dataOnly && Array.isArray(previous.input.cols)
          ? previous.input.cols
          : undefined;
      this.stage(def, id, mergedData, current._creationTime, {
        cols: previousCols,
        dataOnly: !fresh && !previousCols,
        mergeOnly,
      });
      return;
    }
    const mergedCols = extractColEntries(def, mergedData);
    const currentCols = extractColEntries(def, current);
    this.stage(def, id, mergedData, current._creationTime, {
      cols: mergedCols,
      mergeOnly,
      dataOnly:
        currentCols.length === mergedCols.length &&
        currentCols.every(([name, value], index) => {
          const other = mergedCols[index];
          return other !== undefined && other[0] === name && Value.equal(other[1], value);
        }),
    });
  }

  async replace<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    idOrValue: Id<T> | WithoutSystemFields<Doc<DM, T>>,
    maybeValue?: WithoutSystemFields<Doc<DM, T>>,
  ): Promise<void> {
    const { table, id, value } = writeArgs(tableOrId, idOrValue, maybeValue);
    if (!belongs(this.schema, table, id))
      throw new EmbeddedInvalidArgumentError(`replace: id does not belong to table ${table}`);
    const current = await this.read(table, id, "observed", false, false);
    if (!current)
      throw new EmbeddedInvalidArgumentError(`Replace on nonexistent document ID ${id}`);
    this.tracker?.field?.(table, id, undefined);
    assertNoSystemFieldConflict("replace", value, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot replace replicated table ${table}.`,
      );
    }
    const restore = this.writes.revisionRestores.get(id);
    const allowedRestore =
      restore !== undefined && !restore.deleted && Value.equal(data(value), restore.value ?? {});
    const replaced = allowedRestore ? value : this.replaced(def, current._id, value);
    this.stage(def, id, data(replaced), current._creationTime);
    if (allowedRestore) this.writes.revision(id, undefined);
  }

  async delete(
    tableOrId: TableNamesInDataModel<DM> | Id<TableNamesInDataModel<DM>>,
    maybeId?: Id<TableNamesInDataModel<DM>>,
  ): Promise<void> {
    const { table, id } = getArgs(tableOrId, maybeId);
    const { view, writes } = this;
    const def = tableDef(this.schema, table, view);
    if (view === "device" && def.placement === "replicated") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot delete replicated table ${table}.`,
      );
    }
    if (!belongs(this.schema, table, id))
      throw new EmbeddedInvalidArgumentError(`delete: id does not belong to table ${table}`);
    const current = await this.read(table, id, "observed", false, false);
    if (!current) throw new EmbeddedInvalidArgumentError(`Delete on nonexistent document ID ${id}`);
    this.tracker?.field?.(table, id, undefined);
    const existingMapping =
      view === "replicated" ? await this.store.id.read(def.name, id) : undefined;
    const convexId =
      existingMapping?.mapping === "mapped" || existingMapping?.mapping === "deleted"
        ? existingMapping.convexId
        : undefined;
    writes.write(def.name, id, undefined);
    writes.remove(def.name, id, true);
    writes.dropMergeOps(def.name, id);
    if (view === "replicated") {
      writes.push(writes.idMappings, {
        table: def.name,
        localId: id,
        ...(convexId === undefined ? {} : { convexId }),
        mapping: "deleted",
        createdTime: existingMapping?.createdTime ?? Math.trunc(current._creationTime),
        updatedTime: Math.trunc(this.store.clock.read()),
      });
    }
    if (writes.revisionRestores.get(id)?.deleted) writes.revision(id, undefined);
  }

  private stage(
    def: TableDef,
    id: string,
    visible: Record<string, unknown>,
    creationTime: number,
    options: { cols?: ColEntries; mergeOnly?: boolean; dataOnly?: boolean } = {},
  ): void {
    if (def.document)
      validateJson(visible, ordinaryDocument(def.document, mergeFields(def)), def.name);
    const data = Value.clone(visible);
    if (!fits(data)) throw new EmbeddedInadmissibleError("limitExceeded");
    const { writes } = this;
    writes.remove(def.name, id, false);
    const previous = writes.docWrites.get(def.name)?.get(id);
    const pendingCommitTs = Value.pending(data);
    // A data-only write is replication metadata, which a device commit refuses.
    const dataOnly = options.dataOnly === true && def.placement !== "device";
    writes.write(def.name, id, {
      mergeOnly: options.mergeOnly === true && previous?.mergeOnly !== false,
      dataOnly,
      input: {
        table: def.name,
        id,
        data,
        cols: options.cols ?? (dataOnly ? [] : extractColEntries(def, data)),
        creationTime,
        ...(pendingCommitTs ? { pendingCommitTs: true } : {}),
      },
    });
  }

  /** The table a field edit targets, once the row admits it. */
  private mergeTarget(operation: string, table: string, id: string): TableDef {
    if (this.view === "device") {
      throw new EmbeddedUnsupportedError("Local functions cannot write replicated merge fields.");
    }
    if (!belongs(this.schema, table, id))
      throw new EmbeddedInvalidArgumentError(`${operation}: id is not in ${table}`);
    return tableDef(this.schema, table, this.view);
  }

  /** Stages the field's next projection and records the intent that produced it. */
  private contribute(
    def: TableDef,
    current: StoredDoc,
    field: string,
    next: unknown,
    intent: Intent,
    seed: unknown,
  ): MergeOp {
    const op: MergeOp = { table: def.name, id: current._id, field, seed, ...intent };
    if (!fits(next)) throw new EmbeddedInadmissibleError("limitExceeded");
    this.stage(
      def,
      current._id,
      data(withValueAtPath(current, field, next)),
      current._creationTime,
      { mergeOnly: true },
    );
    this.writes.mergeOp(op);
    return op;
  }

  /**
   * A row with each field this mutation edited read as its edits so far leave it, as Convex reads
   * a mutation's own writes: the field's value with the group so far placed on it, unplaced. A
   * field the handler's view does not show reads as it is.
   */
  protected override editing(table: string, id: string): boolean {
    for (const edit of this.writes.edits.values())
      if (edit.table === table && edit.id === id && !edit.editor.empty) return true;
    return false;
  }

  protected override async edited(def: TableDef, document: StoredDoc): Promise<StoredDoc> {
    let next = document;
    for (const { table, id, field, editor } of this.writes.edits.values()) {
      const group = editor.scope?.group;
      if (
        table !== def.name ||
        id !== document._id ||
        editor.empty ||
        group === undefined ||
        !Object.hasOwn(document, field)
      )
        continue;
      const seeded = await this.read(table, id, { seed: field }, false);
      const op: MergeOp = {
        table,
        id,
        field,
        seed:
          seeded === null ? emptyMergeValue(editor.kind) : mergeSeed(seeded, field, editor.kind),
        plan: editor.plan(),
        group,
      };
      const value = await this.store.merge.value.read({ table, rowId: id, field }, [
        ...this.writes.mergeOpsOf(table, id),
        op,
      ]);
      next = {
        ...withValueAtPath(next, field, value),
        _id: next._id,
        _creationTime: next._creationTime,
      };
    }
    return next;
  }

  /**
   * The editor of one collaborative field: its edits commit as one group with the mutation. An
   * unstaged one compiles the same group without committing it.
   */
  private edit(table: string, id: string, field: string, staged = true): Editor {
    const def = this.mergeTarget("field", table, id);
    const kind = mergeKind(def, field);
    if (kind === undefined)
      throw new EmbeddedInvalidArgumentError(`${table}.${field} is not an embedded merge field`);
    // A row this mutation inserted has no field lineage until the insert commits, so no identity
    // its edits hand out could name the field they land in.
    if (this.writes.fresh(def.name, id))
      throw new EmbeddedInvalidArgumentError(
        `field: ${table}.${field} is edited in a mutation after the one that inserts its row`,
      );
    const at = { table: def.name, rowId: id, field };
    const { store } = this;
    const port: EditorPort = {
      open: async () => {
        const writer = await store.merge.writer.read(at, kind);
        return {
          group: writer.group,
          scope: { lineage: writer.lineage, epoch: BigInt(writer.epoch) },
        };
      },
      read: (request) => this.fieldRead(def.name, id, field, request),
    };
    return staged ? this.writes.editor(def.name, id, field, kind, port) : new Editor(kind, port);
  }

  /**
   * Compiles one written collaborative field, the change from the value the mutation found to the
   * value it wrote, into its editor; answers that base, and the editor when the field changed.
   */
  async #compile(
    write: { table: string; id: string; field: string; value: unknown },
    staged: boolean,
  ): Promise<{ base: unknown; editor: Editor | undefined } | undefined> {
    const { table, id, field, value } = write;
    const def = tableDef(this.schema, table, this.view);
    const kind = mergeKind(def, field);
    if (kind === undefined) return undefined;
    const marked = marks(def, field);
    const stored = await this.base(def, id, field);
    const base =
      stored === undefined ? emptyMergeValue(kind, marked) : mergeSeed(stored, field, kind, marked);
    // The group names rows by their lineage ids, as the field's history does.
    const [from, to] = await Promise.all([
      this.#lineage(def, field, base),
      this.#lineage(def, field, value),
    ]);
    if (kind === "doc" || marked) {
      const editor = this.edit(table, id, field, staged);
      const nested = new Nested(editor, new Reads(editor));
      await (marked ? nested.text(from, to) : nested.write(documentShape(def, field), from, to));
      return { base, editor };
    }
    const diff = new Diff(kind, from, to);
    if (diff.empty) return { base, editor: undefined };
    const editor = this.edit(table, id, field, staged);
    await new FieldPatch(editor).write(diff);
    return { base, editor };
  }

  /**
   * The ops this mutation's writes of a row's collaborative fields would author if it committed
   * now, staging nothing: a savepoint taken in the mutation holds them, as a read there does.
   * Each is the group the commit authors, unless the mutation writes the field again after.
   */
  async preview(table: string, id: string): Promise<MergeOp[]> {
    const name = tableDef(this.schema, table, this.view).name;
    const ops: MergeOp[] = [];
    for (const write of this.writes.patches.values()) {
      if (tableDef(this.schema, write.table, this.view).name !== name || write.id !== id) continue;
      const compiled = await this.#compile(write, false);
      const editor = compiled?.editor;
      const group = editor?.scope?.group;
      if (editor === undefined || editor.empty || group === undefined) continue;
      ops.push({
        table: name,
        id,
        field: write.field,
        seed: compiled?.base,
        plan: editor.plan(),
        group,
      });
    }
    return ops;
  }

  /**
   * Stages each edited field's plan as the op the commit authors, and the projection the row
   * carries. The group is authored against whatever the field holds when the mutation commits and
   * merges wherever it has moved since, so no read here is a witness of the mutation's outcome.
   */
  async settle(): Promise<void> {
    // A written field's seed is the value the mutation found, never the one it staged.
    const bases = new Map<string, unknown>();
    for (const [key, write] of this.writes.patches) {
      const compiled = await this.#compile(write, true);
      if (compiled !== undefined) bases.set(key, compiled.base);
    }
    for (const { table, id, field, editor } of this.writes.edits.values()) {
      const group = editor.scope?.group;
      if (editor.empty || group === undefined) continue;
      const def = tableDef(this.schema, table, this.view);
      const kind = editor.kind;
      const current = await this.read(table, id, "none", false);
      if (!current) throw new EmbeddedInvalidArgumentError(`field: document not found: ${id}`);
      const plan = editor.plan();
      if (
        !disclosedFields(this.disclosure, def.name, mergeFields(def)).includes(field) &&
        (await this.store.merge.manifest.read({ table: def.name, rowId: id, field })) !== undefined
      ) {
        this.stage(def, current._id, data(current), current._creationTime, { mergeOnly: true });
        this.writes.mergeOp({
          table: def.name,
          id,
          field,
          seed: emptyMergeValue(kind),
          plan,
          group,
        });
        continue;
      }
      const seeded = await this.read(table, id, { seed: field }, false);
      if (!seeded) throw new EmbeddedInvalidArgumentError(`field: document not found: ${id}`);
      const key = `${table}\u0000${id}\u0000${field}`;
      const op: MergeOp = {
        table: def.name,
        id,
        field,
        seed: bases.has(key) ? bases.get(key) : mergeSeed(seeded, field, kind),
        plan,
        group,
      };
      const projection = await this.store.merge.value.read({ table: def.name, rowId: id, field }, [
        ...this.writes.mergeOpsOf(def.name, id),
        op,
      ]);
      this.contribute(def, seeded, field, projection, op, op.seed);
    }
  }

  /**
   * `value`, a collaborative value as this replica renders it, with each id its validator
   * declares as the row's lineage id: a row pulled from the deployment under the id a pull gives
   * it is named by its hosted id; any other by the id this replica holds it under.
   */
  async #lineage<T>(def: TableDef, field: string, value: T): Promise<T> {
    if (def.document === undefined) return value;
    const copy = structuredClone(value);
    const root: Record<string, T> = { [field]: copy };
    for (const reference of validatorIdReferences(def.document, root)) {
      const id = Pointer.read(root, reference.path);
      if (typeof id !== "string" || owner(id) !== reference.table) continue;
      const mapping = await this.store.id.read(reference.table, id);
      const convexId = mapping?.mapping === "mapped" ? mapping.convexId : undefined;
      if (convexId !== undefined && id === (await pulledId(reference.table, convexId)))
        Pointer.write(root, reference.path, convexId);
    }
    return root[field] ?? copy;
  }

  /**
   * Records each collaborative field a patch writes, the value it leaves: `settle` diffs it
   * against the field as the mutation found it. A row this mutation inserted has no lineage yet,
   * so the value it writes is the insert's seed. Answers how many collaborative fields it wrote.
   */
  private collaborative(def: TableDef, id: string, value: Record<string, unknown>): number {
    let written = 0;
    for (const key of Object.keys(value)) {
      const merge = def.mergeFields?.find(({ field }) => field === key || root(field) === key);
      if (merge === undefined) continue;
      if (merge.field !== key)
        throw new EmbeddedInvalidArgumentError(
          `${def.name}.${merge.field} is written by its own path`,
        );
      written += 1;
      if (!fits(value[key])) throw new EmbeddedInadmissibleError("limitExceeded");
      // The deployment's admission judges a set's members against the declared member validator
      // before any row validator sees them, so the device refuses them by the same law.
      if (
        merge.kind === "set" &&
        Array.isArray(value[key]) &&
        !value[key].every((member) => admitted(member, merge.member))
      )
        throw new EmbeddedInadmissibleError("memberSchemaMismatch");
      if (this.writes.fresh(def.name, id)) continue;
      this.writes.patch(def.name, id, key, Value.clone(value[key]));
      this.tracker?.written?.(def.name, id, key);
    }
    return written;
  }

  /**
   * A replace's value, which names every collaborative field: one it omits would be dropped by
   * a writer that may never have read it, so it is refused as Convex refuses a missing field.
   */
  private replaced(
    def: TableDef,
    id: string,
    value: Record<string, unknown>,
  ): Record<string, unknown> {
    for (const merge of def.mergeFields ?? []) {
      if (merge.field.includes(".")) continue;
      if (!Object.hasOwn(value, merge.field) || value[merge.field] === undefined)
        throw new EmbeddedInvalidArgumentError(
          `replace names every collaborative field; ${def.name}.${merge.field} is missing`,
        );
    }
    this.collaborative(def, id, value);
    return value;
  }
}

function mergeKind(def: TableDef, field: string): MergeKind | undefined {
  return def.mergeFields?.find((candidate) => candidate.field === field)?.kind;
}

function mergeSeed(
  document: Record<string, unknown>,
  field: string,
  kind: MergeKind,
  marked = false,
): unknown {
  const value = fieldValue(document, field);
  return Value.clone(value === undefined ? emptyMergeValue(kind, marked) : value);
}

/** Whether a text field is rich: read and written as `{ text, marks }`. */
function marks(def: TableDef, field: string): boolean {
  const merge = def.mergeFields?.find((candidate) => candidate.field === field);
  return merge?.kind === "text" && merge.marks === true;
}

function assertMergeInitialValues(def: TableDef, value: Record<string, unknown>): void {
  for (const meta of def.mergeFields ?? []) {
    const initial = fieldValue(value, meta.field);
    if (initial === undefined) continue;
    if (meta.kind === "count" && (typeof initial !== "number" || !Number.isFinite(initial))) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial count must be a finite number`,
      );
    }
    if (
      meta.kind === "text" &&
      meta.marks === true &&
      (record(initial)?.["marks"] === undefined ||
        !Array.isArray(record(initial)?.["marks"]) ||
        (record(initial)?.["marks"] as unknown[]).length > 0)
    ) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial rich text carries no marks; mark it in a later mutation`,
      );
    }
    if (meta.kind === "text" && typeof initial === "string" && hasUnpairedSurrogate(initial)) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial text is not valid Unicode (contains an unpaired surrogate)`,
      );
    }
    if (!fits(initial)) {
      throw new EmbeddedInadmissibleError("limitExceeded");
    }
    if (
      meta.kind === "doc" &&
      (typeof initial !== "object" ||
        initial === null ||
        Array.isArray(initial) ||
        Object.keys(initial).length !== 0)
    ) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial document must be an empty object; write it with a later patch`,
      );
    }
  }
}

/**
 * The row validator a staged write answers to: a merge field's value lives in its own causal log
 * and a writer stages it only when the function disclosed it, so its absence is not a violation.
 */
function ordinaryDocument(document: ValidatorJSON, fields: readonly string[]): ValidatorJSON {
  let out = document;
  for (const field of fields) out = optionalAtPath(out, field.split("."));
  return out;
}

function optionalAtPath(validator: ValidatorJSON, [head, ...tail]: string[]): ValidatorJSON {
  if (validator.type !== "object" || head === undefined) return validator;
  const entry = validator.value[head];
  if (entry === undefined) return validator;
  return {
    ...validator,
    value: {
      ...validator.value,
      [head]:
        tail.length === 0
          ? { ...entry, optional: true }
          : { ...entry, fieldType: optionalAtPath(entry.fieldType, tail) },
    },
  };
}

function withValueAtPath(
  value: Record<string, unknown>,
  field: string,
  next: unknown,
): Record<string, unknown> {
  const segments = field.split(".");
  const last = segments.pop() ?? field;
  const root = Value.clone(value);
  let cursor = root;
  for (const segment of segments) {
    const child = Value.clone(
      Value.plain(Object.hasOwn(cursor, segment) ? cursor[segment] : {}) ?? {},
    );
    Value.put(cursor, segment, child);
    cursor = child;
  }
  Value.put(cursor, last, Value.clone(next));
  return root;
}

function getArgs(tableOrId: string, maybeId?: string): { table: string; id: string } {
  if (maybeId !== undefined) return { table: tableOrId, id: maybeId };
  return { table: owner(tableOrId) ?? "", id: tableOrId };
}

function writeArgs<V extends Record<string, unknown>>(
  tableOrId: string,
  idOrValue: string | V,
  maybeValue: V | undefined,
): { table: string; id: string; value: V } {
  if (typeof idOrValue === "string") {
    if (maybeValue === undefined)
      throw new EmbeddedInvalidArgumentError("A table write needs the document value.");
    return { table: tableOrId, id: idOrValue, value: maybeValue };
  }
  return { table: owner(tableOrId) ?? "", id: tableOrId, value: idOrValue };
}

/** The local id a hosted id is mapped to, or `undefined` when no mapping knows it. */
export async function mapped(
  store: RuntimeStorageReader,
  table: string,
  hostedId: string,
): Promise<string | undefined> {
  return (await store.id.hosted.read(table, hostedId))?.localId;
}

function invalidId(id: string): Error {
  return new EmbeddedInvalidArgumentError(
    `Invalid argument \`id\` for \`db.get\`: ${id} is not a valid Convex ID`,
  );
}

/** The id a pull gives a row the deployment holds as `convexId`, as the store derives it. */
async function pulledId(table: string, convexId: string): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(`embedded:projection-local-id\u0000${table}\u0000${convexId}`),
  );
  return `${table}|${hex(new Uint8Array(digest).slice(0, 16))}`;
}
