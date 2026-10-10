import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { Value } from "convex/values";

import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "../component/bounds";
import { rich } from "../merge/shape";
import { SYNC_FIELD, decodeSync, type Sync } from "../schema/sync";
import type { Capture } from "./capture";
import type { Installation } from "./installation";

/**
 * A field an edit or insert reached, with the text it starts as when an insert seeds it, and the
 * value it renders when the write that moved it already read it back.
 */
type Edited = {
  table: string;
  rowId: string;
  field: string;
  value?: unknown;
  rendered?: Value | undefined;
};
/** A row this mutation inserted, with the id the replica that inserted it offline minted. */
type Inserted = { table: string; rowId: string; lineage?: string | undefined };
type Row = {
  table: string;
  rowId: string;
  /** The collaborative fields whose sync state the row rewrites. */
  fields: Set<string>;
  /** Those of them a group moved, whose rendered value the row keeps. */
  stored: Set<string>;
  /** Those of them whose write read back what they render. */
  rendered: Map<string, Value | undefined>;
  lineage?: string;
};
type Synced = { field: string; lineage: ArrayBuffer; moved: boolean };

/**
 * The rendered value of every collaborative field and the sync state of its row, kept in its app
 * row: each group that lands rewrites them in the mutation's transaction, so a hosted read and a
 * page answer read the row they read anyway and nothing per field, and a searched text is covered
 * by Convex's own index.
 */
export class Mirror {
  constructor(
    private readonly ctx: GenericMutationCtx<GenericDataModel>,
    private readonly installation: Installation,
    private readonly capture: Capture,
  ) {}

  /** Rewrites the copy and sync state of every field `edited` reached and every row inserted. */
  async write(edited: Iterable<Edited>, inserted: Iterable<Inserted> = []): Promise<void> {
    const rows = new Map<string, Row>();
    const row = (table: string, rowId: string) => {
      const key = `${table}\u0000${rowId}`;
      const held = rows.get(key) ?? {
        table,
        rowId,
        fields: new Set<string>(),
        stored: new Set<string>(),
        rendered: new Map<string, Value | undefined>(),
      };
      rows.set(key, held);
      return held;
    };
    for (const at of edited) {
      if (this.installation.mergeFields.get(at.table)?.has(at.field) !== true) continue;
      const held = row(at.table, at.rowId);
      held.fields.add(at.field);
      held.stored.add(at.field);
      if ("rendered" in at) held.rendered.set(at.field, at.rendered);
    }
    // An inserted row's fields all sync under the lineage its insert gave them, written or not.
    for (const at of inserted) {
      const merge = this.installation.mergeFields.get(at.table);
      const lineage = at.lineage !== undefined && at.lineage !== at.rowId ? at.lineage : undefined;
      if (lineage === undefined && (merge === undefined || merge.size === 0)) continue;
      const held = row(at.table, at.rowId);
      for (const field of merge?.keys() ?? []) held.fields.add(field);
      if (lineage !== undefined) held.lineage = lineage;
    }
    if (rows.size === 0) return;
    const reached = [...rows.values()];
    const values = await this.#render(reached);
    const synced = new Map<string, readonly Synced[]>();
    for (const batch of Mirror.#batches(reached, (at) => at.fields.size)) {
      const read = await this.ctx.runQuery(this.installation.component.protocol.sync, {
        rows: batch.map(({ table, rowId, fields }) => ({ table, rowId, fields: [...fields] })),
      });
      for (const each of read) synced.set(`${each.table}\u0000${each.rowId}`, each.fields);
    }
    for (const at of reached) {
      const key = `${at.table}\u0000${at.rowId}`;
      const id = this.ctx.db.normalizeId(at.table, at.rowId);
      // The row as the mutation last read or wrote it: its sync state is unchanged since.
      const current = id === null ? null : await this.capture.row(at.table, id);
      if (id === null || current === null) continue;
      const patch: Record<string, Value> = Object.fromEntries(
        this.capture.empties(at.table, at.rowId),
      );
      const rendered = values.get(key) ?? {};
      for (const field of at.stored) {
        const value = at.rendered.has(field) ? at.rendered.get(field) : rendered[field];
        if (value !== undefined) patch[field] = value;
      }
      patch[SYNC_FIELD] = this.#sync(decodeSync(current[SYNC_FIELD]), at, synced.get(key));
      await this.ctx.db.patch(id, patch);
      this.capture.patched(at.table, id, patch);
    }
  }

  /**
   * The rendered value of each field a row's groups moved that its write did not read back, read
   * in bounded batches.
   */
  async #render(reached: readonly Row[]): Promise<Map<string, Record<string, Value>>> {
    const values = new Map<string, Record<string, Value>>();
    // A row's fields are split into slices of what one call reads, so a row holds any number of
    // collaborative fields, as many as Convex lets a document hold.
    const unread = reached.flatMap((at) => {
      const stored = [...at.stored].filter((field) => !at.rendered.has(field));
      return Array.from(
        { length: Math.ceil(stored.length / MAX_MATERIALIZE_FIELDS) },
        (_, slice) => ({
          ...at,
          stored: new Set(
            stored.slice(slice * MAX_MATERIALIZE_FIELDS, (slice + 1) * MAX_MATERIALIZE_FIELDS),
          ),
        }),
      );
    });
    for (const batch of Mirror.#batches(unread, (at) => at.stored.size)) {
      const rendered = await this.ctx.runQuery(this.installation.component.protocol.materialize, {
        rows: batch.map(({ table, rowId, stored: fields }) => ({
          table,
          rowId,
          fields: [...fields],
          ...this.#shapes(table, [...fields]),
        })),
      });
      for (const each of rendered) {
        const key = `${each.table}\u0000${each.rowId}`;
        values.set(key, { ...values.get(key), ...each.values });
      }
    }
    return values;
  }

  /** Rows in batches the component reads at once: its row bound, and its field bound per row. */
  static *#batches(rows: readonly Row[], width: (row: Row) => number): Generator<Row[]> {
    let batch: Row[] = [];
    let fields = 0;
    for (const at of rows) {
      if (
        batch.length > 0 &&
        (batch.length === MAX_MATERIALIZE_ROWS || fields + width(at) > MAX_MATERIALIZE_FIELDS)
      ) {
        yield batch;
        batch = [];
        fields = 0;
      }
      batch.push(at);
      fields += width(at);
    }
    if (batch.length > 0) yield batch;
  }

  /** The row's sync state with each field `moved` names at this commit, and its lineage. */
  #sync(previous: Sync | undefined, at: Row, fields: readonly Synced[] = []): Sync {
    const entries = new Map((previous?.fields ?? []).map((entry) => [entry.field, entry]));
    for (const { field, lineage, moved } of fields) {
      const cursor = moved ? this.ctx.db.vars.commitTs : entries.get(field)?.cursor;
      entries.set(field, { field, lineage, ...(cursor === undefined ? {} : { cursor }) });
    }
    const lineage = at.lineage ?? previous?.lineage;
    return {
      ...(lineage === undefined ? {} : { lineage }),
      fields: [...entries.values()].sort((left, right) =>
        left.field < right.field ? -1 : left.field > right.field ? 1 : 0,
      ),
    };
  }

  /** The shapes a rich text or a document with rich parts renders by. */
  #shapes(table: string, fields: readonly string[]) {
    const merge = this.installation.mergeFields.get(table);
    const shapes = Object.fromEntries(
      fields.flatMap((field): [string, unknown][] => {
        const definition = merge?.get(field);
        if (definition?.kind === "doc" && rich(definition.shape))
          return [[field, definition.shape]];
        if (definition?.kind === "text" && definition.marks === true)
          return [[field, { kind: "text", marks: true }]];
        return [];
      }),
    );
    return Object.keys(shapes).length > 0 ? { shapes } : {};
  }
}
