import { ByteReader } from "../../merge/bytes";
import { groupAt, hex } from "../../merge/identity";
import { Refusal } from "../../merge/refusal";
import { ACTOR_HEX, SEGMENT } from "./packer";
import type { Finding } from "./tree";

const decoder = new TextDecoder("utf-8", { fatal: true });

/**
 * An arena page as {@link Packer} wrote it, read back strictly: bytes it cannot read, or bytes
 * left over, are the finding `malformed` names.
 */
export class Unpacker {
  readonly #reader: ByteReader;
  readonly #actors: string[];

  constructor(
    bytes: Uint8Array,
    private readonly malformed: () => Finding,
  ) {
    this.#reader = new ByteReader(bytes);
    this.#actors = Array.from({ length: this.count() }, () => hex(this.raw(ACTOR_HEX / 2)));
  }

  #read<T>(read: () => T): T {
    try {
      return read();
    } catch (error) {
      if (error instanceof Refusal || error instanceof TypeError) throw this.malformed();
      throw error;
    }
  }

  byte(): number {
    return this.#read(() => this.#reader.byte());
  }

  count(): number {
    return this.#read(() => this.#reader.vu32());
  }

  counter(): bigint {
    return this.#read(() => this.#reader.vu64());
  }

  raw(length: number): Uint8Array {
    return this.#read(() => this.#reader.take(length));
  }

  text(): string {
    return this.#read(() => decoder.decode(this.#reader.take(this.#reader.vu32())));
  }

  #part(): string {
    const part = this.count();
    if (part > 0xff_ff) throw this.malformed();
    return part.toString(16).padStart(4, "0");
  }

  /** A group id as {@link Packer.id} wrote it. */
  group(): string {
    const actor = this.#actors[this.count()];
    if (actor === undefined) throw this.malformed();
    return groupAt(actor, this.counter());
  }

  /** An operation id. */
  operation(): string {
    return this.group() + this.#part();
  }

  /** A scalar id. */
  scalar(): string {
    return this.operation() + this.#part();
  }

  /** A text as {@link Packer.spelled} wrote it. */
  spelled(): string {
    let text = "";
    for (let length = this.count(); length > 0; length -= 1) {
      const segment = this.byte();
      switch (segment) {
        case SEGMENT.text:
          text += this.text();
          break;
        case SEGMENT.group:
          text += this.group();
          break;
        case SEGMENT.operation:
          text += this.operation();
          break;
        case SEGMENT.scalar:
          text += this.scalar();
          break;
        case SEGMENT.bytes:
          text += hex(this.raw(this.count()));
          break;
        default:
          throw this.malformed();
      }
    }
    return text;
  }

  /** Every byte was read. */
  end(): void {
    if (this.#reader.rest.length > 0) throw this.malformed();
  }
}
