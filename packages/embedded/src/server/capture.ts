import { ConvexError } from "convex/values";
import type { GenericId } from "convex/values";
import type { GenericDataModel, GenericDatabaseWriter, GenericDocument } from "convex/server";

import { canonicalJson, hashDocument, hashValue } from "../lib/hash";
import { record } from "../lib/record";
import {
  assertReplicatedTable,
  fieldPlacements,
  projectWireDoc,
  type EmbeddedSchemaPlacements,
} from "../schema/define";
import { disclosedFields, guardDisclosure } from "../schema/disclosure";
import { emptyMergeValue, withEmptyMergeValues } from "../schema/field";
import { diffStorageIds, readStorageIds } from "../storage/id";
import {
  ProjectedQuery,
  ProjectedTable,
  locate,
  type HostedReader,
  type Projection,
} from "./hosted";
import type { Installation, MergeFields } from "./installation";
import type { QueryMergeDisclosure } from "./query";
import type { RevisionExpectation } from "./revision";

export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
// Convex does not export its `PatchValue`; this is its definition.
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

export class WriteCapture implements Projection {
  private readonly touched = new Map<
    string,
    {
      table: string;
      id: string;
      inserted: boolean;
      before: Record<string, unknown> | null;
      plain: boolean;
    }
  >();
  private readonly insertOrder: Array<{ table: string; id: string }> = [];
  private readonly initialMerge = new Map<
    string,
    { table: string; rowId: string; fields: Map<string, unknown> }
  >();
  private readonly materialized = new Map<string, GenericDocument>();
  private readonly restoreGrants = new Map<string, RevisionExpectation>();
  /**
   * Rows read in this transaction, by table and id. One replay reads the same row for its
   * witness, its handler, its merge write, and its change set; each read is a database round
   * trip, so a row is read once and dropped when this capture writes it.
   */
  private readonly rows = new Map<string, GenericDocument | null>();
  private hostedOnly = false;
  readonly db: CapturedWriter;

  private readonly tableNames: string[];
  private readonly mergeFields: MergeFields;
  private readonly requiredMergeFields: MergeFields;
  private readonly storageIdPaths: Installation["storageIdPaths"];
  readonly placements: EmbeddedSchemaPlacements;

  constructor(
    private readonly real: HostedWriter,
    { tableNames, mergeFields, requiredMergeFields, storageIdPaths, placements }: Installation,
    private readonly hydrate: (
      rows: Array<{ table: string; rowId: string; fields: string[] }>,
    ) => Promise<Array<{ table: string; rowId: string; values: GenericDocument }>>,
    private readonly disclosure?: QueryMergeDisclosure,
  ) {
    this.tableNames = tableNames;
    this.mergeFields = mergeFields;
    this.requiredMergeFields = requiredMergeFields;
    this.storageIdPaths = storageIdPaths;
    this.placements = placements;
    this.db = new CapturedWriter(this, real);
  }

  inserts(): Array<{ ordinal: number; table: string; id: string }> {
    return this.insertOrder.map((insert, ordinal) => ({ ordinal, ...insert }));
  }

  inserted(table: string, id: string): boolean {
    return this.insertOrder.some((insert) => insert.table === table && insert.id === id);
  }

  withInitialMerge<T extends Record<string, unknown>>(table: string, id: string, row: T): T {
    const initial = this.initialMerge.get(`${table}\u0000${id}`);
    if (!initial) return row;
    const merged: T = { ...row };
    for (const [field, value] of initial.fields) assignFieldPath(merged, field, value);
    return merged;
  }

  rejectHostedMerge(): void {
    this.hostedOnly = true;
  }

  private assertHostedMergeInsert(table: string, value: unknown): void {
    if (!this.hostedOnly) return;
    if (value === null || typeof value !== "object" || Array.isArray(value)) return;
    const declared = this.mergeFields.get(table);
    if (!declared) return;
    for (const field of declared.keys()) {
      if (readField(value, field) === undefined) continue;
      throw new ConvexError({
        code: "EMBEDDED_UNSUPPORTED",
        message: `A hosted insert cannot create the collaborative field ${table}.${field}: its initial causal state is authored by an Embedded client. Insert this row through a replicated mutation called from an Embedded client.`,
      });
    }
  }

  revisionRestore(expectation: RevisionExpectation): void {
    this.restoreGrants.set(`${expectation.table}\u0000${expectation.rowId}`, expectation);
  }

  clearMaterialized(): void {
    this.materialized.clear();
  }

  async changes() {
    const changes: Array<
      | { op: "put"; table: string; rowId: string; fields: unknown; contentHash: string }
      | { op: "del"; table: string; rowId: string; contentHash: string }
    > = [];
    for (const touched of this.touched.values()) {
      const current = await this.known(touched.table, touched.id);
      if (current === null) {
        if (touched.inserted) continue;
        changes.push({
          op: "del",
          table: touched.table,
          rowId: touched.id,
          contentHash: await hashValue(null),
        });
      } else {
        const wire = projectWireDoc(this.placements, touched.table, current);
        changes.push({
          op: "put",
          table: touched.table,
          rowId: touched.id,
          fields: wire,
          contentHash: await hashDocument(wire, this.mergeFields.get(touched.table)?.keys()),
        });
      }
    }
    return changes;
  }

  mergeOnlyRows(): Set<string> {
    const keys = new Set<string>();
    for (const touched of this.touched.values()) {
      if (!touched.plain) keys.add(`${touched.table}\u0000${touched.id}`);
    }
    return keys;
  }

  initializers(): Array<{ table: string; rowId: string; field: string; value: unknown }> {
    const result: Array<{ table: string; rowId: string; field: string; value: unknown }> = [];
    for (const { table, rowId, fields } of this.initialMerge.values()) {
      for (const [field, value] of fields) result.push({ table, rowId, field, value });
    }
    return result;
  }

  async writeMerge(effect: { table: string; rowId: string }): Promise<void> {
    await this.track(effect.table, effect.rowId, false);
  }

  async files(): Promise<Array<{ storageId: string; delta: number }>> {
    const deltas = new Map<string, number>();
    for (const touched of this.touched.values()) {
      const paths = this.storageIdPaths.get(touched.table);
      if (!paths) continue;
      const after = await this.known(touched.table, touched.id);
      const diff = diffStorageIds(
        readStorageIds(touched.before, paths),
        readStorageIds(after, paths),
      );
      for (const storageId of diff.dereferenced) {
        deltas.set(storageId, (deltas.get(storageId) ?? 0) - 1);
      }
      for (const storageId of diff.newlyReferenced) {
        deltas.set(storageId, (deltas.get(storageId) ?? 0) + 1);
      }
    }
    return Array.from(deltas, ([storageId, delta]) => ({ storageId, delta })).filter(
      (change) => change.delta !== 0,
    );
  }

  async insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    assertReplicatedTable(this.tableNames, table);
    this.assertReplicatedWrite(table, value);
    this.assertHostedMergeInsert(table, value);
    const id = await this.real.insert(table, this.plainValue(table, value));
    this.recordInitialMerge(table, id, value);
    this.trackInserted(table, id);
    this.insertOrder.push({ table, id });
    return id;
  }

  async patch(
    table: string,
    id: GenericId<string>,
    value: PatchValue<GenericDocument>,
  ): Promise<void> {
    this.assertPlain(table, value);
    this.assertReplicatedWrite(table, value);
    await this.track(table, id, true);
    await this.real.patch(table, id, this.plainValue(table, value));
    this.rows.delete(`${table}\u0000${id}`);
  }

  async replace(table: string, id: GenericId<string>, value: GenericDocument): Promise<void> {
    const restore = this.revisionRestores("replace", table, id, value);
    if (!restore) {
      this.assertPlain(table, value);
      this.assertReplicatedWrite(table, value);
    }
    await this.track(table, id, true);
    const replaced = restore
      ? value
      : this.withPreservedRemoteMerge(table, value, await this.row(table, id));
    await this.real.replace(table, id, this.plainValue(table, replaced));
    this.rows.delete(`${table}\u0000${id}`);
    if (restore) this.restoreGrants.delete(`${table}\u0000${id}`);
  }

  async delete(table: string, id: GenericId<string>): Promise<void> {
    const restore = this.revisionRestores("delete", table, id, undefined);
    await this.track(table, id, true);
    await this.real.delete(table, id);
    this.rows.delete(`${table}\u0000${id}`);
    if (restore) this.restoreGrants.delete(`${table}\u0000${id}`);
  }

  async read(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    return this.project(table, await this.row(table, id));
  }

  /** Rows of collaborative tables this mutation deleted, whose fields the component still holds. */
  async deletedMergeRows(): Promise<Array<{ table: string; rowId: string }>> {
    const rows: Array<{ table: string; rowId: string }> = [];
    for (const touched of this.touched.values()) {
      if (touched.inserted || !this.mergeFields.has(touched.table)) continue;
      if ((await this.known(touched.table, touched.id)) === null) {
        rows.push({ table: touched.table, rowId: touched.id });
      }
    }
    return rows;
  }

  /** The row as the deployment holds it, read once per transaction until this capture writes it. */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = `${table}\u0000${id}`;
    const cached = this.rows.get(key);
    if (cached !== undefined) return cached === null ? null : structuredClone(cached);
    const current = await this.real.get(table, id);
    this.rows.set(key, current);
    return current === null ? null : structuredClone(current);
  }

  /** `row` for an id that arrived on the wire and may not name a document. */
  async known(table: string, id: string): Promise<GenericDocument | null> {
    const found = this.real.normalizeId(table, id);
    return found === null ? null : this.row(table, found);
  }

  query(table: string): ProjectedQuery {
    assertReplicatedTable(this.tableNames, table);
    return new ProjectedQuery(this, table, this.real.query(table));
  }

  locate(id: string): { table: string; id: GenericId<string> } {
    const row = locate(this.real, this.tableNames, id);
    if (row === undefined) {
      throw new Error("Unable to resolve the table for an unqualified document ID.");
    }
    return row;
  }

  async projectRows(table: string, rows: GenericDocument[]): Promise<GenericDocument[]> {
    const projected = await Promise.all(rows.map((row) => this.project(table, row)));
    return projected.flatMap((row) => (row === null ? [] : [row]));
  }

  private revisionRestores(
    kind: "replace" | "delete",
    table: string,
    id: string,
    value: unknown,
  ): boolean {
    const grant = this.restoreGrants.get(`${table}\u0000${id}`);
    if (!grant) return false;
    if (kind === "delete") return grant.deleted;
    return !grant.deleted && canonicalJson(value) === canonicalJson(grant.value);
  }

  private assertPlain(table: string, value: PatchValue<GenericDocument>): void {
    const declared = this.mergeFields.get(table);
    if (!declared) return;
    for (const field of Object.keys(value)) {
      if (declared.has(field)) {
        throw new ConvexError({
          code: "EMBEDDED_MERGE_WRITE",
          message: `Use ctx.db.${declared.get(field)} intent methods for ${table}.${field}.`,
        });
      }
    }
  }

  private plainValue<T extends PatchValue<GenericDocument>>(table: string, value: T): T {
    const fields = this.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of fields.keys()) assignFieldPath(plain, field, DELETE_FIELD);
    return plain;
  }

  private withPreservedRemoteMerge(
    table: string,
    value: GenericDocument,
    current: GenericDocument | null,
  ): GenericDocument {
    const preserved = Object.fromEntries(
      fieldPlacements(this.placements, table).remote.flatMap((field) =>
        current && Object.hasOwn(current, field) ? [[field, current[field]]] : [],
      ),
    );
    return { ...value, ...preserved };
  }

  private recordInitialMerge(table: string, id: string, value: GenericDocument): void {
    const declared = this.mergeFields.get(table);
    if (!declared) return;
    const initial = new Map<string, unknown>();
    for (const [field, kind] of declared) {
      const initialValue = readField(value, field);
      if (
        initialValue !== undefined &&
        canonicalJson(initialValue) !== canonicalJson(emptyMergeValue(kind))
      ) {
        initial.set(field, initialValue);
      }
    }
    if (initial.size > 0) {
      this.initialMerge.set(`${table}\u0000${id}`, { table, rowId: id, fields: initial });
    }
  }

  private assertReplicatedWrite(table: string, value: PatchValue<GenericDocument>): void {
    const forbidden = new Set([
      ...fieldPlacements(this.placements, table).remote,
      ...fieldPlacements(this.placements, table).local,
    ]);
    const field = Object.keys(value).find((name) => forbidden.has(name));
    if (field !== undefined) {
      throw new Error(`Replicated functions cannot write non-replicated field ${table}.${field}.`);
    }
  }

  async project(table: string, value: GenericDocument | null): Promise<GenericDocument | null> {
    if (value === null) return null;
    const projected = projectWireDoc(this.placements, table, value);
    const fields = this.mergeFields.get(table);
    if (!fields || fields.size === 0) return projected;
    const id = projected._id;
    if (typeof id !== "string") return projected;
    const declared = [...fields.keys()];
    const disclosed = disclosedFields(this.disclosure, table, declared);
    const overlay = disclosed.length === 0 ? {} : await this.overlay(table, id, disclosed);
    return guardDisclosure(
      table,
      this.withInitialMerge(table, id, { ...projected, ...overlay }),
      declared,
      disclosed,
    );
  }

  private async overlay(table: string, id: string, fields: string[]): Promise<GenericDocument> {
    const key = `${table}\u0000${id}`;
    const memo = this.materialized.get(key);
    if (memo !== undefined) return memo;
    const [hydrated] = await this.hydrate([{ table, rowId: id, fields }]);
    const values = withEmptyMergeValues(
      this.requiredMergeFields.get(table),
      hydrated?.values ?? {},
    );
    this.materialized.set(key, values);
    return values;
  }

  private async track(table: string, id: string, plain: boolean): Promise<void> {
    const key = `${table}\u0000${id}`;
    const existing = this.touched.get(key);
    if (existing) {
      if (plain) existing.plain = true;
      return;
    }
    const before = await this.known(table, id);
    this.touched.set(key, { table, id, inserted: false, before, plain });
  }

  private trackInserted(table: string, id: string): void {
    const key = `${table}\u0000${id}`;
    if (this.touched.has(key)) return;
    this.touched.set(key, { table, id, inserted: true, before: null, plain: true });
  }
}

class CapturedWriter implements HostedWriter {
  constructor(
    private readonly capture: WriteCapture,
    private readonly real: HostedWriter,
  ) {}

  get system(): HostedWriter["system"] {
    return this.real.system;
  }

  get vars(): HostedWriter["vars"] {
    return this.real.vars;
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(tableOrId: string, maybeId?: GenericId<string>): Promise<GenericDocument | null> {
    const [table, id] = this.address(tableOrId, maybeId);
    return this.capture.read(table, id);
  }

  query(table: string): ProjectedQuery {
    return this.capture.query(table);
  }

  table(table: string): CapturedTable {
    return new CapturedTable(this.capture, this.real, table);
  }

  async insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    return await this.capture.insert(table, value);
  }

  async patch(
    tableOrId: string,
    idOrValue: GenericId<string> | PatchValue<GenericDocument>,
    maybeValue?: PatchValue<GenericDocument>,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    await this.capture.patch(table, id, value);
  }

  async replace(
    tableOrId: string,
    idOrValue: GenericId<string> | GenericDocument,
    maybeValue?: GenericDocument,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    await this.capture.replace(table, id, value);
  }

  async delete(tableOrId: string, maybeId?: GenericId<string>): Promise<void> {
    const [table, id] = this.address(tableOrId, maybeId);
    await this.capture.delete(table, id);
  }

  private address(
    tableOrId: string,
    maybeId: GenericId<string> | undefined,
  ): [table: string, id: GenericId<string>] {
    if (maybeId !== undefined) return [tableOrId, maybeId];
    const { table, id } = this.capture.locate(tableOrId);
    return [table, id];
  }

  private write<V extends PatchValue<GenericDocument>>(
    tableOrId: string,
    idOrValue: GenericId<string> | V,
    maybeValue: V | undefined,
  ): [table: string, id: GenericId<string>, value: V] {
    if (typeof idOrValue === "string") {
      if (maybeValue === undefined) throw new Error("A table write needs the document value.");
      return [tableOrId, idOrValue, maybeValue];
    }
    const { table, id } = this.capture.locate(tableOrId);
    return [table, id, idOrValue];
  }
}

class CapturedTable extends ProjectedTable {
  constructor(
    private readonly capture: WriteCapture,
    real: HostedReader,
    table: string,
  ) {
    super(capture, real, table);
  }

  insert(value: GenericDocument): Promise<GenericId<string>> {
    return this.capture.insert(this.table, value);
  }

  patch(id: GenericId<string>, value: PatchValue<GenericDocument>): Promise<void> {
    return this.capture.patch(this.table, id, value);
  }

  replace(id: GenericId<string>, value: GenericDocument): Promise<void> {
    return this.capture.replace(this.table, id, value);
  }

  delete(id: GenericId<string>): Promise<void> {
    return this.capture.delete(this.table, id);
  }
}

export function readField(value: unknown, path: string): unknown {
  let current = value;
  for (const segment of path.split(".")) current = record(current)?.[segment];
  return current;
}

const DELETE_FIELD = Symbol("delete field");

function assignFieldPath(value: Record<string, unknown>, path: string, written: unknown): void {
  const parts = path.split(".");
  const last = parts.pop();
  if (!last) return;
  let current: Record<string, unknown> = value;
  for (const part of parts) {
    const child = record(current[part]);
    if (written === DELETE_FIELD) {
      if (child === undefined) return;
      current = child;
    } else {
      const next = { ...child };
      current[part] = next;
      current = next;
    }
  }
  if (written === DELETE_FIELD) delete current[last];
  else current[last] = written;
}
