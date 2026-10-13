import type { WriteBatch } from "../storage/types";
import type { InvalidationKey } from "./core";
import type { StoredDoc } from "../storage/types";

export type CommitSource = "local" | "remote" | "cache";

/** One change that reached the store, with where it came from. */
export interface Commit {
  readonly change: Change;
  readonly source: CommitSource;
}

/**
 * What one commit changed, at the granularity the watchers can use. A table in `tables` changed
 * wholesale and has no entry in `rows`, which a reader of either relies on; a row in `rows` maps
 * to its after image, or `undefined` when no image is known: it was deleted, or only its
 * unindexed local fields or merge history moved.
 */
export class Change {
  readonly tables = new Set<InvalidationKey>();
  readonly rows = new Map<InvalidationKey, Map<string, StoredDoc | undefined>>();
  /**
   * The rows of `rows` whose change was only to these collaborative fields, which moves none of
   * their index keys: a reader that read none of the fields reads the row as it stood.
   */
  readonly fields = new Map<InvalidationKey, Map<string, ReadonlySet<string>>>();

  static wholesale(keys: Iterable<InvalidationKey>): Change {
    const change = new Change();
    for (const key of keys) change.tables.add(key);
    return change;
  }

  static batch(batch: WriteBatch): Change {
    const change = new Change();
    const merged = new Set((batch.mergeOnlyIds ?? []).map((row) => `${row.table}\0${row.id}`));
    const edited = new Map<string, Set<string>>();
    for (const write of batch.fieldWrites ?? []) {
      const key = `${write.table}\0${write.id}`;
      if (!merged.has(key)) continue;
      let fields = edited.get(key);
      if (fields === undefined) edited.set(key, (fields = new Set()));
      fields.add(write.field);
    }
    for (const write of batch.docWrites) {
      change.row(
        write.table,
        write.id,
        { ...write.data, _id: write.id, _creationTime: write.creationTime },
        edited.get(`${write.table}\0${write.id}`),
      );
    }
    for (const row of batch.deletes) {
      change.row(row.table, row.id, undefined);
    }
    change.add(Change.effects(batch));
    return change;
  }

  /** The system tables a batch's effects beside its rows change, as the store reports them. */
  static effects(batch: WriteBatch): Change {
    const change = new Change();
    if (batch.schedules?.length || batch.cancels?.length || batch.completes !== undefined)
      change.tables.add("_scheduled_jobs");
    if (batch.idMappings?.length) change.tables.add("_id_mappings");
    return change;
  }

  get empty(): boolean {
    return this.tables.size === 0 && this.rows.size === 0;
  }

  add(other: Change): void {
    for (const key of other.tables) {
      this.tables.add(key);
      this.rows.delete(key);
      this.fields.delete(key);
    }
    for (const [key, rows] of other.rows) {
      if (this.tables.has(key)) continue;
      for (const [id, doc] of rows) this.row(key, id, doc, other.fields.get(key)?.get(id));
    }
  }

  /**
   * Records a changed row: `fields` names the collaborative fields that alone changed, and is
   * left out for a change to the row as a whole, which a later field change never narrows. A
   * known after image is kept over a later imageless change to the same row: testing a stale
   * image against a scan can only over-approximate, dropping it could miss the scan entirely.
   */
  row(
    key: InvalidationKey,
    id: string,
    doc: StoredDoc | undefined,
    fields?: ReadonlySet<string>,
  ): void {
    let rows = this.rows.get(key);
    if (!rows) {
      rows = new Map();
      this.rows.set(key, rows);
    }
    const known = rows.has(id);
    if (doc !== undefined || !known) rows.set(id, doc);
    const narrowed = this.fields.get(key);
    const held = narrowed?.get(id);
    if (fields === undefined || (known && held === undefined)) {
      narrowed?.delete(id);
      return;
    }
    if (narrowed === undefined) {
      this.fields.set(key, new Map([[id, new Set(fields)]]));
      return;
    }
    narrowed.set(id, held === undefined ? new Set(fields) : new Set([...held, ...fields]));
  }
}
