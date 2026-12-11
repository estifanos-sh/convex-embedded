import type { Value } from "convex/values";

import type { Reader } from "../lib/reader";
import type { Writer as Bytes } from "../lib/writer";
import { ID, Id, WRITER, Writer } from "./id";
import type { Spelled } from "../../../../docs/spec/fields/sequencer.yaml";

/** {@link Spelled} */
export class Writers {
  readonly #slots = new Map<string, number>();
  readonly #writers: Writer[] = [];
  readonly #last: number[] = [];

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

  spelled(writer: Writer): void {
    if (this.#slots.has(writer.hex)) return;
    this.#slots.set(writer.hex, this.#last.length);
    this.#last.push(0);
  }

  held(writer: Writer): void {
    this.#writers.push(writer);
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
}

export class Codec {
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

  static number(this: void, reader: Reader, what: string): number {
    const value = reader.u64();
    return value <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(value) : reader.refuse(what);
  }

  static u32(this: void, reader: Reader, what: string): number {
    const value = Codec.number(reader, what);
    return value <= 0xffff_ffff ? value : reader.refuse(what);
  }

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
