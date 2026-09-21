import type {
  DocumentByName as Doc,
  GenericDataModel,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { CommitTsPlaceholder, GenericId as Id } from "convex/values";
import type {
  ColEntries,
  MergeOp,
  MergeRestore,
  FileSurface,
  DeleteIn,
  IdMapping,
  OneDocWriteCommit,
  RuntimeStorage,
  RuntimeStorageReader,
  StoreSchema,
  StoredDoc,
  TableDef,
  DocWrite,
  WriteBatch,
} from "../storage/types";
import { hashDocument } from "../lib/hash";
import { record } from "../lib/record";
import {
  disclosedFields,
  guardDisclosure,
  omitHiddenFields,
  type DisclosureMap,
} from "../schema/disclosure";
import {
  assertIntentField,
  assertTextBase,
  emptyMergeValue,
  fieldValue,
  hasUnpairedSurrogate,
  textSpliceIntent,
  validateCountAdd,
  validateSetField,
  validateTextSplice,
} from "../schema/field";
import { Query, type QueryOverlay, type ReadTracker, typed } from "./query";
import { validateJson } from "./validate";
import {
  assertNoSystemFieldConflict,
  data,
  extractColEntries,
  type Ids,
  known,
  materialize,
  owner,
} from "./doc";
import { commitTsPlaceholder, Value } from "./value";

export type Schema = Map<string, TableDef>;

export function tables(schema: StoreSchema): Schema {
  return new Map(schema.tables.map((t) => [t.name, t]));
}

export interface DatabaseReader<DM extends GenericDataModel> {
  get<T extends TableNamesInDataModel<DM>>(table: T, id: Id<T>): Promise<Doc<DM, T> | null>;
  get<T extends TableNamesInDataModel<DM>>(id: Id<T>): Promise<Doc<DM, T> | null>;
  normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null;
  query<T extends TableNamesInDataModel<DM>>(table: T): Query<DM, T>;
  system: DatabaseReader<DM>;
  table<T extends TableNamesInDataModel<DM>>(
    table: T,
  ): {
    get(id: Id<T>): Promise<Doc<DM, T> | null>;
    query(): Query<DM, T>;
  };
}

export interface DatabaseWriter<DM extends GenericDataModel> extends DatabaseReader<DM> {
  vars: { readonly commitTs: CommitTsPlaceholder };
  count: {
    add<T extends TableNamesInDataModel<DM>>(
      table: T,
      id: Id<T>,
      field: string,
      delta: number,
    ): Promise<void>;
  };
  field: {
    merge<T extends TableNamesInDataModel<DM>>(
      table: T,
      id: Id<T>,
      field: string,
      change: { update: ArrayBuffer },
    ): Promise<void>;
  };
  insert<T extends TableNamesInDataModel<DM>>(
    table: T,
    value: WithoutSystemFields<Doc<DM, T>>,
  ): Promise<Id<T>>;
  patch<T extends TableNamesInDataModel<DM>>(
    id: Id<T>,
    partial: Partial<WithoutSystemFields<Doc<DM, T>>>,
  ): Promise<void>;
  patch<T extends TableNamesInDataModel<DM>>(
    table: T,
    id: Id<T>,
    partial: Partial<WithoutSystemFields<Doc<DM, T>>>,
  ): Promise<void>;
  replace<T extends TableNamesInDataModel<DM>>(
    id: Id<T>,
    value: WithoutSystemFields<Doc<DM, T>>,
  ): Promise<void>;
  replace<T extends TableNamesInDataModel<DM>>(
    table: T,
    id: Id<T>,
    value: WithoutSystemFields<Doc<DM, T>>,
  ): Promise<void>;
  set: {
    add<T extends TableNamesInDataModel<DM>>(
      table: T,
      id: Id<T>,
      field: string,
      value: unknown,
    ): Promise<void>;
    delete<T extends TableNamesInDataModel<DM>>(
      table: T,
      id: Id<T>,
      field: string,
      value: unknown,
    ): Promise<void>;
  };
  text: {
    splice<T extends TableNamesInDataModel<DM>>(
      table: T,
      id: Id<T>,
      field: string,
      change: { delete: number; index: number; insert: string; base?: string },
    ): Promise<void>;
  };
  delete(id: Id<TableNamesInDataModel<DM>>): Promise<void>;
  delete<T extends TableNamesInDataModel<DM>>(table: T, id: Id<T>): Promise<void>;
  table<T extends TableNamesInDataModel<DM>>(
    table: T,
  ): {
    delete(id: Id<T>): Promise<void>;
    get(id: Id<T>): Promise<Doc<DM, T> | null>;
    insert(value: WithoutSystemFields<Doc<DM, T>>): Promise<Id<T>>;
    patch(id: Id<T>, partial: Partial<WithoutSystemFields<Doc<DM, T>>>): Promise<void>;
    query(): Query<DM, T>;
    replace(id: Id<T>, value: WithoutSystemFields<Doc<DM, T>>): Promise<void>;
  };
}

type StoreView = "replicated" | "device";
type ReaderStore = RuntimeStorageReader & Partial<{ file: FileSurface }>;
type WriterStore = ReaderStore & Pick<RuntimeStorage, "clock">;
type MergeKind = "count" | "doc" | "set" | "text";

function tableDef(schema: Schema, table: string, view: StoreView): TableDef {
  const def = schema.get(table);
  if (!def) throw new Error(`unknown table: ${table}`);
  if (view === "replicated" && def.placement !== "replicated") {
    throw new Error(`Replicated functions cannot access device table ${def.name}.`);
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
    throw new Error(
      `replace cannot write embedded merge fields on ${def.name}; use ctx.db.count/set/text intent APIs`,
    );
  }
  const patched = new Set(Object.keys(value));
  const blocked = fields.find((field) => patched.has(root(field.field)));
  if (blocked) {
    throw new Error(
      `patch cannot write embedded ${blocked.kind} field ${def.name}.${blocked.field}; use ctx.db.${blocked.kind} intent APIs`,
    );
  }
}

interface MergeReadWitness {
  field: string;
  epoch: number;
  cursor?: string;
}

async function mergeReadWitnesses(
  store: RuntimeStorageReader,
  def: TableDef,
  document: Record<string, unknown> | undefined,
  fields?: readonly string[],
): Promise<MergeReadWitness[]> {
  if (document === undefined) return [];
  return await Promise.all(
    mergeFields(def)
      .filter((field) => fields === undefined || fields.includes(field))
      .map(async (field) => {
        const manifest = await store.merge.manifest.read({
          table: def.name,
          rowId: String(document._id),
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

/**
 * What one read commits the mutation to on the document's merge fields.
 *
 * A witness is the hosted replay's proof that the mutation's outcome was computed against the
 * same field state, so a read records one exactly when the outcome depends on it: the handler's
 * own view records whatever it touches, an index-based intent records the field it is derived
 * against, and an already-authored update records nothing because it merges wherever the field
 * has moved.
 */
type MergeWitnessing = "observed" | "none" | { readonly field: string };

function observeMergeReads(
  document: StoredDoc,
  available: MergeReadWitness[],
  observed: MergeReadWitness[],
): StoredDoc {
  const observedFields = new Set(observed.map(({ field }) => field));
  const mark = (property: PropertyKey): void => {
    if (typeof property !== "string") return;
    for (const witness of available) {
      if (root(witness.field) !== property || observedFields.has(witness.field)) continue;
      observedFields.add(witness.field);
      observed.push(witness);
    }
  };
  return new Proxy(document, {
    get(target, property, receiver) {
      mark(property);
      return Reflect.get(target, property, receiver);
    },
    getOwnPropertyDescriptor(target, property) {
      mark(property);
      return Reflect.getOwnPropertyDescriptor(target, property);
    },
    has(target, property) {
      mark(property);
      return Reflect.has(target, property);
    },
  });
}

/** The stored row as the function sees it: device fields laid over, undisclosed fields hidden. */
function shown(
  def: TableDef,
  stored: StoredDoc,
  fields: Record<string, unknown> | undefined,
  disclosure: DisclosureMap | undefined,
): StoredDoc {
  const all = mergeFields(def);
  const selected = disclosedFields(disclosure, def.name, all);
  const doc: StoredDoc = { ...stored, ...omitHiddenFields(fields, all, selected) };
  return guardDisclosure(def.name, doc, all, selected);
}

/** `ctx.db` for a query: reads through the store, recording each read with the tracker. */
export class Reader<DM extends GenericDataModel> implements DatabaseReader<DM> {
  constructor(
    private readonly store: ReaderStore,
    private readonly schema: Schema,
    private readonly tracker?: ReadTracker,
    private readonly view: StoreView = "replicated",
    private readonly disclosure?: DisclosureMap,
  ) {}

  async get<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    maybeId?: Id<T>,
  ): Promise<Doc<DM, T> | null> {
    const { store, tracker, view, disclosure } = this;
    const { table, id } = getArgs(tableOrId, maybeId);
    if (table === "" && store.remote !== undefined && owner(id) === undefined) {
      tracker?.authority?.readPoint(false);
      return null;
    }
    const def = tableDef(this.schema, table, view);
    const minted = owner(id);
    let localId = id;
    if (minted === undefined) {
      if (store.remote !== undefined) {
        const found = await mapped(store, def.name, id);
        if (found !== undefined) localId = found;
      }
      if (localId === id) {
        // An unmapped hosted id can only be resolved by a later disclosure of the table.
        tracker?.table(def.name);
        tracker?.authority?.readPoint(false);
        return null;
      }
    } else if (minted !== table) {
      throw new Error(`get: id does not belong to table ${table}`);
    }
    tracker?.doc?.(def.name, localId);
    const all = mergeFields(def);
    const stored = await store.doc.read(
      def.name,
      localId,
      disclosure === undefined ? undefined : disclosedFields(disclosure, def.name, all),
    );
    tracker?.authority?.readPoint(stored !== undefined && stored !== null, localId);
    tracker?.point?.({
      table: def.name,
      id: localId,
      version: stored ? ((await store.doc.version.read(def.name, localId)) ?? 0) : 0,
      // Causality metadata for the push envelope, not query output: witnesses cover every declared
      // field regardless of disclosure, or a push for an undisclosed field has no base to rebase on.
      merge: await mergeReadWitnesses(store, def, stored),
      contentHash: await hashDocument(stored ?? null, all),
    });
    if (!stored) return null;
    const fields =
      view === "device" && def.placement === "replicated"
        ? await store.local?.fields.read(def.name, localId)
        : undefined;
    return typed<DM, T>(shown(def, stored, fields, disclosure));
  }

  normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
    return known(table, id);
  }

  query<T extends TableNamesInDataModel<DM>>(table: T): Query<DM, T> {
    const { store, tracker, view, disclosure } = this;
    const def = tableDef(this.schema, table, view);
    return new Query<DM, T>(store, def, undefined, tracker, {}, view, disclosure);
  }

  get system(): DatabaseReader<DM> {
    return new System<DM>(this.store);
  }

  table<T extends TableNamesInDataModel<DM>>(table: T) {
    tableDef(this.schema, table, this.view);
    return {
      get: (id: Id<T>) => this.get(table, id),
      query: () => this.query(table),
    };
  }
}

interface StagedWrite {
  mergeOnly: boolean;
  dataOnly: boolean;
  input: DocWrite;
}

interface LocalFieldWrite {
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

/** Everything a writer has staged; a snapshot is a copy of it. */
export interface WriterSnapshot {
  docWrites: Map<string, Map<string, StagedWrite>>;
  deletes: Map<string, Set<string>>;
  mergeOps: MergeOp[];
  mergeRestores: MergeRestore[];
  freshIds: DeleteIn[];
  idMappings: IdMapping[];
  localFieldWrites: Map<string, LocalFieldWrite>;
  localFieldDeletes: Map<string, { table: string; id: string; field: string }>;
  deviceViews: Map<string, Map<string, StoredDoc>>;
  revisionRestores: Map<string, RevisionRestore>;
  pendingCommitTsCount: number;
}

function copied(staged: WriterSnapshot): WriterSnapshot {
  return {
    docWrites: new Map([...staged.docWrites].map(([table, map]) => [table, new Map(map)])),
    deletes: new Map([...staged.deletes].map(([table, ids]) => [table, new Set(ids)])),
    mergeOps: [...staged.mergeOps],
    mergeRestores: [...staged.mergeRestores],
    freshIds: [...staged.freshIds],
    idMappings: [...staged.idMappings],
    localFieldWrites: new Map(staged.localFieldWrites),
    localFieldDeletes: new Map(staged.localFieldDeletes),
    deviceViews: new Map([...staged.deviceViews].map(([table, docs]) => [table, new Map(docs)])),
    revisionRestores: new Map(staged.revisionRestores),
    pendingCommitTsCount: staged.pendingCommitTsCount,
  };
}

const SEP = "\u0000";

/**
 * One scope's writes inside a mutation: the staged rows a handler sees through `db`, and the
 * batch the store commits. `rows` is what the runtime itself reads and writes.
 */
export class Writer<DM extends GenericDataModel> {
  readonly db: DatabaseWriter<DM>;
  readonly rows = {
    get: (id: string) => this.read(id),
    patch: (table: string, id: string, partial: Record<string, unknown>) =>
      this.patchRow(table, id, partial),
    delete: (table: string, id: string) => this.deleteRow(table, id),
  };
  private staged: WriterSnapshot = {
    docWrites: new Map(),
    deletes: new Map(),
    mergeOps: [],
    mergeRestores: [],
    freshIds: [],
    idMappings: [],
    localFieldWrites: new Map(),
    localFieldDeletes: new Map(),
    deviceViews: new Map(),
    revisionRestores: new Map(),
    pendingCommitTsCount: 0,
  };
  private readonly pointBases = new Map<
    string,
    Promise<{ contentHash: string; stored: StoredDoc | undefined; version: number }>
  >();

  constructor(
    private readonly store: WriterStore,
    private readonly schema: Schema,
    private readonly ids: Ids,
    private readonly tracker?: ReadTracker,
    private readonly view: StoreView = "replicated",
    private readonly disclosure?: DisclosureMap,
  ) {
    this.db = this.database();
  }

  mergeRestore(restore: MergeRestore): void {
    this.staged.mergeRestores.push(restore);
  }

  revisionRestore(expectation: RevisionRestore): void {
    this.staged.revisionRestores.set(`${expectation.table}${SEP}${expectation.rowId}`, expectation);
  }

  restoreDocument(
    table: string,
    id: string,
    value: Record<string, unknown>,
    creationTime: number,
    existingMapping?: IdMapping,
  ): void {
    const def = tableDef(this.schema, table, this.view);
    if (owner(id) !== table) throw new Error(`restore: id does not belong to table ${table}`);
    assertNoSystemFieldConflict("restore", value, { creationTime, id });
    this.stage(def, id, data(value), creationTime);
    const convexId = existingMapping?.mapping === "mapped" ? existingMapping.convexId : undefined;
    this.staged.idMappings.push({
      table: def.name,
      localId: id,
      ...(convexId === undefined
        ? { mapping: "local" as const }
        : { mapping: "mapped" as const, convexId }),
      createdTime: existingMapping?.createdTime ?? Math.trunc(creationTime),
      updatedTime: this.store.clock.read(),
    });
  }

  batch(): WriteBatch {
    const { staged } = this;
    const docWrites: DocWrite[] = [];
    const mergeOnlyIds: DeleteIn[] = [];
    const dataOnlyIds: DeleteIn[] = [];
    for (const map of staged.docWrites.values()) {
      for (const entry of map.values()) {
        docWrites.push(entry.input);
        const row = { table: entry.input.table, id: entry.input.id };
        if (entry.mergeOnly) mergeOnlyIds.push(row);
        if (entry.dataOnly) dataOnlyIds.push(row);
      }
    }
    const deletes: DeleteIn[] = [];
    for (const [table, ids] of staged.deletes) {
      for (const id of ids) deletes.push({ table, id });
    }
    return {
      mergeOps: [...staged.mergeOps],
      mergeOnlyIds,
      mergeRestores: [...staged.mergeRestores],
      dataOnlyIds,
      deletes,
      freshIds: [...staged.freshIds],
      idMappings: [...staged.idMappings],
      localFieldDeletes: [...staged.localFieldDeletes.values()],
      localFieldWrites: [...staged.localFieldWrites.values()],
      docWrites,
      ...(staged.pendingCommitTsCount > 0 ? { pendingCommitTs: true } : {}),
    };
  }

  oneDocWrite(): OneDocWriteCommit | undefined {
    const { staged } = this;
    if (
      staged.mergeOps.length > 0 ||
      staged.mergeRestores.length > 0 ||
      staged.idMappings.length > 0 ||
      staged.localFieldWrites.size > 0 ||
      staged.localFieldDeletes.size > 0 ||
      staged.deletes.size > 0 ||
      staged.docWrites.size !== 1
    ) {
      return undefined;
    }
    const [entries] = staged.docWrites.values();
    if (entries?.size !== 1) return undefined;
    const [entry] = entries.values();
    if (!entry || entry.input.pendingCommitTs === true) return undefined;
    const { freshIds } = staged;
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

  snapshot(): WriterSnapshot {
    return copied(this.staged);
  }

  restore(snapshot: WriterSnapshot): void {
    this.staged = copied(snapshot);
  }

  private stage(
    def: TableDef,
    id: string,
    data: Record<string, unknown>,
    creationTime: number,
    options: { cols?: ColEntries; mergeOnly?: boolean; dataOnly?: boolean } = {},
  ): void {
    if (def.placement === "replicated") {
      const forbidden = (def.localFields ?? []).find(({ field }) => Object.hasOwn(data, field));
      if (forbidden !== undefined) {
        throw new Error(
          `Replicated document write contains device-only field ${def.name}.${forbidden.field}.`,
        );
      }
    }
    if (def.document) validateJson(data, def.document, def.name);
    this.staged.deletes.get(def.name)?.delete(id);
    let docWrites = this.staged.docWrites.get(def.name);
    if (!docWrites) this.staged.docWrites.set(def.name, (docWrites = new Map()));
    const previous = docWrites.get(id);
    const pendingCommitTs = Value.pending(data);
    if (previous?.input.pendingCommitTs === true) this.staged.pendingCommitTsCount -= 1;
    if (pendingCommitTs) this.staged.pendingCommitTsCount += 1;
    docWrites.set(id, {
      mergeOnly: options.mergeOnly === true && previous?.mergeOnly !== false,
      dataOnly: options.dataOnly === true,
      input: {
        table: def.name,
        id,
        data,
        cols: options.cols ?? (options.dataOnly === true ? [] : extractColEntries(def, data)),
        creationTime,
        ...(pendingCommitTs ? { pendingCommitTs: true } : {}),
      },
    });
  }

  private pointBase(def: TableDef, id: string) {
    const key = `${def.name}${SEP}${id}`;
    let pending = this.pointBases.get(key);
    if (pending) return pending;
    const { store } = this;
    pending = (async () => {
      const stored = await store.doc.read(def.name, id);
      return {
        stored,
        version: stored ? ((await store.doc.version.read(def.name, id)) ?? 0) : 0,
        contentHash: await hashDocument(stored ?? null, mergeFields(def)),
      };
    })();
    this.pointBases.set(key, pending);
    return pending;
  }

  // `disclosed` is the handler's view: the writer's own patch, replace, and merge paths read the
  // whole document, only `db.get` hides what the function did not disclose.
  private async read(
    id: string,
    witness: MergeWitnessing = "observed",
    disclosed = false,
  ): Promise<StoredDoc | null> {
    const { store, tracker, view, staged } = this;
    const def = tableDef(this.schema, owner(id) ?? "", view);
    const table = def.name;
    if (staged.deletes.get(table)?.has(id)) return null;
    const deviceView = staged.deviceViews.get(table)?.get(id);
    if (deviceView) return Value.clone(deviceView);
    const write = staged.docWrites.get(table)?.get(id);
    if (write && (tracker === undefined || typeof witness !== "object")) {
      return Value.clone(materialize(write.input));
    }
    tracker?.doc?.(table, id);
    const base = await this.pointBase(def, id);
    const available =
      witness === "none"
        ? []
        : await mergeReadWitnesses(
            store,
            def,
            base.stored,
            typeof witness === "object" ? [witness.field] : undefined,
          );
    const observed = typeof witness === "object" ? available : [];
    tracker?.point?.({
      table,
      id,
      version: base.version,
      contentHash: base.contentHash,
      merge: observed,
    });
    if (write) return Value.clone(materialize(write.input));
    if (!base.stored) return null;
    const fields =
      view === "device" && def.placement === "replicated"
        ? await store.local?.fields.read(table, id)
        : undefined;
    const document = disclosed
      ? shown(def, base.stored, fields, this.disclosure)
      : { ...base.stored, ...fields };
    return tracker === undefined || witness !== "observed"
      ? document
      : observeMergeReads(document, available, observed);
  }

  private overlay(def: TableDef): QueryOverlay {
    const { staged } = this;
    const table = def.name;
    return {
      staged: [
        ...[...(staged.docWrites.get(table)?.values() ?? [])].map((e) =>
          Value.clone(materialize(e.input)),
        ),
        ...[...(staged.deviceViews.get(table)?.values() ?? [])].map((doc) => Value.clone(doc)),
      ],
      deleted: staged.deletes.get(table) ?? EMPTY_DELETES,
    };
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
      throw new Error("Local functions cannot write replicated merge fields.");
    }
    if (owner(id) !== table) throw new Error(`${operation}: id is not in ${table}`);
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
    op: MergeOp,
  ): void {
    this.stage(
      def,
      current._id,
      data(withValueAtPath(current, field, next)),
      current._creationTime,
      { mergeOnly: true },
    );
    this.staged.mergeOps.push(op);
  }

  private async fieldMerge(
    table: string,
    id: string,
    field: string,
    change: { update: ArrayBuffer },
  ): Promise<void> {
    const def = this.mergeTarget("field.merge", table, id, field);
    const kind = mergeKind(def, field);
    if (kind === undefined) throw new Error(`${table}.${field} is not an embedded merge field`);
    // The update is already-authored causal history: it merges wherever the field has moved, so
    // nothing about this mutation's outcome depends on the base the field is read at here.
    const current = await this.read(id, "none");
    if (!current) throw new Error(`field.merge: document not found: ${id}`);
    const bytes = new Uint8Array(change.update);
    if (bytes.byteLength === 0) throw new Error(`field.merge: update must not be empty`);
    const op: MergeOp = {
      table: def.name,
      id,
      field,
      seed: mergeSeed(current, field, kind),
      kind: "field.merge",
      update: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
    };
    const projection = await this.store.merge.value.read({ table: def.name, rowId: id, field }, [
      ...this.staged.mergeOps,
      op,
    ]);
    this.contribute(def, current, field, projection, op);
  }

  private async countAdd(table: string, id: string, field: string, delta: number): Promise<void> {
    const def = this.mergeTarget("count.add", table, id, field, "count");
    const current = await this.read(id, { field });
    const decision = validateCountAdd(table, id, field, current, delta);
    if (!decision.consume || !current) return;
    this.contribute(def, current, field, decision.next, {
      table: def.name,
      id,
      field,
      seed: mergeSeed(current, field, "count"),
      kind: "count.add",
      delta,
    });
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
    const current = await this.read(id, { field });
    const members = validateSetField(kind, table, id, field, current);
    if (!current) return;
    const next =
      kind === "set.delete"
        ? members.filter((member) => !Value.equal(member, value))
        : members.some((member) => Value.equal(member, value))
          ? members
          : [...members, Value.clone(value)];
    this.contribute(def, current, field, next, {
      table: def.name,
      id,
      field,
      seed: mergeSeed(current, field, "set"),
      kind,
      value: Value.clone(value),
    });
  }

  private async textSplice(
    table: string,
    id: string,
    field: string,
    change: { delete: number; index: number; insert: string; base?: string },
  ): Promise<void> {
    const def = this.mergeTarget("text.splice", table, id, field, "text");
    const current = await this.read(id, { field });
    const source = validateTextSplice(table, id, field, current, change);
    if (!current) return;
    await assertTextBase(table, field, source, change.base);
    const end = change.index + change.delete;
    const next = source.slice(0, change.index) + change.insert + source.slice(end);
    this.contribute(def, current, field, next, {
      table: def.name,
      id,
      field,
      seed: source,
      kind: "text.splice",
      ...textSpliceIntent(source, change),
    });
  }

  private async patchRow(
    table: string,
    id: string,
    partial: Record<string, unknown>,
  ): Promise<void> {
    if (owner(id) !== table) throw new Error(`patch: id does not belong to table ${table}`);
    const current = await this.read(id);
    if (!current) throw new Error(`patch: document not found: ${id}`);
    assertNoSystemFieldConflict("patch", partial, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      return this.patchLocalFields(def, current, partial);
    }
    assertNoExplicitMergeWrite(def, "patch", partial);
    const mergedData = data({ ...current, ...partial });
    const patched = new Set(Object.keys(partial));
    if (!def.columns.some((column) => patched.has(root(column.field ?? column.name)))) {
      const previous = this.staged.docWrites.get(def.name)?.get(id);
      const fresh = this.staged.freshIds.some((row) => row.table === def.name && row.id === id);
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

  /** A device function's patch of a replicated row reaches only its device-only fields. */
  private patchLocalFields(
    def: TableDef,
    current: StoredDoc,
    partial: Record<string, unknown>,
  ): void {
    const { staged } = this;
    const table = def.name;
    const id = current._id;
    const local = new Map((def.localFields ?? []).map((field) => [field.field, field]));
    for (const [field, value] of Object.entries(partial)) {
      const declared = local.get(field);
      if (declared === undefined) {
        throw new Error(`Local functions cannot write replicated field ${def.name}.${field}.`);
      }
      // Absent only for a field the target dropped; a throw here fails a store that must open.
      if (value !== undefined && declared.validator !== undefined) {
        validateJson(value, declared.validator, `${def.name}.${field}`);
      }
    }
    const next = { ...current };
    for (const [field, value] of Object.entries(partial)) {
      const key = `${table}${SEP}${id}${SEP}${field}`;
      if (staged.localFieldWrites.get(key)?.pendingCommitTs === true) {
        staged.pendingCommitTsCount -= 1;
      }
      staged.localFieldWrites.delete(key);
      if (value === undefined) {
        staged.localFieldDeletes.set(key, { table, id, field });
        delete next[field];
        continue;
      }
      staged.localFieldDeletes.delete(key);
      const pendingCommitTs = Value.pending(value);
      if (pendingCommitTs) staged.pendingCommitTsCount += 1;
      staged.localFieldWrites.set(key, {
        table,
        id,
        field,
        value: Value.clone(value),
        ...(pendingCommitTs ? { pendingCommitTs: true } : {}),
      });
      next[field] = value;
    }
    let views = staged.deviceViews.get(table);
    if (!views) staged.deviceViews.set(table, (views = new Map()));
    views.set(id, next);
  }

  private async deleteRow(table: string, id: string): Promise<void> {
    const { view, staged } = this;
    const def = tableDef(this.schema, table, view);
    if (view === "device" && def.placement === "replicated") {
      throw new Error(`Local functions cannot delete replicated table ${table}.`);
    }
    if (owner(id) !== table) throw new Error(`delete: id does not belong to table ${table}`);
    const current = await this.read(id);
    if (!current) throw new Error(`delete: document not found: ${id}`);
    const existingMapping =
      view === "replicated" ? await this.store.id.read(def.name, id) : undefined;
    const convexId =
      existingMapping?.mapping === "mapped" || existingMapping?.mapping === "deleted"
        ? existingMapping.convexId
        : undefined;
    const restoreKey = `${def.name}${SEP}${id}`;
    const deletedWrite = staged.docWrites.get(def.name)?.get(id);
    if (deletedWrite?.input.pendingCommitTs === true) staged.pendingCommitTsCount -= 1;
    staged.docWrites.get(def.name)?.delete(id);
    let deletes = staged.deletes.get(def.name);
    if (!deletes) staged.deletes.set(def.name, (deletes = new Set()));
    deletes.add(id);
    staged.mergeOps = staged.mergeOps.filter((op) => op.table !== def.name || op.id !== id);
    if (view === "replicated") {
      staged.idMappings.push({
        table: def.name,
        localId: id,
        ...(convexId === undefined ? {} : { convexId }),
        mapping: "deleted",
        createdTime: existingMapping?.createdTime ?? current._creationTime,
        updatedTime: this.store.clock.read(),
      });
    }
    if (staged.revisionRestores.get(restoreKey)?.deleted)
      staged.revisionRestores.delete(restoreKey);
  }

  private database(): DatabaseWriter<DM> {
    const { store, schema, view, tracker, disclosure } = this;
    const db: DatabaseWriter<DM> = {
      vars: { commitTs: commitTsPlaceholder },
      count: { add: (table, id, field, delta) => this.countAdd(table, id, field, delta) },
      field: { merge: (table, id, field, change) => this.fieldMerge(table, id, field, change) },
      get: async <T extends TableNamesInDataModel<DM>>(
        tableOrId: T | Id<T>,
        maybeId?: Id<T>,
      ): Promise<Doc<DM, T> | null> => {
        const { table, id } = getArgs(tableOrId, maybeId);
        const minted = owner(id);
        if (minted === undefined) return null;
        if (minted !== table) throw new Error(`get: id does not belong to table ${table}`);
        const doc = await this.read(id, "observed", true);
        return doc === null ? null : typed<DM, T>(doc);
      },
      normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
        return known(table, id);
      },
      query: <T extends TableNamesInDataModel<DM>>(table: T): Query<DM, T> => {
        const def = tableDef(schema, table, view);
        return new Query<DM, T>(store, def, () => this.overlay(def), tracker, {}, view, disclosure);
      },
      get system(): DatabaseReader<DM> {
        return new System<DM>(store);
      },
      table<T extends TableNamesInDataModel<DM>>(table: T) {
        tableDef(schema, table, view);
        return {
          delete: (id: Id<T>) => db.delete(table, id),
          get: (id: Id<T>) => db.get(table, id),
          insert: (value: WithoutSystemFields<Doc<DM, T>>) => db.insert(table, value),
          patch: (id: Id<T>, partial: Partial<WithoutSystemFields<Doc<DM, T>>>) =>
            db.patch(table, id, partial),
          query: () => db.query(table),
          replace: (id: Id<T>, value: WithoutSystemFields<Doc<DM, T>>) =>
            db.replace(table, id, value),
        };
      },
      insert: <T extends TableNamesInDataModel<DM>>(
        table: T,
        value: WithoutSystemFields<Doc<DM, T>>,
      ): Promise<Id<T>> => {
        const id = this.ids.fresh(table);
        const fields = record(value) ?? {};
        assertNoSystemFieldConflict("insert", fields);
        const def = tableDef(schema, table, view);
        if (view === "device" && def.placement !== "device") {
          throw new Error(`Local functions cannot insert replicated table ${String(table)}.`);
        }
        assertMergeInitialValues(def, fields);
        const creationTime = store.clock.read();
        if (view === "replicated") {
          this.staged.freshIds.push({ table: def.name, id });
          this.staged.idMappings.push({
            table: def.name,
            localId: id,
            mapping: "local",
            createdTime: creationTime,
            updatedTime: creationTime,
          });
        }
        this.stage(def, id, data(fields), creationTime);
        return Promise.resolve(id);
      },
      patch: async <T extends TableNamesInDataModel<DM>>(
        tableOrId: T | Id<T>,
        idOrPartial: Id<T> | Partial<WithoutSystemFields<Doc<DM, T>>>,
        maybePartial?: Partial<WithoutSystemFields<Doc<DM, T>>>,
      ): Promise<void> => {
        const { table, id, value } = writeArgs(tableOrId, idOrPartial, maybePartial);
        await this.patchRow(table, id, value);
      },
      replace: async <T extends TableNamesInDataModel<DM>>(
        tableOrId: T | Id<T>,
        idOrValue: Id<T> | WithoutSystemFields<Doc<DM, T>>,
        maybeValue?: WithoutSystemFields<Doc<DM, T>>,
      ): Promise<void> => {
        const { table, id, value } = writeArgs(tableOrId, idOrValue, maybeValue);
        if (owner(id) !== table) throw new Error(`replace: id does not belong to table ${table}`);
        const current = await this.read(id);
        if (!current) throw new Error(`replace: document not found: ${id}`);
        assertNoSystemFieldConflict("replace", value, { creationTime: current._creationTime, id });
        const def = tableDef(schema, table, view);
        if (view === "device" && def.placement === "replicated") {
          throw new Error(`Local functions cannot replace replicated table ${table}.`);
        }
        const restoreKey = `${def.name}${SEP}${id}`;
        const restore = this.staged.revisionRestores.get(restoreKey);
        const allowedRestore =
          restore !== undefined &&
          !restore.deleted &&
          Value.equal(data(value), restore.value ?? {});
        if (!allowedRestore) assertNoExplicitMergeWrite(def, "replace", value);
        this.stage(def, id, data(value), current._creationTime);
        if (allowedRestore) this.staged.revisionRestores.delete(restoreKey);
      },
      set: {
        add: (table, id, field, value) => this.updateSet("set.add", table, id, field, value),
        delete: (table, id, field, value) => this.updateSet("set.delete", table, id, field, value),
      },
      text: { splice: (table, id, field, change) => this.textSplice(table, id, field, change) },
      delete: async (
        tableOrId: TableNamesInDataModel<DM> | Id<TableNamesInDataModel<DM>>,
        maybeId?: Id<TableNamesInDataModel<DM>>,
      ): Promise<void> => {
        const { table, id } = getArgs(tableOrId, maybeId);
        await this.deleteRow(table, id);
      },
    };
    return db;
  }
}

function mergeKind(def: TableDef, field: string): MergeKind | undefined {
  return def.mergeFields?.find((candidate) => candidate.field === field)?.kind;
}

function mergeSeed(document: Record<string, unknown>, field: string, kind: MergeKind): unknown {
  const value = fieldValue(document, field);
  return Value.clone(value === undefined ? emptyMergeValue(kind) : value);
}

const EMPTY_DELETES: ReadonlySet<string> = new Set();

function assertMergeInitialValues(def: TableDef, value: Record<string, unknown>): void {
  for (const meta of def.mergeFields ?? []) {
    const initial = fieldValue(value, meta.field);
    if (initial === undefined) continue;
    if (meta.kind === "count" && (typeof initial !== "number" || !Number.isFinite(initial))) {
      throw new Error(`insert: ${def.name}.${meta.field} initial count must be a finite number`);
    }
    if (meta.kind === "text" && typeof initial === "string" && hasUnpairedSurrogate(initial)) {
      throw new Error(
        `insert: ${def.name}.${meta.field} initial text is not valid Unicode (contains an unpaired surrogate)`,
      );
    }
    if (
      meta.kind === "doc" &&
      (typeof initial !== "object" ||
        initial === null ||
        Array.isArray(initial) ||
        Object.keys(initial).length !== 0)
    ) {
      throw new Error(
        `insert: ${def.name}.${meta.field} initial document projection must be an empty object; initialize causal structure through ctx.db.field.merge`,
      );
    }
  }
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
    const child = Value.clone(Value.plain(cursor[segment]) ?? {});
    cursor[segment] = child;
    cursor = child;
  }
  cursor[last] = Value.clone(next);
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
    if (maybeValue === undefined) throw new Error("A table write needs the document value.");
    return { table: tableOrId, id: idOrValue, value: maybeValue };
  }
  return { table: owner(tableOrId) ?? "", id: tableOrId, value: idOrValue };
}

/** `ctx.db.system`: only `_storage` is answered, from the store's file metadata. */
class System<DM extends GenericDataModel> implements DatabaseReader<DM> {
  constructor(private readonly store: ReaderStore) {}

  async get<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    maybeId?: Id<T>,
  ): Promise<Doc<DM, T> | null> {
    const { table, id } = getArgs(tableOrId, maybeId);
    if (table !== "_storage") {
      throw new Error(`Convex embedded runtime does not support system table ${table}.`);
    }
    if (!this.store.file) {
      throw new Error("Convex embedded runtime storage backend does not support file metadata.");
    }
    const metadata = await this.store.file.read(id);
    if (!metadata) return null;
    return typed<DM, T>({
      _id: metadata.storageId,
      _creationTime: metadata.createdTime,
      contentType: metadata.contentType,
      sha256: metadata.sha256,
      size: metadata.size,
    });
  }

  normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
    return String(table) === "_storage" ? known(table, id) : null;
  }

  query<T extends TableNamesInDataModel<DM>>(_table: T): Query<DM, T> {
    throw new Error("Convex embedded runtime does not support system tables yet.");
  }

  get system(): DatabaseReader<DM> {
    return this;
  }

  table<T extends TableNamesInDataModel<DM>>(table: T) {
    if (String(table) !== "_storage") {
      throw new Error(`Convex embedded runtime does not support system table ${String(table)}.`);
    }
    return {
      get: (id: Id<T>) => this.get(table, id),
      query: () => this.query(table),
    };
  }
}

/** The local id a hosted id is mapped to, or `undefined` when no mapping knows it. */
export async function mapped(
  store: RuntimeStorageReader,
  table: string,
  hostedId: string,
): Promise<string | undefined> {
  for (const mapping of await store.id.page.read(table)) {
    const convexId =
      mapping.mapping === "mapped" || mapping.mapping === "deleted" ? mapping.convexId : undefined;
    if (convexId === hostedId) return mapping.localId;
  }
  return undefined;
}
