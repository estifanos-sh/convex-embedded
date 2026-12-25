/** {@link Prepared} */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import { Addressed } from "./addressed";
import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Tie } from "../../sequence/chunk/tie";
import type { Prepared } from "../../../../../docs/spec/fields/log.yaml";
import type { Folded } from "../../../../../docs/spec/sync/peers.yaml";

export const writerTie = (writer: string): Tie => {
  const bytes = Hex.decode(writer);
  if (bytes === undefined || bytes.length < 9)
    throw new EmbeddedInvariantError("chunked: a log row's writer is not a writer");
  return Tie.decode(bytes, 1);
};

const SENT = 0;
const CORRECTED = 1;
const RETRACTED = 2;

export interface Logged {
  readonly counter: number;
  /** {@link Folded} */
  readonly record: number;
  readonly ops: readonly Edited[];
  readonly correction?: readonly Edited[];
  /** {@link Prepared} */
  readonly retracted?: true;
}

export class Records {
  constructor(readonly records: readonly Logged[]) {}

  get first(): number {
    return this.records[0]?.counter ?? 0;
  }

  get last(): number {
    return this.records[this.records.length - 1]?.counter ?? 0;
  }

  static folded(this: void, record: Logged): readonly Edited[] {
    return record.retracted === true ? [] : Records.joined(record.ops, record.correction ?? []);
  }

  /** docs/spec/sync/peers.yaml, Folded */
  static joined(this: void, first: readonly Edited[], then: readonly Edited[]): Edited[] {
    const out = new Map<string, Edited>();
    for (const { address, ops } of [...first, ...then]) {
      const at = address.join("\u0000");
      const held = out.get(at);
      out.set(at, held === undefined ? { address, ops } : { address, ops: [...held.ops, ...ops] });
    }
    return [...out.values()];
  }

  encode(writer: string): Uint8Array {
    const own = writerTie(writer);
    const out = new Bytes();
    out.count(this.records.length);
    for (const record of this.records) {
      out.i64(record.counter);
      out.i64(record.record);
      out.bytes(Addressed.encode(record.ops, own));
      if (record.retracted === true) out.u32(RETRACTED);
      else if (record.correction === undefined) out.u32(SENT);
      else {
        out.u32(CORRECTED);
        out.bytes(Addressed.encode(record.correction, own));
      }
    }
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array | ArrayBuffer, writer: string): Records {
    const own = writerTie(writer);
    const reader = new Reader(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes));
    const n = reader.count();
    const records: Logged[] = [];
    let before = Number.NEGATIVE_INFINITY;
    for (let at = 0; at < n; at++) {
      const counter = reader.i64();
      if (counter <= before) reader.refuse("records in counter order");
      before = counter;
      const record = reader.i64();
      const ops = Addressed.decode(reader.bytes(), own);
      const effect = reader.tag(3);
      const correction = effect === CORRECTED ? Addressed.decode(reader.bytes(), own) : undefined;
      records.push({
        counter,
        record,
        ops,
        ...(correction === undefined ? {} : { correction }),
        ...(effect === RETRACTED ? { retracted: true as const } : {}),
      });
    }
    reader.finish();
    return new Records(records);
  }
}
