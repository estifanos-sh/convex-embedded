import type { Explicit } from "../../../../docs/spec/principles.yaml";

/** {@link Explicit} */
export class Rows<V> {
  readonly #at = new Map<string, Map<string, number>>();
  readonly #entries = new Map<number, [table: string, rowId: string, value: V]>();
  #next = 0;

  get(table: string, rowId: string): V | undefined {
    const at = this.#at.get(table)?.get(rowId);
    return at === undefined ? undefined : this.#entries.get(at)?.[2];
  }

  has(table: string, rowId: string): boolean {
    return this.#at.get(table)?.has(rowId) === true;
  }

  set(table: string, rowId: string, value: V): void {
    const rows = this.#at.get(table);
    const at = rows?.get(rowId);
    if (at !== undefined) {
      this.#entries.set(at, [table, rowId, value]);
      return;
    }
    const next = this.#next++;
    if (rows === undefined) this.#at.set(table, new Map([[rowId, next]]));
    else rows.set(rowId, next);
    this.#entries.set(next, [table, rowId, value]);
  }

  group<T>(this: Rows<T[]>, table: string, rowId: string, value: T): void {
    const grouped = this.get(table, rowId);
    if (grouped === undefined) this.set(table, rowId, [value]);
    else grouped.push(value);
  }

  delete(table: string, rowId: string): void {
    const rows = this.#at.get(table);
    const at = rows?.get(rowId);
    if (rows === undefined || at === undefined) return;
    rows.delete(rowId);
    if (rows.size === 0) this.#at.delete(table);
    this.#entries.delete(at);
  }

  clear(): void {
    this.#at.clear();
    this.#entries.clear();
  }

  get size(): number {
    return this.#entries.size;
  }

  entries(): IterableIterator<[table: string, rowId: string, value: V]> {
    return this.#entries.values();
  }

  static distinct<R extends { table: string; rowId: string }>(this: void, rows: Iterable<R>): R[] {
    const out = new Rows<R>();
    for (const row of rows) out.set(row.table, row.rowId, row);
    return [...out.entries()].map(([, , row]) => row);
  }
}
