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

/** Internal read-cache diagnostics consumed by benchmarks. */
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

/** Canonical text for a read spec, with bigint bounds tagged so they cannot collide with text. */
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

/** One committed row in the shape {@link ReadCache.writePageDocs} needs: the doc and its table. */
interface CachedDocWrite {
  doc: StoredDoc;
  table: string;
}

/**
 * One column of an order key, in the store's order-preserving encoding
 * (`ColValue::encode_key` / `encodeColKey`). `memcmp` over two of these is Convex order, so the
 * cache collates exactly as the SQLite B-tree does rather than by JS `<`, which would order
 * strings by UTF-16 code unit instead of UTF-8 bytes.
 */
export type EncodedKey = Uint8Array;

/** One positional bound over an index column, with its values already encoded. */
export type RetentionBound =
  | { kind: "eq"; value: EncodedKey }
  | {
      kind: "range";
      lower?: EncodedKey;
      lowerInclusive?: boolean;
      upper?: EncodedKey;
      upperInclusive?: boolean;
    };

/**
 * What a cached page must carry to prove that a later insert cannot have changed it.
 *
 * `columns` mirrors the store's own order columns — the index's columns with
 * {@link CREATION_TIME_COLUMN} appended when the index does not already name it — but stops
 * short of the trailing {@link ID_COLUMN}. Every comparison below demands a strict decision, and
 * a tie through creation time is reported as "cannot prove". That keeps the cache independent of
 * how the store collates `id`, at the cost of a conservative miss the monotonic creation clock
 * cannot actually produce locally.
 */
export interface PageRetention {
  bounds: RetentionBound[];
  /**
   * The page filled and the store minted a cursor. Both halves matter: a page that did not fill
   * is open at the top and would absorb a later row, and a filled page with no cursor ended the
   * scan exactly at its boundary — serving its `cursor: null` after an insert would tell the
   * query layer the scan is over and silently drop the new row.
   */
  closed: boolean;
  columns: string[];
  lastKey: EncodedKey[] | undefined;
  order: "asc" | "desc";
  schema: string;
}

/**
 * The store's creation-time order column. It is the one physical column an order key reaches
 * that is never an extracted document field: the store binds it as a native `REAL`, and every
 * Convex index carries it implicitly as its final column.
 */
export const CREATION_TIME_COLUMN = "creation_time_ms";

/** The store's row-identity order column, which no order key here reaches. */
export const ID_COLUMN = "id";

/** A freshly inserted row: its extracted index columns by physical name, plus its creation time. */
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

/** Lexicographic over the order columns. `0` means the keys tie, which never proves anything. */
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

/**
 * Whether the row falls outside the spec's bounds. Bounds are positional over the index columns
 * and exact on this backend, so a row that fails one is not in the query's result set at any
 * page or cursor position. An absent inclusivity flag is read as inclusive: claiming a boundary
 * row is outside when the store would include it is the one direction that serves stale data.
 */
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

/** Whether this one insert provably leaves the page byte-identical. */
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

/**
 * The store's order columns for a spec, stopping before the trailing `id`. `undefined` refuses
 * retention: an unknown index has no order, and neither has an index this cannot map onto the
 * columns the store actually sorts by.
 */
function retentionColumns(table: TableDef, index: string | undefined): string[] | undefined {
  // An extracted column sharing a system order column's name would be compared here as an
  // order-key blob while the store binds it as a native value.
  if (table.columns.some((column) => isSystemOrderColumn(column.name))) return undefined;
  if (index === undefined) return [CREATION_TIME_COLUMN];
  const def = table.indexes.find((entry) => entry.name === index);
  if (!def) return undefined;
  // Without explicit columns the store treats the Convex field paths as physical column names,
  // which is only a faithful order for a schema that names no system field among them.
  if (!def.columns && def.fields.some((field) => field.startsWith("_"))) return undefined;
  const columns = def.columns ?? def.fields;
  if (columns.some((column) => column === ID_COLUMN)) return undefined;
  return columns.includes(CREATION_TIME_COLUMN) ? [...columns] : [...columns, CREATION_TIME_COLUMN];
}

function isSystemOrderColumn(name: string): boolean {
  return name === CREATION_TIME_COLUMN || name === ID_COLUMN;
}

/**
 * A creation time only orders the same way here as it does in the store while it is a finite
 * number: the store binds that column as a native `REAL`, and only over finite values does the
 * float order key agree with numeric comparison.
 */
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

/** The order key of a page's last row, one value per column in {@link retentionColumns} order. */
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

/**
 * One order-preserving key per value, sliced out of the frame {@link encodeColKeys} builds. Going
 * through that encoder rather than reimplementing it is what keeps the cache's collation and the
 * store's the same encoding rather than two that agree today.
 */
function encodedOrderKey(values: ColValue[]): EncodedKey[] | undefined {
  for (const value of values) if (isPendingCommitTsColumn(value)) return undefined;
  const frame = encodeColKeys(values.map((value, index) => [String(index), value]));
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

/**
 * The address of one cache entry plus the invalidation generation the lookup observed. A read
 * forms its slot before awaiting storage and presents the same slot when the answer arrives, so a
 * commit that landed mid-read shows up as a moved generation.
 */
interface CacheSlot {
  generation: number;
  global: number;
  key: string;
  kind: ReadCacheKind;
  table: string;
}

/**
 * One kind of cache entry, addressed by key and also indexed by table so invalidation and the
 * data-only page walk reach only the tables they concern. `entries` is in LRU order, which is what
 * eviction and the `touch` on a hit maintain.
 */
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

  /**
   * Record the schema the store now indexes by, and drop everything read under the previous one.
   * Page retention reads index definitions from here, so an entry outliving the schema its order
   * key was built from would be compared under the wrong columns.
   */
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
      // This path only ever runs for writes that left every indexed column alone, so the order
      // key the retention was built from still describes the rewritten page.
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

  /**
   * Table invalidation narrowed to the rows a commit of fresh inserts can actually reach. A page
   * survives only when every inserted row is provably absent from it: outside the spec's bounds,
   * or past the end of a page that already filled. Counts and key pages are dropped outright —
   * an insert moves a count, and one policy is enough.
   *
   * The table's query generation still moves for every commit, retention or not. That generation
   * is not what a lookup consults; it is the guard {@link stale} applies to an answer that raced
   * the commit. Keeping more entries resident makes that race window matter more, not less.
   */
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

  /**
   * What a cached page of `spec` needs to survive a later insert. Absent whenever the answer
   * cannot be derived exactly — no recorded schema, an unknown table or index, an index this
   * cannot map onto the store's order columns, or a page whose size the spec left implicit.
   */
  private pageRetention(spec: ReadSpec, page: DocPage): PageRetention | undefined {
    const schema = this.schema;
    if (!schema) return undefined;
    const table = schema.tables.find((def) => def.name === spec.table);
    if (!table) return undefined;
    const columns = retentionColumns(table, spec.index);
    if (!columns) return undefined;
    // With no index the store retargets bounds at the `id` column, which this key does not model.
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

  /**
   * The commit's fresh rows grouped by table, or `undefined` when anything else in the batch
   * could have moved a page. A delete carries no columns and an update carries only its new
   * ones, so neither can be bounded away from a cached page from both sides.
   */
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

  /**
   * Invalidation deletes the table's entries rather than retiring the keys that address them. A
   * generation that only moved would leave every superseded entry resident and unreachable: it
   * would hold its bytes until the byte cap evicted it and would still be walked by
   * {@link writePageDocs}. The generation survives as the guard {@link stale} reads, which is the
   * one thing the retired key bought — an answer that raced this invalidation must not be stored.
   */
  private invalidateQueries(table: string): void {
    this.queryTableEpochs.set(table, this.queryTableEpoch(table) + 1);
    this.dropTable(this.count, table);
    this.dropTable(this.key, table);
    this.dropTable(this.page, table);
  }

  private dropTable<T>(store: CacheStore<T>, table: string): void {
    const cached = store.in(table);
    if (!cached) return;
    for (const key of [...cached.keys()]) this.delete(store, key);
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
