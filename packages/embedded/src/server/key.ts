import { CommitTsPlaceholder } from "convex/values";

import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { record } from "../lib/record";

const TAG = {
  end: 0x00,
  undefined: 0x01,
  null: 0x02,
  int64: 0x03,
  float64: 0x04,
  boolean: 0x05,
  string: 0x06,
  bytes: 0x07,
  array: 0x08,
  object: 0x09,
} as const;

/** Above every tag, so a bound built from it sorts after each key that starts with its prefix. */
const TOP = 0xff;
const SIGN = 0x8000000000000000n;
const MASK = 0xffffffffffffffffn;

/**
 * Index sort keys: a tuple of Convex values encoded so that comparing the bytes orders the tuples
 * exactly as Convex's index does (`Value.compare`, and the backend's `values_to_bytes`). A string
 * or bytes element escapes `0x00` as `0x00 0xff` and ends at `0x00`, below every tag, so a tuple
 * sorts before any tuple it prefixes. The id closes every key as a string, as the backend's
 * `IndexKey::to_bytes` writes it (`ConvexValue::String` of the encoded id): within one table every
 * id has one length and base32 keeps byte order, so ties order by internal id.
 */
export class IndexKey {
  readonly #bytes: number[] = [];

  static encode(values: readonly unknown[]): Uint8Array {
    const key = new IndexKey();
    for (const value of values) key.#value(value);
    return Uint8Array.from(key.#bytes);
  }

  /** The fields an index's keys hold, in order: the declared ones and then the id. */
  static fields(declared: readonly string[]): string[] {
    return declared.at(-1) === "_id" ? [...declared] : [...declared, "_id"];
  }

  /** Keys encoded one element each, joined into the key of their tuple. */
  static join(parts: readonly Uint8Array[]): Uint8Array {
    const joined = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
    let offset = 0;
    for (const part of parts) {
      joined.set(part, offset);
      offset += part.length;
    }
    return joined;
  }

  /** An exclusive lower bound just below `key`: every key ends in the id's `0x00` terminator. */
  static below(key: Uint8Array): Uint8Array {
    return key.slice(0, -1);
  }

  /** A bound above every key that starts with `prefix`. */
  static above(prefix: Uint8Array): Uint8Array {
    const bound = new Uint8Array(prefix.length + 1);
    bound.set(prefix);
    bound[prefix.length] = TOP;
    return bound;
  }

  /** The 32-byte topic of a tuple: a row `[table, null, id]` or a range `[table, index, ...prefix]`. */
  static topic(values: readonly unknown[]): Uint8Array {
    return new Hasher(Domain.INDEX_TOPIC).fixed(IndexKey.encode(values)).finish();
  }

  static compare(left: Uint8Array, right: Uint8Array): number {
    const length = Math.min(left.length, right.length);
    for (let index = 0; index < length; index += 1) {
      const difference = (left[index] ?? 0) - (right[index] ?? 0);
      if (difference !== 0) return difference;
    }
    return left.length - right.length;
  }

  #value(value: unknown): void {
    if (value === undefined) this.#bytes.push(TAG.undefined);
    else if (value === null) this.#bytes.push(TAG.null);
    else if (typeof value === "bigint" || value instanceof CommitTsPlaceholder) {
      this.#bytes.push(TAG.int64);
      this.#word(typeof value === "bigint" ? (BigInt.asUintN(64, value) ^ SIGN) & MASK : MASK);
    } else if (typeof value === "number") this.#float(value);
    else if (typeof value === "boolean") this.#bytes.push(TAG.boolean, value ? 1 : 0);
    else if (typeof value === "string") {
      this.#bytes.push(TAG.string);
      this.#escaped(new TextEncoder().encode(value));
    } else if (value instanceof ArrayBuffer) {
      this.#bytes.push(TAG.bytes);
      this.#escaped(new Uint8Array(value));
    } else if (Array.isArray(value)) {
      this.#bytes.push(TAG.array);
      for (const element of value) this.#value(element);
      this.#bytes.push(TAG.end);
    } else {
      const fields = record(value);
      if (fields === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An index key holds only Convex values.");
      this.#bytes.push(TAG.object);
      for (const key of Object.keys(fields).sort()) {
        this.#bytes.push(TAG.string);
        this.#escaped(new TextEncoder().encode(key));
        this.#value(fields[key]);
      }
      this.#bytes.push(TAG.end);
    }
  }

  /**
   * A float in IEEE total order (-0 below 0), as `Value.compare` orders it: every NaN is the
   * positive one the codec writes, above every number.
   */
  #float(value: number): void {
    if (Number.isNaN(value)) {
      this.#bytes.push(TAG.float64, 2);
      return;
    }
    const view = new DataView(new ArrayBuffer(8));
    view.setFloat64(0, value);
    const bits = view.getBigUint64(0);
    this.#bytes.push(TAG.float64, 1);
    this.#word((bits & SIGN) !== 0n ? ~bits & MASK : bits ^ SIGN);
  }

  #word(word: bigint): void {
    for (let shift = 56n; shift >= 0n; shift -= 8n) {
      this.#bytes.push(Number((word >> shift) & 0xffn));
    }
  }

  #escaped(bytes: Uint8Array): void {
    for (const byte of bytes) {
      this.#bytes.push(byte);
      if (byte === TAG.end) this.#bytes.push(TOP);
    }
    this.#bytes.push(TAG.end);
  }
}
