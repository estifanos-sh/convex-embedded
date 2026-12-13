import type { Value } from "convex/values";

import type { Reader } from "../lib/reader";
import type { Writer as Bytes } from "../lib/writer";
import { Id } from "./id";
import { WRITER } from "./writer";
import { Writer } from "./writer";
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
    writeOption(out, id, (held) => this.id(out, held));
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
    return readOption(reader, () => this.readId(reader));
  }
}

export function writeOptValue(out: Bytes, value: Value | undefined): void {
  if (value === undefined) out.byte(0);
  else {
    out.byte(1);
    out.value(value);
  }
}

export function readOptValue(reader: Reader): Value | undefined {
  return readPresent(reader) ? reader.value() : undefined;
}

export function readNumber(reader: Reader, what: string): number {
  const value = reader.u64();
  return value <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(value) : reader.refuse(what);
}

export function writeOption<T>(out: Bytes, value: T | undefined, write: (held: T) => void): void {
  if (value === undefined) out.byte(0);
  else {
    out.byte(1);
    write(value);
  }
}

export function readOption<T>(reader: Reader, read: () => T): T | undefined {
  return readPresent(reader) ? read() : undefined;
}

function readPresent(reader: Reader): boolean {
  const byte = reader.byte();
  if (byte > 1) reader.refuse("an option");
  return byte === 1;
}
