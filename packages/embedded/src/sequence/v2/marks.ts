/**
 * Rich text marks (architecture v2 §4.2): a mark is a framed range of the text with a key and a
 * value, and at the head one op per interval, assigned in a mark view tree of maximal stretches by
 * split, replace and join. Wave 3 (`marks`) builds the mark view tree and its placement; this
 * module holds the forms and their bytes. `crates/sequence/src/v2/marks.rs` is the same.
 */
import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Codec } from "./codec";
import type { Interval, Range } from "./resolve";

export const MARK = 0x03;

/** `0x03 range lp(key) opt(value)`: the scalars its author marked. */
export class MarkEdit {
  constructor(
    readonly range: Range,
    readonly key: string,
    readonly value: Value | undefined,
  ) {}

  write(out: Bytes): void {
    out.byte(MARK);
    Codec.range(out, this.range);
    out.str(this.key);
    Codec.optValue(out, this.value);
  }

  static read(reader: Reader): MarkEdit {
    const range = Codec.readRange(reader);
    const key = reader.str();
    return new MarkEdit(range, key, Codec.readOptValue(reader));
  }
}

/** `0x03 interval lp(key) opt(value)`: one head interval of a mark. */
export class MarkOp {
  constructor(
    readonly interval: Interval,
    readonly key: string,
    readonly value: Value | undefined,
  ) {}

  write(out: Bytes): void {
    out.byte(MARK);
    Codec.interval(out, this.interval);
    out.str(this.key);
    Codec.optValue(out, this.value);
  }

  static read(reader: Reader): MarkOp {
    const interval = Codec.readInterval(reader);
    const key = reader.str();
    return new MarkOp(interval, key, Codec.readOptValue(reader));
  }
}
