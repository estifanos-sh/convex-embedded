import { Value } from "../runtime/value";
import type { Change } from "../runtime/change";
import { extractColEntries } from "../runtime/doc";
import { encodeColKeys } from "./keys";
import { pendingColumn } from "./types";
import type {
  Bound,
  ColValue,
  CountSpec,
  DocPage,
  KeyPage,
  ReadSpec,
  StoreSchema,
  StoredDoc,
  TableDef,
} from "./types";

type ReadCacheKind = "count" | "doc" | "key" | "page";

/** What the cache holds and how reads fared against it: what a bench reports. */
export interface ReadCacheStats {
  bytes: number;
  entries: Record<ReadCacheKind, number>;
  hits: Record<ReadCacheKind, number>;
  misses: Record<ReadCacheKind, number>;
}

const READ_CACHE_LIMIT_BYTES = 64 * 1024 * 1024;

const CREATION_TIME_COLUMN = "creation_time_ms";

const ID_COLUMN = "id";

interface CachedValue<T> {
  bytes: number;
  shareable: boolean;
  table: string;
  value: T;
  window?: Window;
}

type CacheLookup<T> = { found: true; value: T } | { found: false };

/**
 * A cached page's place in its index order, so a written row can be proven absent from it: a
 * row outside the scan's bounds, or past the last row of a page that filled and closed.
 */
interface Window {
  bounds: Bound[];
  closed: boolean;
  columns: string[];
  last: Uint8Array[] | undefined;
  order: "asc" | "desc";
  table: TableDef;
}

/** A read slot: the table's epoch when the read began, so a read that raced a commit is not kept. */
interface CacheSlot {
  cleared: number;
  epoch: number;
  key: string;
  kind: ReadCacheKind;
  table: string;
}

function cacheKey(value: unknown): string {
  return JSON.stringify(value, (_key, child) =>
    typeof child === "bigint" ? { $integer: child.toString() } : child,
  );
}

/** The store's own byte collation of one index value. */
function encoded(value: ColValue): Uint8Array {
  return encodeColKeys([["", value]]).subarray(8);
}

function compare(left: Uint8Array, right: Uint8Array): number {
  for (const [index, byte] of left.entries()) {
    const other = right[index];
    if (other === undefined) break;
    if (byte !== other) return byte - other;
  }
  return left.length - right.length;
}

function compareKeys(left: readonly Uint8Array[], right: readonly Uint8Array[]): number {
  for (const [index, key] of left.entries()) {
    const other = right[index];
    if (other === undefined) break;
    const difference = compare(key, other);
    if (difference !== 0) return difference;
  }
  return 0;
}

function orderable(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function windowColumns(table: TableDef, index: string | undefined): string[] | undefined {
  if (table.columns.some(({ name }) => name === CREATION_TIME_COLUMN || name === ID_COLUMN))
    return undefined;
  if (index === undefined) return [CREATION_TIME_COLUMN];
  const def = table.indexes.find((entry) => entry.name === index);
  if (!def) return undefined;
  if (!def.columns && def.fields.some((field) => field.startsWith("_"))) return undefined;
  const columns = def.columns ?? def.fields;
  if (columns.includes(ID_COLUMN)) return undefined;
  return columns.includes(CREATION_TIME_COLUMN) ? [...columns] : [...columns, CREATION_TIME_COLUMN];
}

function orderKey(window: Window, doc: StoredDoc): Uint8Array[] | undefined {
  let entries;
  try {
    entries = new Map(extractColEntries(window.table, doc));
  } catch {
    return undefined;
  }
  const key: Uint8Array[] = [];
  for (const column of window.columns) {
    if (column === CREATION_TIME_COLUMN) {
      if (!orderable(doc._creationTime)) return undefined;
      key.push(encoded(doc._creationTime));
      continue;
    }
    const value = entries.get(column);
    if (!entries.has(column) || pendingColumn(value)) return undefined;
    key.push(encoded(value));
  }
  return key;
}

function outside(bound: Bound, value: Uint8Array): boolean {
  if (bound.kind === "eq") return compare(value, encoded(bound.value)) !== 0;
  if (bound.lower !== undefined) {
    const against = compare(value, encoded(bound.lower));
    if (against < 0 || (against === 0 && bound.lowerInclusive === false)) return true;
  }
  if (bound.upper !== undefined) {
    const against = compare(value, encoded(bound.upper));
    if (against > 0 || (against === 0 && bound.upperInclusive === false)) return true;
  }
  return false;
}

/** Whether `doc`, a row the page does not hold, provably cannot appear in it. */
function misses(window: Window, doc: StoredDoc): boolean {
  const key = orderKey(window, doc);
  if (!key) return false;
  for (const [index, bound] of window.bounds.entries()) {
    const value = key[index];
    if (value !== undefined && outside(bound, value)) return true;
  }
  if (!window.closed || !window.last) return false;
  const against = compareKeys(key, window.last);
  return window.order === "asc" ? against > 0 : against < 0;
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

/**
 * What the store answered until a change reached it. A change is applied as the runtime sees it:
 * a table changed wholesale drops everything of it; a changed row drops its document, every count
 * and key page of its table, and every page it can appear in, and its after image, when known,
 * becomes the cached document.
 */
export class ReadCache {
  private bytes = 0;
  private readonly count = new CacheStore<number | null>();
  private readonly doc = new CacheStore<StoredDoc | undefined>();
  private readonly key = new CacheStore<KeyPage>();
  private readonly page = new CacheStore<DocPage>();
  private readonly hits: Record<ReadCacheKind, number> = { count: 0, doc: 0, key: 0, page: 0 };
  private readonly misses: Record<ReadCacheKind, number> = { count: 0, doc: 0, key: 0, page: 0 };
  private schema: StoreSchema | undefined;
  private cleared = 0;
  private readonly epochs = new Map<string, number>();

  adoptSchema(schema: StoreSchema): void {
    this.clear();
    this.schema = schema;
  }

  docSlot(table: string, id: string): CacheSlot {
    return this.slot("doc", table, `${table}\0${id}`);
  }

  pageSlot(spec: ReadSpec): CacheSlot {
    return this.slot("page", spec.table, cacheKey(spec));
  }

  keySlot(spec: ReadSpec): CacheSlot {
    return this.slot("key", spec.table, cacheKey(spec));
  }

  countSlot(spec: CountSpec): CacheSlot {
    return this.slot("count", spec.table, cacheKey(spec));
  }

  readDoc(slot: CacheSlot): CacheLookup<StoredDoc | undefined> {
    return this.get(this.doc, slot);
  }

  writeDoc(slot: CacheSlot, value: StoredDoc | undefined): StoredDoc | undefined {
    return this.write(this.doc, slot, value);
  }

  readPage(slot: CacheSlot): DocPage | undefined {
    const lookup = this.get(this.page, slot);
    return lookup.found ? lookup.value : undefined;
  }

  writePage(slot: CacheSlot, value: DocPage, spec: ReadSpec): DocPage {
    return this.write(this.page, slot, value, this.window(spec, value));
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

  apply(change: Change): void {
    for (const table of change.tables) {
      this.epochs.set(table, this.epoch(table) + 1);
      this.dropTable(this.count, table);
      this.dropTable(this.doc, table);
      this.dropTable(this.key, table);
      this.dropTable(this.page, table);
    }
    for (const [table, rows] of change.rows) {
      if (change.tables.has(table)) continue;
      this.epochs.set(table, this.epoch(table) + 1);
      this.dropTable(this.count, table);
      this.dropTable(this.key, table);
      for (const [key, entry] of [...(this.page.in(table) ?? [])]) {
        const survives = [...rows].every(
          ([id, doc]) =>
            !entry.value.docs.some((held) => held._id === id) &&
            (doc === undefined || (entry.window !== undefined && misses(entry.window, doc))),
        );
        if (!survives) this.delete(this.page, key);
      }
      for (const [id, doc] of rows) {
        if (doc === undefined) this.delete(this.doc, `${table}\0${id}`);
        else this.writeDoc(this.docSlot(table, id), doc);
      }
    }
  }

  clear(): void {
    this.bytes = 0;
    this.count.clear();
    this.doc.clear();
    this.key.clear();
    this.page.clear();
    this.epochs.clear();
    this.cleared += 1;
  }

  stats(): ReadCacheStats {
    return {
      bytes: this.bytes,
      entries: {
        count: this.count.size,
        doc: this.doc.size,
        key: this.key.size,
        page: this.page.size,
      },
      hits: { ...this.hits },
      misses: { ...this.misses },
    };
  }

  private window(spec: ReadSpec, page: DocPage): Window | undefined {
    const table = this.schema?.tables.find((def) => def.name === spec.table);
    if (!table) return undefined;
    const columns = windowColumns(table, spec.index);
    if (!columns) return undefined;
    const bounds = spec.bounds ?? [];
    if ((spec.index === undefined && bounds.length > 0) || bounds.length > columns.length)
      return undefined;
    for (const [index, bound] of bounds.entries()) {
      const edges = bound.kind === "eq" ? [bound.value] : [bound.lower, bound.upper];
      if (edges.some((edge) => pendingColumn(edge))) return undefined;
      if (
        columns[index] === CREATION_TIME_COLUMN &&
        !edges.every((edge) => edge === undefined || orderable(edge))
      )
        return undefined;
    }
    const window: Window = {
      bounds,
      closed:
        spec.pageSize !== undefined && page.docs.length >= spec.pageSize && page.cursor !== null,
      columns,
      last: undefined,
      order: spec.order,
      table,
    };
    const last = page.docs.at(-1);
    return { ...window, last: last === undefined ? undefined : orderKey(window, last) };
  }

  private slot(kind: ReadCacheKind, table: string, key: string): CacheSlot {
    return { cleared: this.cleared, epoch: this.epoch(table), key, kind, table };
  }

  private dropTable<T>(store: CacheStore<T>, table: string): void {
    for (const key of [...(store.in(table)?.keys() ?? [])]) this.delete(store, key);
  }

  private get<T>(store: CacheStore<T>, slot: CacheSlot): CacheLookup<T> {
    const entry = store.read(slot.key);
    if (!entry) {
      this.misses[slot.kind] += 1;
      return { found: false };
    }
    this.hits[slot.kind] += 1;
    store.touch(slot.key, entry);
    return { found: true, value: entry.shareable ? entry.value : Value.clone(entry.value) };
  }

  private write<T>(store: CacheStore<T>, slot: CacheSlot, value: T, window?: Window): T {
    const frozen = Value.freeze(value);
    const entry: CachedValue<T> = {
      bytes: frozen.bytes,
      shareable: frozen.shareable,
      table: slot.table,
      value,
      ...(window ? { window } : {}),
    };
    if (slot.cleared === this.cleared && slot.epoch === this.epoch(slot.table)) {
      this.delete(store, slot.key);
      store.add(slot.key, entry);
      this.bytes += entry.bytes;
      this.evict();
    }
    return entry.shareable ? entry.value : Value.clone(entry.value);
  }

  private delete<T>(store: CacheStore<T>, key: string): void {
    const existing = store.drop(key);
    if (existing) this.bytes -= existing.bytes;
  }

  private evict(): void {
    while (this.bytes > READ_CACHE_LIMIT_BYTES) {
      if (
        !this.evictOne(this.page) &&
        !this.evictOne(this.key) &&
        !this.evictOne(this.count) &&
        !this.evictOne(this.doc)
      )
        return;
    }
  }

  private evictOne<T>(store: CacheStore<T>): boolean {
    const oldest = store.oldestKey();
    if (oldest === undefined) return false;
    this.delete(store, oldest);
    return true;
  }

  private epoch(table: string): number {
    return this.epochs.get(table) ?? 0;
  }
}
