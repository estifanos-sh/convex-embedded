import type {
  IndexNames,
  IndexRange,
  IndexRangeBuilder,
  NamedIndex,
  NamedTableInfo,
} from "convex/server";

import type { DataModel, Doc, TableNames } from "./_generated/dataModel";
import { Meter } from "./meter";
import type { MutationCtx } from "./server";
import type { Retired } from "../../../../docs/spec/sync/retention.yaml";
import type { Retained } from "../../../../docs/spec/sync/keys.yaml";

export type Bound<T extends TableNames, I extends IndexNames<NamedTableInfo<DataModel, T>>> = (
  q: IndexRangeBuilder<Doc<T>, NamedIndex<NamedTableInfo<DataModel, T>, I>>,
) => IndexRange;

interface Keyed<P extends string, PV, K extends string, KV> {
  eq(
    field: P,
    value: PV,
  ): IndexRange & {
    eq(field: K, value: KV): { gt(field: "_creationTime", value: number): IndexRange };
    gt(field: K, value: KV): IndexRange;
  };
}

interface Paired<P extends string, PV, K extends string, KV, L extends string, LV> {
  eq(
    field: P,
    value: PV,
  ): IndexRange & {
    eq(
      field: K,
      value: KV,
    ): {
      eq(field: L, value: LV): { gt(field: "_creationTime", value: number): IndexRange };
      gt(field: L, value: LV): IndexRange;
    };
    gt(field: K, value: KV): IndexRange;
  };
}

/** {@link Retired}, {@link Retained} */
export class Walk {
  readonly #meter: Meter;
  readonly #line = Meter.plus(Meter.STEP, Meter.LINE);

  constructor(private readonly ctx: MutationCtx) {
    this.#meter = new Meter(ctx);
  }

  /** {@link Retired} */
  static past<P extends string, PV, K extends string, KV>(
    this: void,
    [field, value]: readonly [P, PV],
    key: K,
    past: readonly [KV, number] | undefined,
  ): readonly ((q: Keyed<P, PV, K, KV>) => IndexRange)[] {
    if (past === undefined) return [(q) => q.eq(field, value)];
    const [at, created] = past;
    return [
      (q) => q.eq(field, value).eq(key, at).gt("_creationTime", created),
      (q) => q.eq(field, value).gt(key, at),
    ];
  }

  /** {@link Retired} */
  static paired<P extends string, PV, K extends string, KV, L extends string, LV>(
    this: void,
    [field, value]: readonly [P, PV],
    [key, next]: readonly [K, L],
    past: readonly [KV, LV, number] | undefined,
  ): readonly ((q: Paired<P, PV, K, KV, L, LV>) => IndexRange)[] {
    if (past === undefined) return [(q) => q.eq(field, value)];
    const [at, then, created] = past;
    return [
      (q) => q.eq(field, value).eq(key, at).eq(next, then).gt("_creationTime", created),
      (q) => q.eq(field, value).eq(key, at).gt(next, then),
      (q) => q.eq(field, value).gt(key, at),
    ];
  }

  async spent(): Promise<boolean> {
    return (await this.#meter.shortfall(this.#line)) !== undefined;
  }

  async delete<T extends TableNames, P>(
    table: T,
    rows: AsyncIterable<Doc<T>>,
    past: (row: Doc<T>) => P,
    each?: (row: Doc<T>) => Promise<void>,
  ): Promise<P | undefined> {
    for await (const row of rows) {
      await this.ctx.db.delete(table, row._id);
      await each?.(row);
      if (await this.spent()) return past(row);
    }
    return undefined;
  }

  async *ranges<T extends TableNames, I extends IndexNames<NamedTableInfo<DataModel, T>>>(
    table: T,
    index: I,
    bounds: readonly (Bound<T, I> | undefined)[],
  ): AsyncIterable<Doc<T>> {
    for (const bound of bounds)
      if (bound !== undefined) yield* this.ctx.db.query(table).withIndex(index, bound);
  }

  /** {@link Retired} */
  static async take<T extends TableNames, I extends IndexNames<NamedTableInfo<DataModel, T>>>(
    this: void,
    db: MutationCtx["db"],
    table: T,
    index: I,
    bounds: readonly Bound<T, I>[],
    count: number,
  ): Promise<Doc<T>[]> {
    const found: Doc<T>[] = [];
    for (const bound of bounds)
      if (found.length < count)
        found.push(
          ...(await db
            .query(table)
            .withIndex(index, bound)
            .take(count - found.length)),
        );
    return found;
  }
}
