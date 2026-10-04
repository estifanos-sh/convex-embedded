import type { StoredDoc } from "../storage/types";
import type { ReadAuthority } from "./cache";
import type { Change } from "./change";
import type { InvalidationKey } from "./core";
import type { Paged, ReadTracker, ScanPoint } from "./query";

type Matcher = (doc: StoredDoc) => boolean;

/**
 * The read set one evaluation of a watched query produced, keyed by invalidation key. A table
 * read wholesale reruns on any row of it; a point read reruns on that row; an index-bounded scan
 * reruns when a written row's after image falls inside its bounds.
 */
export class Reads implements ReadTracker {
  readonly whole = new Set<InvalidationKey>();
  readonly docs = new Map<InvalidationKey, Set<string>>();
  readonly scans = new Map<InvalidationKey, Matcher[]>();
  /** The leading equalities of scans that have one: only a row holding the value can match. */
  readonly points = new Map<InvalidationKey, ScanPoint[]>();
  /** Tables with a scan that has no leading equality, so any written row may match it. */
  readonly ranges = new Set<InvalidationKey>();
  authority: ReadAuthority | undefined;
  /** The ends the watch pinned its paginated reads at, by read. */
  ends: ReadonlyMap<string, string> | undefined;
  /** The paginated reads the evaluation made, in order. */
  readonly pages: Paged[] = [];
  /** Where each page pinned its end, by `PageCursor.page`, across the watch's peers. */
  starts: ReadonlyMap<string, string> | undefined;
  /** The pages whose pinned end a paginated read of the evaluation started at. */
  readonly anchors = new Set<string>();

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

  scan(key: InvalidationKey, match: Matcher, point?: ScanPoint): void {
    let matchers = this.scans.get(key);
    if (!matchers) {
      matchers = [];
      this.scans.set(key, matchers);
    }
    matchers.push(match);
    if (point === undefined) {
      this.ranges.add(key);
      return;
    }
    let points = this.points.get(key);
    if (!points) {
      points = [];
      this.points.set(key, points);
    }
    points.push(point);
  }

  get tables(): Set<InvalidationKey> {
    return new Set([...this.whole, ...this.docs.keys(), ...this.scans.keys()]);
  }

  touches(key: InvalidationKey): boolean {
    return this.whole.has(key) || this.docs.has(key) || this.scans.has(key);
  }

  /**
   * The changed rows this read set already held: `undefined` when the result's shape may move,
   * empty when nothing it read changed.
   */
  changed(change: Change): Set<string> | undefined {
    for (const key of change.tables) if (this.touches(key)) return undefined;
    const out = new Set<string>();
    for (const [key, rows] of change.rows) {
      if (this.whole.has(key)) return undefined;
      const ids = this.docs.get(key);
      const matchers = this.scans.get(key);
      for (const [id, doc] of rows) {
        if (ids?.has(id)) out.add(id);
        else if (doc !== undefined && matchers?.some((match) => match(doc))) return undefined;
      }
    }
    return out;
  }
}
