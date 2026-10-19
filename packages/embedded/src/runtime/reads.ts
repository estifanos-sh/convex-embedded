import type { Lease } from "./objects";
import type { ReadEnd, ReadMatch, ReadPoint, ReadSet, ReadWindow } from "../storage/call";
import { encodeScalar } from "../storage/shape";
import type { ReadAuthority } from "./cache";
import type { InvalidationKey } from "./core";
import type { End, Interval } from "./intervals";
import type { Paged, ReadTracker, ScanMatch, ScanPoint } from "./query";

/** A read of the rows whose key on one index lies inside an interval, and its whole predicate. */
export interface Window {
  readonly index: string;
  readonly fields: readonly string[];
  readonly interval: Interval;
  readonly match: ScanMatch;
}

/** A scan with a leading equality, and its whole predicate. */
export interface Point extends ScanPoint {
  readonly match: ScanMatch;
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
  /** Where each page pinned its end, by `Answer.pin`, across the watch's peers. */
  starts: ReadonlyMap<string, string> | undefined;
  /** The pages whose pinned end a paginated read of the evaluation started at. */
  readonly anchors = new Set<string>();
  /** The collaborative fields of each table the evaluation read. */
  readonly disclosed = new Map<InvalidationKey, Set<string>>();
  /** Whether the evaluation read a hosted file whose bytes the device does not hold yet. */
  waiting = false;
  /** What holds the local URLs the evaluation was handed (`Objects.open`). */
  readonly lease: Lease | undefined;

  constructor(lease?: Lease) {
    this.lease = lease;
  }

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

  scan(key: InvalidationKey, match: ScanMatch, point: ScanPoint): void {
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
    match: ScanMatch,
  ): void {
    let windows = this.windows.get(key);
    if (!windows) {
      windows = [];
      this.windows.set(key, windows);
    }
    windows.push({ index, fields, interval, match });
  }

  /**
   * What the core matches commits against: a read it cannot name by index keys (an endpoint no
   * column holds) reads its table whole.
   */
  wire(): ReadSet {
    const whole = new Set(this.whole);
    const points: ReadPoint[] = [];
    const windows: ReadWindow[] = [];
    for (const [table, scans] of this.points) {
      for (const { field, value, match } of scans) {
        const scalar = encodeScalar(value);
        const matcher = encodeMatch(match);
        if (scalar === undefined || matcher === undefined) whole.add(table);
        else points.push({ table, field, value: scalar, match: matcher });
      }
    }
    for (const [table, ranges] of this.windows) {
      for (const { index, fields, interval, match } of ranges) {
        const lower = encodeEnd(interval.lower);
        const upper = encodeEnd(interval.upper);
        const matcher = encodeMatch(match);
        if (lower === null || upper === null || matcher === undefined) {
          whole.add(table);
          continue;
        }
        windows.push({
          table,
          index,
          fields: [...fields],
          ...(lower === undefined ? {} : { lower }),
          ...(upper === undefined ? {} : { upper }),
          match: matcher,
        });
      }
    }
    return {
      whole: [...whole],
      docs: [...this.docs].map(([table, ids]) => ({ table, ids: [...ids] })),
      disclosed: [...this.disclosed].map(([table, fields]) => ({ table, fields: [...fields] })),
      points,
      windows,
    };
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

/** An end as the core files it; `null` when a key part is no column value. */
function encodeEnd(end: End | undefined): ReadEnd | undefined | null {
  if (end === undefined) return undefined;
  const key = end.key.map((part) => encodeScalar(part));
  const scalars = key.filter((part) => part !== undefined);
  return scalars.length === key.length ? { key: scalars, after: end.side === 1 } : null;
}

function encodeMatch(match: ScanMatch): ReadMatch | undefined {
  const bounds: ReadMatch["bounds"] = [];
  for (const bound of match.bounds) {
    if (bound.kind === "eq") {
      const value = encodeScalar(bound.value);
      if (value === undefined) return undefined;
      bounds.push({ kind: "eq", value });
      continue;
    }
    const lower = bound.lowerInclusive === undefined ? undefined : encodeScalar(bound.lower);
    const upper = bound.upperInclusive === undefined ? undefined : encodeScalar(bound.upper);
    if (
      (bound.lowerInclusive !== undefined && lower === undefined) ||
      (bound.upperInclusive !== undefined && upper === undefined)
    )
      return undefined;
    bounds.push({
      kind: "range",
      ...(lower === undefined ? {} : { lower }),
      lowerInclusive: bound.lowerInclusive === true,
      ...(upper === undefined ? {} : { upper }),
      upperInclusive: bound.upperInclusive === true,
    });
  }
  return { fields: [...match.fields], bounds };
}
