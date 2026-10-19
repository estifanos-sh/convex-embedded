import type { StoreBinding } from "../storage/binding";
import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import type {
  DocumentByName as Doc,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  GenericDataModel,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { GenericId as Id } from "convex/values";
import type { StoreSchema, StoredDoc, TableDef } from "../storage/types";
import { record } from "../lib/record";
import type { Disclosure } from "../schema/disclosure";
import type { Meter } from "./meter";
import { Query, type QueryOverlay, type ReadTracker, typed } from "./query";
import { assertNoSystemFieldConflict, type Ids, known, hosted, localized, owner } from "./doc";
import type { Shim } from "../device/shim";
import type { Transaction } from "./transaction";
import { Walk } from "../schema/id";
import { commitTsPlaceholder } from "../lib/commit";
import { Value } from "./value";
import type { Effects } from "./effects";
import { System } from "./system";

/** A table as the runtime holds it: its definition, and the id walk its document compiles to. */
export type Table = TableDef & { readonly walk: Walk };

export type Schema = Map<string, Table>;

export function tables(schema: StoreSchema): Schema {
  return new Map(schema.tables.map((t) => [t.name, { ...t, walk: Walk.compile(t.document) }]));
}

type StoreView = "replicated" | "device";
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

const SEP = "\u0000";

/** Where a replicated mutation records each alias a hosted id normalizes to. */
export type Aliases = Pick<Shim, "alias">;

/** `ctx.db` for a query: reads through the store, recording each read with the tracker. */
export class Reader<DM extends GenericDataModel> implements GenericDatabaseReader<DM> {
  private readonly bases = new Map<string, Promise<StoredDoc | undefined>>();

  constructor(
    protected readonly store: StoreBinding,
    protected readonly schema: Schema,
    protected readonly tracker?: ReadTracker,
    protected readonly view: StoreView = "replicated",
    protected readonly disclosure?: Disclosure,
    protected readonly meter?: Meter,
  ) {}

  /** The row of `table` that `id` names with the collaborative `fields` built; a handler's own read builds them `early`. */
  private async point(
    table: string,
    id: string,
    fields: readonly string[] | undefined,
  ): Promise<StoredDoc | undefined> {
    const doc = await this.store.doc.point.read(table, id, fields, this.disclosure !== undefined);
    this.holding(table, [doc]);
    return doc;
  }

  /** The rows one point read answered, asked of the store at once which fields each holds. */
  private holding(table: string, docs: readonly (StoredDoc | undefined)[]): void {
    const declared = this.schema.get(table)?.mergeFields;
    if (this.disclosure === undefined || !declared?.length) return;
    this.disclosure.holding(
      table,
      docs.filter((doc) => doc !== undefined),
      declared,
    );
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
  protected mappings(): Aliases | undefined {
    return undefined;
  }

  get<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    maybeId?: Id<T>,
  ): Promise<Doc<DM, T> | null> {
    const { table, id } = getArgs(tableOrId, maybeId);
    userTable(table);
    return typed<DM, T>(this.read(table, id, true));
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
    if (!local.mapped) this.mappings()?.alias(def.name, local.id, id);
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

  // A `metered` read is the handler's own `get`, which Convex charges as a point of the id index
  // and the row it finds, as stored.
  protected async read(table: string, id: string, metered = false): Promise<StoredDoc | null> {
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
    const stored = await this.base(def, localId);
    tracker?.authority?.readPoint(stored !== undefined, localId);
    if (stored === undefined) return null;
    if (def.mergeFields?.length) tracker?.point?.({ table: def.name, id: localId });
    meter?.read(def, stored);
    return this.disclosure?.watch(def.name, stored, def.mergeFields ?? []) ?? stored;
  }

  /**
   * The stored row with the collaborative fields the function's disclosure builds. A field the
   * handler never reads is never rendered: nothing the function observes depends on it.
   */
  private base(def: TableDef, id: string): Promise<StoredDoc | undefined> {
    // A table without collaborative fields reads through the store's shared row cache.
    const selected = def.mergeFields?.length ? this.built(def) : undefined;
    // Keyed by the fields the read builds, so a read naming a field the row's read builds
    // already, as every field of a mutation's reads is, shares it rather than reading again.
    const key = `${def.name}${SEP}${id}${selected === undefined ? "" : `${SEP}${selected.join(SEP)}`}`;
    let base = this.bases.get(key);
    if (base === undefined) {
      base = this.point(def.name, id, selected);
      this.bases.set(key, base);
      // A read that fails is not kept: the next read of the row asks the store again.
      base.catch(() => this.bases.delete(key));
    }
    return base;
  }

  /** The collaborative fields of `def` a read of its rows builds: those the disclosure builds. */
  private built(def: TableDef): readonly string[] | undefined {
    return this.disclosure?.fields(def.name);
  }
}

/**
 * `ctx.db` inside a mutation: Convex's writer over the store's run (`Shim`). Each write is
 * checked as a Convex value and encoded once here; the run reads the row it stands on, checks the
 * row it leaves against the table's validator and bounds, measures and stages it, and its commit
 * carries what the mutation left in each collaborative field. Each read answers from the run, the
 * staged row the handler wrote or the stored row with every collaborative field built: a mutation
 * cannot run twice, so one no held page discloses is refused `EMBEDDED_FIELD_PENDING`
 * (docs/laws/disclosure.md).
 */
export class Writer<DM extends GenericDataModel>
  extends Reader<DM>
  implements GenericDatabaseWriter<DM>
{
  declare protected readonly store: StoreBinding;
  readonly vars = { commitTs: commitTsPlaceholder };
  /** Each table's collaborative fields, which a written value's walk holds to the field bounds. */
  private readonly merged = new Map<string, ReadonlySet<string>>();
  private readonly shim: Shim;
  constructor(
    store: StoreBinding,
    schema: Schema,
    private readonly ids: Ids,
    private readonly tx: Transaction,
    /** Whether the writer is the application's own scope's, whose reads and rows its push names. */
    private readonly root: boolean,
    view: StoreView,
    meter: Meter,
    private readonly deferred: Effects,
  ) {
    super(store, schema, undefined, view, undefined, meter);
    this.shim = tx.shim;
  }

  protected override effects(): Effects {
    return this.deferred;
  }

  protected override mappings(): Aliases | undefined {
    return this.view === "replicated" ? this.shim : undefined;
  }

  protected override overlay(def: TableDef): QueryOverlay {
    return this.tx.overlay(def.name);
  }

  protected override async read(table: string, id: string): Promise<StoredDoc | null> {
    const { store } = this;
    const minted = owner(id);
    // A string this store never minted may still be a hosted id, resolvable only through a
    // mapping; anything else is no id at all.
    if (minted === undefined && (store.remote === undefined || hosted(id) === undefined))
      throw invalidId(id);
    if (table === "" && minted === undefined) return null;
    const def = tableDef(this.schema, table, this.view);
    this.meter?.point(def.name, id);
    let localId = id;
    if (minted === undefined) {
      const found = store.remote === undefined ? undefined : await mapped(store, [def.name], id);
      if (found === undefined) return null;
      localId = found;
    } else if (!belongs(this.schema, table, minted)) {
      throw new EmbeddedInvalidArgumentError(`get: id does not belong to table ${table}`);
    }
    return this.shim.read(def, localId, this.root) ?? null;
  }

  async insert<T extends TableNamesInDataModel<DM>>(
    table: T,
    value: WithoutSystemFields<Doc<DM, T>>,
  ): Promise<Id<T>> {
    if (table.startsWith("_"))
      throw new EmbeddedInvalidArgumentError("System tables (prefixed with `_`) are read-only.");
    const { view } = this;
    const id = this.ids.fresh(table);
    const def = tableDef(this.schema, table, view);
    const fields = record(value) ?? {};
    assertNoSystemFieldConflict("insert", fields);
    if (view === "device" && def.placement !== "device") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot insert replicated table ${String(table)}.`,
      );
    }
    const bytes = Value.write(fields, this.fitted(def));
    this.shim.write(def, { kind: "insert", table: def.name, id, root: this.root }, bytes);
    const overlay = this.tx.overlay(def.name);
    overlay.insert(id);
    overlay.write(id);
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
    const def = tableDef(this.schema, table, this.view);
    const { fields, time } = system("patch", partial, id);
    if (this.view === "device" && def.placement === "replicated") {
      const [field] = Object.keys(fields);
      throw new EmbeddedUnsupportedError(
        `Local functions cannot write replicated field ${def.name}.${field}.`,
      );
    }
    const unset = Object.keys(fields).filter((key) => fields[key] === undefined);
    this.meter?.point(def.name, id);
    const bytes = Value.write(fields, this.fitted(def));
    this.shim.write(
      def,
      {
        kind: "patch",
        table: def.name,
        id,
        unset,
        ...(time === undefined ? {} : { time }),
        root: this.root,
      },
      bytes,
    );
    this.tx.overlay(def.name).write(id);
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
    const def = tableDef(this.schema, table, this.view);
    const { fields, time } = system("replace", value, id);
    if (this.view === "device" && def.placement === "replicated") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot replace replicated table ${table}.`,
      );
    }
    this.meter?.point(def.name, id);
    const bytes = Value.write(fields, this.fitted(def));
    this.shim.write(
      def,
      {
        kind: "replace",
        table: def.name,
        id,
        ...(time === undefined ? {} : { time }),
        root: this.root,
      },
      bytes,
    );
    this.tx.overlay(def.name).write(id);
  }

  async delete(
    tableOrId: TableNamesInDataModel<DM> | Id<TableNamesInDataModel<DM>>,
    maybeId?: Id<TableNamesInDataModel<DM>>,
  ): Promise<void> {
    const { table, id: named } = getArgs(tableOrId, maybeId);
    const id = await this.target(table, named);
    if (id === undefined)
      throw new EmbeddedInvalidArgumentError(`Delete on nonexistent document ID ${named}`);
    const def = tableDef(this.schema, table, this.view);
    if (this.view === "device" && def.placement === "replicated") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot delete replicated table ${table}.`,
      );
    }
    if (!belongs(this.schema, table, owner(id)))
      throw new EmbeddedInvalidArgumentError(`delete: id does not belong to table ${table}`);
    this.meter?.point(def.name, id);
    this.shim.write(def, { kind: "delete", table: def.name, id, root: this.root });
    this.tx.overlay(def.name).delete(id);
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

  /** The table's collaborative fields, whose values `fits` bounds. */
  private fitted(def: TableDef): ReadonlySet<string> {
    let merged = this.merged.get(def.name);
    if (merged === undefined)
      this.merged.set(
        def.name,
        (merged = new Set((def.mergeFields ?? []).map(({ field }) => field))),
      );
    return merged;
  }
}

/**
 * A patch's or replace's fields without the system fields, which name the row it writes and are
 * checked against it: `_id` here, `_creationTime` by the run, which holds the row's.
 */
function system(
  method: string,
  value: Record<string, unknown>,
  id: string,
): { fields: Record<string, unknown>; time: number | undefined } {
  const { _id, _creationTime, ...fields } = value;
  if ("_id" in value && _id !== id)
    throw new EmbeddedInvalidArgumentError(
      `${method}: "_id" (${String(_id)}) does not match the document id ${id}`,
    );
  if (!("_creationTime" in value)) return { fields, time: undefined };
  if (typeof _creationTime !== "number")
    throw new EmbeddedInvalidArgumentError(
      `${method}: "_creationTime" does not match the stored document`,
    );
  return { fields, time: _creationTime };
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
