import { Paths } from "./paths";
import type { StoreBinding } from "../storage/binding";
import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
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
import type { DocWrite, StoreSchema, StoredDoc, TableDef } from "../storage/types";
import { record } from "../lib/record";
import { root, type Disclosure } from "../schema/disclosure";
import { fieldValue } from "../schema/field";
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
import { commitTsPlaceholder } from "../lib/commit";
import { Value, type Encoded, type RowData } from "./value";
import { Reader as Input } from "../lib/reader";
import { Writer as Output } from "../lib/writer";
import type { Effects } from "./effects";
import { System } from "./system";
import type { Creation } from "./creation";

/**
 * A table as the runtime holds it: its definition, the id walk its document compiles to, and the
 * validator its stored rows hold, every collaborative field optional.
 */
export type Table = TableDef & { readonly walk: Walk; readonly stored?: ValidatorJSON };

export type Schema = Map<string, Table>;

export function tables(schema: StoreSchema): Schema {
  return new Map(
    schema.tables.map((t) => [
      t.name,
      {
        ...t,
        walk: Walk.compile(t.document),
        ...(t.document === undefined
          ? {}
          : { stored: ordinaryDocument(t.document, mergeFields(t)) }),
      },
    ]),
  );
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

function mergeFields(def: TableDef): string[] {
  return (def.mergeFields ?? []).map(({ field }) => field);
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
    this.points = new Points(
      store,
      (table, docs) => this.holding(table, docs),
      disclosure !== undefined,
    );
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
  protected mappings(): Staged | undefined {
    return undefined;
  }

  get<T extends TableNamesInDataModel<DM>>(
    tableOrId: T | Id<T>,
    maybeId?: Id<T>,
  ): Promise<Doc<DM, T> | null> {
    const { table, id } = getArgs(tableOrId, maybeId);
    userTable(table);
    return typed<DM, T>(this.read(table, id, true, true));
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

  /**
   * A staged row (`null` once deleted), or `undefined` when the store's row stands; `plain`
   * answers it as its write stands, without the collaborative fields it did not write.
   */
  protected staged(_table: string, _id: string, _plain = false): StoredDoc | null | undefined {
    return undefined;
  }

  // `disclosed` is the handler's view: the writer's own patch, replace, and delete read the row
  // with every staged value, only `db.get` hides what the function did not disclose. A `metered`
  // read is the handler's own `get`, `patch`, `replace` or `delete`, which Convex charges as a
  // point of the id index and the row it finds, as stored.
  protected async read(
    table: string,
    id: string,
    disclosed = true,
    metered = false,
    fields?: readonly string[],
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
    const staged = this.staged(def.name, id, fields !== undefined);
    if (staged === null) return null;
    if (staged !== undefined) {
      meter?.read(def, staged);
      return staged;
    }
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
    const stored = await this.base(def, localId, fields);
    tracker?.authority?.readPoint(stored !== undefined, localId);
    if (stored === undefined) return null;
    if (def.mergeFields?.length) tracker?.point?.({ table: def.name, id: localId });
    meter?.read(def, stored);
    return (
      (disclosed ? this.disclosure?.watch(def.name, stored, def.mergeFields ?? []) : undefined) ??
      stored
    );
  }

  /**
   * The stored row with the collaborative fields the function's disclosure builds. A field the
   * handler never reads is never rendered: nothing the function observes depends on it.
   */
  protected base(
    def: TableDef,
    id: string,
    fields?: readonly string[],
  ): Promise<StoredDoc | undefined> {
    // A table without collaborative fields reads through the store's shared row cache.
    const selected = def.mergeFields?.length ? (fields ?? this.built(def)) : undefined;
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

  /** The collaborative fields of `def` a read of its rows builds: those the disclosure builds. */
  protected built(def: TableDef): readonly string[] | undefined {
    return this.disclosure?.fields(def.name);
  }
}

/**
 * `ctx.db` inside a mutation: Convex's writer. Every write lands in the staged set the transaction
 * turns into the batch the store commits, a collaborative field's as the value the mutation left.
 */
export class Writer<DM extends GenericDataModel>
  extends Reader<DM>
  implements GenericDatabaseWriter<DM>
{
  declare protected readonly store: StoreBinding;
  readonly vars = { commitTs: commitTsPlaceholder };
  /** Each table's collaborative fields by path, compiled the first time the writer writes it. */
  private readonly paths = new Map<string, Paths>();
  private readonly merged = new Map<string, ReadonlySet<string>>();
  constructor(
    store: StoreBinding,
    schema: Schema,
    private readonly ids: Ids,
    private readonly creation: Creation,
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

  /**
   * Every collaborative field of the row: a mutation cannot run twice, so it builds each field of
   * a row it reads, and one no held page discloses is refused `EMBEDDED_FIELD_PENDING`
   * (docs/laws/disclosure.md).
   */
  protected override built(def: TableDef): readonly string[] {
    return mergeFields(def);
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

  protected override staged(
    table: string,
    id: string,
    plain = false,
  ): StoredDoc | null | undefined {
    const overlay = this.writes.overlays.get(table);
    if (overlay?.deleted.has(id)) return null;
    const write = plain ? this.writes.docWrites.get(table)?.get(id) : undefined;
    const row =
      write === undefined
        ? overlay?.row(id)
        : standing(write.shown, this.fitted(tableDef(this.schema, table, this.view)));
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
    const fields = record(value) ?? {};
    assertNoSystemFieldConflict("insert", fields);
    if (view === "device" && def.placement !== "device") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot insert replicated table ${String(table)}.`,
      );
    }
    assertMergeInitialValues(def, fields);
    const creationTime = this.creation.next();
    writes.insert(def.name, id);
    if (view === "replicated") {
      writes.push(writes.freshIds, { table: def.name, id });
      writes.map({
        table: def.name,
        localId: id,
        mapping: "local",
        createdTime: Math.trunc(creationTime),
        updatedTime: Math.trunc(creationTime),
      });
    }
    const visible = Value.data(fields, this.fitted(def));
    this.meter?.write(def, visible.bytes);
    this.stage(def, id, visible, creationTime, visible.encoded);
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
    const current = await this.read(table, id, false, true, this.blind(table));
    if (!current) throw new EmbeddedInvalidArgumentError(`Update on nonexistent document ID ${id}`);
    assertNoSystemFieldConflict("patch", partial, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    this.writes.base(def.name, id, current);
    if (this.view === "device" && def.placement === "replicated") {
      const [field] = Object.keys(partial);
      throw new EmbeddedUnsupportedError(
        `Local functions cannot write replicated field ${def.name}.${field}.`,
      );
    }
    const written = this.collaborative(def, partial);
    const mergeOnly = written.length > 0 && written.length === Object.keys(partial).length;
    const mergedData = data({ ...current, ...partial }, this.fitted(def));
    const fields = this.carried(def.name, id, written, mergedData.encoded);
    this.written(def, current._id, written, fields);
    this.meter?.write(def, mergedData.bytes + carriedSize(fields, mergedData.encoded));
    // A data-only write keeps the index columns the store holds for the row, so it is one only
    // while the store holds the row and nothing staged before it moved them.
    const previous = this.writes.docWrites.get(def.name)?.get(id);
    const stored =
      !this.writes.fresh(def.name, id) && (previous === undefined || previous.dataOnly);
    const patched = new Set(Object.keys(partial));
    if (!def.columns.some((column) => patched.has(root(column.field ?? column.name)))) {
      this.stage(def, id, mergedData, current._creationTime, fields, {
        dataOnly: stored,
        mergeOnly,
      });
      this.lazy(def, id, current._creationTime);
      return;
    }
    const mergedCols = extractColEntries(def, mergedData.value);
    const currentCols = extractColEntries(def, current);
    this.stage(def, id, mergedData, current._creationTime, fields, {
      mergeOnly,
      dataOnly:
        stored &&
        currentCols.length === mergedCols.length &&
        currentCols.every(([name, value], index) => {
          const other = mergedCols[index];
          return other !== undefined && other[0] === name && Value.equal(other[1], value);
        }),
    });
    this.lazy(def, id, current._creationTime);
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
    const current = await this.read(table, id, false, true, this.blind(table));
    if (!current)
      throw new EmbeddedInvalidArgumentError(`Replace on nonexistent document ID ${id}`);
    assertNoSystemFieldConflict("replace", value, { creationTime: current._creationTime, id });
    const def = tableDef(this.schema, table, this.view);
    this.writes.base(def.name, id, current);
    if (this.view === "device" && def.placement === "replicated") {
      throw new EmbeddedUnsupportedError(
        `Local functions cannot replace replicated table ${table}.`,
      );
    }
    const replaced = this.replaced(def, value);
    const written = this.collaborative(def, replaced);
    const visible = data(replaced, this.fitted(def));
    this.written(def, current._id, written, visible.encoded);
    this.meter?.write(def, visible.bytes);
    this.stage(def, id, visible, current._creationTime, visible.encoded);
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
    const current = await this.read(table, id, false, true, this.blind(table));
    if (!current) throw new EmbeddedInvalidArgumentError(`Delete on nonexistent document ID ${id}`);
    writes.base(def.name, id, current);
    this.meter?.write(def, undefined);
    const existingMapping =
      view === "replicated" ? await this.store.id.read(def.name, id) : undefined;
    const convexId =
      existingMapping?.mapping === "mapped" || existingMapping?.mapping === "deleted"
        ? existingMapping.convexId
        : undefined;
    writes.write(def.name, id, undefined);
    writes.remove(def.name, id, true);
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

  /**
   * Stages the row a write leaves: `visible`'s data, with each collaborative field the mutation
   * has written to it (`fields`) read from its bytes, which the commit carries, on first read.
   */
  private stage(
    def: Table,
    id: string,
    visible: RowData,
    creationTime: number,
    fields: ReadonlyMap<string, Encoded>,
    options: { mergeOnly?: boolean; dataOnly?: boolean } = {},
  ): void {
    const { value: data, pending: pendingCommitTs } = visible;
    if (def.stored) validateJson(data, def.stored, def.name);
    const oversized = DocumentSize.refusal(
      visible.bytes +
        carriedSize(fields, visible.encoded) +
        DocumentSize.id(this.meter?.hosted(def) ?? this.store.id.hosted.length(def.name)),
    );
    if (oversized !== undefined) throw new EmbeddedInvalidArgumentError(oversized);
    const { writes } = this;
    writes.remove(def.name, id, false);
    const previous = writes.docWrites.get(def.name)?.get(id);
    // A data-only write is replication metadata, which a device commit refuses.
    const dataOnly = options.dataOnly === true && def.placement !== "device";
    const shown: DocWrite = {
      table: def.name,
      id,
      data: readable(data, fields),
      creationTime,
      ...(pendingCommitTs ? { pendingCommitTs: true } : {}),
      ...(writes.fresh(def.name, id) ? { insert: true } : {}),
    };
    const plain = plainData(def, data);
    writes.write(def.name, id, {
      mergeOnly: options.mergeOnly === true && previous?.mergeOnly !== false,
      dataOnly,
      // The store keeps no collaborative field in a row: each travels as its field write.
      input: plain === shown.data ? shown : { ...shown, data: plain },
      shown,
      fields,
    });
  }

  /**
   * The collaborative fields of row `id` this mutation has written, once a write that wrote
   * `written` with `encoded` adds them: one it wrote as `undefined` holds nothing.
   */
  private carried(
    table: string,
    id: string,
    written: readonly string[],
    encoded: ReadonlyMap<string, Encoded>,
  ): ReadonlyMap<string, Encoded> {
    const out = new Map(this.writes.docWrites.get(table)?.get(id)?.fields);
    for (const field of written) {
      const held = encoded.get(field);
      if (held === undefined) out.delete(field);
      else out.set(field, held);
    }
    return out;
  }

  /**
   * Stages what the mutation left in each collaborative field it wrote, which its commit diffs
   * against the field's overlay into the mutation's record: each field a patch or replace wrote,
   * and every field a row it inserted holds. A row it deleted writes none.
   */
  async settle(): Promise<void> {
    const { writes } = this;
    const stage = async (def: Table, id: string, field: string, bytes: Uint8Array) =>
      writes.push(writes.fieldWrites, {
        table: def.name,
        id,
        field,
        value: await this.#lineage(def, field, bytes),
      });
    for (const { table, id, field, bytes } of writes.patches.values()) {
      if (writes.overlays.get(table)?.deleted.has(id) === true) continue;
      await stage(tableDef(this.schema, table, this.view), id, field, bytes);
    }
    for (const [table, rows] of writes.docWrites) {
      const def = this.schema.get(table);
      if (def?.mergeFields === undefined || def.mergeFields.length === 0) continue;
      for (const [id, write] of rows) {
        if (!writes.fresh(table, id)) continue;
        for (const { field } of def.mergeFields) {
          const held = write.fields.get(field);
          if (held !== undefined) {
            await stage(def, id, field, held.bytes);
            continue;
          }
          // A collaborative field nested in a plain value travels inside it, copied.
          const value = fieldValue(standing(write.shown, this.fitted(def)), field);
          if (value !== undefined)
            await stage(
              def,
              id,
              field,
              Output.encode((out) => out.value(value)),
            );
        }
      }
    }
  }

  /**
   * `value`, a collaborative value as this replica renders it, with each id its validator
   * declares as the row's lineage id: a row pulled from the deployment under the id a pull gives
   * it is named by its hosted id; any other by the id this replica holds it under.
   */
  async #lineage(def: Table, field: string, bytes: Uint8Array): Promise<Uint8Array> {
    if (!def.walk.declares(field)) return bytes;
    const value = new Input(bytes).value();
    const root: Record<string, ConvexValue> = { [field]: value };
    const hosted: { path: string; id: string }[] = [];
    for (const { path, tables, id } of def.walk.references(root)) {
      const table = owner(id);
      if (table === undefined || !tables.includes(table)) continue;
      const mapping = await this.store.id.read(table, id);
      const convexId = mapping?.mapping === "mapped" ? mapping.convexId : undefined;
      if (convexId !== undefined && id === alias(table, convexId))
        hosted.push({ path, id: convexId });
    }
    // Only a value naming a pulled row is rewritten, so only it is encoded again.
    if (hosted.length === 0) return bytes;
    for (const { path, id } of hosted) Pointer.write(root, path, id);
    return Output.encode((out) => out.value(root[field]));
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
      // The deployment refuses a set member outside the declared member validator, so the device
      // refuses it by the same law.
      if (
        merge.kind === "set" &&
        Array.isArray(value[key]) &&
        !value[key].every((member) => admitted(member, merge.member))
      )
        throw new EmbeddedInvalidArgumentError(
          `${def.name}.${key} holds a member its set's validator refuses`,
        );
    }
    return written;
  }

  /**
   * The collaborative fields a write's read of its row builds: none, since a mutation builds no
   * field of a row it only writes (docs/laws/disclosure.md), but each one nested in a plain value,
   * which the row's plain value holds.
   */
  private blind(table: string): readonly string[] {
    const def = tableDef(this.schema, table, this.view);
    return mergeFields(def).filter((field) => field.includes("."));
  }

  /**
   * The row a patch leaves, as a later read in the mutation sees it: what it staged, and each
   * collaborative field it did not write that the row holds built from the store on first read,
   * so a read of it is refused `EMBEDDED_FIELD_PENDING` as a read of the stored row is.
   */
  private lazy(def: TableDef, id: string, time: number): void {
    const write = this.writes.docWrites.get(def.name)?.get(id);
    if (write === undefined || this.writes.fresh(def.name, id)) return;
    const unwritten = mergeFields(def).filter(
      (field) => !field.includes(".") && !write.fields.has(field),
    );
    if (unwritten.length === 0) return;
    // Copied as descriptors: a spread would read every field the mutation wrote.
    const data: Record<string, unknown> = Object.defineProperties(
      {},
      Object.getOwnPropertyDescriptors(write.shown.data),
    );
    const held = this.store.doc.held(def.name, [id], unwritten);
    unwritten.forEach((field, at) => {
      if (held[at] !== true) return;
      Object.defineProperty(data, field, {
        configurable: true,
        enumerable: true,
        get: () => {
          const [row] = this.store.doc.rows.read(def.name, [id], [time], [field]);
          const value = row?.[field];
          Object.defineProperty(data, field, { value, enumerable: true, writable: true });
          return value;
        },
      });
    });
    this.writes.write(def.name, id, { ...write, shown: { ...write.shown, data } });
  }

  private written(
    def: TableDef,
    id: string,
    fields: readonly string[],
    encoded: ReadonlyMap<string, Encoded>,
  ): void {
    if (this.writes.fresh(def.name, id)) return;
    for (const field of fields) {
      const bytes = encoded.get(field)?.bytes ?? Output.encode((out) => out.value(null));
      this.writes.patch(def.name, id, field, bytes);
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

/**
 * `data` with each collaborative field in `fields` read from its bytes on its first read, and
 * held from then on: the bytes are the write, so the value a handler handed in is never copied.
 */
function readable(
  data: Record<string, unknown>,
  fields: ReadonlyMap<string, Encoded>,
): Record<string, unknown> {
  if (fields.size === 0) return data;
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(data)) if (!fields.has(key)) Value.put(out, key, data[key]);
  for (const [field, { bytes }] of fields)
    Object.defineProperty(out, field, {
      configurable: true,
      enumerable: true,
      get(this: object) {
        const value = new Input(bytes).held().value;
        Object.defineProperty(this, field, { value, enumerable: true, writable: true });
        return value;
      },
    });
  return out;
}

/** What the collaborative fields `fields` holds that `encoded` does not add to a row's size. */
function carriedSize(
  fields: ReadonlyMap<string, Encoded>,
  encoded: ReadonlyMap<string, Encoded>,
): number {
  let size = 0;
  for (const [field, held] of fields) if (!encoded.has(field)) size += held.size;
  return size;
}

/**
 * A staged row's plain fields as its write stands: none of the collaborative fields `merged`
 * names, which the mutation's writes carry as bytes or a read builds from the store.
 */
function standing(write: DocWrite, merged: ReadonlySet<string>): StoredDoc {
  const data: Record<string, unknown> = {};
  for (const [key, held] of Object.entries(Object.getOwnPropertyDescriptors(write.data)))
    if ("value" in held && !merged.has(key)) data[key] = held.value;
  return { ...data, _id: write.id, _creationTime: write.creationTime };
}

function plainData(def: TableDef, data: Record<string, unknown>): Record<string, unknown> {
  const fields = def.mergeFields ?? [];
  if (!fields.some(({ field }) => Object.hasOwn(data, field))) return data;
  const kept: Record<string, unknown> = {};
  for (const key of Object.keys(data))
    if (!fields.some(({ field }) => field === key)) Value.put(kept, key, data[key]);
  return kept;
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
