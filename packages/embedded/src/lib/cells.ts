import { Rows } from "./rows";
import type { Explicit } from "../../../../docs/spec/principles.yaml";

/** {@link Explicit} */
export class Cells<V = true> {
  readonly #rows = new Rows<Map<string, V>>();

  set(table: string, rowId: string, name: string, value: V): void {
    const names = this.#rows.get(table, rowId);
    if (names === undefined) this.#rows.set(table, rowId, new Map([[name, value]]));
    else names.set(name, value);
  }

  add(this: Cells<true>, table: string, rowId: string, name: string): void {
    this.set(table, rowId, name, true);
  }

  get(table: string, rowId: string, name: string): V | undefined {
    return this.#rows.get(table, rowId)?.get(name);
  }

  has(table: string, rowId: string, name: string): boolean {
    return this.#rows.get(table, rowId)?.has(name) === true;
  }

  delete(table: string, rowId: string, name: string): void {
    const names = this.#rows.get(table, rowId);
    if (names === undefined) return;
    names.delete(name);
    if (names.size === 0) this.#rows.delete(table, rowId);
  }

  get size(): number {
    let size = 0;
    for (const [, , names] of this.#rows.entries()) size += names.size;
    return size;
  }

  rows(): IterableIterator<[table: string, rowId: string, names: ReadonlyMap<string, V>]> {
    return this.#rows.entries();
  }

  *entries(): Generator<[table: string, rowId: string, name: string, value: V]> {
    for (const [table, rowId, names] of this.#rows.entries())
      for (const [name, value] of names) yield [table, rowId, name, value];
  }
}
