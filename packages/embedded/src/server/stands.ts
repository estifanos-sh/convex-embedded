import type { Value } from "convex/values";

import type { Stood } from "./batch";
import { memberKey } from "./capture";
import type { Prepared } from "../../../../docs/spec/fields/log.yaml";

interface Entry {
  readonly read: Value;
  readonly named: boolean;
}

/**
 * {@link Prepared}: what a run's records read of the held fields they do not name, by row then
 * field: the entries the run's first record was handed, and past each record those it took since,
 * so a run holds one entry a field, not one a record. A record reads a row's entries where it
 * names the row, and elsewhere only those of fields a record of the call named.
 */
export class Stands {
  readonly #rows = new Map<string, Map<string, Entry>>();

  constructor(stood: readonly Stood[] = []) {
    this.add(stood);
  }

  /** Entries from the next record on: an entry with no read is back at its row's value. */
  add(stood: readonly Stood[]): void {
    for (const { table, rowId, name, read, named } of stood) {
      const key = memberKey(table, rowId);
      const fields = this.#rows.get(key);
      if (read !== undefined) {
        const entry = { read, named: named === true };
        if (fields === undefined) this.#rows.set(key, new Map([[name, entry]]));
        else fields.set(name, entry);
      } else if (fields !== undefined) {
        fields.delete(name);
        if (fields.size === 0) this.#rows.delete(key);
      }
    }
  }

  /** The row's fields that read other than the row holds them, for a record naming `rows`. */
  get(table: string, rowId: string, rows: ReadonlySet<string>): ReadonlyMap<string, Value> {
    const key = memberKey(table, rowId);
    const out = new Map<string, Value>();
    const all = rows.has(key);
    for (const [name, { read, named }] of this.#rows.get(key) ?? [])
      if (all || named) out.set(name, read);
    return out;
  }
}
