import type { CachedValue } from "./cache";
import type { DocPage, StoredDoc } from "./types";
import type { Window } from "./window";

interface Held {
  ids: readonly string[];
  table: string;
  window: Window | undefined;
}

/** The pages of one index whose windows open with an equality bound, by its encoded value. */
interface Points {
  pages: Map<string, Map<string, Window>>;
  window: Window;
}

/**
 * The cached pages a written row can reach: those holding it, those of its index whose leading
 * equality bound it matches, and those whose window has no such bound. A write visits only these.
 */
export class PageIndex {
  private readonly entries = new Map<string, Held>();
  private readonly held = new Map<string, Set<string>>();
  private readonly open = new Map<string, Map<string, Window | undefined>>();
  private readonly points = new Map<string, Map<string, Points>>();

  add(key: string, entry: CachedValue<DocPage>): void {
    const { table, window } = entry;
    const ids = entry.value.docs.map((doc) => doc._id);
    this.entries.set(key, { ids, table, window });
    for (const id of ids) grow(this.held, `${table}\0${id}`, () => new Set<string>()).add(key);
    const point = window?.point;
    if (window === undefined || point === undefined) {
      grow(this.open, table, () => new Map<string, Window | undefined>()).set(key, window);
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
    const { ids, table, window } = entry;
    for (const id of ids) shrink(this.held, `${table}\0${id}`, (keys) => keys.delete(key));
    const point = window?.point;
    if (window === undefined || point === undefined) {
      shrink(this.open, table, (pages) => pages.delete(key));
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

  clear(): void {
    this.entries.clear();
    this.held.clear();
    this.open.clear();
    this.points.clear();
  }

  /** Adds to `into` every page a write of `id` in `table`, with after image `doc`, can change. */
  reach(table: string, id: string, doc: StoredDoc | undefined, into: Set<string>): void {
    for (const key of this.held.get(`${table}\0${id}`) ?? []) into.add(key);
    if (doc === undefined) return;
    for (const [key, window] of this.open.get(table) ?? []) {
      if (window === undefined || !window.misses(doc)) into.add(key);
    }
    for (const group of this.points.get(table)?.values() ?? []) {
      const head = group.window.head(doc);
      const reached = head === undefined ? [...group.pages.values()] : [group.pages.get(head)];
      for (const pages of reached) {
        for (const [key, window] of pages ?? []) if (!window.misses(doc)) into.add(key);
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
