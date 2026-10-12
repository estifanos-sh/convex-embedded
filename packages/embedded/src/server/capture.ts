import { hostedError } from "../lib/error";
import type { GenericId, Value } from "convex/values";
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
import { Value as RuntimeValue } from "../runtime/value";
import { record } from "../lib/record";
import { assertReplicatedTable, projectWireDoc } from "../schema/define";
import type { Disclosure } from "../schema/disclosure";
import { emptyMergeValue, fieldValue, fillMergeValues } from "../schema/field";
import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "../component/bounds";
import { rich } from "../merge/shape";
import { ProjectedQuery } from "./hosted";
import { DocumentSize } from "../lib/size";
import { TableNumber } from "../lib/table";
import { Numbers } from "./numbers";
import { IndexKey } from "./key";
import { Lineages } from "./lineage";
import { Reads } from "./reads";
import type { Installation } from "./installation";
import type { Boundary, Measured, QueryRow, Start } from "./query";
import { LIMITS } from "../lib/limits";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
// Convex does not export its `PatchValue`; this is its definition.
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };
type Address = { table: string; rowId: string };
/** A row as the component answers it: its lineage, its fields' sync state, rendered values. */
type Read = {
  lineage?: string;
  fields: Array<{ field: string; lineage: ArrayBuffer; cursor?: bigint }>;
  values: Record<string, Value>;
};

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
  private readonly reader: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">;
  private readonly tables: readonly string[];
  private readonly touched = new Map<
    string,
    { table: string; id: string; inserted: boolean; plain: boolean }
  >();
  private readonly insertOrder: Array<{ table: string; id: string }> = [];
  private readonly initialMerge = new Map<string, Map<string, unknown>>();
  /** Each inserted row's collaborative fields its insert seeded with their kind's empty value. */
  readonly #empties = new Map<string, Map<string, Value>>();
  private readonly overlays = new Map<string, GenericDocument>();
  /** Each field this mutation edited, by row: its value with the edits made so far. */
  readonly #previews = new Map<string, Map<string, () => Promise<Value>>>();
  readonly #merged = new Map<string, { table: string; id: string; field: string; value: Value }>();
  /** Each row's sync state as the component answered it, by row. */
  readonly #syncs = new Map<string, Read>();
  /** What the component answered for rows before the handler read them, by row. */
  readonly #held = new Map<string, Read>();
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
    private readonly writes?: HostedWriter,
    recording = false,
  ) {
    this.real = ctx.db;
    this.reader = ctx;
    this.lineages = new Lineages(ctx, installation);
    this.tables = [...installation.tableNames, ...installation.placements.remoteTables];
    this.reads = recording && writes === undefined ? new Reads(installation.indexes) : undefined;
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
    // A searched text's copy stays until the group this replace authors rewrites it.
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

  /** Keeps the row this capture holds in step with `patch`, written beside it by the mutation. */
  patched(table: string, id: GenericId<string>, patch: Record<string, Value>): void {
    const key = memberKey(table, id);
    const held = this.rows.get(key);
    if (held !== undefined && held !== null) this.rows.set(key, { ...held, ...patch });
  }

  /** The row as the deployment holds it, read once per transaction until this capture writes it. */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = memberKey(table, id);
    const cached = this.rows.get(key);
    if (cached !== undefined) return cached === null ? null : structuredClone(cached);
    const current = await this.real.get(table, id);
    this.rows.set(key, current);
    return current === null ? null : structuredClone(current);
  }

  async project(table: string, row: GenericDocument | null): Promise<GenericDocument | null> {
    if (row === null) return null;
    return (await this.projectRows(table, [row]))[0] ?? null;
  }

  /**
   * A batch of hosted rows projected to the replicated shape, the collaborative fields its
   * disclosure builds read from the copies the rows keep, and each recorded as a row the query
   * read.
   */
  async projectRows(table: string, values: GenericDocument[]): Promise<GenericDocument[]> {
    const rows = values.map((value) => projectWireDoc(this.installation.placements, table, value));
    const merge = this.installation.mergeFields.get(table) ?? new Map();
    const declared = [...merge.keys()];
    const watched = declared.map((field) => ({ field }));
    const required = new Map(
      [...merge].flatMap(([field, definition]) =>
        definition.optional !== true ? [[field, definition]] : [],
      ),
    );
    const missing = values.flatMap((value) =>
      typeof value._id === "string" && !this.overlays.has(memberKey(table, value._id))
        ? [value]
        : [],
    );
    // The component holds every collaborative field and the row's sync state, read for the batch
    // in one call; a searched text is the string its row keeps for Convex's index.
    const read = await this.#component(table, missing);
    for (const value of missing) {
      const rowId = String(value._id);
      const key = memberKey(table, rowId);
      const searched = this.installation.searched.get(table);
      const held: Record<string, Value> = { ...read.get(key)?.values };
      for (const field of declared) {
        const copy = value[field];
        if (searched?.has(field) === true && copy !== undefined) held[field] = copy;
      }
      const synced = read.get(key);
      if (synced !== undefined) this.#syncs.set(key, synced);
      const values = fillMergeValues(required, held);
      for (const [field, each] of Object.entries(values))
        values[field] = await this.lineages.hosted(table, field, each);
      this.overlays.set(memberKey(table, rowId), values);
    }
    const previewed = new Map<string, Record<string, Value>>();
    for (const row of rows) {
      if (typeof row._id !== "string") continue;
      const key = memberKey(table, row._id);
      const edited = this.#previews.get(key);
      if (edited === undefined) continue;
      const values: Record<string, Value> = {};
      for (const [field, value] of edited)
        values[field] = await this.lineages.hosted(table, field, await value());
      previewed.set(key, values);
    }
    return rows.map((row, index) => {
      if (typeof row._id !== "string" || typeof row._creationTime !== "number") return row;
      const key = memberKey(table, row._id);
      const materialized = { ...row, ...this.overlays.get(key), ...previewed.get(key) };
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
      return this.disclosure?.watch(table, materialized, watched) ?? materialized;
    });
  }

  /** A row's sync state as its page carries it, as the component holds it. */
  static #sync(read: Read | undefined) {
    if (read === undefined) return {};
    const { lineage, fields } = read;
    return { sync: { ...(lineage === undefined ? {} : { lineage }), fields } };
  }

  /**
   * What a read of `rowIds` asks the component for: every collaborative field's sync state, and the
   * rendered value of each the row does not keep and this mutation has not written.
   */
  requests(table: string, rowIds: readonly string[]) {
    const merge = this.installation.mergeFields.get(table);
    if (merge === undefined || merge.size === 0) return [];
    const searched = this.installation.searched.get(table);
    const fields = [...merge.keys()];
    return rowIds.map((rowId) => {
      const written = this.#previews.get(memberKey(table, rowId));
      const render = fields.filter(
        (field) => searched?.has(field) !== true && written?.has(field) !== true,
      );
      const shapes = Object.fromEntries(
        render.flatMap((field): [string, unknown][] => {
          const definition = merge.get(field);
          if (definition?.kind === "doc" && rich(definition.shape))
            return [[field, definition.shape]];
          if (definition?.kind === "text" && definition.marks === true)
            return [[field, { kind: "text", marks: true }]];
          return [];
        }),
      );
      return {
        table,
        rowId,
        fields,
        render,
        ...(Object.keys(shapes).length === 0 ? {} : { shapes }),
      };
    });
  }

  /** What the component answered for rows read before the handler ran, as {@link requests} asked. */
  held(reads: readonly (Read & { table: string; rowId: string })[]): void {
    for (const read of reads) this.#held.set(memberKey(read.table, read.rowId), read);
  }

  /**
   * What the component holds of `rows`: each row's sync state, and the rendered value of each
   * collaborative field the row does not keep, read in batches of what one call reads.
   */
  async #component(table: string, rows: readonly GenericDocument[]): Promise<Map<string, Read>> {
    const read = new Map<string, Read>();
    const unread: string[] = [];
    for (const row of rows) {
      const key = memberKey(table, String(row._id));
      const held = this.#held.get(key);
      if (held === undefined) unread.push(String(row._id));
      else read.set(key, held);
    }
    const requests = this.requests(table, unread);
    if (requests.length === 0) return read;
    const width = Math.max(1, requests[0]?.fields.length ?? 1);
    const size = Math.max(
      1,
      Math.min(MAX_MATERIALIZE_ROWS, Math.floor(MAX_MATERIALIZE_FIELDS / width)),
    );
    for (let start = 0; start < requests.length; start += size) {
      const answers = await this.reader.runQuery(this.installation.component.protocol.mirror, {
        rows: requests.slice(start, start + size),
      });
      for (const answer of answers) read.set(memberKey(table, answer.rowId), answer);
    }
    return read;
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
      // A dotted field is removed from inside an object the handler may have returned.
      const fields = narrower ? structuredClone(record(row.fields) ?? {}) : record(row.fields);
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
   * Each row this mutation wrote, with the key elements its table's indexes read of it now, for
   * the fan. A row only a merge group reached keeps its keys, so it names none and dirties the
   * pages that hold it by id: their re-run carries its new manifest. A row inserted and deleted
   * here was never visible and is left out.
   */
  async changed(): Promise<ChangedRow[]> {
    const rows: ChangedRow[] = [];
    for (const touched of this.touched.values()) {
      const current = await this.known(touched.table, touched.id);
      if (current === null && touched.inserted) continue;
      rows.push(
        touched.plain
          ? changedRow(this.installation, touched.table, touched.id, current)
          : { table: touched.table, id: touched.id, keys: [] },
      );
    }
    return rows;
  }

  mergeOnlyRows(): Set<string> {
    const keys = new Set<string>();
    for (const touched of this.touched.values()) {
      if (!touched.plain) keys.add(memberKey(touched.table, touched.id));
    }
    return keys;
  }

  initializers(): Array<Address & { field: string; value: unknown }> {
    return [...this.initialMerge].flatMap(([key, fields]) => {
      const [table = "", rowId = ""] = key.split("\u0000");
      return [...fields].map(([field, value]) => ({ table, rowId, field, value }));
    });
  }

  /**
   * A field this mutation edits: every later read of its row sees `value`, the field with the
   * edits made so far, as Convex reads a mutation's own writes.
   */
  preview(table: string, rowId: string, field: string, value: () => Promise<Value>): void {
    const key = memberKey(table, rowId);
    const edited = this.#previews.get(key) ?? new Map<string, () => Promise<Value>>();
    edited.set(field, value);
    this.#previews.set(key, edited);
  }

  writeMerge(effect: Address): void {
    this.track(effect.table, effect.rowId, false);
  }

  /** Rows of collaborative tables this mutation deleted, whose fields the component still holds. */
  async deletedMergeRows(): Promise<Address[]> {
    const rows: Address[] = [];
    for (const touched of this.touched.values()) {
      if (touched.inserted || !this.installation.mergeFields.has(touched.table)) continue;
      if ((await this.known(touched.table, touched.id)) === null) {
        rows.push({ table: touched.table, rowId: touched.id });
      }
    }
    return rows;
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
      const written: Value = value[field] ?? null;
      if (this.inserted(table, id)) {
        const initial = this.initialMerge.get(key) ?? new Map<string, unknown>();
        initial.set(field, written);
        this.initialMerge.set(key, initial);
        continue;
      }
      this.#merged.set(`${key}\u0000${field}`, { table, id, field, value: written });
      this.preview(table, id, field, () => Promise.resolve(written));
    }
  }

  /**
   * The collaborative fields the insert of `id` seeded with their kind's empty value: no group
   * reaches them, and the row keeps that value as a Convex field keeps what its insert wrote.
   */
  empties(table: string, id: string): ReadonlyMap<string, Value> {
    return this.#empties.get(memberKey(table, id)) ?? new Map();
  }

  /** Each collaborative field this mutation wrote, with the last value it wrote there. */
  merged(): readonly { table: string; id: string; field: string; value: Value }[] {
    return [...this.#merged.values()];
  }

  private plainValue<T extends PatchValue<GenericDocument>>(table: string, value: T): T {
    const fields = this.installation.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of fields.keys()) assignFieldPath(plain, field, DELETE_FIELD);
    return plain;
  }

  private recordInitialMerge(table: string, id: string, value: GenericDocument): void {
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    const initial = new Map<string, unknown>();
    const empties = new Map<string, Value>();
    for (const [field, merge] of declared) {
      const { kind } = merge;
      const initialValue = fieldValue(value, field);
      if (initialValue === undefined) continue;
      const empty = emptyMergeValue(kind, merge.kind === "text" && merge.marks === true);
      if (RuntimeValue.equal(initialValue, empty)) empties.set(field, empty);
      else initial.set(field, initialValue);
    }
    if (initial.size > 0) this.initialMerge.set(memberKey(table, id), initial);
    this.#empties.set(memberKey(table, id), empties);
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
  let current: Record<string, unknown> = value;
  for (const part of parts) {
    const child = Object.hasOwn(current, part) ? record(current[part]) : undefined;
    if (written === DELETE_FIELD) {
      if (child === undefined) return;
      current = child;
    } else {
      const next = { ...child };
      own(current, part, next);
      current = next;
    }
  }
  if (written === DELETE_FIELD) delete current[last];
  else own(current, last, written);
}
