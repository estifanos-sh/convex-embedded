import { record } from "./record";
import { Value } from "../client/value";

import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { Writer } from "./writer";
import type { Fingerprint, Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/** The digest of a Convex value's one encoding, the bytes `crates/value` `Value::encode` writes. */
export function hashValue(domain: Domain, value: unknown): string {
  const out = new Writer();
  out.value(value);
  return Hex.encode(new Hasher(domain).fixed(out.finish()).finish());
}

/**
 * A revision's content address: the hash of its row and values as every replica names them, the
 * row and each id inside its values by lineage id, so one state of one row has one id on the
 * device and the deployment alike.
 */
export function revisionAddress(row: {
  table: string;
  lineage: string;
  deleted: boolean;
  value?: unknown;
}): string {
  const value = row.deleted ? null : (row.value ?? null);
  return hashValue(Domain.REVISION, {
    table: row.table,
    row: row.lineage,
    deleted: row.deleted,
    value,
  }).slice(0, 32);
}

/** The digest of a row's plain fields: its system fields and `omittedFields`' paths left out. */
export function hashDocument(value: unknown, omittedFields: Iterable<string> = []): string {
  const fields = record(value);
  if (fields === undefined) return hashValue(Domain.PLAIN, value);
  const { _id: _localOrHostedId, _creationTime: _localOrHostedCreationTime, ...rest } = fields;
  const omitted = [...omittedFields];
  if (omitted.length === 0) return hashValue(Domain.PLAIN, rest);
  return hashValue(Domain.PLAIN, omitFields(rest, omitted));
}

/** {@link Fingerprint}: the first 8 bytes of the row's `member` digest. */
export function fingerprint(
  table: string,
  rowId: string,
  plainHash: string,
  merge: readonly Record<string, unknown>[],
  files: readonly (readonly [string, string | null])[],
): Uint8Array {
  const out = new Writer();
  out.value({
    table,
    rowId,
    plainHash,
    merge: merge.map(({ cap: _sealed, ...manifest }) => manifest),
    files,
  });
  return new Hasher(Domain.MEMBER).fixed(out.finish()).finish().subarray(0, 8);
}

/** {@link Unreturned} */
export function withheldPrint(table: string, rowId: string): Uint8Array {
  return fingerprint(table, rowId, "withheld", [], []);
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
  return canonicalText(Value.convexJson(value));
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
 * The one spelling of a value's canonical text: keys in code-point order
 * (written out, since an object would put integer-like keys first), numbers as ECMAScript prints
 * them, strings as `JSON.stringify` escapes them.
 */
export function canonicalText(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonicalText).join(",")}]`;
  const fields = record(value);
  if (fields !== undefined) {
    const keys = Object.keys(fields).sort(byCodePoint);
    return `{${keys.map((key) => `${JSON.stringify(key)}:${canonicalText(fields[key])}`).join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}
