import { EmbeddedError, hostedError, hostedFailure, inadmissible } from "../lib/error";
import { type GenericId, type Value as ConvexValue } from "convex/values";
import type {
  GenericDataModel,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  GenericDocument,
  GenericMutationCtx,
  GenericQueryCtx,
  PaginationResult,
} from "convex/server";

import { hashDocument, hashValue, omitFields } from "../lib/hash";
import { Domain } from "../lib/domain";
import { record } from "../lib/record";
import { assertReplicatedTable, type EmbeddedSchemaPlacements } from "../schema/define";
import type { Disclosure } from "../schema/disclosure";
import { fieldValue } from "../schema/field";
import { ProjectedQuery } from "./hosted";
import { type Reader, type SearchFilterOf, Versioned } from "./versioned";
import { DocumentSize } from "../lib/size";
import { TableNumber } from "../lib/table";
import { Numbers } from "./numbers";
import type { Held, Row, Source } from "./heads";
import { Lineages } from "./lineage";
import { Asked } from "./asked";
import { Shared } from "./shared";
import { Reads } from "./reads";
import type { Installation } from "./installation";
import type { Boundary, Measured, QueryRow, Start } from "./query";
import { Ledger } from "./ledger";
import { Meter } from "../component/meter";
import { LIMITS } from "../lib/limits";
import { Value } from "../client/value";
import type { Versioned as VersionedRule } from "../../../../docs/spec/search/hosted.yaml";
import type { Filter } from "../../../../docs/spec/search/versions.yaml";
import type { Again } from "../../../../docs/spec/fields/disclosure.yaml";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
// Convex does not export its `PatchValue`; this is its definition.
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

export function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

/**
 * The `ctx.db` a replicated function sees, and the record of what it did through it: every read
 * projected to the replicated shape with its collaborative fields materialized, the rows a query
 * read for its subscription, and the rows a mutation wrote for its settlement.
 */
export class Capture implements HostedWriter, Reader {
  private readonly real: HostedReader;
  private readonly tables: readonly string[];
  /** What a mutation wrote through this capture. */
  readonly ledger = new Ledger();
  private readonly overlays = new Map<string, GenericDocument>();
  /**
   * The search filters of each row a write changed plain fields of, as the transaction first found
   * them ({@link Filter}), by row.
   */
  readonly #filters = new Map<string, { table: string; rowId: string; found: string }>();
  /** Each row's lineage and collaborative fields as its source answered them, by row. */
  readonly #syncs = new Map<string, Row>();
  /** The rows this query's own handler read, as the deployment materialized them. */
  private readonly captured = new Map<string, QueryRow>();
  /** The rows nested queries read, each disclosed by its own handler. */
  private readonly nested = new Map<string, QueryRow>();
  /** Every row `captured` and `nested` hold, in the order the query first read it. */
  readonly #members: string[] = [];
  /**
   * Rows read in this transaction, by table and id, and what the query's passes asked ({@link
   * Again}). One replay reads the same row for its witness, its handler, its merge write, and its
   * change set; each read is a database round trip and counts against the transaction's reads, so
   * a row is read once and kept as this capture's patch, replace or delete leaves it; an insert's
   * row, whose `_creationTime` only Convex knows, is read again.
   */
  asked: Asked;
  readonly #asks = new Map<string, number>();
  #system: HostedReader["system"] | undefined;
  /** What a captured query's reads depend on, for the pages that hold it. */
  readonly reads: Reads | undefined;
  /**
   * The documents and bytes the run's paginated read yielded, which count toward Convex's limits
   * alone, never a page's own (`PAGE_LIMITS`), as on the device (`Meter::paged`).
   */
  paged = { documentsRead: 0, bytesRead: 0 };
  /** The boundary the run's first paginated read without a cursor starts past, until it does. */
  seek: Boundary | undefined;
  /** The hosted cursor that boundary resolved to. */
  start: Start | undefined;
  /** The boundary a page's end is pinned past, whose rows the run's paginated read counts. */
  measure: Boundary | undefined;
  /** What the paginated read counted up to that boundary. */
  measured: Measured | undefined;
  /**
   * Whether the run spent its call's one Convex `paginate` (a search, which no index range seeks):
   * the call runs no other page after it.
   */
  journaled = false;
  /** Whether the run read a page, itself or through a query it called. */
  #paged = false;
  /** What the run's transaction has spent and may still spend. */
  readonly meter: Meter;
  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">,
    private readonly installation: Installation,
    /** What a query's handler reads; a mutation builds every field of each row it reads. */
    private readonly disclosure: Disclosure | undefined,
    /** Where its reads of collaborative fields come from. */
    private readonly source: Source,
    private readonly writes?: HostedWriter,
    /** Whether a query's run records its paginated read: a page's run does. */
    paging = false,
    /** A mutation's stale reads, which its searches of versions read through. */
    readonly stale?: GenericMutationCtx<GenericDataModel>["runQuery"],
  ) {
    this.real = ctx.db;
    this.meter = new Meter(ctx);
    this.asked = new Asked(new Lineages(ctx, installation));
    this.tables = [...installation.tableNames, ...installation.placements.remoteTables];
    this.reads = paging && writes === undefined ? new Reads(installation.indexes) : undefined;
  }

  /** The ids inside collaborative values: hosted as the handler sees them, lineage in groups. */
  get lineages(): Lineages {
    return this.asked.lineages;
  }

  get placements(): Installation["placements"] {
    return this.installation.placements;
  }

  get system(): HostedReader["system"] {
    this.#system ??= Shared.system(this, this.real.system);
    return this.#system;
  }

  get vars(): HostedWriter["vars"] {
    return this.writer().vars;
  }

  /** Whether the hosted id `id` names a row of `table`, as Convex's `normalizeId` judges. */
  holds(table: string, id: string): boolean {
    return this.real.normalizeId(table, id) !== null;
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
    return this.project(table, await this.row(table, id));
  }

  /**
   * The search `index` of `table` asks with `filter`, when the index names a collaborative text:
   * read through the text's versions ({@link VersionedRule}).
   */
  versioned(table: string, index: string, filter: SearchFilterOf): Versioned | undefined {
    const field = this.installation.versioned.get(table)?.get(index);
    if (field === undefined) return undefined;
    return new Versioned(this.ctx, this.installation, this, table, index, field, filter);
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
    this.ledger.insert(table, id);
    this.recordInitialMerge(table, id, value);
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
      // A write of collaborative fields alone is the group its field authors: the row's
      // plain state is untouched.
      if ((await this.row(table, id)) === null)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Update on nonexistent document ID ${id}`);
      this.ledger.track(table, id, false);
      return;
    }
    this.ledger.track(table, id, true);
    const plain = this.plainValue(table, value);
    const current = await this.row(table, id);
    this.#found(table, id, current);
    const patched: GenericDocument = { ...current };
    for (const [field, held] of Object.entries(plain))
      if (held === undefined) delete patched[field];
      else patched[field] = held;
    bounded(patched, id.length);
    await this.writer().patch(table, id, plain);
    this.#wrote(table, id, current === null ? undefined : patched);
  }

  /**
   * Keeps the row a write left, as Convex now holds it, so no later read of this transaction (the
   * settlement's) reads it again; a row whose stored form is unknown is read again.
   */
  #wrote(table: string, id: string, row: GenericDocument | null | undefined): void {
    if (row === undefined) this.asked.rows.delete(memberKey(table, id));
    else this.asked.rows.set(memberKey(table, id), row);
  }

  async replace(
    tableOrId: string,
    idOrValue: GenericId<string> | GenericDocument,
    maybeValue?: GenericDocument,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    this.collaborative(table, id, value, true);
    this.ledger.track(table, id, true);
    const next: GenericDocument = this.plainValue(table, value);
    const current = await this.row(table, id);
    this.#found(table, id, current);
    bounded(next, id.length);
    await this.writer().replace(table, id, next);
    this.#wrote(
      table,
      id,
      current === null
        ? undefined
        : { ...next, _id: current._id, _creationTime: current._creationTime },
    );
  }

  async delete(tableOrId: string, maybeId?: GenericId<string>): Promise<void> {
    const [table, id] = maybeId === undefined ? this.located(tableOrId) : [tableOrId, maybeId];
    this.ledger.track(table, id, true);
    await this.writer().delete(table, id);
    this.#wrote(table, id, null);
  }

  /** The page `read` answers, or the one an earlier run of the query read for the same ask. */
  async paginated(
    key: string,
    read: () => Promise<PaginationResult<GenericDocument>>,
  ): Promise<PaginationResult<GenericDocument>> {
    if (this.writes !== undefined) return await read();
    this.page();
    return await this.asked.page(this.#nth(key), read);
  }

  async documents(key: string, read: () => Promise<GenericDocument[]>): Promise<GenericDocument[]> {
    if (this.writes !== undefined) return await read();
    return await this.asked.documents(this.#nth(key), read);
  }

  stream(key: string, open: () => AsyncIterator<GenericDocument>): AsyncGenerator<GenericDocument> {
    if (this.writes !== undefined) return Capture.#walk(open());
    return this.asked.stream(this.#nth(key), open, () => this.#live());
  }

  async call(key: string, read: () => Promise<unknown>): Promise<unknown> {
    if (this.writes !== undefined) return await read();
    return await this.asked.call(this.#nth(key), read);
  }

  static async *#walk(this: void, source: AsyncIterator<GenericDocument>) {
    try {
      for (let next = await source.next(); next.done !== true; next = await source.next())
        yield next.value;
    } finally {
      await source.return?.();
    }
  }

  #nth(key: string): string {
    this.#live();
    const asked = this.#asks.get(key) ?? 0;
    this.#asks.set(key, asked + 1);
    return `${asked}\u0000${key}`;
  }

  /** {@link Again} */
  #live(): void {
    if (this.disclosure?.rerun === true)
      throw hostedError("EMBEDDED_INVARIANT", "A pass read on after its run was to go again.");
  }

  /**
   * Counts a page this query reads, its own or a nested query's: Convex runs one paginated read in
   * a query, a nested query sharing its caller's (`MultiplePaginatedDatabaseQueries`), and refuses
   * a second with its text, as the device does (`crates/kernel/src/handlers/query.rs`); a
   * mutation may read any number.
   */
  page(): void {
    if (this.#paged)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
      );
    this.#paged = true;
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
    const cached = this.asked.rows.get(key);
    if (cached !== undefined) return cached === null ? null : Value.clone(cached);
    this.#live();
    const current = await this.real.get(table, id);
    this.asked.rows.set(key, current);
    return current === null ? null : Value.clone(current);
  }

  async project(table: string, row: GenericDocument | null): Promise<GenericDocument | null> {
    if (row === null) return null;
    return (await this.projectRows(table, [row]))[0] ?? null;
  }

  /**
   * A batch of hosted rows projected to the replicated shape, the collaborative fields its
   * disclosure builds read from the source in one call, and each recorded as a row the query read;
   * `partial`, only the prefix of them the source rendered before the transaction could take no
   * more.
   */
  async projectRows(
    table: string,
    values: GenericDocument[],
    partial = false,
  ): Promise<GenericDocument[]> {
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
        : await this.source.read(
            table,
            missing,
            this.disclosure?.fields(table) ?? declared,
            partial,
            this.disclosure?.returning(table),
            this.disclosure?.outlined(table),
          );
    const cut = missing.find((rowId) => !read.has(rowId));
    const taken =
      cut === undefined
        ? values
        : values.slice(
            0,
            values.findIndex((value) => value._id === cut),
          );
    const rendered = cut === undefined ? missing : missing.slice(0, missing.indexOf(cut));
    const rows = taken.map((value) => projectWireDoc(this.installation.placements, table, value));
    await this.ledger.load(table, rendered);
    for (const rowId of rendered) {
      const key = memberKey(table, rowId);
      const synced = read.get(rowId);
      if (synced !== undefined) this.#syncs.set(key, synced);
      const held: Record<string, ConvexValue> = {};
      for (const answered of synced?.fields ?? [])
        if (answered.value !== undefined)
          held[answered.field] = await this.#overlay(table, rowId, answered, answered.value);
      this.overlays.set(key, held);
    }
    return rows.map((row) => {
      if (typeof row._id !== "string" || typeof row._creationTime !== "number") return row;
      const key = memberKey(table, row._id);
      const materialized: GenericDocument = { ...row, ...this.overlays.get(key) };
      for (const [field, value] of this.ledger.written(table, row._id))
        assignFieldPath(materialized, field, value);
      if (this.writes === undefined) {
        if (!this.captured.has(key) && !this.nested.has(key)) this.#members.push(key);
        this.captured.set(key, {
          table,
          rowId: row._id,
          fields: materialized,
          mergeFields: declared,
          ...Capture.#sync(this.#syncs.get(key)),
          ...Capture.#opened(this.#syncs.get(key)),
        });
      }
      if (this.disclosure === undefined) return materialized;
      const handed = { ...materialized };
      const held = this.#syncs.get(key)?.fields;
      let holds = watched;
      if (held !== undefined && held.length < declared.length) {
        const fields = new Set(held.map(({ field }) => field));
        holds = watched.filter(({ field }) => fields.has(field));
      }
      this.disclosure.watch(table, [handed], holds);
      return handed;
    });
  }

  /** Each row of `table` this capture read, rendered again with what its disclosure now builds. */
  async fill(table: string): Promise<ReadonlyMap<string, Record<string, unknown>>> {
    const out = new Map<string, Record<string, unknown>>();
    const { disclosure } = this;
    if (disclosure === undefined) return out;
    const rowIds = [...this.captured.values()].flatMap((row) =>
      row.table === table && this.overlays.has(memberKey(table, row.rowId)) ? [row.rowId] : [],
    );
    if (rowIds.length === 0) return out;
    const read = await this.source.read(
      table,
      rowIds,
      disclosure.fields(table),
      true,
      disclosure.returning(table),
      disclosure.outlined(table),
    );
    for (const rowId of rowIds) {
      const key = memberKey(table, rowId);
      const synced = read.get(rowId);
      const captured = this.captured.get(key);
      if (synced === undefined || captured === undefined) continue;
      const { opened: _previous, ...row } = captured;
      this.#syncs.set(key, synced);
      const held: Record<string, ConvexValue> = { ...this.overlays.get(key) };
      for (const answered of synced.fields)
        if (answered.value !== undefined && !Object.hasOwn(held, answered.field))
          held[answered.field] = await this.#overlay(table, rowId, answered, answered.value);
      this.overlays.set(key, held);
      const fields = { ...record(row.fields), ...held };
      this.captured.set(key, {
        ...row,
        fields,
        ...Capture.#sync(synced),
        ...Capture.#opened(synced),
      });
      out.set(rowId, fields);
    }
    return out;
  }

  async #overlay(
    table: string,
    rowId: string,
    { field, lazy, hosted: read }: Held,
    value: ConvexValue,
  ): Promise<ConvexValue> {
    // A copy: the run's handler may change what it read in place, and the `B` it came from
    // is what the run's writes compile against. A hosted value is already the reader's own.
    const hosted =
      read === true ? value : await this.lineages.hosted(table, field, Value.clone(value));
    if (lazy === undefined) return hosted;
    if (this.disclosure === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A run with no disclosure read an outline.");
    return this.disclosure.outline({ table, rowId, field }, hosted, lazy);
  }

  /**
   * A row's sync state as its page carries it: its lineage, and each field's ref, seq and cap, a
   * required field with no head yet at seq 0, with no cap while the deployment holds no secret, an
   * optional one left out, and a field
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

  static #opened(read: Row | undefined) {
    const opened = (read?.fields ?? []).flatMap(({ field, seq, opened }) =>
      opened === undefined || seq === undefined ? [] : [{ field, seq, opened }],
    );
    return opened.length === 0 ? {} : { opened };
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
        ...(this.disclosure?.disclosed(row.table, row.rowId) ?? row.mergeFields),
        ...(other === undefined ? [] : (other.disclosedFields ?? other.mergeFields)),
      ]);
      const narrower = row.mergeFields.some((field) => !disclosed.has(field));
      const outlined = (this.#syncs.get(key)?.fields ?? []).flatMap(({ field, lazy }) =>
        lazy === undefined ? [] : [field],
      );
      const fields =
        narrower || outlined.length > 0 ? { ...record(row.fields) } : record(row.fields);
      for (const field of row.mergeFields) {
        if (fields !== undefined && (!disclosed.has(field) || outlined.includes(field)))
          assignFieldPath(fields, field, DELETE_FIELD);
      }
      const opened = [...(row.opened ?? []), ...(other?.opened ?? [])];
      return [
        {
          ...row,
          fields: other === undefined ? fields : { ...fields, ...record(other.fields) },
          ...(narrower ? { disclosedFields: [...disclosed].sort() } : {}),
          ...(opened.length === 0 ? {} : { opened }),
        },
      ];
    });
  }

  /** A nested mutation may have moved a collaborative field; its row and value are read again. */
  clearMaterialized(): void {
    this.overlays.clear();
    this.asked.rows.clear();
    this.lineages.clear();
  }

  async changes(): Promise<Array<Awaited<ReturnType<typeof wireChange>>>> {
    const changes = [];
    for (const touched of this.ledger.rows()) {
      const current = await this.known(touched.table, touched.id);
      if (current === null && touched.inserted) continue;
      changes.push(await wireChange(this.installation, touched.table, touched.id, current));
    }
    return changes;
  }

  /**
   * Each row of a table with collaborative fields that this mutation deleted and that stood
   * before it, with those fields: the component collects them once nothing needs them.
   */
  /**
   * The rows that stand with search filters other than the transaction found them in: each writes
   * a version of its searched texts ({@link Filter}).
   */
  async filtered(): Promise<{ table: string; rowId: string }[]> {
    const rows = [];
    for (const { table, rowId, found } of this.#filters.values()) {
      const now = await this.known(table, rowId);
      if (now !== null && this.#filtering(table, now) !== found) rows.push({ table, rowId });
    }
    return rows;
  }

  #found(table: string, id: string, row: GenericDocument | null): void {
    const key = memberKey(table, id);
    if (
      row === null ||
      this.#filters.has(key) ||
      (this.installation.filters.get(table)?.size ?? 0) === 0
    )
      return;
    this.#filters.set(key, { table, rowId: id, found: this.#filtering(table, row) });
  }

  #filtering(table: string, row: GenericDocument): string {
    const fields = [...(this.installation.filters.get(table) ?? [])];
    return hashValue(
      Domain.PLAIN,
      Object.fromEntries(fields.flatMap((field) => (field in row ? [[field, row[field]]] : []))),
    );
  }

  async deleted(): Promise<{ table: string; rowId: string }[]> {
    const rows = [];
    for (const touched of this.ledger.rows()) {
      const fields = this.installation.mergeFields.get(touched.table);
      if (!touched.plain || touched.inserted || fields === undefined) continue;
      if ((await this.known(touched.table, touched.id)) === null)
        rows.push({ table: touched.table, rowId: touched.id });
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
      this.ledger.write(table, id, field, value[field] ?? null);
    }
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
    for (const field of declared.keys()) {
      const seeded = fieldValue(value, field);
      if (seeded !== undefined) this.ledger.write(table, id, field, seeded);
    }
  }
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
  let nesting: number;
  try {
    ({ nesting } = Value.measure(stored));
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedFailure(error);
    throw error;
  }
  const oversized = DocumentSize.refusal(DocumentSize.measure(stored, id)) ?? Value.nested(nesting);
  if (oversized !== undefined) throw inadmissible("limitExceeded", oversized);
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

function projectWireDoc<T extends Record<string, unknown>>(
  placements: EmbeddedSchemaPlacements,
  table: string,
  document: T,
): T {
  const merge = placements.merge[table];
  return merge === undefined ? document : omitFields(document, merge);
}
