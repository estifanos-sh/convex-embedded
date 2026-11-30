import type { Value } from "convex/values";

import type { Stood } from "./batch";
import { memberKey } from "./capture";
import type { Prepared } from "../../../../docs/spec/fields/log.yaml";

/**
 * {@link Prepared}: what each held field reads in a run's records where the record does not name
 * it, by row then field: the entries the run began with, and past each record those of the fields
 * the call's records moved, so a run holds one entry a field, not one a record.
 */
export class Stands {
  readonly #rows = new Map<string, Map<string, Value>>();

  constructor(stood: readonly Stood[] = []) {
    this.add(stood);
  }

  /** Entries from the next record on: an entry with no read is back at its row's value. */
  add(stood: readonly Stood[]): void {
    for (const { table, rowId, name, read } of stood) {
      const key = memberKey(table, rowId);
      const fields = this.#rows.get(key);
      if (read !== undefined) {
        if (fields === undefined) this.#rows.set(key, new Map([[name, read]]));
        else fields.set(name, read);
      } else if (fields !== undefined) {
        fields.delete(name);
        if (fields.size === 0) this.#rows.delete(key);
      }
    }
  }

  /** The row's fields that read other than the row holds them. */
  get(table: string, rowId: string): ReadonlyMap<string, Value> | undefined {
    return this.#rows.get(memberKey(table, rowId));
  }
}
