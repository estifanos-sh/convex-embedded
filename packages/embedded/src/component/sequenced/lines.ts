import type { Doc, QueryCtx } from "../server";
import { Records } from "../chunked/records";
import { Log, type Past } from "./log";
import type { Cursor, Slice, Unmoved } from "../../../../../docs/spec/fields/log.yaml";

/** A line of an application row's log: a field-log row, or one record of a held field's chunk
 * row, each at its key in the row's one order ({@link Cursor}). */
export type Line =
  | { readonly kind: "log"; readonly key: Past; readonly doc: Doc<"fieldLog"> }
  | {
      readonly kind: "chunk";
      readonly key: Past;
      readonly field: string;
      readonly name: string;
      readonly wake?: string;
      readonly row: Doc<"chunkRows">;
    };

/** {@link Slice}: the logs a row's table declares a field of, the only ones its walk reads. */
export interface Logs {
  readonly logged: boolean;
  readonly held: boolean;
}

/** {@link Slice}: an application row's log over its field-log fields and its held fields alike, by
 * key: a record of a device's chunk row at its counter plus one, as its field-log rows key, and a
 * hosted chunk row at its own key, so a cut through one key holds a record in every field it wrote
 * or in none. A chunk row a narrowed fold folded part of stands at its first record's key, below
 * the cut it is read past, so its records are read from the cut's transaction on and each past the
 * cut taken. */
export class Lines {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly logs: Logs = { logged: true, held: true },
  ) {}

  /** {@link Cursor}: the keys of `row`'s records past `through`, the counter its last fold
   * folded. */
  static keys(this: void, row: Doc<"chunkRows">): Past[] {
    const through = row.through ?? Number.NEGATIVE_INFINITY;
    return Records.decode(row.records, row.writer).records.flatMap(({ counter }) =>
      counter <= through ? [] : [Lines.key(row, counter)],
    );
  }

  /** {@link Cursor}: the key of `row`'s record `counter`. */
  static key(
    this: void,
    row: Pick<Doc<"chunkRows">, "ts" | "seq" | "hosted">,
    counter: number,
  ): Past {
    const ts = typeof row.ts === "bigint" ? row.ts : Log.OWN;
    return row.hosted === undefined ? { ts, seq: counter + 1 } : { ts, seq: row.seq };
  }

  /** Every line of the row past `past` at or below `snapshot`, in key order. */
  async *walk(table: string, rowId: string, past: Past, snapshot: bigint): AsyncGenerator<Line> {
    const logs = (
      this.logs.logged
        ? Log.row(this.db, table, rowId, past, snapshot)
        : Lines.#none<Doc<"fieldLog">>()
    )[Symbol.asyncIterator]();
    const chunks = (this.logs.held ? this.#chunks(rowId, past, snapshot) : Lines.#none<Line>())[
      Symbol.asyncIterator
    ]();
    let log = await logs.next();
    let chunk = await chunks.next();
    for (;;) {
      const doc = log.done === true ? undefined : log.value;
      const line = chunk.done === true ? undefined : chunk.value;
      if (doc === undefined && line === undefined) return;
      if (doc !== undefined && (line === undefined || Log.order(Log.past(doc), line.key) <= 0)) {
        yield { kind: "log", key: Log.past(doc), doc };
        log = await logs.next();
      } else if (line !== undefined) {
        yield line;
        chunk = await chunks.next();
      }
    }
  }

  /** {@link Slice}: the row's oldest line past `past`, its key and the wake it names, and `held`
   * where a held field's chunk row holds a line past it ({@link Unmoved}). */
  async first(
    table: string,
    rowId: string,
    past: Past,
  ): Promise<{ key: Past; wake?: string; held?: true } | null> {
    const logged = this.logs.logged ? await Log.after(this.db, table, rowId, past) : null;
    const key = logged === null ? undefined : Log.past(logged);
    let first: { key: Past; wake?: string } | null =
      logged === null || key === undefined
        ? null
        : { key, ...(logged.wake === undefined ? {} : { wake: logged.wake }) };
    if (!this.logs.held) return first;
    let held = false;
    for await (const row of this.#rows(rowId, past)) {
      const at = Lines.keys(row).find((each) => Log.order(each, past) > 0);
      if (at === undefined) continue;
      held = true;
      if (first === null || Log.order(at, first.key) < 0)
        first = { key: at, ...(row.wake === undefined ? {} : { wake: row.wake }) };
      if (Log.order(Log.past(row), past) > 0) break;
    }
    return first === null || !held ? first : { ...first, held: true };
  }

  /** {@link Cursor}: the row's chunk rows from `past`'s transaction on, or past it where `past` is
   * closed. */
  #rows(rowId: string, past: Past, snapshot?: bigint): AsyncIterable<Doc<"chunkRows">> {
    return this.db.query("chunkRows").withIndex("by_row", (q) => {
      const from =
        past.seq === Log.CLOSED
          ? q.eq("rowId", rowId).gt("ts", past.ts)
          : q.eq("rowId", rowId).gte("ts", past.ts);
      return snapshot === undefined ? from : from.lte("ts", snapshot);
    });
  }

  /** The row's chunk lines past `past`, a transaction's records sorted by key before any is
   * yielded, for one call's rows of two fields interleave. */
  async *#chunks(rowId: string, past: Past, snapshot: bigint): AsyncGenerator<Line> {
    let held: Line[] = [];
    let ts: bigint | undefined;
    const sorted = (): Line[] => held.sort((a, b) => Log.order(a.key, b.key));
    for await (const row of this.#rows(rowId, past, snapshot)) {
      const at = Log.past(row).ts;
      if (ts !== undefined && at !== ts) {
        yield* sorted();
        held = [];
      }
      ts = at;
      for (const key of Lines.keys(row))
        if (Log.order(key, past) > 0)
          held.push({
            kind: "chunk",
            key,
            field: row.field,
            name: row.name,
            ...(row.wake === undefined ? {} : { wake: row.wake }),
            row,
          });
    }
    yield* sorted();
  }

  static async *#none<T>(): AsyncGenerator<T> {}
}
