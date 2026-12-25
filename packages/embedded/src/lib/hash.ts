import { record } from "./record";

import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { Writer } from "./writer";
import type { Canonical, Revision } from "../../../../docs/spec/runtime/value.yaml";

/** {@link Canonical} */
export class ValueHasher {
  readonly #out = new Writer();
  readonly #hasher = new Hasher(Domain.FILE);

  /** {@link Canonical} */
  value(domain: Domain, value: unknown): string {
    this.#out.clear();
    this.#out.value(value);
    return Hex.encode(this.#hasher.reset(domain).fixed(this.#out.finish()).finish());
  }

  /** {@link Canonical} */
  digest(value: unknown): string {
    return plainDigest(this.value(Domain.PLAIN, value));
  }
}

/** {@link Canonical}: a value's digest, from its `Domain.PLAIN` hash. */
export function plainDigest(hash: string): string {
  return hash.slice(0, 32);
}

/** {@link Canonical} */
export function hashValue(domain: Domain, value: unknown): string {
  return new ValueHasher().value(domain, value);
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
