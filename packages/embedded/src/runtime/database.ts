import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import { fits } from "../merge/limits";
import { inadmissible } from "../merge/inadmissible";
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
import { decodeCapability, docField } from "../schema/document";
import { disclosedFields, type DisclosureMap } from "../schema/disclosure";
import {
  type EmbeddedDatabaseWriter,
  type EmbeddedInsertDocument,
  type HostedAuthored,
  type HostedIntent,
  type MergeIntentWriter,
  assertIntentField,
  emptyMergeValue,
  fieldValue,
  hasUnpairedSurrogate,
  textSpliceIntent,
  validateCountAdd,
  validateSetField,
  validateTextSplice,
} from "../schema/field";
import { Query, type QueryOverlay, type ReadTracker, shown, typed } from "./query";
import { validateJson } from "./validate";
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
import type { Editor } from "../merge/editor";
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

function mergeFields(def: TableDef): string[] {
  return (def.mergeFields ?? []).map(({ field }) => field);
}

/** The top-level field a dotted path starts at. */
function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}

function assertNoExplicitMergeWrite(
  def: TableDef,
  operation: "patch" | "replace",
  value: Record<string, unknown>,
): void {
  const fields = def.mergeFields ?? [];
  if (!fields.length) return;
  if (operation === "replace") {
    throw new EmbeddedInvalidArgumentError(
      `replace cannot write embedded merge fields on ${def.name}; use ctx.db.count/set/text intent APIs`,
    );
  }
  const patched = new Set(Object.keys(value));
  const blocked = fields.find((field) => patched.has(root(field.field)));
  if (blocked) {
    throw new EmbeddedInvalidArgumentError(
      `patch cannot write embedded ${blocked.kind} field ${def.name}.${blocked.field}; use ctx.db.${blocked.kind} intent APIs`,
    );
  }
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
    if (staged !== undefined && (tracker === undefined || witnessed === undefined)) {
      return plain && witness === "observed" ? this.observed(staged, def.name, id, [], []) : staged;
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
    } else if (minted !== table) {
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
    if (staged !== undefined) return staged;
    if (!stored) return null;
    const fields =
      view === "device" && def.placement === "replicated"
        ? await store.local?.fields.read(def.name, localId)
        : undefined;
    const document = disclosed
      ? shown(def, stored, fields, this.disclosure)
      : { ...stored, ...fields };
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
  private base(def: TableDef, id: string, field?: string) {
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
    const metadata = await this.store.file.read(id);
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
  implements EmbeddedDatabaseWriter<DM>, MergeIntentWriter
{
  declare protected readonly store: WriterStore;
  readonly vars = { commitTs: commitTsPlaceholder };
  readonly count = {
    add: (table: string, id: string, field: string, delta: number) =>
      this.countAdd(table, id, field, delta),
  };
  readonly field = Object.assign(
    (table: string, id: string, field: string): Editor => this.edit(table, id, field),
    {
      merge: (table: string, id: string, field: string, change: { update: ArrayBuffer }) =>
        this.fieldMerge(table, id, field, change),
      author: async (
        _table: string,
        _id: string,
        _field: string,
        _change: { action: string; intent: HostedIntent },
      ): Promise<HostedAuthored> => {
        throw new EmbeddedUnsupportedError(
          "field.author authors as the hosted writer, so it runs only in hosted server code; a device authors through its field handle.",
        );
      },
    },
  );
  readonly set = {
    add: (table: string, id: string, field: string, value: unknown) =>
      this.updateSet("set.add", table, id, field, value),
    delete: (table: string, id: string, field: string, value: unknown) =>
      this.updateSet("set.delete", table, id, field, value),
  };
  readonly text = {
    splice: (
      table: string,
      id: string,
      field: string,
      change: { delete: number; index: number; insert: string },
    ) => this.textSplice(table, id, field, change),
  };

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
    for (const merge of def.mergeFields ?? []) {
      if (merge.kind !== "doc" || merge.paged !== true) continue;
      const expected = docField(def.name, id, merge.field);
      if (hasFieldPath(fields, merge.field)) {
        throw new EmbeddedInvalidArgumentError(
          `insert: ${def.name}.${merge.field} docField capability is produced by the row address`,
        );
      }
      assignFieldPath(fields, merge.field, expected);
    }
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
    if (owner(id) !== table)
      throw new EmbeddedInvalidArgumentError(`patch: id does not belong to table ${table}`);
    const current = await this.read(table, id, "observed", false, false);
    if (!current) throw new EmbeddedInvalidArgumentError(`Update on nonexistent document ID ${id}`);
    for (const field of Object.keys(partial)) this.tracker?.field?.(table, id, root(field));
    assertNoSystemFieldConflict("patch", partial, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      return this.patchLocalFields(def, current, partial);
    }
    assertNoExplicitMergeWrite(def, "patch", partial);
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
      });
      return;
    }
    const mergedCols = extractColEntries(def, mergedData);
    const currentCols = extractColEntries(def, current);
    this.stage(def, id, mergedData, current._creationTime, {
      cols: mergedCols,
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
    if (owner(id) !== table)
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
    if (!allowedRestore) assertNoExplicitMergeWrite(def, "replace", value);
    this.stage(def, id, data(value), current._creationTime);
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
    if (owner(id) !== table)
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
    if (def.placement === "replicated") {
      const forbidden = (def.localFields ?? []).find(({ field }) => Object.hasOwn(visible, field));
      if (forbidden !== undefined) {
        throw new EmbeddedInvalidArgumentError(
          `Replicated document write contains device-only field ${def.name}.${forbidden.field}.`,
        );
      }
    }
    if (def.document)
      validateJson(visible, ordinaryDocument(def.document, mergeFields(def)), def.name);
    const data = Value.clone(visible);
    let paged = false;
    for (const field of def.mergeFields ?? []) {
      if (field.kind !== "doc" || field.paged !== true) continue;
      paged = true;
      assignFieldPath(data, field.field, {});
    }
    if (!fits(data)) throw inadmissible("limitExceeded");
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
    if (paged) {
      writes.view(def.name, id, { ...Value.clone(visible), _id: id, _creationTime: creationTime });
    }
  }

  /** The table a merge intent targets, once the row and the field's declared kind admit it. */
  private mergeTarget(
    operation: string,
    table: string,
    id: string,
    field: string,
    kind?: MergeKind,
  ): TableDef {
    if (this.view === "device") {
      throw new EmbeddedUnsupportedError("Local functions cannot write replicated merge fields.");
    }
    if (owner(id) !== table)
      throw new EmbeddedInvalidArgumentError(`${operation}: id is not in ${table}`);
    const def = tableDef(this.schema, table, this.view);
    if (kind !== undefined) assertIntentField(table, field, kind, mergeKind(def, field));
    return def;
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
    if (!pagedMerge(def, field) && !fits(next)) throw inadmissible("limitExceeded");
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

  /** The editor of one collaborative field: its edits commit as one group with the mutation. */
  private edit(table: string, id: string, field: string): Editor {
    const def = this.mergeTarget("field", table, id, field);
    const kind = mergeKind(def, field);
    if (kind === undefined)
      throw new EmbeddedInvalidArgumentError(`${table}.${field} is not an embedded merge field`);
    return this.writes.editor(def.name, id, field, kind);
  }

  /**
   * Stages each edited field's plan as the op the commit authors, and the projection the row
   * carries. The group is authored against whatever the field holds when the mutation commits and
   * merges wherever it has moved since, so no read here is a witness of the mutation's outcome.
   */
  async settle(): Promise<void> {
    for (const { table, id, field, editor } of this.writes.edits.values()) {
      if (editor.empty) continue;
      const def = tableDef(this.schema, table, this.view);
      const kind = editor.kind;
      const current = await this.read(table, id, "none", false);
      if (!current) throw new EmbeddedInvalidArgumentError(`field: document not found: ${id}`);
      const plan = editor.plan();
      const paged = pagedMerge(def, field);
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
          kind: "field.plan",
          plan,
        });
        continue;
      }
      const seeded = paged ? current : await this.read(table, id, { seed: field }, false);
      if (!seeded) throw new EmbeddedInvalidArgumentError(`field: document not found: ${id}`);
      const op: MergeOp = {
        table: def.name,
        id,
        field,
        seed: paged ? {} : mergeSeed(seeded, field, kind),
        kind: "field.plan",
        plan,
      };
      const projection = paged
        ? docField(def.name, id, field)
        : await this.store.merge.value.read({ table: def.name, rowId: id, field }, [
            ...this.writes.mergeOpsOf(def.name, id),
            op,
          ]);
      this.contribute(def, seeded, field, projection, op, op.seed);
    }
  }

  private async fieldMerge(
    table: string,
    id: string,
    field: string,
    change: { update: ArrayBuffer },
  ): Promise<void> {
    const def = this.mergeTarget("field.merge", table, id, field);
    const kind = mergeKind(def, field);
    if (kind === undefined)
      throw new EmbeddedInvalidArgumentError(`${table}.${field} is not an embedded merge field`);
    // The update is already-authored causal history: it merges wherever the field has moved, so
    // nothing about this mutation's outcome depends on the base the field is read at here.
    const current = await this.read(table, id, "none", false);
    if (!current) throw new EmbeddedInvalidArgumentError(`field.merge: document not found: ${id}`);
    const bytes = new Uint8Array(change.update);
    const update = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
    const paged = pagedMerge(def, field);
    // An undisclosed field with a manifest never renders here: its seed is ignored once the field
    // holds history, and nothing this function can read shows its value, so staging the whole
    // projection would cost the size of the field on every group.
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
        kind: "field.merge",
        update,
      });
      return;
    }
    const seeded = paged ? current : await this.read(table, id, { field }, false);
    if (!seeded) throw new EmbeddedInvalidArgumentError(`field.merge: document not found: ${id}`);
    const op: MergeOp = {
      table: def.name,
      id,
      field,
      seed: paged ? {} : mergeSeed(seeded, field, kind),
      kind: "field.merge",
      update,
    };
    const projection = paged
      ? docField(def.name, id, field)
      : await this.store.merge.value.read({ table: def.name, rowId: id, field }, [
          ...this.writes.mergeOpsOf(def.name, id),
          op,
        ]);
    this.contribute(def, seeded, field, projection, op, op.seed);
  }

  private async countAdd(table: string, id: string, field: string, delta: number): Promise<void> {
    const def = this.mergeTarget("count.add", table, id, field, "count");
    const current = await this.read(table, id, { field }, false);
    const decision = validateCountAdd(table, id, field, current, delta);
    if (!decision.consume || !current) return;
    this.contribute(
      def,
      current,
      field,
      decision.next,
      { kind: "count.add", delta },
      mergeSeed(current, field, "count"),
    );
  }

  private async updateSet(
    kind: "set.add" | "set.delete",
    table: string,
    id: string,
    field: string,
    value: unknown,
  ): Promise<void> {
    const def = this.mergeTarget(kind, table, id, field, "set");
    Value.settled(value, "merge set values");
    const current = await this.read(table, id, { field }, false);
    const members = validateSetField(kind, table, id, field, current);
    if (!current) return;
    const next =
      kind === "set.delete"
        ? members.filter((member) => !Value.equal(member, value))
        : members.some((member) => Value.equal(member, value))
          ? members
          : [...members, Value.clone(value)];
    this.contribute(
      def,
      current,
      field,
      next,
      { kind, value: Value.clone(value) },
      mergeSeed(current, field, "set"),
    );
  }

  private async textSplice(
    table: string,
    id: string,
    field: string,
    change: { delete: number; index: number; insert: string },
  ): Promise<void> {
    const def = this.mergeTarget("text.splice", table, id, field, "text");
    const current = await this.read(table, id, { field }, false);
    const source = validateTextSplice(table, id, field, current, change);
    if (!current) return;
    const end = change.index + change.delete;
    const next = source.slice(0, change.index) + change.insert + source.slice(end);
    this.contribute(
      def,
      current,
      field,
      next,
      { kind: "text.splice", ...textSpliceIntent(source, change) },
      source,
    );
  }

  /** A device function's patch of a replicated row reaches only its device-only fields. */
  private patchLocalFields(
    def: TableDef,
    current: StoredDoc,
    partial: Record<string, unknown>,
  ): void {
    const { writes } = this;
    const table = def.name;
    const id = current._id;
    const local = new Map((def.localFields ?? []).map((field) => [field.field, field]));
    const next = { ...current };
    for (const [field, value] of Object.entries(partial)) {
      const declared = local.get(field);
      if (declared === undefined) {
        throw new EmbeddedUnsupportedError(
          `Local functions cannot write replicated field ${def.name}.${field}.`,
        );
      }
      // Absent only for a field the target dropped; a throw here fails a store that must open.
      if (value !== undefined && declared.validator !== undefined) {
        validateJson(value, declared.validator, `${def.name}.${field}`);
      }
      const key = `${table}${SEP}${id}${SEP}${field}`;
      if (value === undefined) {
        writes.localField(key, undefined);
        writes.localFieldDelete(key, { table, id, field });
        delete next[field];
        continue;
      }
      writes.localFieldDelete(key, undefined);
      const pendingCommitTs = Value.pending(value);
      writes.localField(key, {
        table,
        id,
        field,
        value: Value.clone(value),
        ...(pendingCommitTs ? { pendingCommitTs: true } : {}),
      });
      Value.put(next, field, value);
    }
    writes.view(table, id, next);
  }
}

function mergeKind(def: TableDef, field: string): MergeKind | undefined {
  return def.mergeFields?.find((candidate) => candidate.field === field)?.kind;
}

function pagedMerge(def: TableDef, field: string): boolean {
  const merge = def.mergeFields?.find((candidate) => candidate.field === field);
  return merge?.kind === "doc" && merge.paged === true;
}

function mergeSeed(document: Record<string, unknown>, field: string, kind: MergeKind): unknown {
  const value = fieldValue(document, field);
  return Value.clone(value === undefined ? emptyMergeValue(kind) : value);
}

function assertMergeInitialValues(def: TableDef, value: Record<string, unknown>): void {
  for (const meta of def.mergeFields ?? []) {
    const initial = fieldValue(value, meta.field);
    if (initial === undefined) continue;
    if (
      meta.kind === "doc" &&
      meta.paged === true &&
      decodeCapability(initial, "docField") === undefined
    ) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} paged document must be its docField capability`,
      );
    }
    if (meta.kind === "count" && (typeof initial !== "number" || !Number.isFinite(initial))) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial count must be a finite number`,
      );
    }
    if (meta.kind === "text" && typeof initial === "string" && hasUnpairedSurrogate(initial)) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial text is not valid Unicode (contains an unpaired surrogate)`,
      );
    }
    if (!(meta.kind === "doc" && meta.paged === true) && !fits(initial)) {
      throw inadmissible("limitExceeded");
    }
    if (
      meta.kind === "doc" &&
      meta.paged !== true &&
      (typeof initial !== "object" ||
        initial === null ||
        Array.isArray(initial) ||
        Object.keys(initial).length !== 0)
    ) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial document projection must be an empty object; initialize causal structure through ctx.db.field.merge`,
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

function hasFieldPath(value: Record<string, unknown>, field: string): boolean {
  const segments = field.split(".");
  const last = segments.pop();
  if (last === undefined) return false;
  let cursor: Record<string, unknown> | undefined = value;
  for (const segment of segments) cursor = Value.plain(cursor?.[segment]);
  return cursor !== undefined && Object.hasOwn(cursor, last);
}

function assignFieldPath(value: Record<string, unknown>, field: string, next: unknown): void {
  const segments = field.split(".");
  const last = segments.pop();
  if (last === undefined) return;
  let cursor = value;
  for (const segment of segments) {
    const child: Record<string, unknown> = Value.plain(cursor[segment]) ?? {};
    cursor[segment] = child;
    cursor = child;
  }
  cursor[last] = Value.clone(next);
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
