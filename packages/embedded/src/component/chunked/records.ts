/**
 * A log row's records: one document a call a field, its records in counter order.
 *
 * ```text
 * records = uv(n) (zig(counter) lp(ops) opt(lp(correction)))*
 * ```
 *
 * `ops` and `correction` are each a chunk row (`sequence/chunk/op.ts`, Row). A replaced record is
 * logged as two entries under its own counter, its ops as sent and then the deployment's
 * correction minted under `Author { writer: pusher, minter: Deployment }`, so a flip removes both
 * (build5.md §4.1, wmint2.md C10).
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { type Op, Row } from "../../sequence/chunk/op";

export interface Logged {
  readonly counter: number;
  readonly ops: readonly Op[];
  readonly correction?: readonly Op[];
}

export class Records {
  constructor(readonly records: readonly Logged[]) {}

  get first(): number {
    return this.records[0]?.counter ?? 0;
  }

  get last(): number {
    return this.records[this.records.length - 1]?.counter ?? 0;
  }

  encode(): Uint8Array {
    const out = new Bytes();
    out.count(this.records.length);
    for (const record of this.records) {
      out.i64(record.counter);
      out.bytes(new Row(record.ops).encode());
      out.bool(record.correction !== undefined);
      if (record.correction !== undefined) out.bytes(new Row(record.correction).encode());
    }
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array | ArrayBuffer): Records {
    const reader = new Reader(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes));
    const n = reader.count();
    const records: Logged[] = [];
    let before = Number.NEGATIVE_INFINITY;
    for (let at = 0; at < n; at++) {
      const counter = reader.i64();
      if (counter <= before) reader.refuse("records in counter order");
      before = counter;
      const ops = Row.decode(reader.bytes()).ops;
      records.push(
        reader.bool()
          ? { counter, ops, correction: Row.decode(reader.bytes()).ops }
          : { counter, ops },
      );
    }
    reader.finish();
    return new Records(records);
  }
}
