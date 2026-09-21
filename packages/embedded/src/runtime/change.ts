import type { WriteBatch } from "../storage/types";
import type { ComponentInstancePath } from "./components";
import { invalidationKey } from "./components";
import type { InvalidationKey } from "./core";
import type { RawDoc } from "./doc";

export type CommitSource = "local" | "remote" | "cache";

/** One change that reached the store, with where it came from. */
export interface Commit {
  readonly change: Change;
  readonly source: CommitSource;
}

/**
 * What one commit changed, at the granularity the watchers can use. A table in `tables` changed
 * wholesale; a row in `rows` maps to its after image, or `undefined` when no image is known: it
 * was deleted, or only its unindexed local fields or merge history moved.
 */
export class Change {
  readonly tables = new Set<InvalidationKey>();
  readonly rows = new Map<InvalidationKey, Map<string, RawDoc | undefined>>();

  static wholesale(keys: Iterable<InvalidationKey>): Change {
    const change = new Change();
    for (const key of keys) change.tables.add(key);
    return change;
  }

  static batch(instancePath: ComponentInstancePath, batch: WriteBatch): Change {
    const change = new Change();
    for (const write of batch.docWrites) {
      change.row(invalidationKey(instancePath, write.table), write.id, {
        ...write.data,
        _id: write.id,
        _creationTime: write.creationTime,
      });
    }
    for (const row of [
      ...batch.deletes,
      ...(batch.localFieldWrites ?? []),
      ...(batch.localFieldDeletes ?? []),
      ...(batch.mergeRestores ?? []),
    ]) {
      change.row(invalidationKey(instancePath, row.table), row.id, undefined);
    }
    return change;
  }

  get empty(): boolean {
    return this.tables.size === 0 && this.rows.size === 0;
  }

  add(other: Change): void {
    for (const key of other.tables) {
      this.tables.add(key);
      this.rows.delete(key);
    }
    for (const [key, rows] of other.rows) {
      if (this.tables.has(key)) continue;
      for (const [id, doc] of rows) this.row(key, id, doc);
    }
  }

  // A known after image is kept over a later imageless change to the same row: testing a stale
  // image against a scan can only over-approximate, dropping it could miss the scan entirely.
  private row(key: InvalidationKey, id: string, doc: RawDoc | undefined): void {
    let rows = this.rows.get(key);
    if (!rows) {
      rows = new Map();
      this.rows.set(key, rows);
    }
    if (doc !== undefined || !rows.has(id)) rows.set(id, doc);
  }
}
