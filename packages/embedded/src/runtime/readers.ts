import { fieldValue } from "../schema/field";
import type { Change } from "./change";
import type { InvalidationKey } from "./core";
import { Intervals } from "./intervals";
import type { Reads, Window } from "./reads";

/**
 * The readers of each table, row, scan equality and window of index keys, so a change reaches
 * the readers whose read set can intersect its write set without visiting any other. A reader
 * reached is only a candidate: its own read set decides whether the change hits it.
 */
export class Readers<T> {
  private readonly tables = new Map<InvalidationKey, Set<T>>();
  private readonly whole = new Map<InvalidationKey, Set<T>>();
  private readonly rows = new Map<InvalidationKey, Map<string, Set<T>>>();
  private readonly points = new Map<InvalidationKey, Map<string, Map<string, Set<T>>>>();
  private readonly windows = new Map<
    InvalidationKey,
    Map<string, { fields: readonly string[]; readers: Intervals<T> }>
  >();
  /** The id each window was filed under, so the reader leaves exactly what it entered. */
  private readonly filed = new WeakMap<Window, number>();

  /** Whether no reader is filed anywhere. */
  get empty(): boolean {
    return [this.tables, this.whole, this.rows, this.points, this.windows].every(
      (map) => map.size === 0,
    );
  }

  /**
   * An equality value's identity: equal keys exactly when `Value.compare` finds the values
   * equal. Only values whose equality is their primitive identity are keyed; a scan on any other
   * is read as a range.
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

  add(reader: T, reads: Reads): void {
    this.visit(reads, (map, key) => {
      let readers = map.get(key);
      if (!readers) {
        readers = new Set();
        map.set(key, readers);
      }
      readers.add(reader);
    });
    for (const [table, windows] of reads.windows) {
      let indexes = this.windows.get(table);
      if (!indexes) {
        indexes = new Map();
        this.windows.set(table, indexes);
      }
      for (const window of windows) {
        let index = indexes.get(window.index);
        if (!index) {
          index = { fields: window.fields, readers: new Intervals<T>() };
          indexes.set(window.index, index);
        }
        this.filed.set(window, index.readers.add(reader, window.interval));
      }
    }
  }

  delete(reader: T, reads: Reads): void {
    this.visit(reads, (map, key) => {
      const readers = map.get(key);
      readers?.delete(reader);
      if (readers?.size === 0) map.delete(key);
    });
    for (const [table, windows] of reads.windows) {
      const indexes = this.windows.get(table);
      for (const window of windows) {
        const id = this.filed.get(window);
        const index = indexes?.get(window.index);
        if (id === undefined || index === undefined) continue;
        index.readers.delete(id, window.interval);
        if (index.readers.size === 0) indexes?.delete(window.index);
      }
      if (indexes?.size === 0) this.windows.delete(table);
    }
  }

  /** Adds to `into` every reader whose read set may intersect `change`. */
  reach(change: Change, into: Set<T>): void {
    for (const key of change.tables)
      for (const reader of this.tables.get(key) ?? []) into.add(reader);
    for (const [key, rows] of change.rows) {
      if (change.tables.has(key)) continue;
      for (const reader of this.whole.get(key) ?? []) into.add(reader);
      const held = this.rows.get(key);
      const points = this.points.get(key);
      const windows = this.windows.get(key);
      for (const [id, doc] of rows) {
        for (const reader of held?.get(id) ?? []) into.add(reader);
        if (doc === undefined) continue;
        for (const { fields, readers } of windows?.values() ?? [])
          readers.stab(
            fields.map((field) => fieldValue(doc, field)),
            into,
          );
        if (points === undefined) continue;
        for (const [field, values] of points) {
          const value = Readers.key(fieldValue(doc, field));
          if (value === undefined) continue;
          for (const reader of values.get(value) ?? []) into.add(reader);
        }
      }
    }
  }

  /**
   * Calls `step` with every index entry `reads` belongs in, pruning each nested map it empties;
   * `add` and `delete` walk the same entries, so a reader leaves every entry it entered.
   */
  private visit(reads: Reads, step: (map: Map<string, Set<T>>, key: string) => void): void {
    for (const table of reads.tables) step(this.tables, table);
    for (const table of reads.whole) step(this.whole, table);
    for (const [table, ids] of reads.docs) {
      const rows = this.rows.get(table) ?? new Map<string, Set<T>>();
      for (const id of ids) step(rows, id);
      if (rows.size === 0) this.rows.delete(table);
      else this.rows.set(table, rows);
    }
    for (const [table, points] of reads.points) {
      const fields = this.points.get(table) ?? new Map<string, Map<string, Set<T>>>();
      for (const { field, value } of points) {
        const key = Readers.key(value);
        const values = fields.get(field) ?? new Map<string, Set<T>>();
        if (key === undefined) step(this.whole, table);
        else step(values, key);
        if (values.size === 0) fields.delete(field);
        else fields.set(field, values);
      }
      if (fields.size === 0) this.points.delete(table);
      else this.points.set(table, fields);
    }
  }
}
