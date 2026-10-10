import type { StoredDoc } from "../storage/types";
import type { ReadAuthority } from "./cache";
import type { InvalidationKey } from "./core";
import type { Interval } from "./intervals";
import type { Paged, ReadTracker, ScanPoint } from "./query";

export type Matcher = (doc: StoredDoc) => boolean;

/** A read of the rows whose key on one index lies inside an interval, and its whole predicate. */
export interface Window {
  readonly index: string;
  readonly fields: readonly string[];
  readonly interval: Interval;
  readonly match: Matcher;
}

/** A scan with a leading equality, and its whole predicate. */
export interface Point extends ScanPoint {
  readonly match: Matcher;
}

/** Where a run in flight files each table it touches, as it touches it. */
export interface Flight {
  touch(reads: Reads, key: InvalidationKey): void;
}

/**
 * The read set one evaluation of a watched query produced, keyed by invalidation key. A table
 * read wholesale reruns on any row of it; a point read reruns on that row; an index-bounded scan
 * or a page reruns when a written row's after image falls inside its bounds or window.
 */
export class Reads implements ReadTracker {
  readonly whole = new Set<InvalidationKey>();
  readonly docs = new Map<InvalidationKey, Set<string>>();
  /** The scans with a leading equality: only a row holding the value can match. */
  readonly points = new Map<InvalidationKey, Point[]>();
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
  /** The local files whose object URLs the evaluation handed out. */
  readonly urls = new Set<string>();
  /** Whether a live watch holds `urls` (`Objects.hold`) until these reads are replaced. */
  holding = false;

  constructor(private readonly flight?: Flight) {}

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

  url(local: string): void {
    this.urls.add(local);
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
    this.flight?.touch(this, key);
    this.whole.add(key);
  }

  doc(key: InvalidationKey, id: string): void {
    this.flight?.touch(this, key);
    let ids = this.docs.get(key);
    if (!ids) {
      ids = new Set();
      this.docs.set(key, ids);
    }
    ids.add(id);
  }

  scan(key: InvalidationKey, match: Matcher, point: ScanPoint): void {
    this.flight?.touch(this, key);
    let points = this.points.get(key);
    if (!points) {
      points = [];
      this.points.set(key, points);
    }
    points.push({ field: point.field, value: point.value, match });
  }

  range(
    key: InvalidationKey,
    index: string,
    fields: readonly string[],
    interval: Interval,
    match: Matcher,
  ): void {
    this.flight?.touch(this, key);
    let windows = this.windows.get(key);
    if (!windows) {
      windows = [];
      this.windows.set(key, windows);
    }
    windows.push({ index, fields, interval, match });
  }

  get tables(): Set<InvalidationKey> {
    return new Set([
      ...this.whole,
      ...this.docs.keys(),
      ...this.points.keys(),
      ...this.windows.keys(),
    ]);
  }
}
