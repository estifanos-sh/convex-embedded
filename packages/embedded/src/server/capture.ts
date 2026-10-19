import { hostedError } from "../lib/error";
import type { GenericId, Value as ConvexValue } from "convex/values";
import type {
  GenericDataModel,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  GenericDocument,
  GenericQueryCtx,
  PaginationResult,
} from "convex/server";

import type { ChangedRow } from "../component/fan";
import { hashDocument, hashValue } from "../lib/hash";
import { Domain } from "../lib/domain";
import { record } from "../lib/record";
import { assertReplicatedTable, projectWireDoc } from "../schema/define";
import type { Disclosure } from "../schema/disclosure";
import { fieldValue } from "../schema/field";
import { ProjectedQuery } from "./hosted";
import { DocumentSize } from "../lib/size";
import { TableNumber } from "../lib/table";
import { Numbers } from "./numbers";
import { IndexKey } from "./key";
import type { Row, Source } from "./heads";
import { Lineages } from "./lineage";
import { Reads } from "./reads";
import type { Installation } from "./installation";
import type { Boundary, Measured, QueryRow, Start } from "./query";
import type { Ledger } from "./batch";
import { LIMITS } from "../lib/limits";
import { Value } from "../runtime/value";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
// Convex does not export its `PatchValue`; this is its definition.
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };
type Address = { table: string; rowId: string };

export function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

/**
 * The `ctx.db` a replicated function sees, and the record of what it did through it: every read
 * projected to the replicated shape with its collaborative fields materialized, the rows a query
 * read for its subscription, and the rows a mutation wrote for its settlement.
 */
export class Capture implements HostedWriter {
  private readonly real: HostedReader;
  private readonly tables: readonly string[];
  private readonly touched = new Map<
    string,
    { table: string; id: string; inserted: boolean; plain: boolean }
  >();
  private readonly insertOrder: Array<{ table: string; id: string }> = [];
  private readonly initialMerge = new Map<string, Map<string, unknown>>();
  private readonly overlays = new Map<string, GenericDocument>();
  /** Each field this mutation wrote, by row: the value it wrote last. */
  readonly #previews = new Map<string, Map<string, ConvexValue>>();
  readonly #merged = new Map<
    string,
    { table: string; id: string; field: string; value: ConvexValue }
  >();
  /** Each row's lineage and collaborative fields as its source answered them, by row. */
  readonly #syncs = new Map<string, Row>();
  /** The rows this query's own handler read, as the deployment materialized them. */
  private readonly captured = new Map<string, QueryRow>();
  /** The rows nested queries read, each disclosed by its own handler. */
  private readonly nested = new Map<string, QueryRow>();
  /** Every row `captured` and `nested` hold, in the order the query first read it. */
  readonly #members: string[] = [];
  /** The ids inside collaborative values: hosted as the handler sees them, lineage in groups. */
  readonly lineages: Lineages;
  /**
   * Rows read in this transaction, by table and id. One replay reads the same row for its
   * witness, its handler, its merge write, and its change set; each read is a database round
   * trip, so a row is read once and dropped when this capture writes it.
   */
  private readonly rows = new Map<string, GenericDocument | null>();
  /** What a captured query's reads depend on, for the pages that hold it. */
  readonly reads: Reads | undefined;
  /**
   * The page each paginated read of a query's runs answered, by what it asked: Convex answers one
   * paginated read per function, and a query whose handler runs again reads its first run's page.
   */
  pages = new Map<string, PaginationResult<GenericDocument>>();
  /** The boundary the run's first paginated read without a cursor starts past, until it does. */
  seek: Boundary | undefined;
  /** The hosted cursor that boundary resolved to. */
  start: Start | undefined;
  /** The boundary a page's end is pinned past, whose rows the run's paginated read counts. */
  measure: Boundary | undefined;
  /** What the paginated read counted up to that boundary. */
  measured: Measured | undefined;
  constructor(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery">,
    private readonly installation: Installation,
    /** What a query's handler reads; a mutation builds every field of each row it reads. */
    private readonly disclosure: Disclosure | undefined,
    /** Where its reads of collaborative fields come from. */
    private readonly source: Source,
    private readonly writes?: HostedWriter,
    /** What a query's run records of its reads: every topic, its paginated read alone, or none. */
    recording: "all" | "paged" | "none" = "none",
  ) {
    this.real = ctx.db;
    this.lineages = new Lineages(ctx, installation);
    this.tables = [...installation.tableNames, ...installation.placements.remoteTables];
    this.reads =
      recording !== "none" && writes === undefined
        ? new Reads(installation.indexes, recording === "paged")
        : undefined;
  }

  get placements(): Installation["placements"] {
    return this.installation.placements;
  }

  get system(): HostedReader["system"] {
    return this.real.system;
  }

  get vars(): HostedWriter["vars"] {
    return this.writer().vars;
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<GenericDocument | null> {
    const [table, id] = address.length === 2 ? address : this.address(address[0]);
    if (table === undefined || id === undefined) return null;
    assertReplicatedTable(this.installation.tableNames, table);
    this.reads?.row(table, id);
    return this.project(table, await this.row(table, id));
  }

  query(table: string): ProjectedQuery {
    assertReplicatedTable(this.installation.tableNames, table);
    return new ProjectedQuery(this, table, this.real.query(table), () => this.real.query(table));
  }

  /**
   * The length of the id the deployment will give `row` in `table`: its table number's, read off
   * the table's first row, the shortest while it has none. Only a row whose size lies between
   * what the shortest and the longest id make of it depends on which, so only that row reads it;
   * every other answer is the same.
   */
  private async idLength(table: string, row: Record<string, unknown>): Promise<number> {
    const shortest = DocumentSize.measure(row, LIMITS.shortestId);
    const longest = shortest - LIMITS.shortestId + LIMITS.longestId;
    if (DocumentSize.refusal(shortest) !== undefined || DocumentSize.refusal(longest) === undefined)
      return LIMITS.shortestId;
    const number = await Numbers.of(this.real, table);
    return number === undefined ? LIMITS.shortestId : TableNumber.length(number);
  }

  async insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    assertReplicatedTable(this.installation.tableNames, table);
    const plain = this.plainValue(table, value);
    bounded(plain, await this.idLength(table, plain));
    const id = await this.writer().insert(table, plain);
    this.recordInitialMerge(table, id, value);
    const key = memberKey(table, id);
    if (!this.touched.has(key)) {
      this.touched.set(key, { table, id, inserted: true, plain: true });
    }
    this.insertOrder.push({ table, id });
    return id;
  }

  async patch(
    tableOrId: string,
    idOrValue: GenericId<string> | PatchValue<GenericDocument>,
    maybeValue?: PatchValue<GenericDocument>,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    this.collaborative(table, id, value, false);
    const merged = this.installation.mergeFields.get(table);
    if (Object.keys(value).every((field) => merged?.has(field) === true)) {
      // A write of collaborative fields alone is the group its field authors, as `writeMerge`
      // records it: the row's plain state is untouched.
      if ((await this.row(table, id)) === null)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Update on nonexistent document ID ${id}`);
      this.track(table, id, false);
      return;
    }
    this.track(table, id, true);
    const plain = this.plainValue(table, value);
    const current = await this.row(table, id);
    bounded({ ...current, ...plain }, id.length);
    await this.writer().patch(table, id, plain);
    this.rows.delete(memberKey(table, id));
  }

  async replace(
    tableOrId: string,
    idOrValue: GenericId<string> | GenericDocument,
    maybeValue?: GenericDocument,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    this.collaborative(table, id, value, true);
    this.track(table, id, true);
    const next: GenericDocument = this.plainValue(table, value);
    // A searched text's copy stays until the batch that sequences this replace's write rewrites it.
    const current = await this.row(table, id);
    for (const field of this.installation.searched.get(table) ?? []) {
      const copy = current?.[field];
      if (copy !== undefined) next[field] = copy;
    }
    bounded(next, id.length);
    await this.writer().replace(table, id, next);
    this.rows.delete(memberKey(table, id));
  }

  async delete(tableOrId: string, maybeId?: GenericId<string>): Promise<void> {
    const [table, id] = maybeId === undefined ? this.located(tableOrId) : [tableOrId, maybeId];
    this.track(table, id, true);
    await this.writer().delete(table, id);
    this.rows.delete(memberKey(table, id));
  }

  /** The page `read` answers, or the one an earlier run of the query read for the same ask. */
  async paginated(
    key: string,
    read: () => Promise<PaginationResult<GenericDocument>>,
  ): Promise<PaginationResult<GenericDocument>> {
    const held = this.pages.get(key);
    if (held !== undefined) return held;
    const page = await read();
    this.pages.set(key, page);
    return page;
  }

  /** A hosted row by its string id, or `null` when the id is not one of the table's. */
  async known(table: string, id: string): Promise<GenericDocument | null> {
    const found = this.real.normalizeId(table, id);
    return found === null ? null : this.row(table, found);
  }

  /** `known`, projected as the function sees it. */
  async visible(table: string, id: string): Promise<GenericDocument | null> {
    return this.project(table, await this.known(table, id));
  }

  /** The row as the deployment holds it, read once per transaction until this capture writes it. */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = memberKey(table, id);
    const cached = this.rows.get(key);
    if (cached !== undefined) return cached === null ? null : Value.clone(cached);
    const current = await this.real.get(table, id);
    this.rows.set(key, current);
    return current === null ? null : Value.clone(current);
  }

  async project(table: string, row: GenericDocument | null): Promise<GenericDocument | null> {
    if (row === null) return null;
    return (await this.projectRows(table, [row]))[0] ?? null;
  }

  /**
   * A batch of hosted rows projected to the replicated shape, the collaborative fields its
   * disclosure builds read from the source in one call, and each recorded as a row the query read.
   */
  async projectRows(table: string, values: GenericDocument[]): Promise<GenericDocument[]> {
    const rows = values.map((value) => projectWireDoc(this.installation.placements, table, value));
    const merge = this.installation.mergeFields.get(table) ?? new Map();
    const declared = [...merge.keys()];
    const watched = declared.map((field) => ({ field }));
    const missing =
      declared.length === 0
        ? []
        : values.flatMap((value) =>
            typeof value._id === "string" && !this.overlays.has(memberKey(table, value._id))
              ? [String(value._id)]
              : [],
          );
    const read =
      missing.length === 0
        ? new Map<string, Row>()
        : await this.source.read(table, missing, this.disclosure?.fields(table) ?? declared);
    for (const rowId of missing) {
      const key = memberKey(table, rowId);
      const synced = read.get(rowId);
      if (synced !== undefined) this.#syncs.set(key, synced);
      const held: Record<string, ConvexValue> = {};
      for (const { field, value } of synced?.fields ?? [])
        if (value !== undefined) held[field] = await this.lineages.hosted(table, field, value);
      this.overlays.set(key, held);
    }
    return rows.map((row) => {
      if (typeof row._id !== "string" || typeof row._creationTime !== "number") return row;
      const key = memberKey(table, row._id);
      const materialized: GenericDocument = { ...row, ...this.overlays.get(key) };
      for (const [field, value] of this.#previews.get(key) ?? []) materialized[field] = value;
      for (const [field, value] of this.initialMerge.get(key) ?? []) {
        assignFieldPath(materialized, field, value);
      }
      this.reads?.row(table, row._id);
      if (this.writes === undefined) {
        if (!this.captured.has(key) && !this.nested.has(key)) this.#members.push(key);
        this.captured.set(key, {
          table,
          rowId: row._id,
          fields: materialized,
          mergeFields: declared,
          mergeKinds: declared.map((field) => {
            const definition = merge.get(field);
            if (definition === undefined)
              throw hostedError("EMBEDDED_INVARIANT", `Unknown merge field ${table}.${field}.`);
            return definition.kind;
          }),
          ...Capture.#sync(this.#syncs.get(key)),
        });
      }
      if (this.disclosure === undefined) return materialized;
      const handed = { ...materialized };
      this.disclosure.watch(table, [handed], watched);
      return handed;
    });
  }

  /**
   * A row's sync state as its page carries it: its lineage, and each field's ref, seq and cap, a
   * field with no head yet at seq 0, with no cap while the deployment holds no secret, and a field
   * the run did not build, once it has started, by its ref alone.
   */
  static #sync(read: Row | undefined) {
    if (read === undefined) return {};
    const fields = read.fields.map(({ field, ref, seq, cap }) => ({
      field,
      ref,
      ...(seq === undefined ? {} : { seq }),
      ...(cap === undefined ? {} : { cap }),
    }));
    return { sync: { lineage: read.lineage, fields } };
  }

  /** Rows a nested replicated query read, joined to this capture's. */
  add(rows: QueryRow[]): void {
    for (const row of rows) {
      const key = memberKey(row.table, row.rowId);
      if (!this.captured.has(key) && !this.nested.has(key)) this.#members.push(key);
      this.nested.set(key, row);
    }
  }

  /**
   * Every row this query read, for the subscription that replicates them: each carries the
   * collaborative fields a handler that read it disclosed, and a field none read travels as a
   * manifest only.
   */
  read(): QueryRow[] {
    return this.#members.flatMap((key) => {
      const row = this.captured.get(key);
      const other = this.nested.get(key);
      if (row === undefined) return other === undefined ? [] : [other];
      const disclosed = new Set([
        ...(this.disclosure?.disclosed(row.table) ?? row.mergeFields),
        ...(other === undefined ? [] : (other.disclosedFields ?? other.mergeFields)),
      ]);
      const narrower = row.mergeFields.some((field) => !disclosed.has(field));
      const fields = narrower ? { ...record(row.fields) } : record(row.fields);
      for (const field of row.mergeFields) {
        if (fields !== undefined && !disclosed.has(field))
          assignFieldPath(fields, field, DELETE_FIELD);
      }
      return [
        {
          ...row,
          fields: other === undefined ? fields : { ...fields, ...record(other.fields) },
          ...(narrower ? { disclosedFields: [...disclosed].sort() } : {}),
        },
      ];
    });
  }

  inserts(): Array<{ ordinal: number; table: string; id: string }> {
    return this.insertOrder.map((insert, ordinal) => ({ ordinal, ...insert }));
  }

  inserted(table: string, id: string): boolean {
    return this.touched.get(memberKey(table, id))?.inserted === true;
  }

  /** A nested mutation may have moved a collaborative field; its row and value are read again. */
  clearMaterialized(): void {
    this.overlays.clear();
    this.rows.clear();
  }

  /** What this capture recorded of the mutation's writes, as a nested call joining it takes it. */
  get ledger(): Pick<Ledger, "touched" | "inserts" | "initial" | "merged"> {
    return {
      touched: [...this.touched.values()].map((touched) => ({ ...touched })),
      inserts: this.insertOrder.map(({ table, id }) => ({ table, id })),
      initial: this.initializers(),
      merged: this.merged().map((merged) => ({ ...merged })),
    };
  }

  /**
   * Takes up what a nested call that joined this mutation left, its writes and this capture's
   * own before it; rows and fields it may have moved are read again.
   */
  take({
    touched,
    inserts,
    initial,
    merged,
  }: Pick<Ledger, "touched" | "inserts" | "initial" | "merged">): void {
    this.touched.clear();
    for (const row of touched) this.touched.set(memberKey(row.table, row.id), { ...row });
    this.insertOrder.splice(0, this.insertOrder.length, ...inserts);
    this.initialMerge.clear();
    for (const { table, rowId, field, value } of initial) {
      const key = memberKey(table, rowId);
      const fields = this.initialMerge.get(key) ?? new Map<string, unknown>();
      fields.set(field, value);
      this.initialMerge.set(key, fields);
    }
    this.#merged.clear();
    this.#previews.clear();
    for (const { table, id, field, value } of merged) {
      const key = memberKey(table, id);
      this.#merged.set(`${key}\u0000${field}`, { table, id, field, value });
      const previews = this.#previews.get(key) ?? new Map<string, ConvexValue>();
      previews.set(field, value);
      this.#previews.set(key, previews);
    }
    this.clearMaterialized();
  }

  async changes(): Promise<Array<Awaited<ReturnType<typeof wireChange>>>> {
    const changes = [];
    for (const touched of this.touched.values()) {
      const current = await this.known(touched.table, touched.id);
      if (current === null && touched.inserted) continue;
      changes.push(await wireChange(this.installation, touched.table, touched.id, current));
    }
    return changes;
  }

  /**
   * Each row this mutation wrote plainly, with the key elements its table's indexes read of it
   * now, for the fan. A row only a collaborative write reached is left out: its field moves when
   * its sequencer places the write, and the field's head row, which every page that reads the
   * field reads, runs that page again. A row inserted and deleted here was never visible and is
   * left out.
   */
  async changed(): Promise<ChangedRow[]> {
    const rows: ChangedRow[] = [];
    for (const touched of this.touched.values()) {
      if (!touched.plain) continue;
      const current = await this.known(touched.table, touched.id);
      if (current === null && touched.inserted) continue;
      rows.push(changedRow(this.installation, touched.table, touched.id, current));
    }
    return rows;
  }

  /**
   * Each row of a table with collaborative fields that this mutation deleted and that stood
   * before it, with those fields: the component collects them once nothing needs them.
   */
  async deleted(): Promise<{ table: string; rowId: string; fields: string[] }[]> {
    const rows = [];
    for (const touched of this.touched.values()) {
      const fields = this.installation.mergeFields.get(touched.table);
      if (!touched.plain || touched.inserted || fields === undefined) continue;
      if ((await this.known(touched.table, touched.id)) === null)
        rows.push({ table: touched.table, rowId: touched.id, fields: [...fields.keys()] });
    }
    return rows;
  }

  initializers(): Array<Address & { field: string; value: unknown }> {
    return [...this.initialMerge].flatMap(([key, fields]) => {
      const [table = "", rowId = ""] = key.split("\u0000");
      return [...fields].map(([field, value]) => ({ table, rowId, field, value }));
    });
  }

  private writer(): HostedWriter {
    if (this.writes === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A replicated query cannot write.");
    return this.writes;
  }

  /** The table an unqualified id addresses, or none when no visible table claims it. */
  private address(id: string): [table?: string, id?: GenericId<string>] {
    for (const table of this.tables) {
      const known = this.real.normalizeId(table, id);
      if (known !== null) return [table, known];
    }
    return [];
  }

  private located(id: string): [table: string, id: GenericId<string>] {
    const [table, known] = this.address(id);
    if (table === undefined || known === undefined) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Unable to resolve the table for an unqualified document ID.",
      );
    }
    return [table, known];
  }

  private write<V extends PatchValue<GenericDocument>>(
    tableOrId: string,
    idOrValue: GenericId<string> | V,
    maybeValue: V | undefined,
  ): [table: string, id: GenericId<string>, value: V] {
    if (typeof idOrValue === "string") {
      if (maybeValue === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A table write needs the document value.");
      return [tableOrId, idOrValue, maybeValue];
    }
    return [...this.located(tableOrId), idOrValue];
  }

  /**
   * Records each collaborative field a write names, the value it leaves, for the replay or the
   * hosted job that diffs it; a replace names every one. Later
   * reads in the mutation return the value written. A row this mutation inserted takes the value
   * as its seed.
   */
  private collaborative(
    table: string,
    id: string,
    value: PatchValue<GenericDocument>,
    whole: boolean,
  ): void {
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    const key = memberKey(table, id);
    for (const field of declared.keys()) {
      const named = Object.hasOwn(value, field) && value[field] !== undefined;
      if (!named && !whole) continue;
      if (field.includes(".")) {
        if (!named) continue;
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `${table}.${field} is written by its own path.`,
        );
      }
      if (!named)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `replace names every collaborative field; ${table}.${field} is missing`,
        );
      const written: ConvexValue = value[field] ?? null;
      if (this.inserted(table, id)) {
        const initial = this.initialMerge.get(key) ?? new Map<string, unknown>();
        initial.set(field, written);
        this.initialMerge.set(key, initial);
        continue;
      }
      this.#merged.set(`${key}\u0000${field}`, { table, id, field, value: written });
      const previews = this.#previews.get(key) ?? new Map<string, ConvexValue>();
      previews.set(field, written);
      this.#previews.set(key, previews);
    }
  }

  /** Each collaborative field this mutation wrote, with the last value it wrote there. */
  merged(): readonly { table: string; id: string; field: string; value: ConvexValue }[] {
    return [...this.#merged.values()];
  }

  private plainValue<T extends PatchValue<GenericDocument>>(table: string, value: T): T {
    const fields = this.installation.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of fields.keys()) assignFieldPath(plain, field, DELETE_FIELD);
    return plain;
  }

  /**
   * The collaborative fields the insert of `id` names: each starts as its own field at seq 0, its
   * value the seed its first record writes.
   */
  private recordInitialMerge(table: string, id: string, value: GenericDocument): void {
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    const initial = new Map<string, unknown>();
    for (const field of declared.keys()) {
      const initialValue = fieldValue(value, field);
      if (initialValue !== undefined) initial.set(field, initialValue);
    }
    if (initial.size > 0) this.initialMerge.set(memberKey(table, id), initial);
  }

  private track(table: string, id: string, plain: boolean): void {
    const key = memberKey(table, id);
    const existing = this.touched.get(key);
    if (existing) {
      if (plain) existing.plain = true;
      return;
    }
    this.touched.set(key, { table, id, inserted: false, plain });
  }
}

/**
 * A row as the fan takes it: the key element each of its table's indexes reads of the row now,
 * or none once it is deleted.
 */
export function changedRow(
  { indexes }: Installation,
  table: string,
  id: string,
  current: GenericDocument | null,
): ChangedRow {
  const fields = new Set(
    [...(indexes.get(table)?.values() ?? [])].flatMap((declared) => IndexKey.fields(declared)),
  );
  return {
    table,
    id,
    keys:
      current === null
        ? []
        : [...fields].map((field) => ({
            field,
            key: IndexKey.encode([fieldValue(current, field)]).slice().buffer,
          })),
  };
}

/** One row's replicated state as the wire carries it: its projected fields, or its absence. */
export async function wireChange(
  { placements, mergeFields }: Installation,
  table: string,
  rowId: string,
  row: GenericDocument | null,
) {
  if (row === null)
    return { op: "del" as const, table, rowId, plainHash: hashValue(Domain.PLAIN, null) };
  const fields = projectWireDoc(placements, table, row);
  const plainHash = hashDocument(fields, mergeFields.get(table)?.keys());
  return { op: "put" as const, table, rowId, fields, plainHash };
}

const DELETE_FIELD = Symbol("delete field");

/**
 * Refuses a row past Convex's document size with Convex's own text, typed, as the device refuses
 * it.
 */
function bounded(row: Record<string, unknown>, id: number): void {
  const stored = Object.fromEntries(
    Object.entries(row).filter(([, value]) => value !== undefined && value !== DELETE_FIELD),
  );
  const oversized = DocumentSize.refusal(DocumentSize.measure(stored, id));
  if (oversized !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", oversized);
}

function assignFieldPath(value: Record<string, unknown>, path: string, written: unknown): void {
  const parts = path.split(".");
  const last = parts.pop();
  if (!last) return;
  // Path segments are document keys: each is read and written as an own property, so `__proto__`
  // names data rather than the prototype.
  const own = (target: Record<string, unknown>, key: string, entry: unknown) =>
    Object.defineProperty(target, key, {
      value: entry,
      writable: true,
      enumerable: true,
      configurable: true,
    });
  // Each object on the path is copied before it changes: the handler may hold the one it read.
  let current: Record<string, unknown> = value;
  for (const part of parts) {
    const child = Object.hasOwn(current, part) ? record(current[part]) : undefined;
    if (written === DELETE_FIELD && child === undefined) return;
    const next = { ...child };
    own(current, part, next);
    current = next;
  }
  if (written === DELETE_FIELD) delete current[last];
  else own(current, last, written);
}
