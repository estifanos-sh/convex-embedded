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
type MirrorRequest = {
  table: string;
  rowId: string;
  fields: string[];
  render: string[];
  shapes?: Record<string, unknown>;
};
type Mirrored = { table: string; rowId: string; fields: Synced[]; values: Record<string, Value> };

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

  /**
   * The reads the copy of every field `edited` reached and every row inserted needs, in the batches
   * one call reads. A commit that lands those fields' groups answers the first in its own call, so
   * a mutation whose rows fit one batch reads nothing more for its copy.
   */
  requests(edited: Iterable<Edited>, inserted: Iterable<Inserted> = []): MirrorRequest[][] {
    return this.#requests(this.#rows(edited, inserted));
  }

  /**
   * Rewrites the copy and sync state of every field `edited` reached and every row inserted.
   * `known` is what a commit already read for them; a batch it does not answer is read here.
   */
  async write(
    edited: Iterable<Edited>,
    inserted: Iterable<Inserted> = [],
    known: { requests: readonly MirrorRequest[]; answers: readonly Mirrored[] } = {
      requests: [],
      answers: [],
    },
  ): Promise<void> {
    const reached = this.#rows(edited, inserted);
    if (reached.length === 0) return;
    const answered = new Map(
      known.requests.map((request, index) => [Mirror.#key(request), known.answers[index]]),
    );
    const values = new Map<string, Record<string, Value>>();
    const synced = new Map<string, Synced[]>();
    for (const batch of this.#requests(reached)) {
      const found = batch.map((request) => answered.get(Mirror.#key(request)));
      const read = found.every((each) => each !== undefined)
        ? found
        : await this.ctx.runQuery(this.installation.component.protocol.mirror, { rows: batch });
      for (const each of read) {
        if (each === undefined) continue;
        const key = `${each.table}\u0000${each.rowId}`;
        values.set(key, { ...values.get(key), ...each.values });
        synced.set(key, [...(synced.get(key) ?? []), ...each.fields]);
      }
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

  /** The rows `edited` and `inserted` reach, each with the fields its copy rewrites. */
  #rows(edited: Iterable<Edited>, inserted: Iterable<Inserted>): Row[] {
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
    return [...rows.values()];
  }

  /**
   * Each row's sync state, and the rendered value of each field its groups moved that its write did
   * not read back, as reads in bounded batches. A row's fields are split into slices of what one
   * call reads, so a row holds any number of collaborative fields, as many as Convex lets a
   * document hold.
   */
  #requests(reached: readonly Row[]): MirrorRequest[][] {
    const slices = reached.flatMap((at) => {
      const fields = [...at.fields];
      return Array.from(
        { length: Math.ceil(fields.length / MAX_MATERIALIZE_FIELDS) },
        (_, slice) => ({
          ...at,
          fields: new Set(
            fields.slice(slice * MAX_MATERIALIZE_FIELDS, (slice + 1) * MAX_MATERIALIZE_FIELDS),
          ),
        }),
      );
    });
    return [...Mirror.#batches(slices, (at) => at.fields.size)].map((batch) =>
      batch.map(({ table, rowId, fields, stored, rendered }) => {
        const render = [...fields].filter((field) => stored.has(field) && !rendered.has(field));
        return { table, rowId, fields: [...fields], render, ...this.#shapes(table, render) };
      }),
    );
  }

  /** A read, by everything it asks. */
  static #key(this: void, request: MirrorRequest): string {
    return JSON.stringify([
      request.table,
      request.rowId,
      request.fields,
      request.render,
      request.shapes,
    ]);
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
