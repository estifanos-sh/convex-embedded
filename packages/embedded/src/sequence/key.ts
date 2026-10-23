/**
 * A value's key as Convex orders it in an index (convex-backend `crates/value/src/sorting.rs`
 * `write_sort_key`, at 306d92ae7c6dd52069ada3cf191f3688895a34a9): bytes that compare as Convex
 * compares the values and are equal exactly when the values are. A set keys its members by it, a
 * plain-value list tells its values apart by it, and both render in its order.
 * `crates/sequence/src/key.rs` writes the same bytes.
 */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { Values } from "./values";

const NULL = 0x03;
const ZERO = 0x08;
const FLOAT = 0x0d;
const FALSE = 0x0e;
const TRUE = 0x0f;
const STRING = 0x10;
const BYTES = 0x11;
const ARRAY = 0x12;
const OBJECT = 0x15;
const TERMINATOR = 0x00;
const ESCAPE = 0xff;
const MASK = (1n << 64n) - 1n;

export class Key {
  static of(value: Value): Uint8Array {
    const out: number[] = [];
    Key.#write(value, out);
    return Uint8Array.from(out);
  }

  /** Whether `left` and `right` are one value: their keys' bytes are equal. */
  static same(left: Value, right: Value): boolean {
    const a: number[] = [];
    const b: number[] = [];
    Key.#write(left, a);
    Key.#write(right, b);
    return a.length === b.length && a.every((byte, at) => byte === b[at]);
  }

  /** The key as text, for a map's lookups: its bytes in lowercase hex. */
  static text(this: void, value: Value): string {
    let out = "";
    for (const byte of Key.of(value)) out += byte.toString(16).padStart(2, "0");
    return out;
  }

  static #write(value: Value, out: number[]): void {
    if (value === null || value instanceof CommitTsPlaceholder) {
      out.push(NULL);
      return;
    }
    switch (typeof value) {
      case "boolean":
        out.push(value ? TRUE : FALSE);
        return;
      case "bigint":
        Key.#integer(value, out);
        return;
      case "number": {
        const view = new DataView(new ArrayBuffer(8));
        view.setFloat64(0, Number.isNaN(value) ? Number.NaN : value);
        const bits = view.getBigUint64(0);
        const ordered = bits >> 63n === 1n ? ~bits & MASK : bits | (1n << 63n);
        out.push(FLOAT);
        Key.#unsigned(ordered, 8, out);
        return;
      }
      case "string":
        out.push(STRING);
        Key.#escaped(Values.utf8(value), out);
        return;
    }
    if (value instanceof ArrayBuffer) {
      out.push(BYTES);
      Key.#escaped(new Uint8Array(value), out);
      return;
    }
    if (Array.isArray(value)) {
      out.push(ARRAY);
      for (const item of value) Key.#write(item, out);
      out.push(TERMINATOR);
      return;
    }
    out.push(OBJECT);
    for (const [key, field] of Values.entries(value)) {
      Key.#escaped(Values.utf8(key), out);
      // An empty field name is told apart from the object's end.
      if (key === "") out.push(ESCAPE);
      Key.#write(field, out);
    }
    out.push(TERMINATOR);
  }

  /** An int64 in the fewest of 1, 2, 4 or 8 big-endian bytes, its tag that many steps from zero's. */
  static #integer(integer: bigint, out: number[]): void {
    if (integer === 0n) {
      out.push(ZERO);
      return;
    }
    const fits = (bits: bigint): boolean =>
      integer >= -(1n << (bits - 1n)) && integer < 1n << (bits - 1n);
    const steps = fits(8n) ? 1 : fits(16n) ? 2 : fits(32n) ? 3 : 4;
    out.push(integer < 0n ? ZERO - steps : ZERO + steps);
    Key.#unsigned(BigInt.asUintN(64, integer), 1 << (steps - 1), out);
  }

  /** The low `width` bytes of `value`, big-endian. */
  static #unsigned(value: bigint, width: number, out: number[]): void {
    for (let at = width - 1; at >= 0; at -= 1) out.push(Number((value >> BigInt(8 * at)) & 0xffn));
  }

  /** `bytes` with every terminator escaped, then a terminator. */
  static #escaped(bytes: Uint8Array, out: number[]): void {
    for (const byte of bytes) {
      out.push(byte);
      if (byte === TERMINATOR) out.push(ESCAPE);
    }
    out.push(TERMINATOR);
  }
}
