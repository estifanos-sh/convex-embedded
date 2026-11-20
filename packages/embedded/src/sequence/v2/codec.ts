/**
 * The pieces every kind's record and op forms are written with, in the one strict codec
 * (`lib/writer.ts` and `lib/reader.ts`, `crates/value`'s `Writer` and `Reader`).
 * `crates/sequence/src/v2/codec.rs` is the same.
 */
import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { ID, Id, WRITER, Writer } from "../id";
import type { Interval, Range } from "./resolve";

/**
 * The writers one message names (a record's field, an entry, a step, a text's lists), which its ids
 * are spelled against, each against the ones before it: `u64(slot) [writer] i64(clock)`, its writer's slot among the writers the
 * message named before it, one past them naming a new writer spelled whole there, and its clock
 * less the last the message spelled of that writer (0 for a new one). A writer alone is its slot.
 * Every message starts its own, so each reads alone and keeps every id its author assigned.
 * `crates/sequence/src/v2/codec.rs` `Writers` writes the same bytes.
 */
export class Writers {
  /** Writing: each writer's slot by its hex. */
  readonly #slots = new Map<string, number>();
  /** Reading: each slot's writer. */
  readonly #writers: Writer[] = [];
  /** Each slot's last clock spelled or read. */
  readonly #last: number[] = [];

  /** `writer`'s slot, its 17 bytes after it the first time the message names it. */
  #name(out: Bytes, writer: Writer): number {
    const held = this.#slots.get(writer.hex);
    if (held !== undefined) {
      out.count(held);
      return held;
    }
    const slot = this.#last.length;
    out.count(slot);
    out.raw(writer.bytes);
    this.#slots.set(writer.hex, slot);
    this.#last.push(0);
    return slot;
  }

  writer(out: Bytes, writer: Writer): void {
    this.#name(out, writer);
  }

  /** Gives `writer` the next slot unspelled, for a message whose every reader holds it already. */
  spelled(writer: Writer): void {
    if (this.#slots.has(writer.hex)) return;
    this.#slots.set(writer.hex, this.#last.length);
    this.#last.push(0);
  }

  id(out: Bytes, id: Id): void {
    const slot = this.#name(out, id.writer);
    out.i64(id.clock - (this.#last[slot] ?? 0));
    this.#last[slot] = id.clock;
  }

  optId(out: Bytes, id: Id | undefined): void {
    Codec.option(out, id, (held) => this.id(out, held));
  }

  /** The slot read next, refused past the writers named so far plus one. */
  #slot(reader: Reader): number {
    const slot = reader.u32();
    if (slot === this.#writers.length) {
      this.#writers.push(new Writer(reader.take(WRITER).slice()));
      this.#last.push(0);
    }
    return slot < this.#writers.length ? slot : reader.refuse("a writer of the message");
  }

  readWriter(reader: Reader): Writer {
    return this.#writers[this.#slot(reader)] ?? reader.refuse("a writer of the message");
  }

  readId(reader: Reader): Id {
    const slot = this.#slot(reader);
    const clock = (this.#last[slot] ?? 0) + reader.i64();
    if (!Number.isSafeInteger(clock) || clock < 0) reader.refuse("a clock within a safe integer");
    this.#last[slot] = clock;
    return new Id(this.#writers[slot] ?? reader.refuse("a writer of the message"), clock);
  }

  readOptId(reader: Reader): Id | undefined {
    return Codec.readOption(reader, () => this.readId(reader));
  }

  range(out: Bytes, range: Range): void {
    this.id(out, range.first);
    this.id(out, range.last);
    out.count(range.frame);
  }

  readRange(reader: Reader): Range {
    const first = this.readId(reader);
    const last = this.readId(reader);
    return { first, last, frame: Codec.u32(reader, "a frame") };
  }

  interval(out: Bytes, interval: Interval): void {
    this.id(out, interval.first);
    this.id(out, interval.last);
  }

  readInterval(reader: Reader): Interval {
    const first = this.readId(reader);
    return { first, last: this.readId(reader) };
  }
}

export class Codec {
  /** An id as a key spells it: `writer ‖ u64be(clock)`, which orders and compares as the id. */
  static id(this: void, out: Bytes, id: Id): void {
    out.raw(id.writer.bytes);
    out.u64be(id.clock);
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
}
