import type { Explicit } from "../../../../docs/spec/principles.yaml";

/** {@link Explicit} */
export class Rows<V> {
  readonly #at = new Map<string, Map<string, number>>();
  readonly #entries: [table: string, rowId: string, value: V][] = [];

  get(table: string, rowId: string): V | undefined {
    const at = this.#at.get(table)?.get(rowId);
    return at === undefined ? undefined : this.#entries[at]?.[2];
  }

  has(table: string, rowId: string): boolean {
    return this.#at.get(table)?.has(rowId) === true;
  }

  set(table: string, rowId: string, value: V): void {
    const rows = this.#at.get(table);
    const at = rows?.get(rowId);
    if (at !== undefined) {
      this.#entries[at] = [table, rowId, value];
      return;
    }
    if (rows === undefined) this.#at.set(table, new Map([[rowId, this.#entries.length]]));
    else rows.set(rowId, this.#entries.length);
    this.#entries.push([table, rowId, value]);
  }

  get size(): number {
    return this.#entries.length;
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
