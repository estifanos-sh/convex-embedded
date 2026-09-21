import { refuse } from "./refusal.js";

const MAX_COUNT = 0xff_ff_ff_ff;

export class ByteReader {
  #at = 0;
  readonly #bytes: Uint8Array;

  constructor(bytes: Uint8Array) {
    this.#bytes = bytes;
  }

  get exhausted(): boolean {
    return this.#at >= this.#bytes.length;
  }

  /** Everything not yet read, as a view. */
  get rest(): Uint8Array {
    return this.#bytes.subarray(this.#at);
  }

  byte(): number {
    const byte = this.#bytes[this.#at];
    if (byte === undefined) refuse("truncated");
    this.#at += 1;
    return byte;
  }

  take(count: number): Uint8Array {
    if (this.#at + count > this.#bytes.length) refuse("truncated");
    // Copied, never a view: a decoded value must not alias the buffer it was read from.
    const slice = this.#bytes.slice(this.#at, this.#at + count);
    this.#at += count;
    return slice;
  }

  /** A minimal LEB128 `u32`: a redundant continuation byte is noncanonical, not merely wasteful. */
  vu32(): number {
    let value = 0n;
    let shift = 0n;
    for (;;) {
      const byte = this.byte();
      value |= BigInt(byte & 0x7f) << shift;
      if ((byte & 0x80) === 0) {
        if (shift > 0n && byte === 0) refuse("nonCanonical");
        if (value > BigInt(MAX_COUNT)) refuse("limitExceeded");
        return Number(value);
      }
      shift += 7n;
      if (shift > 28n) refuse("nonCanonical");
    }
  }
}
