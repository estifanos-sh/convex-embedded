import type { WatchChange } from "../storage/call";
import type { InvalidationKey } from "./core";

export type CommitSource = "local" | "remote" | "cache";

/** One change that reached the store, with where it came from. */
export interface Commit {
  readonly change: Change;
  readonly source: CommitSource;
}

/** What one commit changed: the tables it changed wholesale. */
export class Change {
  readonly tables = new Set<InvalidationKey>();

  static wholesale(keys: Iterable<InvalidationKey>): Change {
    const change = new Change();
    for (const key of keys) change.tables.add(key);
    return change;
  }

  /** The change as the core takes it. */
  wire(): WatchChange {
    return { tables: [...this.tables], rows: [] };
  }

  get empty(): boolean {
    return this.tables.size === 0;
  }
}
