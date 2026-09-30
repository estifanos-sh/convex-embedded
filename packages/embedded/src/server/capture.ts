import { ConvexError } from "convex/values";
import { hostedError } from "../lib/error";
import type { GenericId, Value } from "convex/values";
import type {
  GenericDataModel,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  GenericDocument,
  GenericQueryCtx,
} from "convex/server";

import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "../component/bounds";
import type { ChangedRow } from "../component/fan";
import { canonicalJson, hashDocument, hashValue } from "../lib/hash";
import { record } from "../lib/record";
import { assertReplicatedTable, projectWireDoc } from "../schema/define";
import { disclosedFields, guardDisclosure, hidesMergeFields } from "../schema/disclosure";
import { emptyMergeValue, fieldValue, fillMergeValues } from "../schema/field";
import { docField } from "../schema/document";
import { ProjectedQuery } from "./hosted";
import { fits } from "../merge/limits";
import { inadmissible } from "../merge/inadmissible";
import { IndexKey } from "./key";
import { Reads } from "./reads";
import type { Embedded } from "./define";
import type { Boundary, Measured, QueryMergeDisclosure, QueryRow, Start } from "./query";
import type { RevisionExpectation } from "./revision";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
// Convex does not export its `PatchValue`; this is its definition.
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };
type Address = { table: string; rowId: string };

const MAX_CAPTURED_ROWS = 1_024;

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
    { table: string; id: string; inserted: boolean; before: GenericDocument | null; plain: boolean }
  >();
  private readonly insertOrder: Array<{ table: string; id: string }> = [];
  private readonly initialMerge = new Map<string, Map<string, unknown>>();
  private readonly overlays = new Map<string, GenericDocument>();
  /** Each field this mutation edited, by row: its value with the edits made so far. */
  readonly #previews = new Map<string, Map<string, () => Promise<Value>>>();
  private readonly restoreGrants = new Map<string, RevisionExpectation>();
  private readonly captured = new Map<string, QueryRow>();
  /**
   * Rows read in this transaction, by table and id. One replay reads the same row for its
   * witness, its handler, its merge write, and its change set; each read is a database round
   * trip, so a row is read once and dropped when this capture writes it.
   */
  private readonly rows = new Map<string, GenericDocument | null>();
  private hostedOnly = false;
  /** What a captured query's reads depend on, for the pages that hold it. */
  readonly reads: Reads | undefined;
  /** The boundary the run's first paginated read without a cursor starts past, until it does. */
  seek: Boundary | undefined;
  /** The hosted cursor that boundary resolved to. */
  start: Start | undefined;
  /** The boundary a page's end is pinned past, whose rows the run's paginated read counts. */
  measure: Boundary | undefined;
  /** What the paginated read counted up to that boundary. */
  measured: Measured | undefined;
  /** Whether rows read here only count: their collaborative fields read as empty, unread. */
  bare = false;
  /** Whether a bare read left some row's collaborative fields unread. */
  skipped = false;

  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery">,
    private readonly installation: Embedded,
    private readonly disclosure: QueryMergeDisclosure | undefined,
    private readonly writes?: HostedWriter,
    recording = false,
  ) {
    this.real = ctx.db;
    this.tables = [...installation.tableNames, ...installation.placements.remoteTables];
    this.reads = recording && writes === undefined ? new Reads(installation.indexes) : undefined;
  }

  get placements(): Embedded["placements"] {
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

  async insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    assertReplicatedTable(this.installation.tableNames, table);
    this.assertReplicatedWrite(table, value);
    this.assertHostedMergeInsert(table, value);
    const plain = this.plainValue(table, value);
    bounded(plain);
    const id = await this.writer().insert(table, plain);
    const capabilities = this.pagedCapabilities(table, id);
    if (Object.keys(capabilities).length > 0) await this.writer().patch(table, id, capabilities);
    this.recordInitialMerge(table, id, value);
    const key = memberKey(table, id);
    if (!this.touched.has(key)) {
      this.touched.set(key, { table, id, inserted: true, before: null, plain: true });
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
    this.assertPlain(table, value);
    this.assertReplicatedWrite(table, value);
    await this.track(table, id, true);
    const plain = this.plainValue(table, value);
    const current = await this.row(table, id);
    bounded({ ...current, ...plain });
    await this.writer().patch(table, id, plain);
    this.rows.delete(memberKey(table, id));
  }

  async replace(
    tableOrId: string,
    idOrValue: GenericId<string> | GenericDocument,
    maybeValue?: GenericDocument,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    const restore = this.revisionRestores("replace", table, id, value);
    if (!restore) {
      this.assertPlain(table, value);
      this.assertReplicatedWrite(table, value);
    }
    await this.track(table, id, true);
    const replaced = restore
      ? value
      : this.withPreservedRemoteMerge(table, value, await this.row(table, id));
    const next = this.withPagedCapabilities(table, id, this.plainValue(table, replaced));
    bounded(next);
    await this.writer().replace(table, id, next);
    this.rows.delete(memberKey(table, id));
    if (restore) this.restoreGrants.delete(memberKey(table, id));
  }

  async delete(tableOrId: string, maybeId?: GenericId<string>): Promise<void> {
    const [table, id] = maybeId === undefined ? this.located(tableOrId) : [tableOrId, maybeId];
    const restore = this.revisionRestores("delete", table, id, undefined);
    await this.track(table, id, true);
    await this.writer().delete(table, id);
    this.rows.delete(memberKey(table, id));
    if (restore) this.restoreGrants.delete(memberKey(table, id));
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
   * A batch of hosted rows projected to the replicated shape, their disclosed collaborative
   * fields materialized in one component read, and each recorded as a row the query read.
   */
  async projectRows(table: string, values: GenericDocument[]): Promise<GenericDocument[]> {
    const rows = values.map((value) => projectWireDoc(this.installation.placements, table, value));
    const declared = [...(this.installation.mergeFields.get(table)?.keys() ?? [])];
    const fields = disclosedFields(this.disclosure, table, declared);
    const paged = new Set(
      [...(this.installation.mergeFields.get(table) ?? [])].flatMap(([field, merge]) =>
        merge.kind === "doc" && merge.paged === true ? [field] : [],
      ),
    );
    const hydratedFields = fields.filter((field) => !paged.has(field));
    const required = new Map(
      [...(this.installation.mergeFields.get(table) ?? [])].flatMap(([field, merge]) =>
        merge.optional !== true && hydratedFields.includes(field) ? [[field, merge.kind]] : [],
      ),
    );
    const missing = rows.flatMap((row) =>
      typeof row._id === "string" && !this.overlays.has(memberKey(table, row._id))
        ? [{ table, rowId: row._id, fields: hydratedFields }]
        : [],
    );
    // The component materializes a bounded number of rows and fields per read; a wider page is
    // read in as many bounded batches as it takes.
    const batch = Math.max(
      1,
      Math.min(
        MAX_MATERIALIZE_ROWS,
        Math.floor(MAX_MATERIALIZE_FIELDS / Math.max(1, hydratedFields.length)),
      ),
    );
    if (this.bare && hydratedFields.length > 0 && missing.length > 0) this.skipped = true;
    if (this.bare) {
      for (const { rowId } of missing) {
        this.overlays.set(memberKey(table, rowId), fillMergeValues(required, {}));
      }
    }
    for (
      let start = 0;
      !this.bare && hydratedFields.length > 0 && start < missing.length;
      start += batch
    ) {
      const rows = missing.slice(start, start + batch);
      const hydrated = await this.ctx.runQuery(this.installation.component.protocol.materialize, {
        rows,
      });
      const byId = new Map(hydrated.map((overlay) => [overlay.rowId, overlay.values]));
      for (const { rowId } of rows) {
        this.overlays.set(
          memberKey(table, rowId),
          fillMergeValues(required, byId.get(rowId) ?? {}),
        );
      }
    }
    const previewed = new Map<string, Record<string, Value>>();
    for (const row of rows) {
      if (typeof row._id !== "string") continue;
      const key = memberKey(table, row._id);
      const edited = this.#previews.get(key);
      if (edited === undefined) continue;
      const values: Record<string, Value> = {};
      for (const [field, value] of edited)
        if (hydratedFields.includes(field)) values[field] = await value();
      previewed.set(key, values);
    }
    return rows.map((row) => {
      if (typeof row._id !== "string" || typeof row._creationTime !== "number") return row;
      const key = memberKey(table, row._id);
      const materialized = { ...row, ...this.overlays.get(key), ...previewed.get(key) };
      for (const field of paged) {
        assignFieldPath(materialized, field, docField(table, row._id, field));
      }
      for (const [field, value] of this.initialMerge.get(key) ?? []) {
        assignFieldPath(materialized, field, value);
      }
      const visible = guardDisclosure(table, materialized, declared, fields);
      this.reads?.row(table, row._id);
      if (this.writes === undefined) {
        this.captured.set(key, {
          table,
          rowId: row._id,
          fields: visible,
          // Paged addresses remain outside pull scope until a field query names them in
          // openedFields.
          mergeFields: declared,
          mergeKinds: declared.map((field) => {
            const definition = this.installation.mergeFields.get(table)?.get(field);
            if (definition === undefined)
              throw hostedError("EMBEDDED_INVARIANT", `Unknown merge field ${table}.${field}.`);
            return definition.kind;
          }),
          ...(hidesMergeFields(declared, hydratedFields)
            ? { disclosedFields: hydratedFields }
            : {}),
        });
        this.assertBound();
      }
      return visible;
    });
  }

  /** Rows a nested replicated query read, joined to this capture's. */
  add(rows: QueryRow[]): void {
    for (const row of rows) this.captured.set(memberKey(row.table, row.rowId), row);
    this.assertBound();
  }

  /** Every row this query read, for the subscription that replicates them. */
  read(): QueryRow[] {
    return [...this.captured.values()];
  }

  inserts(): Array<{ ordinal: number; table: string; id: string }> {
    return this.insertOrder.map((insert, ordinal) => ({ ordinal, ...insert }));
  }

  inserted(table: string, id: string): boolean {
    return this.insertOrder.some((insert) => insert.table === table && insert.id === id);
  }

  rejectHostedMerge(): void {
    this.hostedOnly = true;
  }

  revisionRestore(expectation: RevisionExpectation): void {
    this.restoreGrants.set(memberKey(expectation.table, expectation.rowId), expectation);
  }

  /** A nested mutation may have moved a collaborative field; its materialized value is re-read. */
  clearMaterialized(): void {
    this.overlays.clear();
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

  async writeMerge(effect: Address): Promise<void> {
    await this.track(effect.table, effect.rowId, false);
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

  private assertBound(): void {
    if (this.captured.size > MAX_CAPTURED_ROWS) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded query read more than ${MAX_CAPTURED_ROWS} documents.`,
      );
    }
  }

  private assertHostedMergeInsert(table: string, value: GenericDocument): void {
    if (!this.hostedOnly) return;
    for (const field of this.installation.mergeFields.get(table)?.keys() ?? []) {
      if (fieldValue(value, field) === undefined) continue;
      throw new ConvexError({
        code: "EMBEDDED_UNSUPPORTED",
        message: `A hosted insert cannot create the collaborative field ${table}.${field}: its initial causal state is authored by an Embedded client. Insert this row through a replicated mutation called from an Embedded client.`,
      });
    }
  }

  private revisionRestores(
    kind: "replace" | "delete",
    table: string,
    id: string,
    value: unknown,
  ): boolean {
    const grant = this.restoreGrants.get(memberKey(table, id));
    if (!grant) return false;
    if (kind === "delete") return grant.deleted;
    return !grant.deleted && canonicalJson(value) === canonicalJson(grant.value);
  }

  private assertPlain(table: string, value: PatchValue<GenericDocument>): void {
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    for (const field of Object.keys(value)) {
      if (declared.has(field)) {
        throw new ConvexError({
          code: "EMBEDDED_MERGE_WRITE",
          message: `Use ctx.db.${declared.get(field)?.kind} intent methods for ${table}.${field}.`,
        });
      }
    }
  }

  private plainValue<T extends PatchValue<GenericDocument>>(table: string, value: T): T {
    const fields = this.installation.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of fields.keys()) assignFieldPath(plain, field, DELETE_FIELD);
    return plain;
  }

  private pagedCapabilities(table: string, id: string): GenericDocument {
    const value: GenericDocument = {};
    for (const [field, merge] of this.installation.mergeFields.get(table) ?? []) {
      if (merge.kind === "doc" && merge.paged === true) {
        assignFieldPath(value, field, docField(table, id, field));
      }
    }
    return value;
  }

  private withPagedCapabilities<T extends GenericDocument>(table: string, id: string, value: T): T {
    const next = { ...value };
    for (const [field, merge] of this.installation.mergeFields.get(table) ?? []) {
      if (merge.kind === "doc" && merge.paged === true) {
        assignFieldPath(next, field, docField(table, id, field));
      }
    }
    return next;
  }

  private withPreservedRemoteMerge(
    table: string,
    value: GenericDocument,
    current: GenericDocument | null,
  ): GenericDocument {
    const preserved = Object.fromEntries(
      this.installation.placements.fields[table]?.remote.flatMap((field) =>
        current && Object.hasOwn(current, field) ? [[field, current[field]]] : [],
      ) ?? [],
    );
    return { ...value, ...preserved };
  }

  private recordInitialMerge(table: string, id: string, value: GenericDocument): void {
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    const initial = new Map<string, unknown>();
    for (const [field, merge] of declared) {
      if (merge.kind === "doc" && merge.paged === true) continue;
      const { kind } = merge;
      const initialValue = fieldValue(value, field);
      if (
        initialValue !== undefined &&
        canonicalJson(initialValue) !== canonicalJson(emptyMergeValue(kind))
      ) {
        initial.set(field, initialValue);
      }
    }
    if (initial.size > 0) this.initialMerge.set(memberKey(table, id), initial);
  }

  private assertReplicatedWrite(table: string, value: PatchValue<GenericDocument>): void {
    const fields = this.installation.placements.fields[table];
    const forbidden = new Set([...(fields?.remote ?? []), ...(fields?.local ?? [])]);
    const field = Object.keys(value).find((name) => forbidden.has(name));
    if (field !== undefined) {
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `Replicated functions cannot write non-replicated field ${table}.${field}.`,
      );
    }
  }

  private async track(table: string, id: string, plain: boolean): Promise<void> {
    const key = memberKey(table, id);
    const existing = this.touched.get(key);
    if (existing) {
      if (plain) existing.plain = true;
      return;
    }
    const before = await this.known(table, id);
    this.touched.set(key, { table, id, inserted: false, before, plain });
  }
}

/**
 * A row as the fan takes it: the key element each of its table's indexes reads of the row now,
 * or none once it is deleted.
 */
export function changedRow(
  { indexes }: Embedded,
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
  { placements, mergeFields }: Embedded,
  table: string,
  rowId: string,
  row: GenericDocument | null,
) {
  if (row === null) return { op: "del" as const, table, rowId, plainHash: await hashValue(null) };
  const fields = projectWireDoc(placements, table, row);
  const plainHash = await hashDocument(fields, mergeFields.get(table)?.keys());
  return { op: "put" as const, table, rowId, fields, plainHash };
}

const DELETE_FIELD = Symbol("delete field");

/**
 * Refuses a row past a Convex document's bounds as `limitExceeded`, measured by `fits` as the
 * device measures it, before the deployment's own commit would fail it untyped.
 */
function bounded(row: Record<string, unknown>): void {
  const { _id, _creationTime, ...fields } = row;
  const stored = Object.fromEntries(
    Object.entries(fields).filter(([, value]) => value !== undefined && value !== DELETE_FIELD),
  );
  if (!fits(stored)) throw inadmissible("limitExceeded");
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
