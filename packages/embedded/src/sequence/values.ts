/**
 * Convex values as a field holds them where they are plain: read without a cast, compared by their
 * one encoding (`lib/writer.ts`, `crates/value`'s `Value::encode`), and digested as the visible
 * digest names a value (protocol §2.5, `val(v) = H(value, encode(v))`).
 * `crates/sequence/src/values.rs` is the same.
 */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Writer } from "../lib/writer";

const encoder = new TextEncoder();

export type Fields = { readonly [key: string]: Value | undefined };

export class Values {
  static utf8(text: string): Uint8Array {
    return encoder.encode(text);
  }

  /**
   * Text in UTF-8 byte order, which is code point order, as Rust orders `str`. UTF-16 code units
   * order the same except where a surrogate meets a unit from U+E000 up.
   */
  static compare(left: string, right: string): number {
    const length = Math.min(left.length, right.length);
    for (let index = 0; index < length; index++) {
      const a = left.charCodeAt(index);
      const b = right.charCodeAt(index);
      if (a === b) continue;
      if (a >= 0xd800 && b >= 0xd800) {
        const pointA = left.codePointAt(index) ?? a;
        const pointB = right.codePointAt(index) ?? b;
        return pointA - pointB;
      }
      return a - b;
    }
    return left.length - right.length;
  }

  /** Byte strings as Rust orders `[u8]`. */
  static bytes(a: Uint8Array, b: Uint8Array): number {
    const length = Math.min(a.length, b.length);
    for (let at = 0; at < length; at++) {
      const diff = (a[at] ?? 0) - (b[at] ?? 0);
      if (diff !== 0) return diff;
    }
    return a.length - b.length;
  }

  /** An object's present fields in UTF-8 order of their names, as a Convex object holds them. */
  static entries(fields: Fields): (readonly [string, Value])[] {
    const out: (readonly [string, Value])[] = [];
    for (const [key, value] of Object.entries(fields))
      if (value !== undefined) out.push([key, value]);
    return out.sort(([a], [b]) => Values.compare(a, b));
  }

  static object(value: Value | undefined): Fields | undefined {
    if (
      value === null ||
      value === undefined ||
      typeof value !== "object" ||
      Array.isArray(value) ||
      value instanceof ArrayBuffer ||
      value instanceof CommitTsPlaceholder
    )
      return undefined;
    return value;
  }

  static get(value: Value | undefined, key: string): Value | undefined {
    return Values.object(value)?.[key];
  }

  static items(value: Value | undefined): readonly Value[] {
    return Array.isArray(value) ? value : [];
  }

  static text(value: Value | undefined): string {
    return typeof value === "string" ? value : "";
  }

  static encode(value: Value): Uint8Array {
    return Writer.encode((out) => out.value(value));
  }

  static equal(a: Value | undefined, b: Value | undefined): boolean {
    if (a === undefined || b === undefined) return a === b;
    return Values.bytes(Values.encode(a), Values.encode(b)) === 0;
  }

  /** `val(v) = H(value, encode(v))`. */
  static digest(value: Value): Uint8Array {
    return new Hasher(Domain.VISIBLE_VALUE).fixed(Values.encode(value)).finish();
  }
}
