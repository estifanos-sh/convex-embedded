import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import { ConvexError, type Infer, type Value } from "convex/values";

import { MAX_MATERIALIZE_FIELDS, MAX_MATERIALIZE_ROWS } from "../component/bounds";
import { Meter } from "../component/meter";
import type { Based } from "../component/sequenced/answers";
import type { placedValidator } from "../component/sequenced/snapshots";
import { hostedError } from "../lib/error";
import { Limit, type Metric, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { emptyMergeValue } from "../schema/field";
import type { Kind } from "../sequence/schema";
import { Identities } from "./identities";
import type { Installation } from "./installation";
import type { Capability, Started } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Answers, Hosted } from "../../../../docs/spec/storage/component/rendered.md";
import type { Span } from "../../../../docs/spec/sync/pages.yaml";
import type { Carried } from "../../../../docs/spec/fields/feeds.yaml";

export type Opened = Infer<typeof placedValidator>;

/** One collaborative field of a row as a read answers it. */
export interface Held {
  readonly field: string;
  /** Its `fieldRef`: its table's, its row's lineage id's and its name's lineage key. */
  readonly ref: string;
  /** What it renders, each id inside it as the field holds it: a row's lineage id; a field built. */
  readonly value?: Value;
  /**
   * What a page that reads it discloses ({@link Capability}, {@link Started}): the seq it stands at, and its
   * capability; neither for a field the read did not build once it has started, which a page holds
   * as a manifest.
   */
  readonly seq?: number;
  readonly cap?: string;
  /** {@link Carried} */
  readonly opened?: Opened;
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
    partial?: boolean,
    returned?: readonly string[],
  ): Promise<ReadonlyMap<string, Row>>;
}

/** A read waiting for the render call in flight to answer. */
interface Ask {
  readonly table: string;
  readonly rowIds: readonly string[];
  readonly built: readonly string[];
  readonly returned: readonly string[];
  /** Whether a prefix of the rows answers it, where the transaction could take no more. */
  readonly partial: boolean;
  readonly answer: PromiseWithResolvers<ReadonlyMap<string, Row>>;
}

/**
 * Hosted reads as a query or a page reads them ({@link Hosted}, {@link Answers}): every collaborative field
 * at its head, the value of each the read builds, with the seq and capability the page discloses to
 * `identity`.
 *
 * A read made while a render call is in flight waits for its answer and goes in the next call with
 * every other read of the same table and fields made meanwhile: `Promise.all` over `ctx.db.get`
 * costs a call per batch of rows, not one a row. The call's answer is the event that sends the next
 * one; no read waits for anything else, and one made with nothing in flight is sent at once. One
 * call renders every row it can (`sequencer.render`); where the transaction could take no more
 * rows a `partial` read answers the prefix rendered, and any other is refused with Convex's text.
 *
 * What the render calls spend is the deployment's own work for the rows a run read, which the
 * device's run of the same query does not count (its store holds the values), so a page's run
 * holds its handler to `PAGE_LIMITS` without it ({@link spent}).
 */
export class Heads implements Source {
  readonly #asks: Ask[] = [];
  #flying = false;
  readonly #meter: Meter;
  #spent: Partial<Usage> = {};
  /**
   * The caller's identity, read at the first render: a run that renders no field observes none,
   * so Convex caches it for every caller ({@link Span}).
   */
  #identity: Promise<string | undefined> | undefined;

  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery" | "meta" | "auth">,
    private readonly installation: Installation,
    private readonly carry?: ArrayBuffer,
  ) {
    this.#meter = new Meter(ctx);
  }

  /** What the render calls spent of each metric. */
  get spent(): Partial<Usage> {
    return this.#spent;
  }

  read(
    table: string,
    rowIds: readonly string[],
    built: readonly string[],
    partial = false,
    returned: readonly string[] = [],
  ): Promise<ReadonlyMap<string, Row>> {
    const answer = Promise.withResolvers<ReadonlyMap<string, Row>>();
    this.#asks.push({ table, rowIds, built, returned, partial, answer });
    if (!this.#flying) void this.#fly();
    return answer.promise;
  }

  async #fly(): Promise<void> {
    this.#flying = true;
    while (this.#asks.length > 0) {
      const groups = new Map<string, Ask[]>();
      for (const ask of this.#asks.splice(0)) {
        const key = JSON.stringify([ask.table, ask.built, ask.returned, ask.partial]);
        const group = groups.get(key);
        if (group === undefined) groups.set(key, [ask]);
        else group.push(ask);
      }
      for (const asks of groups.values()) {
        const [first] = asks;
        if (first === undefined) continue;
        const rowIds = [...new Set(asks.flatMap(({ rowIds }) => rowIds))];
        try {
          const out = await this.#render(
            first.table,
            rowIds,
            first.built,
            first.returned,
            first.partial,
          );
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
    returned: readonly string[],
    partial: boolean,
  ): Promise<ReadonlyMap<string, Row>> {
    const out = new Map<string, Row>();
    const builds = new Set(built);
    let rows = Heads.rows(this.installation, table, rowIds);
    this.#identity ??= Identities.of(this.ctx);
    const identity = await this.#identity;
    while (rows.length > 0) {
      const asked = rows.slice(0, LIMITS.arrayItems);
      const before = await this.#meter.used();
      const answered = await this.ctx.runQuery(this.installation.component.sequencer.render, {
        rows: asked,
        built: [...built],
        ...(returned.length === 0 ? {} : { returned: [...returned] }),
        ...(identity === undefined ? {} : { identity }),
        ...(this.carry === undefined
          ? {}
          : { carry: { writer: this.carry, ids: this.installation.idFields } }),
      });
      const after = await this.#meter.used();
      const spent: Partial<Record<Metric, number>> = {};
      for (const metric of Limit.METRICS) spent[metric] = after[metric] - before[metric];
      this.#spent = Meter.plus(this.#spent, spent);
      answered.rows.forEach((answer, at) => {
        const rowId = asked[at]?.rowId;
        if (rowId === undefined) return;
        out.set(rowId, {
          lineage: answer.lineage,
          fields: answer.fields.map(({ field, ref, seq, cap, value, opened }) => ({
            field,
            ref,
            ...(seq === undefined ? {} : { seq }),
            ...(cap === undefined ? {} : { cap }),
            ...(opened === undefined ? {} : { opened }),
            ...(builds.has(field)
              ? { value: value ?? Heads.empty(this.installation, table, field) }
              : {}),
          })),
        });
      });
      if (answered.short !== undefined) {
        if (partial) return out;
        throw new ConvexError({
          code: "EMBEDDED_INADMISSIBLE",
          refusal: "limitExceeded",
          message: answered.short,
        });
      }
      rows = rows.slice(answered.rows.length);
    }
    return out;
  }

  /**
   * The rows of `table` as a component read asks for them: every collaborative field, with its kind
   * and whether a row may lack it.
   */
  static rows(this: void, installation: Installation, table: string, rowIds: readonly string[]) {
    const kinds = installation.kinds.get(table) ?? new Map<string, Kind>();
    const declared = installation.mergeFields.get(table);
    const fields = [...kinds].map(([field, kind]) => ({
      field,
      kind,
      ...(declared?.get(field)?.optional === true ? { optional: true } : {}),
    }));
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
