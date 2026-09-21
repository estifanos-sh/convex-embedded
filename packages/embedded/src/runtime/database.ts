import type {
  DocumentByName as Doc,
  GenericDataModel,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type {
  ColEntries,
  MergeOp,
  MergeRestore,
  FileSurface,
  DeleteIn,
  IdMapping,
  OneDocWriteCommit,
  RuntimeStorageReader,
  RuntimeStorageWriter,
  StoreSchema,
  TableDef,
  DocWrite,
  WriteBatch,
} from "../storage/types";
import { hashDocument } from "../lib/hash";
import {
  disclosedFields,
  guardDisclosure,
  omitHiddenFields,
  type DisclosureMap,
} from "../schema/disclosure";
import { cloneTree, equals, plain } from "./codec";
import { record } from "../lib/record";
import {
  assertFiniteDelta,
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
import type { GenericId as Id } from "convex/values";
import { type Query, QueryBuilder, type QueryOverlay, type ReadTracker, typedDoc } from "./query";
import { validateJson } from "./validate";
import {
  assertNoSystemFieldConflict,
  createId,
  data,
  extractColEntries,
  known,
  materialize,
  type RawDoc,
  type StagedDoc,
  owner,
} from "./doc";
import { assertNoPendingCommitTs, commitTsPlaceholder, hasPendingCommitTs } from "./pending";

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
  vars: { readonly commitTs: import("convex/values").CommitTsPlaceholder };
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

function tableDef(schema: Schema, table: string): TableDef {
  const def = schema.get(table);
  if (!def) throw new Error(`unknown table: ${table}`);
  return def;
}

function assertViewTable(def: TableDef, view: "replicated" | "device"): void {
  if (view === "replicated" && def.placement !== "replicated") {
    throw new Error(`Replicated functions cannot access device table ${def.name}.`);
  }
}

function assertLocalFieldPatch(def: TableDef, partial: Record<string, unknown>): void {
  const local = new Map((def.localFields ?? []).map((field) => [field.field, field]));
  const forbidden = Object.keys(partial).find((field) => !local.has(field));
  if (forbidden !== undefined) {
    throw new Error(`Local functions cannot write replicated field ${def.name}.${forbidden}.`);
  }
  for (const [field, value] of Object.entries(partial)) {
    if (value === undefined) continue;
    const validator = local.get(field)?.validator;
    // Absent only for a field the target dropped; a throw here fails a store that must open.
    if (validator === undefined) continue;
    validateJson(value, validator, `${def.name}.${field}`);
  }
}

function assertNoLocalFields(def: TableDef, data: Record<string, unknown>): void {
  if (def.placement !== "replicated") return;
  const forbidden = (def.localFields ?? []).find(({ field }) => Object.hasOwn(data, field));
  if (forbidden !== undefined) {
    throw new Error(
      `Replicated document write contains device-only field ${def.name}.${forbidden.field}.`,
    );
  }
}

function colsEqual(
  left: readonly [string, unknown][],
  right: readonly [string, unknown][],
): boolean {
  return (
    left.length === right.length &&
    left.every(([name, value], index) => {
      const other = right[index];
      return other !== undefined && other[0] === name && equals(other[1], value);
    })
  );
}

/** The row a merge write targets; a write to a row that is not there is refused here. */
function present(operation: string, id: string, doc: RawDoc | null): RawDoc {
  if (doc === null) throw new Error(`${operation}: document not found: ${id}`);
  return doc;
}

function explicitMergeField(
  def: TableDef,
  field: string,
): NonNullable<TableDef["mergeFields"]>[number] | undefined {
  return def.mergeFields?.find((candidate) => candidate.field === field);
}

function assertMergeField(
  def: TableDef,
  field: string,
  kind: "count" | "doc" | "set" | "text",
): void {
  assertIntentField(def.name, field, kind, explicitMergeField(def, field)?.kind);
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

function patchTouchesIndexedColumn(def: TableDef, partial: Record<string, unknown>): boolean {
  if (def.columns.length === 0) return false;
  const patched = new Set(Object.keys(partial));
  return def.columns.some((column) => patched.has(root(column.field ?? column.name)));
}

async function mergeReadWitnesses(
  store: RuntimeStorageReader,
  def: TableDef,
  document: Record<string, unknown> | undefined,
  fields?: readonly string[],
) {
  if (document === undefined) return [];
  return await Promise.all(
    (def.mergeFields ?? [])
      .filter(({ field }) => fields === undefined || fields.includes(field))
      .map(async ({ field }) => {
        const manifest = await store.merge.manifest.read(def.name, String(document._id), field);
        return {
          field,
          epoch: manifest?.epoch ?? 0,
          ...(manifest?.acceptedCursor === undefined ? {} : { cursor: manifest.acceptedCursor }),
        };
      }),
  );
}

type MergeReadWitness = Awaited<ReturnType<typeof mergeReadWitnesses>>[number];

/**
 * What one read commits the mutation to on the document's merge fields.
 *
 * A witness is the hosted replay's proof that the mutation's outcome was computed against the
 * same field state, so a read records one exactly when the outcome depends on it: the handler's
 * own view records whatever it touches, an index-based intent records the field it is derived
 * against, and an already-authored update records nothing because it merges wherever the field
 * has moved.
 */
type MergeWitnessing =
  | { readonly kind: "observed" }
  | { readonly kind: "base"; readonly field: string }
  | { readonly kind: "none" };

const OBSERVED: MergeWitnessing = { kind: "observed" };
const NONE: MergeWitnessing = { kind: "none" };
const derivedAgainst = (field: string): MergeWitnessing => ({ kind: "base", field });

/** The top-level field a dotted path starts at. */
function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}

function observeMergeReads(
  document: RawDoc,
  available: MergeReadWitness[],
  observed: MergeReadWitness[],
): RawDoc {
  const roots = new Map<string, MergeReadWitness[]>();
  const observedFields = new Set(observed.map(({ field }) => field));
  for (const witness of available) {
    const top = root(witness.field);
    const fields = roots.get(top);
    if (fields) fields.push(witness);
    else roots.set(top, [witness]);
  }
  const mark = (property: PropertyKey): void => {
    if (typeof property !== "string") return;
    for (const witness of roots.get(property) ?? []) {
      if (observedFields.has(witness.field)) continue;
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

async function completePointRead(
  store: RuntimeStorageReader,
  def: TableDef,
  table: string,
  id: string,
  stored: RawDoc | undefined,
  tracker: ReadTracker | undefined,
  view: "replicated" | "device",
  disclosure?: DisclosureMap,
): Promise<RawDoc | null> {
  const version = stored ? ((await store.doc.version.read(table, id)) ?? 0) : 0;
  tracker?.point?.({
    table,
    id,
    version,
    // Causality metadata for the push envelope, not query output: witnesses cover every declared
    // field regardless of disclosure, or a push for an undisclosed field has no base to rebase on.
    merge: await mergeReadWitnesses(store, def, stored),
    contentHash: await hashDocument(
      stored ?? null,
      (def.mergeFields ?? []).map(({ field }) => field),
    ),
  });
  if (!stored) return null;
  const fields =
    view === "device" && def.placement === "replicated"
      ? await store.local?.fields.read(table, id)
      : undefined;
  const allFields = (def.mergeFields ?? []).map(({ field }) => field);
  const disclosed = disclosedFields(disclosure, def.name, allFields);
  const shown: RawDoc = { ...stored, ...omitHiddenFields(fields, allFields, disclosed) };
  return guardDisclosure(table, shown, allFields, disclosed);
}

type StoreView = "replicated" | "device";
type ReaderStore = RuntimeStorageReader & Partial<{ file: FileSurface }>;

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
    const def = tableDef(this.schema, table);
    assertViewTable(def, view);
    const readPoint = async (localId: string): Promise<Doc<DM, T> | null> => {
      tracker?.doc?.(table, localId);
      const stored = await store.doc.read(
        table,
        localId,
        disclosure === undefined
          ? undefined
          : disclosedFields(
              disclosure,
              def.name,
              (def.mergeFields ?? []).map(({ field }) => field),
            ),
      );
      tracker?.authority?.readPoint(stored !== undefined && stored !== null, localId);
      return typedDoc<DM, T>(
        await completePointRead(store, def, table, localId, stored, tracker, view, disclosure),
      );
    };
    const minted = owner(id);
    if (minted === table) return readPoint(id);
    if (minted !== undefined) {
      throw new Error(`get: id does not belong to table ${table}`);
    }
    if (store.remote !== undefined) {
      const localId = await mapped(store, table, id);
      if (localId !== undefined) return readPoint(localId);
    }
    // An unmapped hosted id can only be resolved by a later disclosure of the table.
    tracker?.table(table);
    tracker?.authority?.readPoint(false);
    return null;
  }

  normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
    return known(table, id);
  }

  query<T extends TableNamesInDataModel<DM>>(table: T): Query<DM, T> {
    const def = tableDef(this.schema, table);
    assertViewTable(def, this.view);
    return new QueryBuilder<DM, T>(
      this.store,
      def,
      undefined,
      this.tracker,
      {},
      this.view,
      this.disclosure,
    );
  }

  get system(): DatabaseReader<DM> {
    return systemReader<DM>(this.store);
  }

  table<T extends TableNamesInDataModel<DM>>(table: T) {
    assertViewTable(tableDef(this.schema, table), this.view);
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
  doc: StagedDoc;
}

interface LocalFieldWrite {
  table: string;
  id: string;
  field: string;
  value: unknown;
  pendingCommitTs?: true;
}

interface RevisionRestore {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
}

/**
 * One scope's writes inside a mutation: the staged rows a handler sees through `db`, and the
 * batch the store commits. `rows` is what the runtime itself reads and writes.
 */
export class Writer<DM extends GenericDataModel> {
  readonly db: DatabaseWriter<DM>;
  readonly rows = {
    get: (id: string): Promise<RawDoc | null> => this.read(id),
    patch: (table: string, id: string, partial: Record<string, unknown>): Promise<void> =>
      this.patchRow(table, id, partial),
    delete: (table: string, id: string): Promise<void> => this.deleteRow(table, id),
  };
  private readonly docWritesByTable = new Map<string, Map<string, StagedWrite>>();
  private readonly deletesByTable = new Map<string, Set<string>>();
  private readonly mergeOps: MergeOp[] = [];
  private readonly mergeRestores: MergeRestore[] = [];
  private readonly freshIds: DeleteIn[] = [];
  private readonly idMappings: IdMapping[] = [];
  private readonly localFieldWrites = new Map<string, LocalFieldWrite>();
  private readonly localFieldDeletes = new Map<
    string,
    { table: string; id: string; field: string }
  >();
  private readonly deviceViewsByTable = new Map<string, Map<string, RawDoc>>();
  private readonly revisionRestores = new Map<string, RevisionRestore>();
  private pendingCommitTsCount = 0;
  private readonly pointBases = new Map<
    string,
    Promise<{ contentHash: string; stored: RawDoc | undefined; version: number }>
  >();

  constructor(
    private readonly store: RuntimeStorageWriter & Partial<{ file: FileSurface }>,
    private readonly schema: Schema,
    private readonly tracker?: ReadTracker,
    private readonly view: StoreView = "replicated",
    private readonly disclosure?: DisclosureMap,
  ) {
    this.db = this.database();
  }

  mergeRestore(restore: MergeRestore): void {
    this.mergeRestores.push(restore);
  }

  revisionRestore(expectation: RevisionRestore): void {
    this.revisionRestores.set(`${expectation.table}\u0000${expectation.rowId}`, expectation);
  }

  restoreDocument(
    table: string,
    id: string,
    value: Record<string, unknown>,
    creationTime: number,
    existingMapping?: IdMapping,
  ): void {
    const def = tableDef(this.schema, table);
    if (owner(id) !== table) throw new Error(`restore: id does not belong to table ${table}`);
    assertNoSystemFieldConflict("restore", value, { creationTime, id });
    this.stage(def, id, data(value), creationTime);
    const updatedTime = this.store.clock.read();
    const convexId = existingMapping?.mapping === "mapped" ? existingMapping.convexId : undefined;
    this.idMappings.push({
      table,
      localId: id,
      ...(convexId === undefined
        ? { mapping: "local" as const }
        : { mapping: "mapped" as const, convexId }),
      createdTime: existingMapping?.createdTime ?? Math.trunc(creationTime),
      updatedTime,
    });
  }

  batch(): WriteBatch {
    const docWrites: DocWrite[] = [];
    const mergeOnlyIds: DeleteIn[] = [];
    const dataOnlyIds: DeleteIn[] = [];
    for (const map of this.docWritesByTable.values()) {
      for (const entry of map.values()) {
        docWrites.push(entry.input);
        if (entry.mergeOnly) {
          mergeOnlyIds.push({ table: entry.input.table, id: entry.input.id });
        }
        if (entry.dataOnly) {
          dataOnlyIds.push({ table: entry.input.table, id: entry.input.id });
        }
      }
    }
    const deletes: DeleteIn[] = [];
    for (const [table, ids] of this.deletesByTable) {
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
      this.deletesByTable.size > 0
    ) {
      return undefined;
    }
    if (this.docWritesByTable.size !== 1) return undefined;
    const entries = [...this.docWritesByTable.values()][0];
    if (!entries || entries.size !== 1) return undefined;
    const entry = [...entries.values()][0];
    if (!entry) return undefined;
    if (entry.input.pendingCommitTs === true) return undefined;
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
    return {
      dataOnly: entry.dataOnly,
      fresh,
      docWrite: entry.input,
    };
  }

  snapshot(): WriterSnapshot {
    return {
      deletes: new Map([...this.deletesByTable].map(([table, ids]) => [table, new Set(ids)])),
      freshIds: [...this.freshIds],
      mergeOps: [...this.mergeOps],
      mergeRestores: [...this.mergeRestores],
      idMappings: [...this.idMappings],
      localFieldDeletes: new Map(this.localFieldDeletes),
      localFieldWrites: new Map(this.localFieldWrites),
      deviceViews: new Map(
        [...this.deviceViewsByTable].map(([table, docs]) => [table, new Map(docs)]),
      ),
      revisionRestores: new Map(this.revisionRestores),
      docWrites: new Map([...this.docWritesByTable].map(([table, map]) => [table, new Map(map)])),
      pendingCommitTsCount: this.pendingCommitTsCount,
    };
  }

  restore(snapshot: WriterSnapshot): void {
    this.docWritesByTable.clear();
    for (const [table, map] of snapshot.docWrites) this.docWritesByTable.set(table, new Map(map));
    this.deletesByTable.clear();
    for (const [table, ids] of snapshot.deletes) this.deletesByTable.set(table, new Set(ids));
    this.freshIds.length = 0;
    this.freshIds.push(...snapshot.freshIds);
    this.mergeOps.length = 0;
    this.mergeOps.push(...snapshot.mergeOps);
    this.mergeRestores.length = 0;
    this.mergeRestores.push(...snapshot.mergeRestores);
    this.idMappings.length = 0;
    this.idMappings.push(...snapshot.idMappings);
    this.localFieldWrites.clear();
    for (const [key, value] of snapshot.localFieldWrites) this.localFieldWrites.set(key, value);
    this.localFieldDeletes.clear();
    for (const [key, value] of snapshot.localFieldDeletes) this.localFieldDeletes.set(key, value);
    this.deviceViewsByTable.clear();
    for (const [table, docs] of snapshot.deviceViews) {
      this.deviceViewsByTable.set(table, new Map(docs));
    }
    this.revisionRestores.clear();
    for (const [key, expectation] of snapshot.revisionRestores) {
      this.revisionRestores.set(key, expectation);
    }
    this.pendingCommitTsCount = snapshot.pendingCommitTsCount;
  }

  private tableUpserts(table: string): Map<string, StagedWrite> {
    let map = this.docWritesByTable.get(table);
    if (!map) {
      map = new Map();
      this.docWritesByTable.set(table, map);
    }
    return map;
  }

  private tableDeletes(table: string): Set<string> {
    let set = this.deletesByTable.get(table);
    if (!set) {
      set = new Set();
      this.deletesByTable.set(table, set);
    }
    return set;
  }

  private stage(
    def: TableDef,
    id: string,
    data: Record<string, unknown>,
    creationTime: number,
    options: { cols?: ColEntries; mergeOnly?: boolean; dataOnly?: boolean } = {},
  ): void {
    assertNoLocalFields(def, data);
    if (def.document) validateJson(data, def.document, def.name);
    this.deletesByTable.get(def.name)?.delete(id);
    const docWrites = this.tableUpserts(def.name);
    const previous = docWrites.get(id);
    const pendingCommitTs = hasPendingCommitTs(data);
    if (previous?.input.pendingCommitTs === true) this.pendingCommitTsCount -= 1;
    if (pendingCommitTs) this.pendingCommitTsCount += 1;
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
      doc: { _id: id, _creationTime: creationTime, data },
    });
  }

  private pointBase(table: string, id: string, def: TableDef) {
    const key = `${table}\0${id}`;
    let pending = this.pointBases.get(key);
    if (pending) return pending;
    const { store } = this;
    pending = (async () => {
      const stored = await store.doc.read(table, id);
      return {
        stored,
        version: stored ? ((await store.doc.version.read(table, id)) ?? 0) : 0,
        contentHash: await hashDocument(
          stored ?? null,
          (def.mergeFields ?? []).map((field) => field.field),
        ),
      };
    })();
    this.pointBases.set(key, pending);
    return pending;
  }

  // `disclosed` is the handler's view: the writer's own patch, replace, and merge paths read the
  // whole document, only `db.get` hides what the function did not disclose.
  private async read(
    id: string,
    witness: MergeWitnessing = OBSERVED,
    disclosed = false,
  ): Promise<RawDoc | null> {
    const { store, tracker, view } = this;
    const table = owner(id) ?? "";
    const def = tableDef(this.schema, table);
    assertViewTable(def, view);
    if (this.deletesByTable.get(table)?.has(id)) return null;
    const deviceView = this.deviceViewsByTable.get(table)?.get(id);
    if (deviceView) return cloneTree(deviceView);
    const staged = this.docWritesByTable.get(table)?.get(id);
    if (staged && (tracker === undefined || witness.kind !== "base"))
      return cloneTree(materialize(staged.doc));
    tracker?.doc?.(table, id);
    const base = await this.pointBase(table, id, def);
    const available =
      witness.kind === "none"
        ? []
        : await mergeReadWitnesses(
            store,
            def,
            base.stored,
            witness.kind === "base" ? [witness.field] : undefined,
          );
    const observed = witness.kind === "base" ? available : [];
    tracker?.point?.({
      table,
      id,
      version: base.version,
      contentHash: base.contentHash,
      merge: observed,
    });
    if (staged) return cloneTree(materialize(staged.doc));
    if (!base.stored) return null;
    const fields =
      view === "device" && def.placement === "replicated"
        ? await store.local?.fields.read(table, id)
        : undefined;
    const document = disclosed
      ? this.guardedView(def, table, base.stored, fields)
      : { ...base.stored, ...fields };
    return tracker === undefined || witness.kind !== "observed"
      ? document
      : observeMergeReads(document, available, observed);
  }

  private guardedView(
    def: TableDef,
    table: string,
    stored: RawDoc,
    fields: Record<string, unknown> | undefined,
  ): RawDoc {
    const allFields = (def.mergeFields ?? []).map(({ field }) => field);
    const selected = disclosedFields(this.disclosure, def.name, allFields);
    const shown: RawDoc = { ...stored, ...omitHiddenFields(fields, allFields, selected) };
    return guardDisclosure(table, shown, allFields, selected);
  }

  private overlay(table: string): QueryOverlay {
    return {
      staged: [
        ...[...(this.docWritesByTable.get(table)?.values() ?? [])].map((e) =>
          cloneTree(materialize(e.doc)),
        ),
        ...[...(this.deviceViewsByTable.get(table)?.values() ?? [])].map((doc) => cloneTree(doc)),
      ],
      deleted: this.deletesByTable.get(table) ?? EMPTY_DELETES,
    };
  }

  private writableMergeField(
    operation: string,
    table: TableNamesInDataModel<DM>,
    id: Id<TableNamesInDataModel<DM>>,
    field: string,
    kind: "count" | "doc" | "set" | "text",
  ): TableDef {
    if (this.view === "device") {
      throw new Error("Local functions cannot write replicated merge fields.");
    }
    if (owner(id) !== table) throw new Error(`${operation}: id is not in ${table}`);
    const def = tableDef(this.schema, table);
    assertMergeField(def, field, kind);
    return def;
  }

  private async applyOpaqueUpdate(
    operation: string,
    table: TableNamesInDataModel<DM>,
    id: Id<TableNamesInDataModel<DM>>,
    field: string,
    change: { update: ArrayBuffer },
  ): Promise<void> {
    if (this.view === "device") {
      throw new Error("Local functions cannot write replicated merge fields.");
    }
    if (owner(id) !== table) throw new Error(`${operation}: id is not in ${table}`);
    const def = tableDef(this.schema, table);
    const declared = explicitMergeField(def, field);
    if (!declared) throw new Error(`${table}.${field} is not an embedded merge field`);
    assertMergeField(def, field, declared.kind);
    // The update is already-authored causal history: it merges wherever the field has moved, so
    // nothing about this mutation's outcome depends on the base the field is read at here.
    const current = await this.read(id, NONE);
    if (!current) throw new Error(`${operation}: document not found: ${id}`);
    const bytes = new Uint8Array(change.update);
    if (bytes.byteLength === 0) throw new Error(`${operation}: update must not be empty`);
    const op = {
      table,
      id,
      field,
      seed: mergeSeed(current, field, declared.kind),
      kind: "field.merge" as const,
      update: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
    };
    const projection = await this.store.merge.value.read(table, id, field, [...this.mergeOps, op]);
    this.stage(def, id, data(withValueAtPath(current, field, projection)), current._creationTime, {
      mergeOnly: true,
    });
    this.mergeOps.push(op);
  }

  private async updateSet(
    kind: "set.add" | "set.delete",
    table: TableNamesInDataModel<DM>,
    id: Id<TableNamesInDataModel<DM>>,
    field: string,
    value: unknown,
  ): Promise<void> {
    const def = this.writableMergeField(kind, table, id, field, "set");
    assertNoPendingCommitTs(value, "merge set values");
    const current = present(kind, id, await this.read(id, derivedAgainst(field)));
    const members = validateSetField(kind, table, id, field, current);
    let next: unknown[];
    if (kind === "set.delete") {
      next = members.filter((member) => !equals(member, value));
    } else {
      next = [...members];
      if (!next.some((member) => equals(member, value))) next.push(cloneTree(value));
    }
    this.stage(def, id, data(withValueAtPath(current, field, next)), current._creationTime, {
      mergeOnly: true,
    });
    this.mergeOps.push({
      table,
      id,
      field,
      seed: mergeSeed(current, field, "set"),
      kind,
      value: cloneTree(value),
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
    const def = tableDef(this.schema, table);
    assertViewTable(def, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      assertLocalFieldPatch(def, partial);
      const local = new Set((def.localFields ?? []).map(({ field }) => field));
      for (const [field, value] of Object.entries(partial)) {
        if (!local.has(field)) continue;
        const key = `${table}\u0000${id}\u0000${field}`;
        if (value === undefined) {
          if (this.localFieldWrites.get(key)?.pendingCommitTs === true) {
            this.pendingCommitTsCount -= 1;
          }
          this.localFieldWrites.delete(key);
          this.localFieldDeletes.set(key, { table, id, field });
        } else {
          this.localFieldDeletes.delete(key);
          const pendingCommitTs = hasPendingCommitTs(value);
          if (this.localFieldWrites.get(key)?.pendingCommitTs === true) {
            this.pendingCommitTsCount -= 1;
          }
          if (pendingCommitTs) this.pendingCommitTsCount += 1;
          this.localFieldWrites.set(key, {
            table,
            id,
            field,
            value: cloneTree(value),
            ...(pendingCommitTs ? { pendingCommitTs: true } : {}),
          });
        }
      }
      const next = { ...current, ...partial };
      for (const [field, value] of Object.entries(partial)) {
        if (value === undefined) delete next[field];
      }
      let views = this.deviceViewsByTable.get(table);
      if (!views) this.deviceViewsByTable.set(table, (views = new Map()));
      views.set(id, next);
      return;
    }
    assertNoExplicitMergeWrite(def, "patch", partial);
    const merged = { ...current, ...partial };
    const mergedData = data(merged);
    const previous = this.docWritesByTable.get(table)?.get(id);
    if (!patchTouchesIndexedColumn(def, partial)) {
      const fresh = this.freshIds.some((row) => row.table === table && row.id === id);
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
    this.stage(def, id, mergedData, current._creationTime, {
      cols: mergedCols,
      dataOnly: colsEqual(extractColEntries(def, current), mergedCols),
    });
  }

  private async deleteRow(table: string, id: string): Promise<void> {
    const { view } = this;
    const def = tableDef(this.schema, table);
    assertViewTable(def, view);
    if (view === "device" && def.placement === "replicated") {
      throw new Error(`Local functions cannot delete replicated table ${table}.`);
    }
    if (owner(id) !== table) throw new Error(`delete: id does not belong to table ${table}`);
    const current = await this.read(id);
    if (!current) throw new Error(`delete: document not found: ${id}`);
    const existingMapping = view === "replicated" ? await this.store.id.read(table, id) : undefined;
    const convexId =
      existingMapping?.mapping === "mapped" || existingMapping?.mapping === "deleted"
        ? existingMapping.convexId
        : undefined;
    const restore = this.revisionRestores.get(`${table}\u0000${id}`);
    const deletedWrite = this.docWritesByTable.get(table)?.get(id);
    if (deletedWrite?.input.pendingCommitTs === true) this.pendingCommitTsCount -= 1;
    this.docWritesByTable.get(table)?.delete(id);
    this.tableDeletes(table).add(id);
    const kept = this.mergeOps.filter((op) => op.table !== table || op.id !== id);
    this.mergeOps.splice(0, this.mergeOps.length, ...kept);
    if (view === "replicated") {
      this.idMappings.push({
        table,
        localId: id,
        ...(convexId === undefined ? {} : { convexId }),
        mapping: "deleted",
        createdTime: existingMapping?.createdTime ?? current._creationTime,
        updatedTime: this.store.clock.read(),
      });
    }
    if (restore?.deleted) this.revisionRestores.delete(`${table}\u0000${id}`);
  }

  private database(): DatabaseWriter<DM> {
    const { store, schema, view } = this;
    const db: DatabaseWriter<DM> = {
      vars: { commitTs: commitTsPlaceholder },
      count: {
        add: async (
          table: TableNamesInDataModel<DM>,
          id: Id<TableNamesInDataModel<DM>>,
          field: string,
          delta: number,
        ): Promise<void> => {
          const def = this.writableMergeField("count.add", table, id, field, "count");
          assertFiniteDelta(table, field, delta);
          const current = present("count.add", id, await this.read(id, derivedAgainst(field)));
          const decision = validateCountAdd(table, id, field, current, delta);
          if (!decision.consume) return;
          this.stage(
            def,
            id,
            data(withValueAtPath(current, field, decision.next)),
            current._creationTime,
            {
              mergeOnly: true,
            },
          );
          this.mergeOps.push({
            table,
            id,
            field,
            seed: mergeSeed(current, field, "count"),
            kind: "count.add",
            delta,
          });
        },
      },
      field: {
        merge: async (
          table: TableNamesInDataModel<DM>,
          id: Id<TableNamesInDataModel<DM>>,
          field: string,
          change: { update: ArrayBuffer },
        ): Promise<void> => {
          await this.applyOpaqueUpdate("field.merge", table, id, field, change);
        },
      },
      get: async <T extends TableNamesInDataModel<DM>>(
        tableOrId: T | Id<T>,
        maybeId?: Id<T>,
      ): Promise<Doc<DM, T> | null> => {
        const { table, id: parsedId } = getArgs(tableOrId, maybeId);
        const minted = owner(parsedId);
        if (minted === table) {
          return typedDoc<DM, T>(await this.read(parsedId, OBSERVED, true));
        }
        if (minted !== undefined) {
          throw new Error(`get: id does not belong to table ${table}`);
        }
        return null;
      },
      normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
        return known(table, id);
      },
      query: <T extends TableNamesInDataModel<DM>>(table: T): Query<DM, T> => {
        const def = tableDef(schema, table);
        assertViewTable(def, view);
        return new QueryBuilder<DM, T>(
          store,
          def,
          () => this.overlay(table),
          this.tracker,
          {},
          view,
          this.disclosure,
        );
      },
      get system(): DatabaseReader<DM> {
        return systemReader<DM>(store);
      },
      table<T extends TableNamesInDataModel<DM>>(table: T) {
        assertViewTable(tableDef(schema, table), view);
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
        const id = createId(table);
        const fields = record(value) ?? {};
        assertNoSystemFieldConflict("insert", fields);
        const def = tableDef(schema, table);
        assertViewTable(def, view);
        if (view === "device" && def.placement !== "device") {
          throw new Error(`Local functions cannot insert replicated table ${String(table)}.`);
        }
        assertMergeInitialValues(def, fields);
        const creationTime = store.clock.read();
        if (view === "replicated") {
          this.freshIds.push({ table, id });
          this.idMappings.push({
            table,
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
        const def = tableDef(schema, table);
        assertViewTable(def, view);
        if (view === "device" && def.placement === "replicated") {
          throw new Error(`Local functions cannot replace replicated table ${table}.`);
        }
        const restore = this.revisionRestores.get(`${table}\u0000${id}`);
        const allowedRestore =
          restore !== undefined && !restore.deleted && equals(data(value), restore.value ?? {});
        if (!allowedRestore) assertNoExplicitMergeWrite(def, "replace", value);
        this.stage(def, id, data(value), current._creationTime);
        if (allowedRestore) this.revisionRestores.delete(`${table}\u0000${id}`);
      },
      set: {
        add: (table, id, field, value) => this.updateSet("set.add", table, id, field, value),
        delete: (table, id, field, value) => this.updateSet("set.delete", table, id, field, value),
      },
      text: {
        splice: async (
          table: TableNamesInDataModel<DM>,
          id: Id<TableNamesInDataModel<DM>>,
          field: string,
          change: { delete: number; index: number; insert: string; base?: string },
        ): Promise<void> => {
          const def = this.writableMergeField("text.splice", table, id, field, "text");
          const current = present("text.splice", id, await this.read(id, derivedAgainst(field)));
          const source = validateTextSplice(table, id, field, current, change);
          await assertTextBase(table, field, source, change.base);
          const end = change.index + change.delete;
          const next = source.slice(0, change.index) + change.insert + source.slice(end);
          this.stage(def, id, data(withValueAtPath(current, field, next)), current._creationTime, {
            mergeOnly: true,
          });
          this.mergeOps.push({
            table,
            id,
            field,
            seed: source,
            kind: "text.splice",
            ...textSpliceIntent(source, change),
          });
        },
      },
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

function mergeSeed(
  document: Record<string, unknown>,
  field: string,
  kind: "count" | "doc" | "set" | "text",
): unknown {
  const value = fieldValue(document, field);
  return cloneTree(value === undefined ? emptyMergeValue(kind) : value);
}

const EMPTY_DELETES: ReadonlySet<string> = new Set();

function assertMergeInitialValues(def: TableDef, value: Record<string, unknown>): void {
  for (const meta of def.mergeFields ?? []) {
    const initial = valueAtPath(value, meta.field);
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

function valueAtPath(value: Record<string, unknown>, field: string): unknown {
  let cursor: unknown = value;
  for (const segment of field.split(".")) cursor = record(cursor)?.[segment];
  return cursor;
}

function withValueAtPath(
  value: Record<string, unknown>,
  field: string,
  next: unknown,
): Record<string, unknown> {
  const segments = field.split(".");
  const root = cloneTree(value);
  let cursor = root;
  for (const segment of segments.slice(0, -1)) {
    const child = plain(cursor[segment]) ?? {};
    const next = cloneTree(child);
    cursor[segment] = next;
    cursor = next;
  }
  cursor[segments.at(-1)!] = cloneTree(next);
  return root;
}

export interface WriterSnapshot {
  mergeOps: MergeOp[];
  mergeRestores: MergeRestore[];
  deletes: Map<string, Set<string>>;
  freshIds: DeleteIn[];
  idMappings: IdMapping[];
  localFieldDeletes: Map<string, { table: string; id: string; field: string }>;
  localFieldWrites: Map<string, LocalFieldWrite>;
  pendingCommitTsCount: number;
  deviceViews: Map<string, Map<string, RawDoc>>;
  revisionRestores: Map<string, RevisionRestore>;
  docWrites: Map<string, Map<string, StagedWrite>>;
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

function systemReader<DM extends GenericDataModel>(store: ReaderStore): DatabaseReader<DM> {
  return {
    async get<T extends TableNamesInDataModel<DM>>(
      tableOrId: T | Id<T>,
      maybeId?: Id<T>,
    ): Promise<Doc<DM, T> | null> {
      const { table, id } = getArgs(tableOrId, maybeId);
      if (table !== "_storage") {
        throw new Error(`Convex embedded runtime does not support system table ${table}.`);
      }
      if (!store.file) {
        throw new Error("Convex embedded runtime storage backend does not support file metadata.");
      }
      const metadata = await store.file.read(id);
      if (!metadata) return null;
      return typedDoc<DM, T>({
        _id: metadata.storageId,
        _creationTime: metadata.createdTime,
        contentType: metadata.contentType,
        sha256: metadata.sha256,
        size: metadata.size,
      });
    },
    normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
      return String(table) === "_storage" ? known(table, id) : null;
    },
    query: () => {
      throw new Error("Convex embedded runtime does not support system tables yet.");
    },
    get system(): DatabaseReader<DM> {
      return this;
    },
    table<T extends TableNamesInDataModel<DM>>(table: T) {
      if (String(table) !== "_storage") {
        throw new Error(`Convex embedded runtime does not support system table ${String(table)}.`);
      }
      return {
        get: (id: Id<T>) => this.get(table, id),
        query: () => this.query(table),
      };
    },
  };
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
