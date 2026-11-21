/**
 * A value's key as Convex orders it in an index (convex-backend `crates/value/src/sorting.rs`
 * `write_sort_key`, at 306d92ae7c6dd52069ada3cf191f3688895a34a9): bytes that compare as Convex
 * compares the values and are equal exactly when the values are. A set keys its members by it, a
 * plain-value list tells its values apart by it, and both render in its order.
 * `crates/sequence/src/key.rs` writes the same bytes.
 */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { put } from "../lib/reader";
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
const DIGITS = new TextEncoder().encode("0123456789abcdef");
const decoder = new TextDecoder();

interface In {
  readonly bytes: Uint8Array;
  at: number;
}

interface Out {
  bytes: Uint8Array;
  view: DataView;
  at: number;
}

export class Key {
  static of(value: Value): Uint8Array {
    const { bytes, at } = Key.#written(value);
    return bytes.slice(0, at);
  }

  /** Whether `left` and `right` are one value: their keys' bytes are equal. */
  static same(left: Value, right: Value): boolean {
    const [a, b] = [Key.of(left), Key.of(right)];
    return a.length === b.length && a.every((byte, at) => byte === b[at]);
  }

  /** The value `key` spells, or `undefined` where no value's key is `key`: the bytes it reads are the ones
   * {@link Key.of} spells, an int64 in its fewest bytes. A commit timestamp's
   * key is a null's, so it decodes as null. */
  static decode(this: void, key: Uint8Array): Value | undefined {
    const read = { bytes: key, at: 0 };
    const value = Key.#read(read);
    return value !== undefined && read.at === key.length ? value : undefined;
  }

  /** The key as text, for a map's lookups: its bytes in lowercase hex. */
  static text(this: void, value: Value): string {
    const { bytes, at: end } = Key.#written(value);
    const out = new Uint8Array(2 * end);
    for (let at = 0; at < end; at += 1) {
      const byte = bytes[at] ?? 0;
      out[2 * at] = DIGITS[byte >> 4] ?? 0;
      out[2 * at + 1] = DIGITS[byte & 0x0f] ?? 0;
    }
    return decoder.decode(out);
  }

  static #written(value: Value): Out {
    const bytes = new Uint8Array(64);
    const out: Out = { bytes, view: new DataView(bytes.buffer), at: 0 };
    Key.#write(value, out);
    return out;
  }

  static #write(value: Value, out: Out): void {
    if (value === null || value instanceof CommitTsPlaceholder) {
      Key.#push(out, NULL);
      return;
    }
    switch (typeof value) {
      case "boolean":
        Key.#push(out, value ? TRUE : FALSE);
        return;
      case "bigint":
        Key.#integer(value, out);
        return;
      case "number": {
        Key.#room(out, 9);
        const { bytes, at } = out;
        bytes[at] = FLOAT;
        out.view.setFloat64(at + 1, Number.isNaN(value) ? Number.NaN : value);
        if ((bytes[at + 1] ?? 0) >= 0x80)
          for (let i = at + 1; i < at + 9; i += 1) bytes[i] = ~(bytes[i] ?? 0);
        else bytes[at + 1] = (bytes[at + 1] ?? 0) | 0x80;
        out.at = at + 9;
        return;
      }
      case "string":
        Key.#push(out, STRING);
        Key.#escaped(Values.utf8(value), out);
        return;
    }
    if (value instanceof ArrayBuffer) {
      Key.#push(out, BYTES);
      Key.#escaped(new Uint8Array(value), out);
      return;
    }
    if (Array.isArray(value)) {
      Key.#push(out, ARRAY);
      for (const item of value) Key.#write(item, out);
      Key.#push(out, TERMINATOR);
      return;
    }
    Key.#push(out, OBJECT);
    for (const [key, field] of Values.entries(value)) {
      Key.#escaped(Values.utf8(key), out);
      // An empty field name is told apart from the object's end.
      if (key === "") Key.#push(out, ESCAPE);
      Key.#write(field, out);
    }
    Key.#push(out, TERMINATOR);
  }

  static #read(from: In): Value | undefined {
    const { bytes } = from;
    const tag = bytes[from.at];
    if (tag === undefined) return undefined;
    from.at += 1;
    switch (tag) {
      case NULL:
        return null;
      case FALSE:
        return false;
      case TRUE:
        return true;
      case ZERO:
        return 0n;
      case FLOAT: {
        const body = bytes.slice(from.at, from.at + 8);
        if (body.length < 8) return undefined;
        from.at += 8;
        if ((body[0] ?? 0) >= 0x80) body[0] = (body[0] ?? 0) & 0x7f;
        else for (let i = 0; i < 8; i += 1) body[i] = ~(body[i] ?? 0);
        return new DataView(body.buffer).getFloat64(0);
      }
      case STRING: {
        const text = Key.#unescaped(from);
        return text === undefined ? undefined : Key.#text(text);
      }
      case BYTES: {
        const raw = Key.#unescaped(from);
        return raw?.buffer;
      }
      case ARRAY: {
        const items: Value[] = [];
        while (bytes[from.at] !== TERMINATOR) {
          const item = Key.#read(from);
          if (item === undefined) return undefined;
          items.push(item);
        }
        from.at += 1;
        return items;
      }
      case OBJECT: {
        const fields: Record<string, Value> = {};
        for (;;) {
          let name: string | undefined = "";
          if (bytes[from.at] === TERMINATOR) {
            if (bytes[from.at + 1] !== ESCAPE) break;
            from.at += 2;
          } else {
            const raw = Key.#unescaped(from);
            name = raw === undefined || raw.includes(0) ? undefined : Key.#text(raw);
          }
          const field = name === undefined ? undefined : Key.#read(from);
          if (name === undefined || field === undefined) return undefined;
          put(fields, name, field);
        }
        from.at += 1;
        return fields;
      }
    }
    const steps = tag > ZERO ? tag - ZERO : ZERO - tag;
    if (steps < 1 || steps > 4 || tag < ZERO - 4 || tag > ZERO + 4) return undefined;
    const width = 1 << (steps - 1);
    if (from.at + width > bytes.length) return undefined;
    let bits = 0n;
    for (let at = 0; at < width; at += 1) bits = (bits << 8n) | BigInt(bytes[from.at + at] ?? 0);
    from.at += width;
    const integer = BigInt.asIntN(8 * width, bits);
    return integer !== 0n && Key.#steps(integer) === steps && integer < 0n === tag < ZERO
      ? integer
      : undefined;
  }

  /** How many steps from zero's tag the fewest bytes of a nonzero int64 put its tag. */
  static #steps(integer: bigint): number {
    const fits = (bits: bigint): boolean =>
      integer >= -(1n << (bits - 1n)) && integer < 1n << (bits - 1n);
    return fits(8n) ? 1 : fits(16n) ? 2 : fits(32n) ? 3 : 4;
  }

  static #text(bytes: Uint8Array): string | undefined {
    try {
      return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    } catch {
      return undefined;
    }
  }

  /** The bytes up to their terminator, each escaped terminator one zero byte. */
  static #unescaped(from: In): Uint8Array<ArrayBuffer> | undefined {
    const out: number[] = [];
    for (;;) {
      const byte = from.bytes[from.at];
      if (byte === undefined) return undefined;
      from.at += 1;
      if (byte !== TERMINATOR) {
        out.push(byte);
        continue;
      }
      if (from.bytes[from.at] !== ESCAPE) return new Uint8Array(out);
      from.at += 1;
      out.push(0);
    }
  }

  static #room(out: Out, more: number): void {
    if (out.at + more <= out.bytes.length) return;
    const bytes = new Uint8Array(Math.max(2 * out.bytes.length, out.at + more));
    bytes.set(out.bytes.subarray(0, out.at));
    out.bytes = bytes;
    out.view = new DataView(bytes.buffer);
  }

  static #push(out: Out, byte: number): void {
    Key.#room(out, 1);
    out.bytes[out.at] = byte;
    out.at += 1;
  }

  /** An int64 in the fewest of 1, 2, 4 or 8 big-endian bytes, its tag that many steps from zero's. */
  static #integer(integer: bigint, out: Out): void {
    if (integer === 0n) {
      Key.#push(out, ZERO);
      return;
    }
    const steps = Key.#steps(integer);
    Key.#push(out, integer < 0n ? ZERO - steps : ZERO + steps);
    const width = 1 << (steps - 1);
    const bits = BigInt.asUintN(64, integer);
    for (let at = width - 1; at >= 0; at -= 1)
      Key.#push(out, Number((bits >> BigInt(8 * at)) & 0xffn));
  }

  /** `bytes` with every terminator escaped, then a terminator. */
  static #escaped(bytes: Uint8Array, out: Out): void {
    Key.#room(out, 2 * bytes.length + 1);
    for (const byte of bytes) {
      out.bytes[out.at++] = byte;
      if (byte === TERMINATOR) out.bytes[out.at++] = ESCAPE;
    }
    out.bytes[out.at++] = TERMINATOR;
  }
}
