import { Paths } from "./paths";
import type { StoreBinding } from "../storage/binding";
import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedUnsupportedError,
} from "../lib/error";
import { fits } from "../merge/limits";
import { DocumentSize } from "../lib/size";
import type {
  DocumentByName as Doc,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  GenericDataModel,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { GenericId as Id, ValidatorJSON, Value as ConvexValue } from "convex/values";
import type { ColEntries, StoreSchema, StoredDoc, TableDef } from "../storage/types";
import { record } from "../lib/record";
import { root, type Disclosure } from "../schema/disclosure";
import { emptyMergeValue, fieldValue } from "../schema/field";
import type { Meter } from "./meter";
import { Points } from "./points";
import { Query, type QueryOverlay, type ReadTracker, typed } from "./query";
import { admitted, validateJson } from "./validate";
import {
  assertNoSystemFieldConflict,
  data,
  extractColEntries,
  type Ids,
  alias,
  known,
  hosted,
  localized,
  owner,
} from "./doc";
import { Staged } from "./transaction";
import { Pointer } from "../lib/pointer";
import { Walk } from "../schema/id";
import { documentShape } from "../schema/shape";
import { Seed } from "../merge/seed";
import type { FieldKind } from "../merge/editor";
import { commitTsPlaceholder } from "../lib/commit";
import { Value, type RowData } from "./value";
import type { Effects } from "./effects";
import { System } from "./system";

/** A table as the runtime holds it: its definition and the id walk its document compiles to. */
export type Table = TableDef & { readonly walk: Walk };

export type Schema = Map<string, Table>;

export function tables(schema: StoreSchema): Schema {
  return new Map(schema.tables.map((t) => [t.name, { ...t, walk: Walk.compile(t.document) }]));
}

type StoreView = "replicated" | "device";
type MergeKind = "count" | "doc" | "set" | "text";
type Patch<D> = { [P in keyof D]?: undefined extends D[P] ? D[P] | undefined : D[P] };

function tableDef(schema: Schema, table: string, view: StoreView): Table {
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
 * Whether an id minted under `minted` (its `owner`) names a row of `table`: a component table's
 * rows are minted under its name or, by the store, under the prefixed name it holds them as.
 */
function belongs(schema: Schema, table: string, minted: string | undefined): boolean {
  return minted !== undefined && (minted === table || minted === schema.get(table)?.name);
}

function mergeFields(def: TableDef): string[] {
  return (def.mergeFields ?? []).map(({ field }) => field);
}

interface MergeReadWitness {
  field: string;
  cursor?: bigint;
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

/** The document as the handler reads it, recording each merge field it reads as a witness. */
function observeReads(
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
      if (property === Value.view) return true;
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

const SEP = "\u0000";

/** `ctx.db` for a query: reads through the store, recording each read with the tracker. */
export class Reader<DM extends GenericDataModel> implements GenericDatabaseReader<DM> {
  private readonly bases = new Map<string, Promise<StoredDoc | undefined>>();
  private readonly points: Points;

  constructor(
    protected readonly store: StoreBinding,
    protected readonly schema: Schema,
    protected readonly tracker?: ReadTracker,
    protected readonly view: StoreView = "replicated",
    protected readonly disclosure?: Disclosure,
    protected readonly meter?: Meter,
  ) {
    this.points = new Points(store);
  }

  #system: System | undefined;

  get system(): System {
    return (this.#system ??= new System(
      this.store,
      this.tracker,
      this.effects(),
      this.meter,
      this.mappings(),
    ));
  }

  /** What a mutation defers to its commit, which its system table reads see: a query has none. */
  protected effects(): Effects | undefined {
    return undefined;
  }

  /** Where a replicated mutation records the aliases it hands out: a query records none. */
  protected mappings(): Staged | undefined {
    return undefined;
  }

  get<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    maybeId?: Id<T>,
  ): Promise<Doc<DM, T> | null> {
    const { table, id } = getArgs(tableOrId, maybeId);
    userTable(table);
    return typed<DM, T>(this.read(table, id, "observed", true, true));
  }

  /** A hosted id normalizes to the device's id for it, as every id a function sees is. */
  normalizeId<T extends TableNamesInDataModel<DM>>(table: T, id: string): Id<T> | null {
    if (table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError(
        "System tables can only be accessed from db.system.normalizeId().",
      );
    const def = this.schema.get(table);
    if (def === undefined) return null;
    if (owner(id) !== undefined || hosted(id) === undefined || this.store.remote === undefined)
      return known(table, id, def.name);
    const local = localized(this.store, def.name, id);
    if (local === null) return null;
    if (!local.mapped) this.mappings()?.alias(def.name, local.id, id, this.store.clock.read());
    return known(table, local.id, def.name);
  }

  query<T extends TableNamesInDataModel<DM>>(table: T): Query<DM, T> {
    if (table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError(
        "System tables can only be accessed from db.system.query().",
      );
    const def = tableDef(this.schema, table, this.view);
    return new Query<DM, T>(
      this.store,
      def,
      () => this.overlay(def),
      this.tracker,
      this.view,
      this.disclosure,
      this.meter,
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
  // row with every staged value, only `db.get` hides what the function did not disclose. A
  // `metered` read is the handler's own `get`, `patch`, `replace` or `delete`, which Convex charges
  // as a point of the id index and the row it finds, as stored.
  protected async read(
    table: string,
    id: string,
    witness: MergeWitnessing = "observed",
    disclosed = true,
    metered = false,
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
    const meter = metered ? this.meter : undefined;
    meter?.point(def.name, id);
    const staged = this.staged(def.name, id);
    if (staged === null) return null;
    if (staged !== undefined) meter?.read(def, staged);
    const witnessed = typeof witness === "object" && "field" in witness ? witness.field : undefined;
    if (staged !== undefined && (tracker === undefined || witnessed === undefined)) return staged;
    let localId = id;
    if (minted === undefined) {
      const found = store.remote === undefined ? undefined : await mapped(store, [def.name], id);
      if (found === undefined) {
        // An unmapped hosted id can only be resolved by a later disclosure of the table.
        tracker?.table(def.name);
        tracker?.authority?.readPoint(false);
        return null;
      }
      localId = found;
    } else if (!belongs(this.schema, table, minted)) {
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
      tracker.point({ table: def.name, id: localId, merge: observed });
    }
    if (staged !== undefined) return staged;
    if (!stored) return null;
    meter?.read(def, stored);
    const shownDocument =
      (disclosed ? this.disclosure?.watch(def.name, stored, def.mergeFields ?? []) : undefined) ??
      stored;
    return witness === "observed"
      ? this.observed(shownDocument, available, observed)
      : shownDocument;
  }

  /** `document` recording each merge field the handler reads of it, when a tracker witnesses one. */
  private observed(
    document: StoredDoc,
    available: MergeReadWitness[],
    observed: MergeReadWitness[],
  ): StoredDoc {
    return this.tracker === undefined || available.length === 0
      ? document
      : observeReads(document, available, observed);
  }

  /**
   * The stored row with the merge fields the function's disclosure builds, plus `field` when a
   * merge intent reads it. A field the handler never reads is never materialized: its value can
   * be the size of the field's whole history, and nothing the function observes depends on it.
   */
  protected base(def: TableDef, id: string, field?: string): Promise<StoredDoc | undefined> {
    // A table without collaborative fields reads through the store's shared row cache.
    const selected = def.mergeFields?.length ? this.disclosure?.fields(def.name) : undefined;
    if (field !== undefined && selected !== undefined && !selected.includes(field))
      selected.push(field);
    // Keyed by the fields the read builds, so a read naming a field the row's read builds
    // already, as every field of a mutation's reads is, shares it rather than reading again.
    const key = `${def.name}${SEP}${id}${selected === undefined ? "" : `${SEP}${selected.join(SEP)}`}`;
    let base = this.bases.get(key);
    if (base === undefined) {
      base = this.points.read(def.name, id, selected);
      this.bases.set(key, base);
      // A read that fails is not kept: the next read of the row asks the store again.
      base.catch(() => this.bases.delete(key));
    }
    return base;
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
            ...(manifest?.acceptedCursor === undefined ? {} : { cursor: manifest.acceptedCursor }),
          };
        }),
    );
  }
}

/**
 * `ctx.db` inside a mutation: Convex's writer with the merge intents the hosted side accepts. Every
 * write lands in the staged set the transaction turns into the batch the store commits.
 */
export class Writer<DM extends GenericDataModel>
  extends Reader<DM>
  implements GenericDatabaseWriter<DM>
{
  declare protected readonly store: StoreBinding;
  readonly vars = { commitTs: commitTsPlaceholder };
  /** Each table's collaborative fields by path, compiled the first time the writer writes it. */
  private readonly paths = new Map<string, Paths>();
  constructor(
    store: StoreBinding,
    schema: Schema,
    private readonly ids: Ids,
    private readonly writes: Staged = new Staged(),
    tracker?: ReadTracker,
    view: StoreView = "replicated",
    meter?: Meter,
    private readonly deferred?: Effects,
  ) {
    super(store, schema, tracker, view, undefined, meter);
  }

  protected override effects(): Effects | undefined {
    return this.deferred;
  }

  protected override mappings(): Staged | undefined {
    return this.view === "replicated" ? this.writes : undefined;
  }

  /**
   * The device's id for a row a write names: a local id as it is, a hosted id as the row its
   * mapping names, or `undefined` when no mapping knows it.
   */
  private async target(table: string, id: string): Promise<string | undefined> {
    userTable(table);
    if (owner(id) !== undefined || hosted(id) === undefined) return id;
    const def = tableDef(this.schema, table, this.view);
    return await mapped(this.store, [def.name], id);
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

  async insert<T extends TableNamesInDataModel<DM>>(
    table: T,
    value: WithoutSystemFields<Doc<DM, T>>,
  ): Promise<Id<T>> {
    if (table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError("System tables (prefixed with `_`) are read-only.");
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
      writes.map({
        table: def.name,
        localId: id,
        mapping: "local",
        createdTime: Math.trunc(creationTime),
        updatedTime: Math.trunc(creationTime),
      });
    }
    const visible = data(fields);
    this.meter?.write(def, visible.bytes);
    this.stage(def, id, visible, creationTime);
    await this.seed(def, id, fields);
    return id;
  }

  async patch<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    idOrPartial: Id<T> | Patch<Doc<DM, T>>,
    maybePartial?: Patch<Doc<DM, T>>,
  ): Promise<void> {
    const { table, id: named, value: partial } = writeArgs(tableOrId, idOrPartial, maybePartial);
    const id = await this.target(table, named);
    if (id === undefined)
      throw new EmbeddedInvalidArgumentError(`Update on nonexistent document ID ${named}`);
    if (!belongs(this.schema, table, owner(id)))
      throw new EmbeddedInvalidArgumentError(`patch: id does not belong to table ${table}`);
    const current = await this.read(table, id, "none", false, true);
    if (!current) throw new EmbeddedInvalidArgumentError(`Update on nonexistent document ID ${id}`);
    assertNoSystemFieldConflict("patch", partial, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      const [field] = Object.keys(partial);
      throw new EmbeddedUnsupportedError(
        `Local functions cannot write replicated field ${def.name}.${field}.`,
      );
    }
    const written = this.collaborative(def, partial);
    if (this.writes.fresh(def.name, id)) await this.seed(def, id, { ...current, ...partial });
    const mergeOnly = written.length > 0 && written.length === Object.keys(partial).length;
    const mergedData = data({ ...current, ...partial });
    this.written(def, current._id, written, mergedData.value);
    this.meter?.write(def, mergedData.bytes);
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
    const mergedCols = extractColEntries(def, mergedData.value);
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
    const { table, id: named, value } = writeArgs(tableOrId, idOrValue, maybeValue);
    const id = await this.target(table, named);
    if (id === undefined)
      throw new EmbeddedInvalidArgumentError(`Replace on nonexistent document ID ${named}`);
    if (!belongs(this.schema, table, owner(id)))
      throw new EmbeddedInvalidArgumentError(`replace: id does not belong to table ${table}`);
    const current = await this.read(table, id, "observed", false, true);
    if (!current)
      throw new EmbeddedInvalidArgumentError(`Replace on nonexistent document ID ${id}`);
    assertNoSystemFieldConflict("replace", value, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot replace replicated table ${table}.`,
      );
    }
    const replaced = this.replaced(def, value);
    const written = this.collaborative(def, replaced);
    const visible = data(replaced);
    this.written(def, current._id, written, visible.value);
    this.meter?.write(def, visible.bytes);
    this.stage(def, id, visible, current._creationTime);
    if (this.writes.fresh(def.name, id)) await this.seed(def, id, replaced);
  }

  async delete(
    tableOrId: TableNamesInDataModel<DM> | Id<TableNamesInDataModel<DM>>,
    maybeId?: Id<TableNamesInDataModel<DM>>,
  ): Promise<void> {
    const { table, id: named } = getArgs(tableOrId, maybeId);
    const id = await this.target(table, named);
    if (id === undefined)
      throw new EmbeddedInvalidArgumentError(`Delete on nonexistent document ID ${named}`);
    const { view, writes } = this;
    const def = tableDef(this.schema, table, view);
    if (view === "device" && def.placement === "replicated") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot delete replicated table ${table}.`,
      );
    }
    if (!belongs(this.schema, table, owner(id)))
      throw new EmbeddedInvalidArgumentError(`delete: id does not belong to table ${table}`);
    const current = await this.read(table, id, "observed", false, true);
    if (!current) throw new EmbeddedInvalidArgumentError(`Delete on nonexistent document ID ${id}`);
    this.meter?.write(def, undefined);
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
      writes.map({
        table: def.name,
        localId: id,
        ...(convexId === undefined ? {} : { convexId }),
        mapping: "deleted",
        createdTime: existingMapping?.createdTime ?? Math.trunc(current._creationTime),
        updatedTime: Math.trunc(this.store.clock.read()),
      });
    }
  }

  private stage(
    def: TableDef,
    id: string,
    visible: RowData,
    creationTime: number,
    options: { cols?: ColEntries; mergeOnly?: boolean; dataOnly?: boolean } = {},
  ): void {
    const { value: data, pending: pendingCommitTs } = visible;
    if (def.document)
      validateJson(data, ordinaryDocument(def.document, mergeFields(def)), def.name);
    const oversized = DocumentSize.refusal(
      visible.bytes +
        DocumentSize.id(this.meter?.hosted(def) ?? this.store.id.hosted.length(def.name)),
    );
    if (oversized !== undefined) throw new EmbeddedInvalidArgumentError(oversized);
    const { writes } = this;
    writes.remove(def.name, id, false);
    const previous = writes.docWrites.get(def.name)?.get(id);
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
    if (!belongs(this.schema, table, owner(id)))
      throw new EmbeddedInvalidArgumentError(`${operation}: id is not in ${table}`);
    return tableDef(this.schema, table, this.view);
  }

  /**
   * Checks that a collaborative field may be edited in this mutation, and answers its kind.
   */
  #editable(table: string, id: string, field: string): FieldKind {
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
    return kind;
  }

  /**
   * Stages one written collaborative field for its commit, which diffs the value written against
   * the field the store holds, by each kind's law, as the deployment's compile of the replay does,
   * and authors the change as one group. Answers the base the mutation found.
   */
  async #compile(write: {
    table: string;
    id: string;
    field: string;
    value: ConvexValue;
  }): Promise<{ base: unknown } | undefined> {
    const { table, id, field, value } = write;
    const def = tableDef(this.schema, table, this.view);
    const kind = mergeKind(def, field);
    if (kind === undefined) return undefined;
    const marked = marks(def, field);
    this.#editable(table, id, field);
    const stored = await this.base(def, id, field);
    // A document's first write seeds nothing: its row's insert seeded it (`Seed.plan`).
    const base =
      kind === "doc"
        ? null
        : stored === undefined
          ? emptyMergeValue(kind, marked)
          : mergeSeed(stored, field, kind, marked);
    // The group names rows by their lineage ids, as the field's history does.
    const written = await this.#lineage(def, field, value);
    const writer = await this.store.merge.writer.read({ table: def.name, rowId: id, field }, kind);
    this.writes.plan(def.name, id, field, { kind, value: written, group: writer.group });
    return { base };
  }

  /**
   * Stages each written field as the op its commit authors. The group is authored against whatever
   * the field holds when the mutation commits and merges wherever it has moved since, so no read
   * here is a witness of the mutation's outcome.
   */
  async settle(): Promise<void> {
    // A written field's seed is the value the mutation found, never the one it staged.
    const bases = new Map<string, unknown>();
    for (const [key, write] of this.writes.patches) {
      const compiled = await this.#compile(write);
      if (compiled !== undefined) bases.set(key, compiled.base);
    }
    // The row already holds the value the mutation wrote, which is what a later read of it
    // returns; the engine assigns any new item's `_id` at commit, and the commit's reply names it.
    for (const { table, id, field, edit } of this.writes.edits.values()) {
      const { kind, value, group } = edit;
      const key = `${table}\u0000${id}\u0000${field}`;
      let seed = bases.get(key);
      if (!bases.has(key)) {
        const seeded = await this.read(table, id, { seed: field }, false);
        if (!seeded) throw new EmbeddedInvalidArgumentError(`field: document not found: ${id}`);
        seed = mergeSeed(seeded, field, kind);
      }
      this.writes.mergeOp({
        table: tableDef(this.schema, table, this.view).name,
        id,
        field,
        seed,
        value,
        group,
      });
    }
  }

  /**
   * `value`, a collaborative value as this replica renders it, with each id its validator
   * declares as the row's lineage id: a row pulled from the deployment under the id a pull gives
   * it is named by its hosted id; any other by the id this replica holds it under.
   */
  async #lineage<T>(def: Table, field: string, value: T): Promise<T> {
    const root: Record<string, T> = { [field]: value };
    const hosted: { path: string; id: string }[] = [];
    for (const { path, tables, id } of def.walk.references(root)) {
      const table = owner(id);
      if (table === undefined || !tables.includes(table)) continue;
      const mapping = await this.store.id.read(table, id);
      const convexId = mapping?.mapping === "mapped" ? mapping.convexId : undefined;
      if (convexId !== undefined && id === alias(table, convexId))
        hosted.push({ path, id: convexId });
    }
    // Only a value naming a pulled row is rewritten, so only it is copied.
    if (hosted.length === 0) return value;
    const copy: Record<string, T> = { [field]: structuredClone(value) };
    for (const { path, id } of hosted) Pointer.write(copy, path, id);
    return copy[field] ?? value;
  }

  /**
   * The collaborative fields a patch writes, each refused here when its value crosses a bound or
   * holds a set member the schema refuses.
   */
  private collaborative(def: TableDef, value: Record<string, unknown>): string[] {
    const written: string[] = [];
    let paths = this.paths.get(def.name);
    if (paths === undefined) this.paths.set(def.name, (paths = Paths.compile(def.mergeFields)));
    for (const key of Object.keys(value)) {
      const node = paths.child(key);
      if (node === undefined) continue;
      const merge = node.field;
      if (merge === undefined)
        throw new EmbeddedInvalidArgumentError(
          `${def.name}.${node.first?.field ?? key} is written by its own path`,
        );
      written.push(key);
      if (!fits(value[key])) throw new EmbeddedInadmissibleError("limitExceeded");
      // The deployment's admission judges a set's members against the declared member validator
      // before any row validator sees them, so the device refuses them by the same law.
      if (
        merge.kind === "set" &&
        Array.isArray(value[key]) &&
        !value[key].every((member) => admitted(member, merge.member))
      )
        throw new EmbeddedInadmissibleError("memberSchemaMismatch");
    }
    return written;
  }

  /**
   * Records the value each written collaborative field leaves, as the row's checked data holds
   * it: `settle` diffs it against the field as the mutation found it. A row this mutation
   * inserted has no lineage yet, so the value it writes is the insert's seed.
   */
  private written(
    def: TableDef,
    id: string,
    fields: readonly string[],
    row: Record<string, unknown>,
  ): void {
    if (this.writes.fresh(def.name, id)) return;
    for (const field of fields) {
      this.writes.patch(def.name, id, field, checked(row[field]));
      this.tracker?.written?.(def.name, id, field);
    }
  }

  /**
   * The seed of each document an inserted row holds: the plan the one shape-aware writer authors
   * over the empty document, which the store authors under the reserved seed actor and the
   * deployment compiles alike. A write in the mutation that inserts the row replaces it.
   */
  private async seed(def: TableDef, id: string, row: Record<string, unknown>): Promise<void> {
    for (const merge of def.mergeFields ?? []) {
      if (merge.kind !== "doc") continue;
      const value = fieldValue(row, merge.field);
      const empty = record(value) === undefined || Object.keys(record(value) ?? {}).length === 0;
      const plan = empty
        ? undefined
        : await Seed.plan(documentShape(def, merge.field), value, { lineage: new Uint8Array(32) });
      this.writes.seed(def.name, id, merge.field, plan);
    }
  }

  /**
   * A replace's value, which names every collaborative field: one it omits would be dropped by
   * a writer that may never have read it, so it is refused as Convex refuses a missing field.
   */
  private replaced(def: TableDef, value: Record<string, unknown>): Record<string, unknown> {
    for (const merge of def.mergeFields ?? []) {
      if (merge.field.includes(".")) continue;
      if (!Object.hasOwn(value, merge.field) || value[merge.field] === undefined)
        throw new EmbeddedInvalidArgumentError(
          `replace names every collaborative field; ${def.name}.${merge.field} is missing`,
        );
    }
    return value;
  }
}

// `Value.data` checked every field of the row it answers as a Convex value, and copied what a
// handler could still change.
function checked(value: unknown): ConvexValue;
function checked(value: unknown): unknown {
  return value ?? null;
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
    if (meta.kind === "text" && typeof initial === "string" && !Value.wellFormed(initial)) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial text is not valid Unicode (contains an unpaired surrogate)`,
      );
    }
    if (!fits(initial)) {
      throw new EmbeddedInadmissibleError("limitExceeded");
    }
    if (
      meta.kind === "doc" &&
      (typeof initial !== "object" || initial === null || Array.isArray(initial))
    ) {
      throw new EmbeddedInvalidArgumentError(
        `insert: ${def.name}.${meta.field} initial document must be an object`,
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

/** Refuses a system table through `ctx.db`, as convex-backend's `system_table_guard` does. */
function userTable(table: string): void {
  if (table.startsWith("_"))
    throw new EmbeddedInvalidArgumentError("System tables can only be accessed with db.system.");
}

/** The local id a hosted id is mapped to, or `undefined` when no mapping knows it. */
/** The local id hosted `hostedId` resolves to in the first of `tables` that maps it. */
export async function mapped(
  store: StoreBinding,
  tables: readonly string[],
  hostedId: string,
): Promise<string | undefined> {
  for (const table of tables) {
    const local = (await store.id.hosted.read(table, hostedId))?.localId;
    if (local !== undefined) return local;
  }
  return undefined;
}

function invalidId(id: string): Error {
  return new EmbeddedInvalidArgumentError(
    `Invalid argument \`id\` for \`db.get\`: ${id} is not a valid Convex ID`,
  );
}
