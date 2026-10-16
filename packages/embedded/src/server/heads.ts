import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import type { Value } from "convex/values";

import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "../component/bounds";
import { States } from "../component/sequenced/states";
import type { Based } from "../component/sequenced/answers";
import { Bytes } from "../component/sequenced/bytes";
import { hostedError } from "../lib/error";
import { emptyMergeValue } from "../schema/field";
import type { Kind } from "../sequence/schema";
import type { Installation } from "./installation";

/** One collaborative field of a row as a read answers it. */
export interface Held {
  readonly field: string;
  /** Its `fieldRef`: its table's, its row's lineage id's and its name's lineage key. */
  readonly ref: string;
  /** What it renders, each id inside it as the field holds it: a row's lineage id. */
  readonly value: Value;
  /** What a page that reads it discloses (§3.6): the seq it stands at, and its capability. */
  readonly seq?: number;
  readonly cap?: string;
}

/** A row's lineage id and its collaborative fields, as a read answers them. */
export interface Row {
  readonly lineage: string;
  readonly fields: readonly Held[];
}

/** Where a replicated function's reads of collaborative fields come from. */
export interface Source {
  /** Each row of `table` named, its lineage and every collaborative field it declares, by id. */
  read(table: string, rowIds: readonly string[]): Promise<ReadonlyMap<string, Row>>;
}

/**
 * Hosted reads as a query or a page reads them (protocol §3.6): every collaborative field at its
 * head, with the seq and capability the page discloses to `identity`.
 */
export class Heads implements Source {
  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly installation: Installation,
    private readonly identity: string | undefined,
  ) {}

  async read(table: string, rowIds: readonly string[]): Promise<ReadonlyMap<string, Row>> {
    const out = new Map<string, Row>();
    const rows = Heads.rows(this.installation, table, rowIds);
    // A row's rendered fields are one range in the component whatever their number, so a read
    // batch is bounded by its rows alone.
    for (const batch of Heads.batches(rows, 1)) {
      const answers = await this.ctx.runQuery(this.installation.component.sequencer.render, {
        rows: batch,
        ...(this.identity === undefined ? {} : { identity: this.identity }),
      });
      answers.forEach((answer, at) => {
        const rowId = batch[at]?.rowId;
        if (rowId === undefined) return;
        out.set(rowId, {
          lineage: answer.lineage,
          fields: answer.fields.map(({ field, ref, seq, cap, value }) => ({
            field,
            ref,
            seq,
            cap,
            value: value ?? Heads.empty(this.installation, table, field),
          })),
        });
      });
    }
    return out;
  }

  /** The rows of `table` as a component read asks for them: every collaborative field, with its kind. */
  static rows(this: void, installation: Installation, table: string, rowIds: readonly string[]) {
    const kinds = installation.kinds.get(table) ?? new Map<string, Kind>();
    const fields = [...kinds].map(([field, kind]) => ({ field, kind }));
    return rowIds.map((rowId) => ({ table, rowId, fields }));
  }

  /** Rows in the batches one component read takes: its row bound, and its field bound per row. */
  static *batches<T>(this: void, rows: readonly T[], width: number): Generator<T[]> {
    const size = Math.max(
      1,
      Math.min(MAX_MATERIALIZE_ROWS, Math.floor(MAX_MATERIALIZE_FIELDS / Math.max(1, width))),
    );
    for (let start = 0; start < rows.length; start += size) yield rows.slice(start, start + size);
  }

  /** What `B` renders: a text's value, or any other kind's state rendered. */
  static value(this: void, base: Based, kind: Kind | undefined): Value {
    if (base.text !== undefined)
      return base.marks === undefined ? base.text : { marks: base.marks, text: base.text };
    if (kind === undefined || base.state === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A field's base holds neither text nor state.");
    return States.decode(kind, Bytes.of(base.state)).render([]);
  }

  /** The value a field with no head row reads as: its kind's empty value. */
  static empty(this: void, installation: Installation, table: string, field: string): Value {
    const definition = installation.mergeFields.get(table)?.get(field);
    if (definition === undefined) return null;
    return emptyMergeValue(
      definition.kind,
      definition.kind === "text" && definition.marks === true,
    );
  }
}
