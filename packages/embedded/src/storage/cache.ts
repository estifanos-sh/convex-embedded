import { cloneTree, freezeNormalizedTreeWithEstimate } from "../runtime/codec";
import { encodeColKeys } from "./keys";
import { extractColEntries } from "../runtime/doc";
import { isPendingCommitTsColumn } from "./types";
import type {
  Bound,
  ColValue,
  CountSpec,
  DocPage,
  DocWrite,
  KeyPage,
  OneDocWriteCommit,
  ReadSpec,
  StoreSchema,
  StoredDoc,
  TableDef,
  WriteBatch,
} from "./types";

export interface ReadCacheStats {
  bytes: number;
  countEntries: number;
  docTableEpochs: Record<string, number>;
  docEntries: number;
  evictions: number;
  globalEpoch: number;
  hits: Record<ReadCacheKind, number>;
  keyEntries: number;
  misses: Record<ReadCacheKind, number>;
  pageEntries: number;
  pagesRetained: number;
  queryTableEpochs: Record<string, number>;
  unshareableReturns: number;
}

type ReadCacheKind = "count" | "doc" | "key" | "page";

function cacheKey(value: unknown): string {
  return JSON.stringify(value, (_key, child) =>
    typeof child === "bigint" ? { $integer: child.toString() } : child,
  );
}

const READ_CACHE_LIMIT_BYTES = 64 * 1024 * 1024;

interface CachedValue<T> {
  bytes: number;
  retention?: PageRetention;
  shareable: boolean;
  table: string;
  value: T;
}

interface CacheLookup<T> {
  found: boolean;
  value: T;
}

interface CachedDocWrite {
  doc: StoredDoc;
  table: string;
}

export type EncodedKey = Uint8Array;

export type RetentionBound =
  | { kind: "eq"; value: EncodedKey }
  | {
      kind: "range";
      lower?: EncodedKey;
      lowerInclusive?: boolean;
      upper?: EncodedKey;
      upperInclusive?: boolean;
    };

export interface PageRetention {
  bounds: RetentionBound[];
  closed: boolean;
  columns: string[];
  lastKey: EncodedKey[] | undefined;
  order: "asc" | "desc";
  schema: string;
}

export const CREATION_TIME_COLUMN = "creation_time_ms";

export const ID_COLUMN = "id";

export interface InsertedRow {
  cols: ReadonlyMap<string, EncodedKey>;
  creationTime: EncodedKey;
}

function compareEncoded(left: EncodedKey, right: EncodedKey): number {
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    const difference = left[index]! - right[index]!;
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
}

function compareOrderKeys(left: readonly EncodedKey[], right: readonly EncodedKey[]): number {
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    const difference = compareEncoded(left[index]!, right[index]!);
    if (difference !== 0) return difference;
  }
  return 0;
}

function orderKeyOf(retention: PageRetention, row: InsertedRow): EncodedKey[] | undefined {
  const key: EncodedKey[] = [];
  for (const column of retention.columns) {
    if (column === CREATION_TIME_COLUMN) {
      key.push(row.creationTime);
      continue;
    }
    const value = row.cols.get(column);
    if (!value) return undefined;
    key.push(value);
  }
  return key;
}

function outsideBounds(retention: PageRetention, key: readonly EncodedKey[]): boolean {
  for (let index = 0; index < retention.bounds.length; index += 1) {
    const bound = retention.bounds[index]!;
    const value = key[index];
    if (!value) return false;
    if (bound.kind === "eq") {
      if (compareEncoded(value, bound.value) !== 0) return true;
      continue;
    }
    if (bound.lower) {
      const against = compareEncoded(value, bound.lower);
      if (against < 0 || (against === 0 && bound.lowerInclusive === false)) return true;
    }
    if (bound.upper) {
      const against = compareEncoded(value, bound.upper);
      if (against > 0 || (against === 0 && bound.upperInclusive === false)) return true;
    }
  }
  return false;
}

function insertMissesPage(retention: PageRetention, row: InsertedRow): boolean {
  const key = orderKeyOf(retention, row);
  if (!key) return false;
  if (outsideBounds(retention, key)) return true;
  if (!retention.closed || !retention.lastKey) return false;
  const against = compareOrderKeys(key, retention.lastKey);
  return retention.order === "asc" ? against > 0 : against < 0;
}

function isDataOnlyQueryCacheSafe(batch: WriteBatch): boolean {
  if ((batch.localFieldWrites?.length ?? 0) > 0) return false;
  if ((batch.localFieldDeletes?.length ?? 0) > 0) return false;
  if (batch.docWrites.length === 0 || batch.deletes.length > 0) return false;
  if ((batch.crdtOps?.length ?? 0) > 0) return false;
  if ((batch.freshIds?.length ?? 0) > 0) return false;
  const dataOnlyIds = batch.dataOnlyIds ?? [];
  if (dataOnlyIds.length !== batch.docWrites.length) return false;
  const dataOnly = new Set(dataOnlyIds.map((row) => `${row.table}\0${row.id}`));
  return batch.docWrites.every((docWrite) => dataOnly.has(`${docWrite.table}\0${docWrite.id}`));
}

function retentionColumns(table: TableDef, index: string | undefined): string[] | undefined {
  if (table.columns.some((column) => isSystemOrderColumn(column.name))) return undefined;
  if (index === undefined) return [CREATION_TIME_COLUMN];
  const def = table.indexes.find((entry) => entry.name === index);
  if (!def) return undefined;
  if (!def.columns && def.fields.some((field) => field.startsWith("_"))) return undefined;
  const columns = def.columns ?? def.fields;
  if (columns.some((column) => column === ID_COLUMN)) return undefined;
  return columns.includes(CREATION_TIME_COLUMN) ? [...columns] : [...columns, CREATION_TIME_COLUMN];
}

function isSystemOrderColumn(name: string): boolean {
  return name === CREATION_TIME_COLUMN || name === ID_COLUMN;
}

function nativeOrderValue(value: ColValue): boolean {
  return typeof value === "number" && Number.isFinite(value);
}

function retentionBounds(
  bounds: Bound[] | undefined,
  columns: string[],
): RetentionBound[] | undefined {
  if (!bounds || bounds.length === 0) return [];
  if (bounds.length > columns.length) return undefined;
  const out: RetentionBound[] = [];
  for (let index = 0; index < bounds.length; index += 1) {
    const bound = bounds[index]!;
    const native = columns[index] === CREATION_TIME_COLUMN;
    if (bound.kind === "eq") {
      if (native && !nativeOrderValue(bound.value)) return undefined;
      const encoded = encodedOrderKey([bound.value]);
      if (!encoded) return undefined;
      out.push({ kind: "eq", value: encoded[0]! });
      continue;
    }
    if (
      native &&
      [bound.lower, bound.upper].some((edge) => edge !== undefined && !nativeOrderValue(edge))
    ) {
      return undefined;
    }
    const encoded = encodedOrderKey([bound.lower, bound.upper]);
    if (!encoded) return undefined;
    out.push({
      kind: "range",
      ...(bound.lower === undefined
        ? {}
        : { lower: encoded[0]!, lowerInclusive: bound.lowerInclusive }),
      ...(bound.upper === undefined
        ? {}
        : { upper: encoded[1]!, upperInclusive: bound.upperInclusive }),
    });
  }
  return out;
}

function rowOrderKey(table: TableDef, columns: string[], doc: StoredDoc): EncodedKey[] | undefined {
  let entries;
  try {
    entries = new Map(extractColEntries(table, doc));
  } catch {
    return undefined;
  }
  const values: ColValue[] = [];
  for (const column of columns) {
    if (column === CREATION_TIME_COLUMN) {
      if (!nativeOrderValue(doc._creationTime)) return undefined;
      values.push(doc._creationTime);
      continue;
    }
    if (!entries.has(column)) return undefined;
    values.push(entries.get(column));
  }
  return encodedOrderKey(values);
}

function insertedRow(docWrite: DocWrite): InsertedRow | undefined {
  if (docWrite.pendingCommitTs === true) return undefined;
  if (!nativeOrderValue(docWrite.creationTime)) return undefined;
  const entries = Array.isArray(docWrite.cols) ? docWrite.cols : Object.entries(docWrite.cols);
  const encoded = encodedOrderKey([...entries.map(([, value]) => value), docWrite.creationTime]);
  if (!encoded) return undefined;
  const cols = new Map<string, EncodedKey>();
  for (let index = 0; index < entries.length; index += 1) {
    cols.set(entries[index]![0], encoded[index]!);
  }
  return { cols, creationTime: encoded[entries.length]! };
}

function encodedOrderKey(values: ColValue[]): EncodedKey[] | undefined {
  for (const value of values) if (isPendingCommitTsColumn(value)) return undefined;
  const frame = encodeColKeys(
    values.map((value, index): [name: string, value: ColValue] => [String(index), value]),
  );
  const view = new DataView(frame.buffer, frame.byteOffset, frame.byteLength);
  const keys: EncodedKey[] = [];
  let offset = 4;
  for (let index = 0; index < values.length; index += 1) {
    const length = view.getUint32(offset, true);
    offset += 4;
    keys.push(frame.subarray(offset, offset + length));
    offset += length;
  }
  return keys;
}

function docWriteToStoredDoc(docWrite: WriteBatch["docWrites"][number]): StoredDoc {
  return {
    _creationTime: docWrite.creationTime,
    _id: docWrite.id,
    ...docWrite.data,
  };
}

interface CacheSlot {
  generation: number;
  global: number;
  key: string;
  kind: ReadCacheKind;
  table: string;
}

class CacheStore<T> {
  private readonly entries = new Map<string, CachedValue<T>>();
  private readonly byTable = new Map<string, Map<string, CachedValue<T>>>();

  get size(): number {
    return this.entries.size;
  }

  add(key: string, entry: CachedValue<T>): void {
    this.entries.set(key, entry);
    const table = this.byTable.get(entry.table);
    if (table) table.set(key, entry);
    else this.byTable.set(entry.table, new Map([[key, entry]]));
  }

  clear(): void {
    this.entries.clear();
    this.byTable.clear();
  }

  drop(key: string): CachedValue<T> | undefined {
    const entry = this.entries.get(key);
    if (!entry) return undefined;
    this.entries.delete(key);
    const table = this.byTable.get(entry.table);
    if (!table) return entry;
    table.delete(key);
    if (table.size === 0) this.byTable.delete(entry.table);
    return entry;
  }

  in(table: string): ReadonlyMap<string, CachedValue<T>> | undefined {
    return this.byTable.get(table);
  }

  oldestKey(): string | undefined {
    const first = this.entries.keys().next();
    return first.done ? undefined : first.value;
  }

  read(key: string): CachedValue<T> | undefined {
    return this.entries.get(key);
  }

  touch(key: string, entry: CachedValue<T>): void {
    this.entries.delete(key);
    this.entries.set(key, entry);
  }
}

export class ReadCache {
  private bytes = 0;
  private evictions = 0;
  private globalEpoch = 0;
  private readonly count = new CacheStore<number | null>();
  private readonly doc = new CacheStore<StoredDoc | undefined>();
  private readonly hits: Record<ReadCacheKind, number> = { count: 0, doc: 0, key: 0, page: 0 };
  private readonly key = new CacheStore<KeyPage>();
  private readonly misses: Record<ReadCacheKind, number> = { count: 0, doc: 0, key: 0, page: 0 };
  private readonly page = new CacheStore<DocPage>();
  private pagesRetained = 0;
  private schema: StoreSchema | undefined;

  adoptSchema(schema: StoreSchema): void {
    this.clear();
    this.schema = schema;
  }
  private readonly docTableEpochs = new Map<string, number>();
  private readonly queryTableEpochs = new Map<string, number>();
  private unshareableReturns = 0;

  docSlot(table: string, id: string): CacheSlot {
    return {
      generation: this.docTableEpoch(table),
      global: this.globalEpoch,
      key: `${table}\0${id}`,
      kind: "doc",
      table,
    };
  }

  pageSlot(spec: ReadSpec): CacheSlot {
    return this.querySlot("page", spec.table, cacheKey(spec));
  }

  keySlot(spec: ReadSpec): CacheSlot {
    return this.querySlot("key", spec.table, cacheKey(spec));
  }

  countSlot(spec: CountSpec): CacheSlot {
    return this.querySlot("count", spec.table, cacheKey(spec));
  }

  readDoc(slot: CacheSlot): CacheLookup<StoredDoc | undefined> {
    return this.get(this.doc, slot);
  }

  writeDoc(slot: CacheSlot, value: StoredDoc | undefined): StoredDoc | undefined {
    return this.write(this.doc, slot, value);
  }

  deleteDoc(table: string, id: string): void {
    this.delete(this.doc, `${table}\0${id}`);
  }

  readPage(slot: CacheSlot): DocPage | undefined {
    const lookup = this.get(this.page, slot);
    return lookup.found ? lookup.value : undefined;
  }

  writePage(slot: CacheSlot, value: DocPage, spec: ReadSpec): DocPage {
    return this.write(this.page, slot, value, this.pageRetention(spec, value));
  }

  private writePageDocs(rows: CachedDocWrite[]): void {
    if (!rows.length || this.page.size === 0) return;
    const byTable = new Map<string, Map<string, StoredDoc>>();
    for (const row of rows) {
      const rewrites = byTable.get(row.table);
      if (rewrites) rewrites.set(row.doc._id, row.doc);
      else byTable.set(row.table, new Map([[row.doc._id, row.doc]]));
    }
    for (const [table, byId] of byTable) {
      const cached = this.page.in(table);
      if (!cached) continue;
      const updates: [string, DocPage, PageRetention | undefined][] = [];
      for (const [key, entry] of cached) {
        let changed = false;
        const docs = entry.value.docs.map((doc) => {
          const row = byId.get(doc._id);
          if (!row) return doc;
          changed = true;
          return row;
        });
        if (changed) {
          updates.push([key, { cursor: entry.value.cursor, docs }, entry.retention]);
        }
      }
      for (const [key, page, retention] of updates) {
        this.write(this.page, this.querySlot("page", table, key), page, retention);
      }
    }
  }

  readKey(slot: CacheSlot): KeyPage | undefined {
    const lookup = this.get(this.key, slot);
    return lookup.found ? lookup.value : undefined;
  }

  writeKey(slot: CacheSlot, value: KeyPage): KeyPage {
    return this.write(this.key, slot, value);
  }

  readCount(slot: CacheSlot): CacheLookup<number | null> {
    return this.get(this.count, slot);
  }

  writeCount(slot: CacheSlot, value: number | null): number | null {
    return this.write(this.count, slot, value);
  }

  applyCommit(tables: string[], batch: WriteBatch): void {
    if (isDataOnlyQueryCacheSafe(batch)) {
      this.writePageDocs(
        batch.docWrites.map((docWrite) => ({
          doc: docWriteToStoredDoc(docWrite),
          table: docWrite.table,
        })),
      );
    } else {
      this.invalidateCommitted(tables, batch);
    }
    const freshIds =
      batch.freshIds && batch.freshIds.length > 0
        ? new Set(batch.freshIds.map((row) => `${row.table}\0${row.id}`))
        : undefined;
    for (const deleteRow of batch.deletes) this.deleteDoc(deleteRow.table, deleteRow.id);
    for (const docWrite of batch.docWrites) {
      if (freshIds?.has(`${docWrite.table}\0${docWrite.id}`)) continue;
      this.writeDoc(this.docSlot(docWrite.table, docWrite.id), docWriteToStoredDoc(docWrite));
    }
  }

  applyOneDocWrite(tables: string[], one: OneDocWriteCommit): void {
    if (one.dataOnly === true) {
      this.writePageDocs([{ doc: docWriteToStoredDoc(one.docWrite), table: one.docWrite.table }]);
    } else {
      this.invalidateCommitted(tables, {
        deletes: [],
        docWrites: [one.docWrite],
        ...(one.fresh === true
          ? { freshIds: [{ table: one.docWrite.table, id: one.docWrite.id }] }
          : {}),
      });
    }
    if (one.fresh !== true) {
      this.writeDoc(
        this.docSlot(one.docWrite.table, one.docWrite.id),
        docWriteToStoredDoc(one.docWrite),
      );
    }
  }

  invalidateTables(tables: Iterable<string>): void {
    for (const table of new Set(tables)) {
      this.docTableEpochs.set(table, this.docTableEpoch(table) + 1);
      this.dropTable(this.doc, table);
      this.invalidateQueries(table);
    }
  }

  private invalidateTableQueries(tables: Iterable<string>): void {
    for (const table of new Set(tables)) this.invalidateQueries(table);
  }

  invalidateQueriesForInserts(table: string, rows: InsertedRow[], schema: string): void {
    this.queryTableEpochs.set(table, this.queryTableEpoch(table) + 1);
    this.dropTable(this.count, table);
    this.dropTable(this.key, table);
    const cached = this.page.in(table);
    if (!cached) return;
    const reached: string[] = [];
    for (const [key, entry] of cached) {
      const retention = entry.retention;
      if (
        retention &&
        retention.schema === schema &&
        rows.every((row) => insertMissesPage(retention, row))
      ) {
        this.pagesRetained += 1;
        continue;
      }
      reached.push(key);
    }
    for (const key of reached) this.delete(this.page, key);
  }

  clear(): void {
    this.bytes = 0;
    this.globalEpoch += 1;
    this.count.clear();
    this.doc.clear();
    this.key.clear();
    this.page.clear();
    this.docTableEpochs.clear();
    this.queryTableEpochs.clear();
  }

  stats(): ReadCacheStats {
    return {
      bytes: this.bytes,
      countEntries: this.count.size,
      docTableEpochs: Object.fromEntries(this.docTableEpochs),
      docEntries: this.doc.size,
      evictions: this.evictions,
      globalEpoch: this.globalEpoch,
      hits: { ...this.hits },
      keyEntries: this.key.size,
      misses: { ...this.misses },
      pageEntries: this.page.size,
      pagesRetained: this.pagesRetained,
      queryTableEpochs: Object.fromEntries(this.queryTableEpochs),
      unshareableReturns: this.unshareableReturns,
    };
  }

  private pageRetention(spec: ReadSpec, page: DocPage): PageRetention | undefined {
    const schema = this.schema;
    if (!schema) return undefined;
    const table = schema.tables.find((def) => def.name === spec.table);
    if (!table) return undefined;
    const columns = retentionColumns(table, spec.index);
    if (!columns) return undefined;
    if (spec.index === undefined && (spec.bounds?.length ?? 0) > 0) return undefined;
    const bounds = retentionBounds(spec.bounds, columns);
    if (!bounds) return undefined;
    const pageSize = spec.pageSize;
    const last = page.docs[page.docs.length - 1];
    return {
      bounds,
      closed: pageSize !== undefined && page.docs.length >= pageSize && page.cursor !== null,
      columns,
      lastKey: last ? rowOrderKey(table, columns, last) : undefined,
      order: spec.order,
      schema: schema.hash,
    };
  }

  private insertOnlyRows(batch: WriteBatch): Map<string, InsertedRow[]> | undefined {
    if (!this.schema) return undefined;
    if (batch.deletes.length > 0) return undefined;
    if (batch.docWrites.length === 0) return undefined;
    if ((batch.crdtOps?.length ?? 0) > 0) return undefined;
    if ((batch.crdtRestores?.length ?? 0) > 0) return undefined;
    if ((batch.localFieldWrites?.length ?? 0) > 0) return undefined;
    if ((batch.localFieldDeletes?.length ?? 0) > 0) return undefined;
    const fresh = new Set((batch.freshIds ?? []).map((row) => `${row.table}\0${row.id}`));
    const rows = new Map<string, InsertedRow[]>();
    for (const docWrite of batch.docWrites) {
      if (!fresh.has(`${docWrite.table}\0${docWrite.id}`)) return undefined;
      const row = insertedRow(docWrite);
      if (!row) return undefined;
      const existing = rows.get(docWrite.table);
      if (existing) existing.push(row);
      else rows.set(docWrite.table, [row]);
    }
    return rows;
  }

  private invalidateCommitted(tables: string[], batch: WriteBatch): void {
    const inserts = this.insertOnlyRows(batch);
    const schema = this.schema?.hash;
    if (!inserts || schema === undefined) {
      this.invalidateTableQueries(tables);
      return;
    }
    for (const table of new Set(tables)) {
      const rows = inserts.get(table);
      if (rows) this.invalidateQueriesForInserts(table, rows, schema);
      else this.invalidateQueries(table);
    }
  }

  private querySlot(kind: ReadCacheKind, table: string, key: string): CacheSlot {
    return { generation: this.queryTableEpoch(table), global: this.globalEpoch, key, kind, table };
  }

  private invalidateQueries(table: string): void {
    this.queryTableEpochs.set(table, this.queryTableEpoch(table) + 1);
    this.dropTable(this.count, table);
    this.dropTable(this.key, table);
    this.dropTable(this.page, table);
  }

  private dropTable<T>(store: CacheStore<T>, table: string): void {
    const cached = store.in(table);
    if (!cached) return;
    for (const key of Array.from(cached.keys())) this.delete(store, key);
  }

  private stale(slot: CacheSlot): boolean {
    if (slot.global !== this.globalEpoch) return true;
    const generation =
      slot.kind === "doc" ? this.docTableEpoch(slot.table) : this.queryTableEpoch(slot.table);
    return slot.generation !== generation;
  }

  private get<T>(store: CacheStore<T>, slot: CacheSlot): CacheLookup<T> {
    const entry = store.read(slot.key);
    if (!entry) {
      this.misses[slot.kind] += 1;
      return { found: false, value: undefined as T };
    }
    this.hits[slot.kind] += 1;
    store.touch(slot.key, entry);
    if (entry.shareable) return { found: true, value: entry.value };
    this.unshareableReturns += 1;
    return { found: true, value: cloneTree(entry.value) };
  }

  private write<T>(store: CacheStore<T>, slot: CacheSlot, value: T, retention?: PageRetention): T {
    const entry = freezeCached(value, slot.table, retention);
    if (!this.stale(slot)) {
      this.delete(store, slot.key);
      store.add(slot.key, entry);
      this.bytes += entry.bytes;
      this.evict();
    }
    if (entry.shareable) return entry.value;
    this.unshareableReturns += 1;
    return cloneTree(entry.value);
  }

  private delete<T>(store: CacheStore<T>, key: string): void {
    const existing = store.drop(key);
    if (existing) this.bytes -= existing.bytes;
  }

  private evict(): void {
    while (this.bytes > READ_CACHE_LIMIT_BYTES) {
      if (
        this.evictOne(this.page) ||
        this.evictOne(this.key) ||
        this.evictOne(this.count) ||
        this.evictOne(this.doc)
      ) {
        this.evictions += 1;
      } else {
        return;
      }
    }
  }

  private evictOne<T>(store: CacheStore<T>): boolean {
    const oldest = store.oldestKey();
    if (oldest === undefined) return false;
    this.delete(store, oldest);
    return true;
  }

  private docTableEpoch(table: string): number {
    return this.docTableEpochs.get(table) ?? 0;
  }

  private queryTableEpoch(table: string): number {
    return this.queryTableEpochs.get(table) ?? 0;
  }
}

function freezeCached<T>(
  value: T,
  table: string,
  retention: PageRetention | undefined,
): CachedValue<T> {
  const frozen = freezeNormalizedTreeWithEstimate(value);
  return {
    bytes: frozen.bytes,
    ...(retention ? { retention } : {}),
    shareable: frozen.shareable,
    table,
    value,
  };
}
