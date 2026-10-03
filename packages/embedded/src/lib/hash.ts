import { record } from "./record";
import { Value } from "../runtime/value";

import { sha256Bytes } from "./sha";

const SYNCHRONOUS_DIGEST_MAX_BYTES = 2048;

export async function hashValue(value: unknown): Promise<string> {
  const bytes = new TextEncoder().encode(canonicalJson(value));
  if (bytes.length <= SYNCHRONOUS_DIGEST_MAX_BYTES) return sha256Bytes(bytes);
  return await bytesHash(bytes);
}

export async function bytesHash(bytes: BufferSource): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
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

/**
 * `hashDocument` narrowed to the top-level `fields` a mutation read or wrote, or the whole row
 * when `fields` is undefined. A missing row hashes apart from one holding none of the fields.
 */
export async function hashFields(
  value: unknown,
  fields: readonly string[] | undefined,
  omittedFields: Iterable<string> = [],
): Promise<string> {
  if (fields === undefined) return await hashDocument(value, omittedFields);
  const row = record(value);
  if (row === undefined) return await hashValue(value);
  const picked = Object.fromEntries(
    fields.filter((field) => Object.hasOwn(row, field)).map((field) => [field, row[field]]),
  );
  return await hashDocument(picked, omittedFields);
}

export function omitFields<T extends Record<string, unknown>>(
  document: T,
  omitted: readonly string[],
): T {
  const result = structuredClone(document);
  for (const field of omitted) deletePath(result, field.split("."));
  return result;
}

function deletePath(value: Record<string, unknown>, path: string[]): void {
  const [head, ...tail] = path;
  if (head === undefined) return;
  if (tail.length === 0) {
    delete value[head];
    return;
  }
  const child = Object.hasOwn(value, head) ? record(value[head]) : undefined;
  if (child !== undefined) deletePath(child, tail);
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
