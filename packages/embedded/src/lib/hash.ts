import { record } from "./record";
import { Value } from "../runtime/value";

import { sha256Bytes, sha256Digest } from "./sha";
import { Writer } from "./writer";

/** The SHA-256 of a Convex value's one encoding, the bytes `crates/value` `Value::encode` writes. */
export async function hashValue(value: unknown): Promise<string> {
  const out = new Writer();
  out.value(value);
  return sha256Bytes(out.finish());
}

/**
 * A revision's content address: the hash of its row and values as every replica names them, the
 * row and each id inside its values by lineage id, so one state of one row has one id on the
 * device and the deployment alike.
 */
export async function revisionAddress(row: {
  table: string;
  lineage: string;
  deleted: boolean;
  value?: unknown;
}): Promise<string> {
  const value = row.deleted ? null : (row.value ?? null);
  return (
    await hashValue({ table: row.table, row: row.lineage, deleted: row.deleted, value })
  ).slice(0, 32);
}

/** The SHA-256 of bytes, as a Convex `v.bytes()` value holds it. */
export function bytesHash(bytes: BufferSource): ArrayBuffer {
  return sha256Digest(
    ArrayBuffer.isView(bytes)
      ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
      : new Uint8Array(bytes),
  ).slice().buffer;
}

export async function hashDocument(
  value: unknown,
  omittedFields: Iterable<string> = [],
): Promise<string> {
  const fields = record(value);
  if (fields === undefined) return hashValue(value);
  const { _id: _localOrHostedId, _creationTime: _localOrHostedCreationTime, ...rest } = fields;
  const omitted = [...omittedFields];
  if (omitted.length === 0) return hashValue(rest);
  return hashValue(omitFields(rest, omitted));
}

/** `document` without `omitted`'s dotted paths: only the objects along a path are copied. */
export function omitFields<T extends Record<string, unknown>>(
  document: T,
  omitted: readonly string[],
): T {
  const result = { ...document };
  for (const field of omitted) deletePath(result, field.split("."));
  return result;
}

function deletePath(value: Record<string, unknown>, path: string[]): void {
  const [head, ...tail] = path;
  if (head === undefined || !Object.hasOwn(value, head)) return;
  if (tail.length === 0) {
    delete value[head];
    return;
  }
  const child = record(value[head]);
  if (child === undefined) return;
  const copy = { ...child };
  Value.put(value, head, copy);
  deletePath(copy, tail);
}

export function canonicalJson(value: unknown): string {
  // Callers hand over arguments and rows already validated as Convex values; the conversion throws
  // on anything else, so the claim is checked at runtime. It keeps every key as data, so a
  // document's `__proto__` field is hashed rather than dropped.
  return canonical(Value.convexJson(value));
}

/** Code-point order, which is the byte order of the keys' UTF-8: what `crates/remote` sorts by. */
const byCodePoint = (left: string, right: string): number => {
  const a = Array.from(left);
  const b = Array.from(right);
  for (let at = 0; at < Math.min(a.length, b.length); at += 1) {
    const difference = (a[at]?.codePointAt(0) ?? 0) - (b[at]?.codePointAt(0) ?? 0);
    if (difference !== 0) return difference;
  }
  return a.length - b.length;
};

/**
 * The one spelling `crates/remote/src/codec.rs` `canonical_text` writes: keys in code-point order
 * (written out, since an object would put integer-like keys first), numbers as ECMAScript prints
 * them, strings as `JSON.stringify` escapes them.
 */
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  const fields = record(value);
  if (fields !== undefined) {
    const keys = Object.keys(fields).sort(byCodePoint);
    return `{${keys.map((key) => `${JSON.stringify(key)}:${canonical(fields[key])}`).join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}

export function sortJson(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(sortJson);
  const fields = record(value);
  if (fields === undefined) return value;
  return Object.fromEntries(
    Object.entries(fields)
      .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
      .map(([key, child]) => [key, sortJson(child)]),
  );
}
