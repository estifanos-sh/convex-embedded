import { concat } from "./identity.js";
import { refuse } from "./refusal.js";

export const u8 = (value: number): Uint8Array => Uint8Array.of(value);

export const u16be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value, false);
  return bytes;
};

export const u32be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value, false);
  return bytes;
};

export const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

/** Minimal LEB128 — the same spelling the decoder accepts and no other. */
export const vu32 = (value: number): Uint8Array => {
  const bytes: number[] = [];
  let rest = value;
  do {
    const byte = rest & 0x7f;
    rest >>>= 7;
    bytes.push(rest === 0 ? byte : byte | 0x80);
  } while (rest !== 0);
  return Uint8Array.from(bytes);
};

/** Minimal LEB128 of a `u64`. */
export const vu64 = (value: bigint): Uint8Array => {
  const bytes: number[] = [];
  let rest = value;
  do {
    const byte = Number(rest & 0x7fn);
    rest >>= 7n;
    bytes.push(rest === 0n ? byte : byte | 0x80);
  } while (rest !== 0n);
  return Uint8Array.from(bytes);
};

export const framed = (bytes: Uint8Array): Uint8Array => concat(vu32(bytes.length), bytes);

/** Absent is one byte; present is its marker and the value. No third spelling. */
export const optional = (value: Uint8Array | null): Uint8Array =>
  value === null ? u8(0x00) : concat(u8(0x01), value);

const MAX_COUNT = 0xff_ff_ff_ff;

export class ByteReader {
  #at = 0;
  readonly #bytes: Uint8Array;

  constructor(bytes: Uint8Array) {
    this.#bytes = bytes;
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

  /**
   * A minimal LEB128 `u64`; the tenth byte may carry only the one bit left, as
   * `crates/merge/src/bytes.rs` reads it.
   */
  vu64(): bigint {
    let value = 0n;
    for (let index = 0n; index < 10n; index += 1n) {
      const byte = this.byte();
      if (index === 9n && byte > 0x01)
        refuse((byte & 0x80) === 0 ? "limitExceeded" : "nonCanonical");
      value |= BigInt(byte & 0x7f) << (index * 7n);
      if ((byte & 0x80) === 0) {
        if (index > 0n && byte === 0) refuse("nonCanonical");
        return value;
      }
    }
    return refuse("nonCanonical");
  }
}
