import { record } from "./record";
import { Value } from "../client/value";

import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { Prints } from "./prints";
import { Writer } from "./writer";
import type { Fingerprint } from "../../../../docs/spec/sync/pages.yaml";
import type { Canonical, Revision } from "../../../../docs/spec/runtime/value.yaml";

/** {@link Canonical} */
export function hashValue(domain: Domain, value: unknown): string {
  const out = new Writer();
  out.value(value);
  return Hex.encode(new Hasher(domain).fixed(out.finish()).finish());
}

/** {@link Revision} */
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

/** {@link Canonical} */
export function hashDocument(value: unknown, omittedFields: Iterable<string> = []): string {
  return new Prints().plain(value, [...omittedFields]);
}

/** {@link Fingerprint} */
export function fingerprint(
  table: string,
  rowId: string,
  plainHash: string,
  merge: readonly Record<string, unknown>[],
  files: readonly (readonly [string, string | null])[],
): Uint8Array {
  return new Prints().member(table, rowId, plainHash, merge, files);
}

export function canonicalJson(value: unknown): string {
  // docs/spec/runtime/value.yaml, Canonical
  return canonicalText(Value.convexJson(value));
}

/** {@link Canonical} */
const byCodePoint = (left: string, right: string): number => {
  const a = Array.from(left);
  const b = Array.from(right);
  for (let at = 0; at < Math.min(a.length, b.length); at += 1) {
    const difference = (a[at]?.codePointAt(0) ?? 0) - (b[at]?.codePointAt(0) ?? 0);
    if (difference !== 0) return difference;
  }
  return a.length - b.length;
};

/** {@link Canonical} */
export function canonicalText(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonicalText).join(",")}]`;
  const fields = record(value);
  if (fields !== undefined) {
    const keys = Object.keys(fields).sort(byCodePoint);
    return `{${keys.map((key) => `${JSON.stringify(key)}:${canonicalText(fields[key])}`).join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}
