import { fieldValue } from "../schema/field";
import type { Change } from "./change";
import type { InvalidationKey } from "./core";
import { type Interval, Intervals } from "./intervals";
import type { Matcher, Point, Reads, Window } from "./reads";

/** One scan or page a reader made, filed with the predicate that decides whether a row hits it. */
interface Filed<T> {
  readonly reader: T;
  readonly match: Matcher;
}

/**
 * The readers of each table, row, scan equality and window of index keys, so a change reaches
 * exactly the readers its write set hits without visiting any other: each entry carries what
 * decides a hit on it, the reader's disclosed fields for a row and the scan's predicate for an
 * equality or a window.
 */
export class Readers<T> {
  private readonly tables = new Map<InvalidationKey, Set<T>>();
  private readonly whole = new Map<InvalidationKey, Set<T>>();
  /**
   * The readers of each table read wholesale by each collaborative field they disclosed of it: a
   * change to some of a row's collaborative fields moves no key, so only these see it.
   */
  private readonly wholeFields = new Map<InvalidationKey, Map<string, Set<T>>>();
  private readonly rows = new Map<InvalidationKey, Map<string, Set<T>>>();
  /**
   * The readers of each row by each collaborative field they disclosed of its table, so a change
   * to some of a row's collaborative fields reaches exactly the readers of those fields.
   */
  private readonly fields = new Map<InvalidationKey, Map<string, Map<string, Set<T>>>>();
  private readonly points = new Map<
    InvalidationKey,
    Map<string, Map<string, Map<Point, Filed<T>>>>
  >();
  private readonly windows = new Map<
    InvalidationKey,
    Map<string, { fields: readonly string[]; readers: Intervals<Filed<T>> }>
  >();
  /** The id each window, or equality read as one, was filed under, so it leaves exactly that. */
  private readonly filed = new WeakMap<Window | Point, number>();

  /**
   * An equality value's identity: equal keys exactly when `Value.compare` finds the values
   * equal. Only values whose equality is their primitive identity are keyed; a scan on any other
   * is filed as the one-key interval holding its value, which `Value.compare` decides.
   */
  private static key(value: unknown): string | undefined {
    switch (typeof value) {
      case "string":
        return `s${value}`;
      case "boolean":
        return `b${value}`;
      case "bigint":
        return `i${value}`;
      default:
        return value === null ? "n" : undefined;
    }
  }

  /** The index an unkeyed equality on `field` is filed under; no index name starts with NUL. */
  private static equality(field: string): string {
    return `\0${field}`;
  }

  private static only(value: unknown): Interval {
    return { lower: { key: [value], side: -1 }, upper: { key: [value], side: 1 } };
  }

  add(reader: T, reads: Reads): void {
    for (const table of reads.tables) Readers.enter(this.tables, table, reader);
    for (const table of reads.whole) {
      Readers.enter(this.whole, table, reader);
      const disclosed = reads.disclosed.get(table);
      if (disclosed === undefined) continue;
      let byField = this.wholeFields.get(table);
      if (byField === undefined) this.wholeFields.set(table, (byField = new Map()));
      for (const field of disclosed) Readers.enter(byField, field, reader);
    }
    for (const [table, ids] of reads.docs) {
      let rows = this.rows.get(table);
      if (rows === undefined) this.rows.set(table, (rows = new Map()));
      const disclosed = reads.disclosed.get(table);
      let byRow = this.fields.get(table);
      if (disclosed !== undefined && byRow === undefined)
        this.fields.set(table, (byRow = new Map()));
      for (const id of ids) {
        let held = rows.get(id);
        if (held === undefined) rows.set(id, (held = new Set()));
        held.add(reader);
        if (disclosed === undefined || byRow === undefined) continue;
        let byField = byRow.get(id);
        if (byField === undefined) byRow.set(id, (byField = new Map()));
        for (const field of disclosed) {
          let readers = byField.get(field);
          if (readers === undefined) byField.set(field, (readers = new Set()));
          readers.add(reader);
        }
      }
    }
    for (const [table, points] of reads.points) {
      for (const point of points) {
        const key = Readers.key(point.value);
        const filed = { reader, match: point.match };
        if (key === undefined) {
          const index = this.index(table, Readers.equality(point.field), [point.field]);
          this.filed.set(point, index.add(filed, Readers.only(point.value)));
          continue;
        }
        let fields = this.points.get(table);
        if (fields === undefined) this.points.set(table, (fields = new Map()));
        let values = fields.get(point.field);
        if (values === undefined) fields.set(point.field, (values = new Map()));
        let entries = values.get(key);
        if (entries === undefined) values.set(key, (entries = new Map()));
        entries.set(point, filed);
      }
    }
    for (const [table, windows] of reads.windows) {
      for (const window of windows) {
        const index = this.index(table, window.index, window.fields);
        this.filed.set(window, index.add({ reader, match: window.match }, window.interval));
      }
    }
  }

  delete(reader: T, reads: Reads): void {
    for (const table of reads.tables) Readers.leave(this.tables, table, reader);
    for (const table of reads.whole) {
      Readers.leave(this.whole, table, reader);
      const byField = this.wholeFields.get(table);
      if (byField === undefined) continue;
      for (const field of reads.disclosed.get(table) ?? []) Readers.leave(byField, field, reader);
      if (byField.size === 0) this.wholeFields.delete(table);
    }
    for (const [table, ids] of reads.docs) {
      const rows = this.rows.get(table);
      if (rows === undefined) continue;
      const disclosed = reads.disclosed.get(table);
      const byRow = this.fields.get(table);
      for (const id of ids) {
        const held = rows.get(id);
        held?.delete(reader);
        if (held?.size === 0) rows.delete(id);
        const byField = byRow?.get(id);
        if (disclosed === undefined || byField === undefined) continue;
        for (const field of disclosed) {
          const readers = byField.get(field);
          readers?.delete(reader);
          if (readers?.size === 0) byField.delete(field);
        }
        if (byField.size === 0) byRow?.delete(id);
      }
      if (rows.size === 0) this.rows.delete(table);
      if (byRow?.size === 0) this.fields.delete(table);
    }
    for (const [table, points] of reads.points) {
      for (const point of points) {
        const key = Readers.key(point.value);
        if (key === undefined) {
          this.unfile(table, Readers.equality(point.field), point, Readers.only(point.value));
          continue;
        }
        const fields = this.points.get(table);
        const values = fields?.get(point.field);
        const entries = values?.get(key);
        entries?.delete(point);
        if (entries?.size === 0) values?.delete(key);
        if (values?.size === 0) fields?.delete(point.field);
        if (fields?.size === 0) this.points.delete(table);
      }
    }
    for (const [table, windows] of reads.windows) {
      for (const window of windows) this.unfile(table, window.index, window, window.interval);
    }
  }

  /**
   * Whether a change to a row of `table` needs the row's after image to reach its readers: some
   * reader scanned or paged it, and so is hit only when the row's keys fall inside its read.
   */
  stabs(table: InvalidationKey): boolean {
    return this.windows.has(table) || this.points.has(table);
  }

  /** Adds to `into` every reader whose read set `change` hits. */
  reach(change: Change, into: Set<T>): void {
    for (const key of change.tables)
      for (const reader of this.tables.get(key) ?? []) into.add(reader);
    const stabbed = new Set<Filed<T>>();
    for (const [key, rows] of change.rows) {
      if (change.tables.has(key)) continue;
      const held = this.rows.get(key);
      const byRow = this.fields.get(key);
      const wholeBy = this.wholeFields.get(key);
      const points = this.points.get(key);
      const windows = this.windows.get(key);
      const narrowed = change.fields.get(key);
      let keyed = false;
      for (const [id, doc] of rows) {
        const fields = narrowed?.get(id);
        if (fields !== undefined) {
          // Its keys did not move, so only a reader that read a changed field sees it.
          const byField = byRow?.get(id);
          for (const field of fields) {
            for (const reader of byField?.get(field) ?? []) into.add(reader);
            for (const reader of wholeBy?.get(field) ?? []) into.add(reader);
          }
          continue;
        }
        if (!keyed) {
          keyed = true;
          for (const reader of this.whole.get(key) ?? []) into.add(reader);
        }
        for (const reader of held?.get(id) ?? []) into.add(reader);
        if (doc === undefined) continue;
        stabbed.clear();
        for (const index of windows?.values() ?? [])
          index.readers.stab(
            index.fields.map((field) => fieldValue(doc, field)),
            stabbed,
          );
        for (const [field, values] of points ?? []) {
          const value = Readers.key(fieldValue(doc, field));
          if (value === undefined) continue;
          for (const filed of values.get(value)?.values() ?? []) stabbed.add(filed);
        }
        for (const { reader, match } of stabbed)
          if (!into.has(reader) && match(doc)) into.add(reader);
      }
    }
  }

  private index(
    table: InvalidationKey,
    name: string,
    fields: readonly string[],
  ): Intervals<Filed<T>> {
    let indexes = this.windows.get(table);
    if (indexes === undefined) this.windows.set(table, (indexes = new Map()));
    let index = indexes.get(name);
    if (index === undefined) indexes.set(name, (index = { fields, readers: new Intervals() }));
    return index.readers;
  }

  private unfile(
    table: InvalidationKey,
    name: string,
    entry: Window | Point,
    interval: Interval,
  ): void {
    const indexes = this.windows.get(table);
    const index = indexes?.get(name);
    const id = this.filed.get(entry);
    if (index === undefined || id === undefined) return;
    index.readers.delete(id, interval);
    if (index.readers.size === 0) indexes?.delete(name);
    if (indexes?.size === 0) this.windows.delete(table);
  }

  private static enter<T>(
    map: Map<InvalidationKey, Set<T>>,
    key: InvalidationKey,
    reader: T,
  ): void {
    let readers = map.get(key);
    if (readers === undefined) map.set(key, (readers = new Set()));
    readers.add(reader);
  }

  private static leave<T>(
    map: Map<InvalidationKey, Set<T>>,
    key: InvalidationKey,
    reader: T,
  ): void {
    const readers = map.get(key);
    readers?.delete(reader);
    if (readers?.size === 0) map.delete(key);
  }
}
