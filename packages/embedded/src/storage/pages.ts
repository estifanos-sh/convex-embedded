import type { CachedValue } from "./cache";
import type { DocPage, StoredDoc } from "./types";
import { Intervals } from "../runtime/intervals";
import { Window } from "./window";

interface Held {
  docs: readonly StoredDoc[];
  table: string;
  window: Window | undefined;
}

/** The pages of one index whose windows open with an equality bound, by its encoded value. */
interface Points {
  pages: Map<string, Map<string, Window>>;
  window: Window;
}

/** The pages of one index whose windows have no leading equality, by the keys each can hold. */
interface Ranges {
  pages: Intervals<string>;
  ids: Map<string, number>;
  window: Window;
}

/**
 * The cached pages a written row can reach: those holding it, those of its index whose leading
 * equality bound it matches, those whose window of keys holds it, and those with no window. A
 * write visits only these.
 */
export class PageIndex {
  private readonly entries = new Map<string, Held>();
  /** The pages holding each row, by table then id: one key alone, or the set of several. */
  private readonly held = new Map<string, Map<string, string | Set<string>>>();
  /** Pages with no window to prove a row outside: every write to their table reaches them. */
  private readonly open = new Map<string, Set<string>>();
  private readonly ranges = new Map<string, Map<string, Ranges>>();
  private readonly points = new Map<string, Map<string, Points>>();

  add(key: string, entry: CachedValue<DocPage>): void {
    const { table, window } = entry;
    const { docs } = entry.value;
    this.entries.set(key, { docs, table, window });
    const rows = grow(this.held, table, () => new Map<string, string | Set<string>>());
    for (const { _id: id } of docs) {
      const keys = rows.get(id);
      if (keys === undefined) rows.set(id, key);
      else if (typeof keys !== "string") keys.add(key);
      else if (keys !== key) rows.set(id, new Set([keys, key]));
    }
    if (window === undefined) {
      grow(this.open, table, () => new Set<string>()).add(key);
      return;
    }
    const point = window.point;
    if (point === undefined) {
      const group = grow(
        grow(this.ranges, table, () => new Map<string, Ranges>()),
        window.columns.join("\0"),
        () => ({ pages: new Intervals<string>(), ids: new Map(), window }),
      );
      group.ids.set(key, group.pages.add(key, window.interval));
      return;
    }
    const group = grow(
      grow(this.points, table, () => new Map<string, Points>()),
      window.columns.join("\0"),
      () => ({ pages: new Map(), window }),
    );
    grow(group.pages, point, () => new Map<string, Window>()).set(key, window);
  }

  drop(key: string): void {
    const entry = this.entries.get(key);
    if (!entry) return;
    this.entries.delete(key);
    const { docs, table, window } = entry;
    const rows = this.held.get(table);
    for (const { _id: id } of docs) {
      const keys = rows?.get(id);
      if (keys === key) rows?.delete(id);
      else if (typeof keys === "object") {
        keys.delete(key);
        if (keys.size === 0) rows?.delete(id);
      }
    }
    if (rows?.size === 0) this.held.delete(table);
    if (window === undefined) {
      shrink(this.open, table, (pages) => pages.delete(key));
      return;
    }
    const point = window.point;
    if (point === undefined) {
      const ranges = this.ranges.get(table);
      const columns = window.columns.join("\0");
      const group = ranges?.get(columns);
      const id = group?.ids.get(key);
      if (ranges === undefined || group === undefined || id === undefined) return;
      group.ids.delete(key);
      group.pages.delete(id, window.interval);
      if (group.ids.size === 0) ranges.delete(columns);
      if (ranges.size === 0) this.ranges.delete(table);
      return;
    }
    const groups = this.points.get(table);
    const columns = window.columns.join("\0");
    const group = groups?.get(columns);
    if (groups === undefined || group === undefined) return;
    shrink(group.pages, point, (pages) => pages.delete(key));
    if (group.pages.size === 0) groups.delete(columns);
    if (groups.size === 0) this.points.delete(table);
  }

  /** How many tables and index groups pages are filed under, beside the pages themselves. */
  get filed(): number {
    let count = this.open.size + this.ranges.size + this.points.size;
    for (const groups of this.ranges.values()) count += groups.size;
    for (const groups of this.points.values()) count += groups.size;
    return count;
  }

  clear(): void {
    this.entries.clear();
    this.held.clear();
    this.open.clear();
    this.ranges.clear();
    this.points.clear();
  }

  /** Adds to `into` every page a write of `id` in `table`, with after image `doc`, can change. */
  reach(table: string, id: string, doc: StoredDoc | undefined, into: Set<string>): void {
    const keys = this.held.get(table)?.get(id);
    if (typeof keys === "string") into.add(keys);
    else for (const key of keys ?? []) into.add(key);
    if (doc === undefined) return;
    for (const key of this.open.get(table) ?? []) into.add(key);
    for (const group of this.ranges.get(table)?.values() ?? []) {
      const row = group.window.key(doc);
      const text = Window.text(row);
      const reached = new Set<string>();
      if (text === undefined) for (const page of group.ids.keys()) reached.add(page);
      else group.pages.stab(text, reached);
      for (const page of reached)
        if (this.entries.get(page)?.window?.misses(row) !== true) into.add(page);
    }
    for (const group of this.points.get(table)?.values() ?? []) {
      const row = group.window.key(doc);
      const head = Window.head(row);
      const reached = head === undefined ? [...group.pages.values()] : [group.pages.get(head)];
      for (const pages of reached) {
        for (const [key, window] of pages ?? []) if (!window.misses(row)) into.add(key);
      }
    }
  }
}

function grow<K, V>(map: Map<K, V>, key: K, create: () => V): V {
  let value = map.get(key);
  if (value === undefined) {
    value = create();
    map.set(key, value);
  }
  return value;
}

function shrink<K, V extends { size: number }>(
  map: Map<K, V>,
  key: K,
  remove: (value: V) => unknown,
): void {
  const value = map.get(key);
  if (value === undefined) return;
  remove(value);
  if (value.size === 0) map.delete(key);
}
