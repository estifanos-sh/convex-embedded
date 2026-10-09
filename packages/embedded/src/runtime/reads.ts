import type { StoredDoc } from "../storage/types";
import type { ReadAuthority } from "./cache";
import type { Change } from "./change";
import type { InvalidationKey } from "./core";
import type { Interval } from "./intervals";
import type { Paged, ReadTracker, ScanPoint } from "./query";

type Matcher = (doc: StoredDoc) => boolean;

/** A read of the rows whose key on one index lies inside an interval. */
export interface Window {
  readonly index: string;
  readonly fields: readonly string[];
  readonly interval: Interval;
}

/**
 * The read set one evaluation of a watched query produced, keyed by invalidation key. A table
 * read wholesale reruns on any row of it; a point read reruns on that row; an index-bounded scan
 * or a page reruns when a written row's after image falls inside its bounds or window.
 */
export class Reads implements ReadTracker {
  readonly whole = new Set<InvalidationKey>();
  readonly docs = new Map<InvalidationKey, Set<string>>();
  readonly scans = new Map<InvalidationKey, Matcher[]>();
  /** The leading equalities of scans that have one: only a row holding the value can match. */
  readonly points = new Map<InvalidationKey, ScanPoint[]>();
  /** The scans without a leading equality, and the pages, by the interval of keys each covers. */
  readonly windows = new Map<InvalidationKey, Window[]>();
  authority: ReadAuthority | undefined;
  /** The ends the watch pinned its paginated reads at, by read. */
  ends: ReadonlyMap<string, string> | undefined;
  /** The paginated reads the evaluation made, in order. */
  readonly pages: Paged[] = [];
  /** Where each page pinned its end, by `PageCursor.page`, across the watch's peers. */
  starts: ReadonlyMap<string, string> | undefined;
  /** The pages whose pinned end a paginated read of the evaluation started at. */
  readonly anchors = new Set<string>();
  /** The collaborative fields of each table the evaluation read. */
  readonly disclosed = new Map<InvalidationKey, Set<string>>();
  /** Whether the evaluation read a hosted file whose bytes the device does not hold yet. */
  waiting = false;

  wait(): void {
    this.waiting = true;
  }

  read(key: InvalidationKey, fields: Iterable<string>): void {
    let read = this.disclosed.get(key);
    if (!read) {
      read = new Set();
      this.disclosed.set(key, read);
    }
    for (const field of fields) read.add(field);
  }

  pinned(key: string): string | undefined {
    return this.ends?.get(key);
  }

  anchor(page: string): string | undefined {
    this.anchors.add(page);
    return this.starts?.get(page);
  }

  paged(read: Paged): void {
    this.pages.push(read);
  }

  table(key: InvalidationKey): void {
    this.whole.add(key);
  }

  doc(key: InvalidationKey, id: string): void {
    let ids = this.docs.get(key);
    if (!ids) {
      ids = new Set();
      this.docs.set(key, ids);
    }
    ids.add(id);
  }

  scan(key: InvalidationKey, match: Matcher, point: ScanPoint): void {
    this.#match(key, match);
    let points = this.points.get(key);
    if (!points) {
      points = [];
      this.points.set(key, points);
    }
    points.push(point);
  }

  range(
    key: InvalidationKey,
    index: string,
    fields: readonly string[],
    interval: Interval,
    match: Matcher,
  ): void {
    this.#match(key, match);
    let windows = this.windows.get(key);
    if (!windows) {
      windows = [];
      this.windows.set(key, windows);
    }
    windows.push({ index, fields, interval });
  }

  #match(key: InvalidationKey, match: Matcher): void {
    let matchers = this.scans.get(key);
    if (!matchers) {
      matchers = [];
      this.scans.set(key, matchers);
    }
    matchers.push(match);
  }

  get tables(): Set<InvalidationKey> {
    return new Set([...this.whole, ...this.docs.keys(), ...this.scans.keys()]);
  }

  touches(key: InvalidationKey): boolean {
    return this.whole.has(key) || this.docs.has(key) || this.scans.has(key);
  }

  /** Whether `change` reaches anything this read set read. */
  hits(change: Change): boolean {
    for (const key of change.tables) if (this.touches(key)) return true;
    for (const [key, rows] of change.rows) {
      if (this.whole.has(key)) return true;
      const ids = this.docs.get(key);
      const matchers = this.scans.get(key);
      const narrowed = change.fields.get(key);
      const read = this.disclosed.get(key);
      for (const [id, doc] of rows) {
        const fields = narrowed?.get(id);
        if (fields !== undefined) {
          // Its keys did not move, so only a reader of the row that read a changed field sees it.
          if (ids?.has(id) && [...fields].some((field) => read?.has(field))) return true;
          continue;
        }
        if (ids?.has(id)) return true;
        if (doc !== undefined && matchers?.some((match) => match(doc))) return true;
      }
    }
    return false;
  }
}
