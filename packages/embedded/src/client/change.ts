import type { WatchChange } from "../storage/call";
import type { InvalidationKey } from "./core";
import type { Delivered } from "../../../../docs/spec/runtime/client.yaml";

export type CommitSource = "local" | "remote";

/** {@link Delivered} */
export interface Commit {
  readonly change: Change;
  readonly source: CommitSource;
}

/** {@link Delivered} */
export class Change {
  readonly tables = new Set<InvalidationKey>();

  static wholesale(keys: Iterable<InvalidationKey>): Change {
    const change = new Change();
    for (const key of keys) change.tables.add(key);
    return change;
  }

  /** {@link Delivered} */
  wire(): WatchChange {
    return { tables: [...this.tables], rows: [] };
  }

  // docs/engineering/lexicon.yaml, Getters
  get empty(): boolean {
    return this.tables.size === 0;
  }
}
