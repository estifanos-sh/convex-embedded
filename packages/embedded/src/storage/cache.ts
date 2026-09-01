import { cloneTree, freezeNormalizedTreeWithEstimate } from "../runtime/codec";
import type { CountSpec, DocPage, KeyPage, ReadSpec, StoredDoc } from "./types";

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

  writePage(slot: CacheSlot, value: DocPage): DocPage {
    return this.write(this.page, slot, value);
  }

  writePageDocs(rows: CachedDocWrite[]): void {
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
      const updates: [string, DocPage][] = [];
      for (const [key, entry] of cached) {
        let changed = false;
        const docs = entry.value.docs.map((doc) => {
          const row = byId.get(doc._id);
          if (!row) return doc;
          changed = true;
          return row;
        });
        if (changed) updates.push([key, { cursor: entry.value.cursor, docs }]);
      }
      for (const [key, page] of updates) {
        this.write(this.page, this.querySlot("page", table, key), page);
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

  hasPageEntries(): boolean {
    return this.page.size > 0;
  }

  invalidateTables(tables: Iterable<string>): void {
    for (const table of new Set(tables)) {
      this.docTableEpochs.set(table, this.docTableEpoch(table) + 1);
      this.dropTable(this.doc, table);
      this.invalidateQueries(table);
    }
  }

  invalidateTableQueries(tables: Iterable<string>): void {
    for (const table of new Set(tables)) this.invalidateQueries(table);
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
      queryTableEpochs: Object.fromEntries(this.queryTableEpochs),
      unshareableReturns: this.unshareableReturns,
    };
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

  private write<T>(store: CacheStore<T>, slot: CacheSlot, value: T): T {
    const entry = freezeCached(value, slot.table);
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

function freezeCached<T>(value: T, table: string): CachedValue<T> {
  const frozen = freezeNormalizedTreeWithEstimate(value);
  return {
    bytes: frozen.bytes,
    shareable: frozen.shareable,
    table,
    value,
  };
}
