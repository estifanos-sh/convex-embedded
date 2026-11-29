/**
 * A log row's records: one document a call a field, its records in counter order.
 *
 * ```text
 * records = uv(n) (zig(counter) lp(ops) effect opt(u64(stamp) raw(chain 8)))*
 * effect  = 0 | 1 lp(correction) | 2   -- applied as sent, corrected, retracted
 * ```
 *
 * `stamp` is the Lamport stamp of the frame a session sent the record in, none for a record no
 * session framed ({@link Framed}), and `chain` its author's session chain through that frame as
 * its push stated it ({@link Chain}), zero for none, which breaks a stamp tie in its rank.
 *
 * `ops` and `correction` are each a record's ops by container ({@link Addressed}). A replaced record is
 * logged as two entries under its own counter, its ops as sent and then the deployment's
 * correction minted under `Author { writer: pusher, minter: Deployment }`, so a flip removes both
 * (build5.md §4.1, wmint2.md C10). Both spell the row's writer's places under its tie, which the
 * row's `writer` names. A record whose handler kept what it read is logged as sent and retracted:
 * no fold applies its ops ({@link Prepared}).
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import { Addressed } from "./addressed";
import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Tie } from "../../sequence/chunk/tie";
import type { Framed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Prepared } from "../../../../../docs/spec/fields/log.yaml";
import type { Chain } from "../../../../../docs/spec/sync/peers.yaml";
import { CHAIN } from "../../sequence/chunk/rank";

/** The tie of the writer `writer` (hex) names, which its rows' own places carry. */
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
  readonly ops: readonly Edited[];
  readonly correction?: readonly Edited[];
  /** Its handler kept what it read: the fold takes none of its ops ({@link Prepared}). */
  readonly retracted?: true;
  readonly stamp?: number;
  readonly chain?: Uint8Array;
}

export class Records {
  constructor(readonly records: readonly Logged[]) {}

  get first(): number {
    return this.records[0]?.counter ?? 0;
  }

  get last(): number {
    return this.records[this.records.length - 1]?.counter ?? 0;
  }

  /** The ops `record` folds: its own then its correction, none where it is retracted. */
  static folded(this: void, record: Logged): readonly Edited[] {
    return record.retracted === true ? [] : [...record.ops, ...(record.correction ?? [])];
  }

  /** Its bytes as writer `writer` (hex) logs them. */
  encode(writer: string): Uint8Array {
    const own = writerTie(writer);
    const out = new Bytes();
    out.count(this.records.length);
    for (const record of this.records) {
      out.i64(record.counter);
      out.bytes(Addressed.encode(record.ops, own));
      if (record.retracted === true) out.u32(RETRACTED);
      else if (record.correction === undefined) out.u32(SENT);
      else {
        out.u32(CORRECTED);
        out.bytes(Addressed.encode(record.correction, own));
      }
      out.bool(record.stamp !== undefined);
      if (record.stamp !== undefined) {
        out.count(record.stamp);
        out.raw(record.chain ?? new Uint8Array(CHAIN));
      }
    }
    return out.finish();
  }

  /** The records writer `writer` (hex) logged as `bytes`. */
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
      const ops = Addressed.decode(reader.bytes(), own);
      const effect = reader.tag(3);
      const correction = effect === CORRECTED ? Addressed.decode(reader.bytes(), own) : undefined;
      const stamp = reader.bool() ? Records.#stamp(reader) : undefined;
      const chain = stamp === undefined ? undefined : reader.take(CHAIN).slice();
      records.push({
        counter,
        ops,
        ...(correction === undefined ? {} : { correction }),
        ...(effect === RETRACTED ? { retracted: true as const } : {}),
        ...(stamp === undefined || chain === undefined ? {} : { stamp, chain }),
      });
    }
    reader.finish();
    return new Records(records);
  }

  static #stamp(this: void, reader: Reader): number {
    const stamp = reader.u64();
    if (stamp > BigInt(Number.MAX_SAFE_INTEGER)) reader.refuse("a stamp within 2^53 - 1");
    return Number(stamp);
  }
}
