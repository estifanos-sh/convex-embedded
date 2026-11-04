import { Row } from "../../sequence/fold/row";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { View } from "./view";
import type { Cursor, Feed, Idle, Slice } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Slice} */
const SLICE_BYTES = 2_097_152;
const SLICE_OPS = 2048;

export interface Logged {
  readonly row: Row;
  readonly ts: bigint;
  readonly seq: number;
  readonly refused: boolean;
}

/** {@link Cursor} */
export interface Past {
  readonly ts: bigint;
  readonly seq: number;
}

const OWN = 9_223_372_036_854_775_807n;

/** {@link Cursor} */
export class Log {
  static decode(this: void, doc: Doc<"fieldLog">): Logged {
    return {
      row: Row.decode(Bytes.of(doc.row)),
      ts: typeof doc.ts === "bigint" ? doc.ts : OWN,
      seq: doc.seq,
      refused: doc.refused === true,
    };
  }

  static own(this: void, row: Row, seq: number): Logged {
    return { row, ts: OWN, seq, refused: false };
  }

  static async append(
    this: void,
    db: MutationCtx["db"],
    field: string,
    row: Row,
    seq: number,
    refused = false,
  ): Promise<void> {
    const bytes = row.encode();
    await db.insert("fieldLog", {
      field,
      ts: db.vars.commitTs,
      seq,
      writer: row.writer.hex,
      counter: row.counter,
      row: bytes.slice().buffer,
      ...(refused ? { refused } : {}),
    });
  }

  /** {@link Slice} */
  static async slice(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past,
    snapshot: bigint,
  ): Promise<Logged[]> {
    const out: Logged[] = [];
    let bytes = 0;
    let ops = 0;
    const take = (doc: Doc<"fieldLog">): boolean => {
      const logged = Log.decode(doc);
      bytes += doc.row.byteLength;
      ops += logged.row.ops.length;
      if (out.length > 0 && (bytes > SLICE_BYTES || ops > SLICE_OPS)) return false;
      out.push(logged);
      return true;
    };
    for await (const doc of db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", past.ts).gt("seq", past.seq)))
      if (!take(doc)) return out;
    for await (const doc of db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", past.ts).lte("ts", snapshot)))
      if (!take(doc)) return out;
    return out;
  }

  /** {@link Slice} */
  static async more(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past,
    snapshot: bigint,
  ): Promise<boolean> {
    const [same, later] = await Promise.all([
      db
        .query("fieldLog")
        .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", past.ts).gt("seq", past.seq))
        .first(),
      db
        .query("fieldLog")
        .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", past.ts).lte("ts", snapshot))
        .first(),
    ]);
    return same !== null || later !== null;
  }

  /** {@link Idle} */
  static async pending(
    this: void,
    db: QueryCtx["db"],
    field: string,
    past: Past,
  ): Promise<boolean> {
    const later = await db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", past.ts))
      .first();
    const same = await db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", past.ts).gt("seq", past.seq))
      .first();
    return same !== null || later !== null;
  }

  /** {@link Feed} */
  static async feed(
    this: void,
    db: QueryCtx["db"],
    field: string,
    cursor: Past | null,
    shown: View,
  ): Promise<{
    rows: { row: ArrayBuffer; refused?: true }[];
    past: Past | null;
    more: boolean;
    values: unknown[];
  }> {
    const rows: { row: ArrayBuffer; refused?: true }[] = [];
    const values: unknown[] = [];
    let past = cursor;
    let holding = true;
    let bytes = 0;
    const read = (doc: Doc<"fieldLog">): boolean => {
      bytes += doc.row.byteLength;
      if (rows.length > 0 && bytes > SLICE_BYTES) return false;
      if (!shown.knows(doc.writer, doc.counter)) {
        holding = false;
        return true;
      }
      if (holding) past = { ts: typeof doc.ts === "bigint" ? doc.ts : OWN, seq: doc.seq };
      rows.push({ row: doc.row, ...(doc.refused === true ? { refused: true as const } : {}) });
      for (const { form } of Row.decode(Bytes.of(doc.row)).ops)
        if ("value" in form) values.push(form.value);
        else if ("values" in form) values.push(...form.values);
      return true;
    };
    const after = cursor ?? { ts: 0n, seq: 0 };
    for await (const doc of db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", after.ts).gt("seq", after.seq)))
      if (!read(doc)) return { rows, past, more: true, values };
    for await (const doc of db
      .query("fieldLog")
      .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", after.ts)))
      if (!read(doc)) return { rows, past, more: true, values };
    return { rows, past, more: false, values };
  }

  static async dots(
    this: void,
    db: QueryCtx["db"],
    field: string,
    ranges: readonly (readonly [string, number, number])[],
  ): Promise<Logged[]> {
    const rows = await Promise.all(
      ranges.map(([writer, low, high]) =>
        db
          .query("fieldLog")
          .withIndex("by_dot", (q) =>
            q.eq("field", field).eq("writer", writer).gt("counter", low).lte("counter", high),
          )
          .collect(),
      ),
    );
    return rows
      .flat()
      .map(Log.decode)
      .sort((a, b) => Log.order(a, b));
  }

  static order(this: void, a: Past, b: Past): number {
    if (a.ts !== b.ts) return a.ts < b.ts ? -1 : 1;
    return a.seq - b.seq;
  }
}
