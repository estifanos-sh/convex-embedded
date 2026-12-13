import type { Doc, QueryCtx } from "../server";
import { Records } from "../chunked/records";
import { type Past, CLOSED, OWN, logAfter, logPast, pastOrder, rowLog } from "./log";
import type { Cursor, Slice, Unmoved } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Cursor} */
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

/** {@link Slice} */
export interface Logs {
  readonly logged: boolean;
  readonly held: boolean;
}

/** {@link Slice} */
export class Lines {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly logs: Logs = { logged: true, held: true },
  ) {}

  /** {@link Cursor} */
  static keys(this: void, row: Doc<"chunkRows">): Past[] {
    const through = row.through ?? Number.NEGATIVE_INFINITY;
    return Records.decode(row.records, row.writer).records.flatMap(({ counter }) =>
      counter <= through ? [] : [Lines.key(row, counter)],
    );
  }

  /** {@link Cursor} */
  static key(
    this: void,
    row: Pick<Doc<"chunkRows">, "ts" | "seq" | "hosted">,
    counter: number,
  ): Past {
    const ts = typeof row.ts === "bigint" ? row.ts : OWN;
    return row.hosted === undefined ? { ts, seq: counter + 1 } : { ts, seq: row.seq };
  }

  async *walk(table: string, rowId: string, past: Past, snapshot: bigint): AsyncGenerator<Line> {
    const logs = (
      this.logs.logged
        ? rowLog(this.db, table, rowId, past, snapshot)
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
      if (doc !== undefined && (line === undefined || pastOrder(logPast(doc), line.key) <= 0)) {
        yield { kind: "log", key: logPast(doc), doc };
        log = await logs.next();
      } else if (line !== undefined) {
        yield line;
        chunk = await chunks.next();
      }
    }
  }

  /** {@link Slice} {@link Unmoved} */
  async first(
    table: string,
    rowId: string,
    past: Past,
  ): Promise<{ key: Past; wake?: string; held?: true } | null> {
    const logged = this.logs.logged ? await logAfter(this.db, table, rowId, past) : null;
    const key = logged === null ? undefined : logPast(logged);
    let first: { key: Past; wake?: string } | null =
      logged === null || key === undefined
        ? null
        : { key, ...(logged.wake === undefined ? {} : { wake: logged.wake }) };
    if (!this.logs.held) return first;
    let held = false;
    for await (const row of this.#rows(rowId, past)) {
      const at = Lines.keys(row).find((each) => pastOrder(each, past) > 0);
      if (at === undefined) continue;
      held = true;
      if (first === null || pastOrder(at, first.key) < 0)
        first = { key: at, ...(row.wake === undefined ? {} : { wake: row.wake }) };
      if (pastOrder(logPast(row), past) > 0) break;
    }
    return first === null || !held ? first : { ...first, held: true };
  }

  /** {@link Cursor} */
  #rows(rowId: string, past: Past, snapshot?: bigint): AsyncIterable<Doc<"chunkRows">> {
    return this.db.query("chunkRows").withIndex("by_row", (q) => {
      const from =
        past.seq === CLOSED
          ? q.eq("rowId", rowId).gt("ts", past.ts)
          : q.eq("rowId", rowId).gte("ts", past.ts);
      return snapshot === undefined ? from : from.lte("ts", snapshot);
    });
  }

  /** {@link Cursor} */
  async *#chunks(rowId: string, past: Past, snapshot: bigint): AsyncGenerator<Line> {
    let held: Line[] = [];
    let ts: bigint | undefined;
    const sorted = (): Line[] => held.sort((a, b) => pastOrder(a.key, b.key));
    for await (const row of this.#rows(rowId, past, snapshot)) {
      const at = logPast(row).ts;
      if (ts !== undefined && at !== ts) {
        yield* sorted();
        held = [];
      }
      ts = at;
      for (const key of Lines.keys(row))
        if (pastOrder(key, past) > 0)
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
