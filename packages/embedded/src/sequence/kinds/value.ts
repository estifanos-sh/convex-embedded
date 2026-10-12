/**
 * The values a collaborative field holds where they are plain, and the one byte form the digest,
 * a set's member key and every wire message write them in: fixed-width big-endian integers,
 * `lp(x) = u32be(len) ‖ x`, and a tag before each value. `crates/sequence/src/value.rs` writes the
 * same bytes.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Hash, Scalar } from "../proto/id";

export type Value =
  | null
  | boolean
  | number
  | string
  | readonly Value[]
  | { readonly [key: string]: Value };

const encoder = new TextEncoder();

export class Bytes {
  #buffer = new Uint8Array(64);
  #at = 0;

  #reserve(extra: number): void {
    if (this.#at + extra <= this.#buffer.length) return;
    const grown = new Uint8Array(Math.max(this.#buffer.length * 2, this.#at + extra));
    grown.set(this.#buffer.subarray(0, this.#at));
    this.#buffer = grown;
  }

  u8(value: number): void {
    this.#reserve(1);
    this.#buffer[this.#at++] = value;
  }

  u32(value: number): void {
    this.#reserve(4);
    new DataView(this.#buffer.buffer).setUint32(this.#at, value);
    this.#at += 4;
  }

  /** A nonnegative integer below 2^53, as eight bytes. */
  u64(value: number): void {
    this.u32(Math.floor(value / 0x1_0000_0000));
    this.u32(value % 0x1_0000_0000);
  }

  f64(value: number): void {
    this.#reserve(8);
    new DataView(this.#buffer.buffer).setFloat64(this.#at, value);
    this.#at += 8;
  }

  len(value: number): void {
    this.u32(value);
  }

  raw(bytes: Uint8Array): void {
    this.#reserve(bytes.length);
    this.#buffer.set(bytes, this.#at);
    this.#at += bytes.length;
  }

  lp(bytes: Uint8Array): void {
    this.len(bytes.length);
    this.raw(bytes);
  }

  str(text: string): void {
    this.lp(encoder.encode(text));
  }

  id(id: Scalar): void {
    this.raw(id.bytes);
  }

  optId(id: Scalar | undefined): void {
    if (id === undefined) this.u8(0);
    else {
      this.u8(1);
      this.id(id);
    }
  }

  optValue(value: Value | undefined): void {
    if (value === undefined) this.u8(0);
    else {
      this.u8(1);
      Values.encode(value, this);
    }
  }

  finish(): Uint8Array {
    return this.#buffer.slice(0, this.#at);
  }
}

/** Order two byte strings as Rust orders `Vec<u8>`. */
export function compareBytes(a: Uint8Array, b: Uint8Array): number {
  const len = Math.min(a.length, b.length);
  for (let at = 0; at < len; at++) {
    const diff = (a[at] as number) - (b[at] as number);
    if (diff !== 0) return diff;
  }
  return a.length - b.length;
}

/** Order two strings by their UTF-8 bytes, as Rust orders `String`. */
export function compareText(a: string, b: string): number {
  return a === b ? 0 : compareBytes(encoder.encode(a), encoder.encode(b));
}

export class Values {
  static encode(value: Value, out: Bytes): void {
    if (value === null) out.u8(0);
    else if (value === false) out.u8(1);
    else if (value === true) out.u8(2);
    else if (typeof value === "number") {
      out.u8(3);
      out.f64(value);
    } else if (typeof value === "string") {
      out.u8(4);
      out.str(value);
    } else if (Array.isArray(value)) {
      out.u8(5);
      out.len(value.length);
      for (const item of value as readonly Value[]) Values.encode(item, out);
    } else {
      const fields = value as { readonly [key: string]: Value };
      const keys = Object.keys(fields).sort(compareText);
      out.u8(6);
      out.len(keys.length);
      for (const key of keys) {
        out.str(key);
        Values.encode(fields[key] as Value, out);
      }
    }
  }

  /** The value's bytes: a set's member key, and what two values are compared by. */
  static bytes(value: Value): Uint8Array {
    const out = new Bytes();
    Values.encode(value, out);
    return out.finish();
  }

  static equal(a: Value | undefined, b: Value | undefined): boolean {
    if (a === undefined || b === undefined) return a === b;
    return compareBytes(Values.bytes(a), Values.bytes(b)) === 0;
  }

  /** `val(v) = H(value, encode(v))`. */
  static digest(value: Value): Uint8Array {
    return Hash.of("value", Values.bytes(value));
  }

  static get(value: Value | undefined, key: string): Value | undefined {
    if (value === null || value === undefined || typeof value !== "object" || Array.isArray(value))
      return undefined;
    return (value as { readonly [key: string]: Value })[key];
  }

  static items(value: Value | undefined): readonly Value[] {
    return Array.isArray(value) ? (value as readonly Value[]) : [];
  }

  static text(value: Value | undefined): string {
    return typeof value === "string" ? value : "";
  }

  static number(value: Value | undefined): number {
    return typeof value === "number" ? value : 0;
  }

  static object(value: Value | undefined): { readonly [key: string]: Value } | undefined {
    if (value === null || value === undefined || typeof value !== "object" || Array.isArray(value))
      return undefined;
    return value as { readonly [key: string]: Value };
  }
}

const HEX = "0123456789abcdef";

/** An element id as an application reads it: the 25 bytes in lowercase hex. */
export function hex(bytes: Uint8Array): string {
  let out = "";
  for (const byte of bytes) out += (HEX[byte >> 4] as string) + (HEX[byte & 15] as string);
  return out;
}

/** The element an application's `_id` names, when it is one. */
export function unhex(text: string): Scalar | undefined {
  if (text.length !== 50 || !/^[0-9a-f]+$/.test(text)) return undefined;
  const bytes = new Uint8Array(25);
  for (let at = 0; at < 25; at++) bytes[at] = Number.parseInt(text.slice(at * 2, at * 2 + 2), 16);
  return Scalar.decode(bytes);
}

export function invariant(message: string): never {
  throw new EmbeddedInvariantError(message);
}
