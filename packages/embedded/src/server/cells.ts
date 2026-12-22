import { Rows } from "./rows";
import type { Explicit } from "../../../../docs/spec/principles.yaml";

/** {@link Explicit} */
export class Cells {
  readonly #rows = new Rows<Set<string>>();

  add(table: string, rowId: string, name: string): void {
    const names = this.#rows.get(table, rowId);
    if (names === undefined) this.#rows.set(table, rowId, new Set([name]));
    else names.add(name);
  }

  has(table: string, rowId: string, name: string): boolean {
    return this.#rows.get(table, rowId)?.has(name) === true;
  }

  entries(): IterableIterator<[table: string, rowId: string, names: ReadonlySet<string>]> {
    return this.#rows.entries();
  }
}
