/** {@link Compared} */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";
import type { Compared } from "../../../../docs/spec/fields/cost.yaml";

const encoder = new TextEncoder();

export type Fields = { readonly [key: string]: Value | undefined };

export function utf8Bytes(text: string): Uint8Array {
  return encoder.encode(text);
}

export function compareStrings(left: string, right: string): number {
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

export function compareBytes(a: Uint8Array, b: Uint8Array, end = a.length): number {
  const length = Math.min(end, b.length);
  for (let at = 0; at < length; at++) {
    const diff = (a[at] ?? 0) - (b[at] ?? 0);
    if (diff !== 0) return diff;
  }
  return end - b.length;
}

export function valueEntries(fields: Fields): (readonly [string, Value])[] {
  const out: (readonly [string, Value])[] = [];
  for (const [key, value] of Object.entries(fields))
    if (value !== undefined) out.push([key, value]);
  return out.sort(([a], [b]) => compareStrings(a, b));
}

export function valueObject(value: Value | undefined): Fields | undefined {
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

export function pendingValue(value: Value): boolean {
  if (!Array.isArray(value) && valueObject(value) === undefined)
    return value instanceof CommitTsPlaceholder;
  const stack: Value[] = [value];
  for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
    if (next instanceof CommitTsPlaceholder) return true;
    if (Array.isArray(next)) stack.push(...next);
    else {
      const fields = valueObject(next);
      if (fields !== undefined)
        for (const field of Object.values(fields)) if (field !== undefined) stack.push(field);
    }
  }
  return false;
}

export function valueField(value: Value | undefined, key: string): Value | undefined {
  return valueObject(value)?.[key];
}

export function valueItems(value: Value | undefined): readonly Value[] {
  return Array.isArray(value) ? value : [];
}

export function valueText(value: Value | undefined): string {
  return typeof value === "string" ? value : "";
}

export function equalValues(a: Value | undefined, b: Value | undefined): boolean {
  if (a === undefined || b === undefined) return a === b;
  return sameTree(a, b);
}

/** {@link Compared} */
function sameTree(a: Value, b: Value): boolean {
  if (typeof a === "string" || typeof a === "boolean" || typeof a === "bigint" || a === null)
    return a === b;
  if (typeof a === "number" && !Number.isNaN(a)) return Object.is(a, b);
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false;
    for (let at = 0; at < a.length; at++) if (!sameTree(a[at] ?? null, b[at] ?? null)) return false;
    return true;
  }
  const fields = ArrayBuffer.isView(a) ? undefined : valueObject(a);
  if (fields === undefined) return compareBytes(Values.encode(a), Values.encode(b)) === 0;
  const other = ArrayBuffer.isView(b) ? undefined : valueObject(b);
  if (other === undefined) return false;
  let present = 0;
  for (const key of Object.keys(fields)) {
    const held = fields[key];
    if (held === undefined) continue;
    const next = Object.hasOwn(other, key) ? other[key] : undefined;
    if (next === undefined || !sameTree(held, next)) return false;
    present++;
  }
  for (const key of Object.keys(other)) if (other[key] !== undefined) present--;
  return present === 0;
}

export class Values {
  static encode(value: Value): Uint8Array {
    return Writer.encode((out) => out.value(value));
  }

  static decode(bytes: Uint8Array): Value {
    const reader = new Reader(bytes);
    const value = reader.value();
    reader.finish();
    return value;
  }
}
