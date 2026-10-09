import { Value, type Frozen } from "../runtime/value";
import type { Change } from "../runtime/change";
import { fieldValue } from "../schema/field";
import { PageIndex } from "./pages";
import type {
  ColValue,
  CountSpec,
  DocPage,
  ReadSpec,
  StoreSchema,
  StoredDoc,
  TableDef,
} from "./types";
import { Window } from "./window";

type ReadCacheKind = "count" | "doc" | "page";

/** What the cache holds. */
export interface ReadCacheStats {
  bytes: number;
  entries: Record<ReadCacheKind, number>;
}

const READ_CACHE_LIMIT_BYTES = 64 * 1024 * 1024;

export interface CachedValue<T> {
  bytes: number;
  shareable: boolean;
  table: string;
  value: T;
  window?: Window;
}

type CacheLookup<T> = { found: true; value: T } | { found: false };

/** A read slot: the table's epoch when the read began, so a read that raced a commit is not kept. */
interface CacheSlot {
  cleared: number;
  epoch: number;
  key: string;
  table: string;
}

/** What a store keeps beside its entries to find them by more than their key. */
interface CacheIndex<T> {
  add(key: string, entry: CachedValue<T>): void;
  drop(key: string): void;
  clear(): void;
}

class CacheStore<T> {
  private readonly entries = new Map<string, CachedValue<T>>();
  private readonly byTable = new Map<string, Map<string, CachedValue<T>>>();

  constructor(private readonly index?: CacheIndex<T>) {}

  /** Counted through the per-table index, so an entry it kept after dropping counts too. */
  get size(): number {
    let size = 0;
    for (const table of this.byTable.values()) size += table.size;
    return size;
  }

  add(key: string, entry: CachedValue<T>): void {
    this.entries.set(key, entry);
    this.index?.add(key, entry);
    const table = this.byTable.get(entry.table);
    if (table) table.set(key, entry);
    else this.byTable.set(entry.table, new Map([[key, entry]]));
  }

  clear(): void {
    this.entries.clear();
    this.byTable.clear();
    this.index?.clear();
  }

  drop(key: string): CachedValue<T> | undefined {
    const entry = this.entries.get(key);
    if (!entry) return undefined;
    this.entries.delete(key);
    this.index?.drop(key);
    this.byTable.get(entry.table)?.delete(key);
    return entry;
  }

  in(table: string): ReadonlyMap<string, CachedValue<T>> | undefined {
    return this.byTable.get(table);
  }

  oldestKey(): string | undefined {
    return this.entries.keys().next().value;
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
 * of its table, and every page it can appear in, and its after image, when known,
 * becomes the cached document.
 */
export class ReadCache {
  private bytes = 0;
  private readonly count = new CacheStore<number | null>();
  private readonly doc = new CacheStore<StoredDoc | undefined>();
  private readonly pages = new PageIndex();
  private readonly page = new CacheStore<DocPage>(this.pages);
  private tables = new Map<string, TableDef>();
  private cleared = 0;
  private readonly epochs = new Map<string, number>();

  adoptSchema(schema: StoreSchema): void {
    this.clear();
    this.tables = new Map(schema.tables.map((def) => [def.name, def]));
  }

  docSlot(table: string, id: string): CacheSlot {
    return this.slot(table, `${table}\0${id}`);
  }

  pageSlot(spec: ReadSpec): CacheSlot {
    let key = ReadCache.scan(spec) + (spec.order === "asc" ? "a" : "d");
    key += ReadCache.value(spec.pageSize) + ReadCache.value(spec.cursor);
    key += ReadCache.values(spec.resumeAfterKey) + ReadCache.values(spec.merge);
    return this.slot(spec.table, key);
  }

  countSlot(spec: CountSpec): CacheSlot {
    return this.slot(spec.table, ReadCache.scan(spec));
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
    const frozen = value.cost === undefined ? undefined : { bytes: value.cost, shareable: true };
    return this.write(this.page, slot, value, this.window(spec, value), frozen);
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
      this.dropTable(this.page, table);
    }
    for (const [table, rows] of change.rows) {
      this.epochs.set(table, this.epoch(table) + 1);
      this.dropTable(this.count, table);
      const reached = new Set<string>();
      for (const [id, doc] of rows) this.pages.reach(table, id, doc, reached);
      for (const key of reached) this.delete(this.page, key);
      const merge = this.tables.get(table)?.mergeFields ?? [];
      for (const [id, doc] of rows) {
        // The doc slot holds the row with every merge field rendered. A writer stages only the
        // merge fields its function disclosed, so a written row missing one is read through.
        if (doc === undefined || merge.some(({ field }) => fieldValue(doc, field) === undefined))
          this.delete(this.doc, `${table}\0${id}`);
        else this.put(this.doc, this.docSlot(table, id), doc);
      }
    }
  }

  clear(): void {
    this.bytes = 0;
    this.count.clear();
    this.doc.clear();
    this.page.clear();
    this.cleared += 1;
  }

  stats(): ReadCacheStats {
    return {
      bytes: this.bytes,
      entries: {
        count: this.count.size,
        doc: this.doc.size,
        page: this.page.size,
      },
    };
  }

  private window(spec: ReadSpec, page: DocPage): Window | undefined {
    const table = this.tables.get(spec.table);
    if (!table) return undefined;
    return Window.decode(
      table,
      spec.index,
      spec.bounds ?? [],
      spec.order,
      spec.pageSize !== undefined && page.docs.length >= spec.pageSize && page.cursor !== null,
      page.docs.at(-1),
      spec.cursor === undefined ? spec.resumeAfterKey : undefined,
    );
  }

  /**
   * The table, index and bounds of a read as a key. Every part is tagged and self-delimiting, so
   * two reads share a key only when each part is the same.
   */
  private static scan(spec: CountSpec): string {
    let key = ReadCache.value(spec.table) + ReadCache.value(spec.index);
    if (spec.bounds === undefined) return `${key}u`;
    key += `b${spec.bounds.length};`;
    for (const bound of spec.bounds) {
      if (bound.kind === "eq") key += `=${ReadCache.value(bound.value)}`;
      else {
        key += `<${ReadCache.value(bound.lower)}${ReadCache.value(bound.lowerInclusive)}`;
        key += `>${ReadCache.value(bound.upper)}${ReadCache.value(bound.upperInclusive)}`;
      }
    }
    return key;
  }

  private static values(values: readonly ColValue[] | undefined): string {
    if (values === undefined) return "u";
    let key = `l${values.length};`;
    for (const value of values) key += ReadCache.value(value);
    return key;
  }

  private static value(value: ColValue): string {
    switch (typeof value) {
      case "string":
        return `s${value.length};${value}`;
      case "number":
        return Object.is(value, -0) ? "n-0;" : `n${value};`;
      case "bigint":
        return `i${value};`;
      case "boolean":
        return value ? "t" : "f";
      case "undefined":
        return "u";
    }
    return value === null ? "z" : "p";
  }

  private slot(table: string, key: string): CacheSlot {
    return { cleared: this.cleared, epoch: this.epoch(table), key, table };
  }

  private dropTable<T>(store: CacheStore<T>, table: string): void {
    for (const key of [...(store.in(table)?.keys() ?? [])]) this.delete(store, key);
  }

  private get<T>(store: CacheStore<T>, slot: CacheSlot): CacheLookup<T> {
    const entry = store.read(slot.key);
    if (!entry) return { found: false };
    store.touch(slot.key, entry);
    return { found: true, value: entry.shareable ? entry.value : Value.clone(entry.value) };
  }

  private write<T>(
    store: CacheStore<T>,
    slot: CacheSlot,
    value: T,
    window?: Window,
    frozen?: Frozen,
  ): T {
    const entry = this.put(store, slot, value, window, frozen);
    return entry.shareable ? entry.value : Value.clone(entry.value);
  }

  /** Keeps `value` in `slot` unless a change or clear came between the slot and now. */
  private put<T>(
    store: CacheStore<T>,
    slot: CacheSlot,
    value: T,
    window?: Window,
    frozen: Frozen = Value.freeze(value),
  ): CachedValue<T> {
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
    return entry;
  }

  private delete<T>(store: CacheStore<T>, key: string): void {
    const existing = store.drop(key);
    if (existing) this.bytes -= existing.bytes;
  }

  private evict(): void {
    while (this.bytes > READ_CACHE_LIMIT_BYTES) {
      if (!this.evictOne(this.page) && !this.evictOne(this.count) && !this.evictOne(this.doc))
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
