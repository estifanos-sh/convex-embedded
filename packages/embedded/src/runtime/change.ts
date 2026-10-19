import type { RunFinished } from "../storage/call";
import type { WatchChange, WatchedDoc } from "../storage/call";
import { decodeDoc, encodeDocData } from "../storage/shape";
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

  /**
   * What a run's commit changed: each row it wrote, with its plain fields, or deleted, and each
   * system table its effects wrote (its jobs, id mappings and files), wholesale.
   */
  static run(finished: Pick<RunFinished, "changes" | "changedTables">): Change {
    const change = new Change();
    for (const row of finished.changes) {
      const doc = row.op === "write" ? decodeDoc(row.row) : undefined;
      change.row(
        row.table,
        row.id,
        doc,
        row.fields === undefined ? undefined : new Set(row.fields),
      );
    }
    for (const table of finished.changedTables)
      if (table.startsWith("_")) change.add(Change.wholesale([table]));
    return change;
  }

  /** The change as the core takes it: each row with the image it is matched by. */
  wire(): WatchChange {
    const rows: WatchedDoc[] = [];
    for (const [table, byId] of this.rows) {
      const narrowed = this.fields.get(table);
      for (const [id, doc] of byId) {
        const fields = narrowed?.get(id);
        rows.push({
          table,
          id,
          ...(doc === undefined ? {} : { doc: encodeDocData(doc) }),
          ...(fields === undefined ? {} : { fields: [...fields] }),
        });
      }
    }
    return { tables: [...this.tables], rows };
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
