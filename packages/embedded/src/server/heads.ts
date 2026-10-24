import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import type { Value } from "convex/values";

import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "../component/bounds";
import type { Based } from "../component/sequenced/answers";
import { hostedError } from "../lib/error";
import { emptyMergeValue } from "../schema/field";
import type { Kind } from "../sequence/schema";
import type { Installation } from "./installation";

/** One collaborative field of a row as a read answers it. */
export interface Held {
  readonly field: string;
  /** Its `fieldRef`: its table's, its row's lineage id's and its name's lineage key. */
  readonly ref: string;
  /** What it renders, each id inside it as the field holds it: a row's lineage id; a field built. */
  readonly value?: Value;
  /**
   * What a page that reads it discloses (docs/laws/disclosure.md): the seq it stands at, and its
   * capability; neither for a field the read did not build once it has started, which a page holds
   * as a manifest.
   */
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
  /**
   * Each row of `table` named, its lineage and every collaborative field it declares, by id: the
   * value of each of `built`, and of a field this source builds whatever it is asked.
   */
  read(
    table: string,
    rowIds: readonly string[],
    built: readonly string[],
  ): Promise<ReadonlyMap<string, Row>>;
}

/** A read waiting for the render call in flight to answer. */
interface Ask {
  readonly table: string;
  readonly rowIds: readonly string[];
  readonly built: readonly string[];
  readonly answer: PromiseWithResolvers<ReadonlyMap<string, Row>>;
}

/**
 * Hosted reads as a query or a page reads them (docs/laws/component.md): every collaborative field
 * at its head, the value of each the read builds, with the seq and capability the page discloses to
 * `identity`.
 *
 * A read made while a render call is in flight waits for its answer and goes in the next call with
 * every other read of the same table and fields made meanwhile: `Promise.all` over `ctx.db.get`
 * costs a call per batch of rows, not one a row. The call's answer is the event that sends the next
 * one; no read waits for anything else, and one made with nothing in flight is sent at once.
 */
export class Heads implements Source {
  readonly #asks: Ask[] = [];
  #flying = false;

  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly installation: Installation,
    private readonly identity: string | undefined,
  ) {}

  read(
    table: string,
    rowIds: readonly string[],
    built: readonly string[],
  ): Promise<ReadonlyMap<string, Row>> {
    const answer = Promise.withResolvers<ReadonlyMap<string, Row>>();
    this.#asks.push({ table, rowIds, built, answer });
    if (!this.#flying) void this.#fly();
    return answer.promise;
  }

  async #fly(): Promise<void> {
    this.#flying = true;
    while (this.#asks.length > 0) {
      const groups = new Map<string, Ask[]>();
      for (const ask of this.#asks.splice(0)) {
        const key = JSON.stringify([ask.table, ask.built]);
        const group = groups.get(key);
        if (group === undefined) groups.set(key, [ask]);
        else group.push(ask);
      }
      for (const asks of groups.values()) {
        const [first] = asks;
        if (first === undefined) continue;
        const rowIds = [...new Set(asks.flatMap(({ rowIds }) => rowIds))];
        try {
          const out = await this.#render(first.table, rowIds, first.built);
          for (const { answer } of asks) answer.resolve(out);
        } catch (error) {
          for (const { answer } of asks) answer.reject(error);
        }
      }
    }
    this.#flying = false;
  }

  async #render(
    table: string,
    rowIds: readonly string[],
    built: readonly string[],
  ): Promise<ReadonlyMap<string, Row>> {
    const out = new Map<string, Row>();
    const rows = Heads.rows(this.installation, table, rowIds);
    const builds = new Set(built);
    // A row reads its lineage and starts, and each field it builds (`sequencer.render`).
    for (const batch of Heads.batches(rows, 1 + builds.size)) {
      const answers = await this.ctx.runQuery(this.installation.component.sequencer.render, {
        rows: batch,
        built: [...built],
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
            ...(seq === undefined ? {} : { seq }),
            ...(cap === undefined ? {} : { cap }),
            ...(builds.has(field)
              ? { value: value ?? Heads.empty(this.installation, table, field) }
              : {}),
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

  /** What `B` renders: a text's value, or the value any other kind's `B` renders. */
  static value(this: void, base: Based): Value {
    if (base.text !== undefined)
      return base.marks === undefined ? base.text : { marks: base.marks, text: base.text };
    if (base.value === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A field's base holds neither text nor value.");
    return base.value;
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
