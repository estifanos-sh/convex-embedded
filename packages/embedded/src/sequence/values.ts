/** {@link Compared} */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { Hasher } from "../lib/digest";
import { Reader } from "../lib/reader";
import { Domain } from "../lib/domain";
import { Writer } from "../lib/writer";
import type { Compared } from "../../../../docs/spec/fields/cost.yaml";

const encoder = new TextEncoder();

export type Fields = { readonly [key: string]: Value | undefined };

export class Values {
  static utf8(text: string): Uint8Array {
    return encoder.encode(text);
  }

  static compare(this: void, left: string, right: string): number {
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

  static bytes(a: Uint8Array, b: Uint8Array, end = a.length): number {
    const length = Math.min(end, b.length);
    for (let at = 0; at < length; at++) {
      const diff = (a[at] ?? 0) - (b[at] ?? 0);
      if (diff !== 0) return diff;
    }
    return end - b.length;
  }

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

  static pending(value: Value): boolean {
    if (!Array.isArray(value) && Values.object(value) === undefined)
      return value instanceof CommitTsPlaceholder;
    const stack: Value[] = [value];
    for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
      if (next instanceof CommitTsPlaceholder) return true;
      if (Array.isArray(next)) stack.push(...next);
      else {
        const fields = Values.object(next);
        if (fields !== undefined)
          for (const field of Object.values(fields)) if (field !== undefined) stack.push(field);
      }
    }
    return false;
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

  static decode(bytes: Uint8Array): Value {
    const reader = new Reader(bytes);
    const value = reader.value();
    reader.finish();
    return value;
  }

  static nesting(value: Value): number {
    let deepest = 0;
    const stack: [Value, number][] = [[value, 0]];
    for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
      const [held, depth] = next;
      if (Array.isArray(held)) for (const item of held) stack.push([item, depth + 1]);
      else {
        const fields = Values.object(held);
        if (fields === undefined) continue;
        for (const item of Object.values(fields))
          if (item !== undefined) stack.push([item, depth + 1]);
      }
      deepest = Math.max(deepest, depth + 1);
    }
    return deepest;
  }

  static equal(a: Value | undefined, b: Value | undefined): boolean {
    if (a === undefined || b === undefined) return a === b;
    return Values.#same(a, b);
  }

  /** {@link Compared} */
  static #same(a: Value, b: Value): boolean {
    if (typeof a === "string" || typeof a === "boolean" || typeof a === "bigint" || a === null)
      return a === b;
    if (typeof a === "number" && !Number.isNaN(a)) return Object.is(a, b);
    if (Array.isArray(a)) {
      if (!Array.isArray(b) || a.length !== b.length) return false;
      for (let at = 0; at < a.length; at++)
        if (!Values.#same(a[at] ?? null, b[at] ?? null)) return false;
      return true;
    }
    const fields = ArrayBuffer.isView(a) ? undefined : Values.object(a);
    if (fields === undefined) return Values.bytes(Values.encode(a), Values.encode(b)) === 0;
    const other = ArrayBuffer.isView(b) ? undefined : Values.object(b);
    if (other === undefined) return false;
    let present = 0;
    for (const key of Object.keys(fields)) {
      const held = fields[key];
      if (held === undefined) continue;
      const next = Object.hasOwn(other, key) ? other[key] : undefined;
      if (next === undefined || !Values.#same(held, next)) return false;
      present++;
    }
    for (const key of Object.keys(other)) if (other[key] !== undefined) present--;
    return present === 0;
  }

  static digest(value: Value): Uint8Array {
    return Values.hash(Values.encode(value));
  }

  static hash(encoded: Uint8Array): Uint8Array {
    return new Hasher(Domain.VISIBLE_VALUE).fixed(encoded).finish();
  }
}
