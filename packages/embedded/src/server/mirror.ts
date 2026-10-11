import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { Value } from "convex/values";

import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "../component/bounds";
import { rich } from "../merge/shape";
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
  /** The collaborative fields a group moved or the insert seeded, whose copy is rewritten. */
  fields: Set<string>;
  /** Those whose value is known here: read back by their write, or seeded empty. */
  values: Map<string, Value | undefined>;
  lineage?: string;
};
type CopyRequest = {
  table: string;
  rowId: string;
  fields: string[];
  render: string[];
  values?: Record<string, Value>;
  shapes?: Record<string, unknown>;
  lineage?: string;
};
type Copied = { table: string; rowId: string; values: Record<string, Value> };

/**
 * What a hosted read of a replicated row reads, rewritten in the transaction that lands each group
 * that moves one of its fields: the row's copy in the component (each collaborative field's
 * lineage key, newest commit and rendered value), and in the app row only a searched text's
 * rendered text, the string Convex's own index reads. No other collaborative value and no
 * protocol state is kept in an app row.
 */
export class Mirror {
  constructor(
    private readonly ctx: GenericMutationCtx<GenericDataModel>,
    private readonly installation: Installation,
    private readonly capture: Capture,
  ) {}

  /**
   * The copies every field `edited` reached and every row `inserted` rewrite, in the batches one
   * call writes. A commit that lands those fields' groups writes the first in its own call, so a
   * mutation whose rows fit one batch writes nothing more for its copies.
   */
  requests(edited: Iterable<Edited>, inserted: Iterable<Inserted> = []): CopyRequest[][] {
    return this.#requests(this.#rows(edited, inserted));
  }

  /**
   * Rewrites the copy of every field `edited` reached and every row `inserted`, and each searched
   * text's string in its app row. `known` is what a commit already wrote; a batch it did not is
   * written here.
   */
  async write(
    edited: Iterable<Edited>,
    inserted: Iterable<Inserted> = [],
    known: { requests: readonly CopyRequest[]; answers: readonly Copied[] } = {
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
    for (const batch of this.#requests(reached)) {
      const found = batch.map((request) => answered.get(Mirror.#key(request)));
      const written = found.every((each) => each !== undefined)
        ? found
        : await this.ctx.runMutation(this.installation.component.protocol.copy, { rows: batch });
      for (const each of written) {
        if (each === undefined) continue;
        const key = `${each.table}\u0000${each.rowId}`;
        values.set(key, { ...values.get(key), ...each.values });
      }
    }
    for (const at of reached) {
      const searched = this.installation.searched.get(at.table);
      const fields = [...at.fields].filter((field) => searched?.has(field) === true);
      if (fields.length === 0) continue;
      const id = this.ctx.db.normalizeId(at.table, at.rowId);
      if (id === null || (await this.capture.row(at.table, id)) === null) continue;
      const rendered = values.get(`${at.table}\u0000${at.rowId}`) ?? {};
      const patch: Record<string, Value> = {};
      for (const field of fields) {
        const value = at.values.has(field) ? at.values.get(field) : rendered[field];
        if (value !== undefined) patch[field] = value;
      }
      if (Object.keys(patch).length === 0) continue;
      await this.ctx.db.patch(id, patch);
      this.capture.patched(at.table, id, patch);
    }
  }

  /** The rows whose copy `edited` and `inserted` reach, each with the fields it rewrites. */
  #rows(edited: Iterable<Edited>, inserted: Iterable<Inserted>): Row[] {
    const rows = new Map<string, Row>();
    const row = (table: string, rowId: string) => {
      const key = `${table}\u0000${rowId}`;
      const held = rows.get(key) ?? {
        table,
        rowId,
        fields: new Set<string>(),
        values: new Map<string, Value | undefined>(),
      };
      rows.set(key, held);
      return held;
    };
    for (const at of edited) {
      if (this.installation.mergeFields.get(at.table)?.has(at.field) !== true) continue;
      const held = row(at.table, at.rowId);
      held.fields.add(at.field);
      if ("rendered" in at) held.values.set(at.field, at.rendered);
    }
    // An inserted row's copy starts with every field its lineage keys, those it seeded empty
    // holding that value.
    for (const at of inserted) {
      const merge = this.installation.mergeFields.get(at.table);
      if (merge === undefined || merge.size === 0) continue;
      const held = row(at.table, at.rowId);
      for (const [field, value] of this.capture.empties(at.table, at.rowId)) {
        held.fields.add(field);
        held.values.set(field, value);
      }
      if (at.lineage !== undefined && at.lineage !== at.rowId) held.lineage = at.lineage;
    }
    return [...rows.values()];
  }

  /** Each row's copy as the component writes it, in bounded batches. */
  #requests(reached: readonly Row[]): CopyRequest[][] {
    return [
      ...Mirror.#batches(reached, (at) => this.installation.mergeFields.get(at.table)?.size ?? 0),
    ].map((batch) =>
      batch.map(({ table, rowId, fields, values, lineage }) => {
        const render = [...fields];
        const known = Object.fromEntries(
          [...values].flatMap(([field, value]): [string, Value][] =>
            value === undefined ? [] : [[field, value]],
          ),
        );
        return {
          table,
          rowId,
          fields: [...(this.installation.mergeFields.get(table)?.keys() ?? [])],
          render,
          ...(Object.keys(known).length === 0 ? {} : { values: known }),
          ...this.#shapes(
            table,
            render.filter((field) => !values.has(field)),
          ),
          ...(lineage === undefined ? {} : { lineage }),
        };
      }),
    );
  }

  /** A write, by everything it asks. */
  static #key(this: void, request: CopyRequest): string {
    return JSON.stringify([request.table, request.rowId, request.render, request.lineage]);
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
