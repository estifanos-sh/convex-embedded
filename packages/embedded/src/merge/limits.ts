import { CommitTsPlaceholder } from "convex/values";

import { LIMITS } from "../lib/limits";

/**
 * A value's Convex JSON as the wire carries it, `JSON.stringify(convexToJson(value))` in UTF-8,
 * measured one node at a time: what a node adds beside its items and entries. An int64 is
 * `{"$integer":…}`, bytes `{"$bytes":…}`, and a float JSON has no number for `{"$float":…}`. The
 * device measures the same, byte for byte (`crates/storage/src/json.rs` `node_size`).
 */
export class JsonSize {
  /** `{"$integer":"…"}`: braces, the quoted tag and its colon, and 8 bytes in quoted base64. */
  static readonly #INTEGER = 2 + 10 + 1 + 14;
  static readonly #FLOAT = 2 + 8 + 1 + 14;
  /** `{"$bytes":""}` around the base64. */
  static readonly #BYTES = 2 + 8 + 1 + 2;
  /** `{"$commitTs":null}`. */
  static readonly #COMMIT_TS = 2 + 11 + 1 + 4;

  static node(value: unknown): number {
    switch (typeof value) {
      case "boolean":
        return value ? 4 : 5;
      case "string":
        return JsonSize.text(value);
      case "bigint":
        return JsonSize.#INTEGER;
      case "number":
        return Number.isFinite(value) && !Object.is(value, -0)
          ? String(value).length
          : JsonSize.#FLOAT;
    }
    if (typeof value !== "object" || value === null) return 4;
    if (value instanceof ArrayBuffer) return JsonSize.#BYTES + Math.ceil(value.byteLength / 3) * 4;
    if (value instanceof CommitTsPlaceholder) return JsonSize.#COMMIT_TS;
    if (Array.isArray(value)) return 2 + Math.max(0, value.length - 1);
    let size = 1;
    for (const [key, entry] of Object.entries(value))
      if (entry !== undefined) size += JsonSize.text(key) + 2;
    return Math.max(2, size);
  }

  /**
   * `text` as `JSON.stringify` writes it, in UTF-8, counted from its code units: its quotes, each
   * escape, and a lone surrogate as the six-character escape a well-formed stringify writes.
   */
  static text(text: string): number {
    let bytes = text.length + 2;
    for (let at = 0; at < text.length; at += 1) {
      const unit = text.charCodeAt(at);
      if (unit >= 0x20 && unit < 0x80) {
        if (unit === 0x22 || unit === 0x5c) bytes += 1;
      } else if (unit < 0x20) {
        bytes +=
          unit === 0x08 || unit === 0x09 || unit === 0x0a || unit === 0x0c || unit === 0x0d ? 1 : 5;
      } else if (unit < 0x800) bytes += 1;
      else if (unit >= 0xd800 && unit <= 0xdfff) {
        const next = text.charCodeAt(at + 1);
        if (unit <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) {
          bytes += 2;
          at += 1;
        } else bytes += 5;
      } else bytes += 2;
    }
    return bytes;
  }
}

/**
 * Whether a projected value fits a Convex document's bounds: its Convex JSON at most
 * `documentBytes`, each object at most `objectFields` fields and each array at most `arrayItems`
 * items. Walked without recursion and stopped at the first bound crossed, so an oversized value
 * costs the bound, not its size. The device holds a projection to the same (`field/limits.rs`).
 */
export function fits(value: unknown): boolean {
  let bytes = 0;
  const stack: unknown[] = [value];
  while (stack.length > 0) {
    const next = stack.pop();
    if (Array.isArray(next)) {
      if (next.length > LIMITS.arrayItems) return false;
      for (let at = 0; at < next.length; at += 1) stack.push(next[at]);
    } else if (
      typeof next === "object" &&
      next !== null &&
      !(next instanceof ArrayBuffer) &&
      !(next instanceof CommitTsPlaceholder)
    ) {
      let fields = 0;
      for (const entry of Object.values(next)) {
        if (entry === undefined) continue;
        fields += 1;
        stack.push(entry);
      }
      if (fields > LIMITS.objectFields) return false;
    }
    bytes += JsonSize.node(next);
    if (bytes > LIMITS.documentBytes) return false;
  }
  return true;
}
