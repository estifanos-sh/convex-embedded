/**
 * The strict codec protocol v19's prototype writes, byte for byte as `crates/value`'s `Writer` and
 * `Reader`: LEB128 varints, a varint length before bytes and UTF-8 text, a tag byte, and an
 * option as a byte 0 or 1 then the value.
 */
import { EmbeddedInvalidArgumentError } from "../../lib/error";

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

export class Bytes {
  #buffer = new Uint8Array(64);
  #at = 0;

  #reserve(extra: number): void {
    if (this.#at + extra <= this.#buffer.length) return;
    const grown = new Uint8Array(Math.max(this.#buffer.length * 2, this.#at + extra));
    grown.set(this.#buffer.subarray(0, this.#at));
    this.#buffer = grown;
  }

  byte(value: number): void {
    this.#reserve(1);
    this.#buffer[this.#at++] = value;
  }

  /** A nonnegative integer below 2^53. */
  u64(value: number): void {
    let left = value;
    while (left >= 0x80) {
      this.byte((left % 0x80) | 0x80);
      left = Math.floor(left / 0x80);
    }
    this.byte(left);
  }

  raw(bytes: Uint8Array): void {
    this.#reserve(bytes.length);
    this.#buffer.set(bytes, this.#at);
    this.#at += bytes.length;
  }

  bytes(bytes: Uint8Array): void {
    this.u64(bytes.length);
    this.raw(bytes);
  }

  str(text: string): void {
    this.bytes(encoder.encode(text));
  }

  finish(): Uint8Array {
    return this.#buffer.slice(0, this.#at);
  }
}

export class Read {
  #at = 0;

  constructor(private readonly message: Uint8Array) {}

  refuse(expected: string): never {
    throw new EmbeddedInvalidArgumentError(`proto: expected ${expected} at byte ${this.#at}`);
  }

  byte(): number {
    const byte = this.message[this.#at];
    if (byte === undefined) this.refuse("a byte");
    this.#at++;
    return byte;
  }

  u64(): number {
    let value = 0;
    let scale = 1;
    for (let group = 0; group < 8; group++) {
      const byte = this.byte();
      value += (byte & 0x7f) * scale;
      if (byte < 0x80) return value;
      scale *= 0x80;
    }
    return this.refuse("a varint within range");
  }

  bytes(): Uint8Array {
    const length = this.u64();
    if (length > this.message.length - this.#at) this.refuse("bytes within the message");
    const bytes = this.message.slice(this.#at, this.#at + length);
    this.#at += length;
    return bytes;
  }

  str(): string {
    return decoder.decode(this.bytes());
  }

  finish(): void {
    if (this.#at !== this.message.length) this.refuse("the end of the message");
  }
}
