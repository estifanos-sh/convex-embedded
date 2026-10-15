/**
 * The pieces every kind's record and op forms are written with, in the one strict codec
 * (`lib/writer.ts` and `lib/reader.ts`, `crates/value`'s `Writer` and `Reader`).
 * `crates/sequence/src/v2/codec.rs` is the same.
 */
import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { ID, Id } from "../id";
import type { Interval, Range } from "./resolve";

export class Codec {
  /** `writer ‖ u64be(clock)`, written in place. */
  static id(this: void, out: Bytes, id: Id): void {
    out.raw(id.writer.bytes);
    const high = Math.floor(id.clock / 0x1_0000_0000);
    const low = id.clock >>> 0;
    out.byte(high >>> 24);
    out.byte((high >>> 16) & 0xff);
    out.byte((high >>> 8) & 0xff);
    out.byte(high & 0xff);
    out.byte(low >>> 24);
    out.byte((low >>> 16) & 0xff);
    out.byte((low >>> 8) & 0xff);
    out.byte(low & 0xff);
  }

  static readId(this: void, reader: Reader): Id {
    return Id.decode(reader.take(ID)) ?? reader.refuse("an id");
  }

  static optId(this: void, out: Bytes, id: Id | undefined): void {
    if (id === undefined) out.byte(0);
    else {
      out.byte(1);
      Codec.id(out, id);
    }
  }

  static readOptId(this: void, reader: Reader): Id | undefined {
    return Codec.#present(reader) ? Codec.readId(reader) : undefined;
  }

  static optValue(this: void, out: Bytes, value: Value | undefined): void {
    if (value === undefined) out.byte(0);
    else {
      out.byte(1);
      out.value(value);
    }
  }

  static readOptValue(this: void, reader: Reader): Value | undefined {
    return Codec.#present(reader) ? reader.value() : undefined;
  }

  /** A u64 the engine holds as a number. */
  static number(this: void, reader: Reader, what: string): number {
    const value = reader.u64();
    return value <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(value) : reader.refuse(what);
  }

  /** A u32. */
  static u32(this: void, reader: Reader, what: string): number {
    const value = Codec.number(reader, what);
    return value <= 0xffff_ffff ? value : reader.refuse(what);
  }

  /** `opt(x)`: `0x00`, or `0x01` then what `write` writes of it. */
  static option<T>(this: void, out: Bytes, value: T | undefined, write: (held: T) => void): void {
    if (value === undefined) out.byte(0);
    else {
      out.byte(1);
      write(value);
    }
  }

  static readOption<T>(this: void, reader: Reader, read: () => T): T | undefined {
    return Codec.#present(reader) ? read() : undefined;
  }

  static #present(this: void, reader: Reader): boolean {
    const byte = reader.byte();
    if (byte > 1) reader.refuse("an option");
    return byte === 1;
  }

  static range(this: void, out: Bytes, range: Range): void {
    Codec.id(out, range.first);
    Codec.id(out, range.last);
    out.count(range.frame);
  }

  static readRange(this: void, reader: Reader): Range {
    const first = Codec.readId(reader);
    const last = Codec.readId(reader);
    return { first, last, frame: Codec.u32(reader, "a frame") };
  }

  static interval(this: void, out: Bytes, interval: Interval): void {
    Codec.id(out, interval.first);
    Codec.id(out, interval.last);
  }

  static readInterval(this: void, reader: Reader): Interval {
    const first = Codec.readId(reader);
    return { first, last: Codec.readId(reader) };
  }
}
