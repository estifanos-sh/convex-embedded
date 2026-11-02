/**
 * Whether a field's written value fits a Convex document's bounds as it will render
 * ({@link FitsLaw}): its Convex JSON at most `documentBytes`, measured as
 * `JSON.stringify(convexToJson(value))` writes it, each object at most `objectFields` fields and
 * each array at most `arrayItems` items. A list item or tree node the write places renders with the
 * `_id` it mints, and a node with its `children`, so both count where the written value leaves them
 * out. Walked without recursion and stopped at the first bound crossed, so an oversized value costs
 * the bound, not its size. `crates/sequence/src/fits.rs` measures the same.
 */
import { CommitTsPlaceholder, type Value } from "convex/values";

import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { type Kind, Schema } from "./schema";
import { type Fields, Values } from "./values";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";

/** `,"_id":"…"`: a comma, the quoted key and its colon, and 34 base64url characters quoted. */
const ID = 1 + 5 + 1 + 36;
/** `,"children":[]`. */
const CHILDREN = 1 + 10 + 1 + 2;

const refuse = (message: string): never => {
  throw new EmbeddedInadmissibleError("limitExceeded", { message });
};

interface Span {
  readonly from: number;
  readonly to: number;
  readonly length: number;
}

interface Cut {
  readonly path: readonly string[];
  readonly at: number;
  readonly cut: number;
}

export class Fits {
  /** Refuses `written` past a bound, `limitExceeded`, naming the bound. */
  static check(kind: Kind, written: Value): void {
    Fits.#walk(kind, written, new Map(), 0, true);
  }

  static size(kind: Kind, value: Value): number {
    return Fits.#walk(kind, value, new Map(), 0, false);
  }

  /** `check` of a windowed write on its cut, `bytes` the size of `base` ({@link FitsLaw}). */
  static cut(
    kind: Kind,
    base: Value,
    bytes: number,
    written: Value,
    windows: readonly Cut[],
  ): number {
    const held = new Map<string, Span>();
    const cut = new Map<string, Span>();
    for (const { path, at, cut: count } of windows) {
      const key = Fits.#key(path);
      const length = Values.items(Fits.#at(base, path)).length;
      const items = Values.items(Fits.#at(written, path)).length;
      held.set(key, { from: at, to: at + count, length });
      cut.set(key, { from: 0, to: items, length: length - count + items });
    }
    return Fits.#walk(kind, written, cut, bytes - Fits.#walk(kind, base, held, 0, false), true);
  }

  static #key(this: void, path: readonly string[]): string {
    return path.join("\u0000");
  }

  static #at(this: void, value: Value, path: readonly string[]): Value | undefined {
    let at: Value | undefined = value;
    for (const key of path) at = Values.get(at, key);
    return at;
  }

  static #walk(
    kind: Kind,
    value: Value,
    spans: ReadonlyMap<string, Span>,
    from: number,
    checked: boolean,
  ): number {
    let bytes = from;
    const stack: [Value, Kind | undefined, readonly string[] | undefined][] = [[value, kind, []]];
    for (;;) {
      const top = stack.pop();
      if (top === undefined) return bytes;
      const [held, at, path] = top;
      if (Array.isArray(held)) {
        const span = path === undefined ? undefined : spans.get(Fits.#key(path));
        const length = span?.length ?? held.length;
        bytes += span === undefined ? Fits.#node(held) : 2 + Math.max(0, length - 1);
        if (checked && length > LIMITS.arrayItems)
          refuse(`a field's array holds more than ${LIMITS.arrayItems} items`);
        const item = at === undefined ? undefined : Schema.item(at);
        const tree = at?.kind === "tree";
        for (let index = span?.from ?? 0; index < (span?.to ?? held.length); index++) {
          const member = held[index] ?? null;
          const fields = Values.object(member);
          if (item?.kind === "map" && fields !== undefined) {
            let count = Fits.#present(fields);
            if (fields._id === undefined) {
              bytes += ID;
              count++;
            }
            if (tree && fields.children === undefined) {
              bytes += CHILDREN;
              count++;
            }
            if (checked && count > LIMITS.objectFields) Fits.#fields();
          }
          stack.push([member, tree ? at : item, undefined]);
        }
      } else {
        bytes += Fits.#node(held);
        const fields = Values.object(held);
        if (fields !== undefined) {
          const entries = Values.entries(fields);
          if (checked && entries.length > LIMITS.objectFields) Fits.#fields();
          for (const [key, field] of entries) {
            // A tree's node is visited under the tree's kind: its `children` are the tree's.
            let nested: Kind | undefined;
            if (at?.kind === "tree") nested = key === "children" ? at : Schema.field(at.item, key);
            else nested = at === undefined ? undefined : Schema.field(at, key);
            stack.push([
              field,
              nested,
              path !== undefined && at?.kind === "map" ? [...path, key] : undefined,
            ]);
          }
        }
      }
      if (checked && bytes > LIMITS.documentBytes)
        refuse(`a field's value is more than ${LIMITS.documentBytes} bytes of JSON`);
    }
  }

  /** Refuses a plain text whose JSON is `json` bytes long past the document bound, as `check` does. */
  static text(json: number): void {
    if (json > LIMITS.documentBytes)
      refuse(`a field's value is more than ${LIMITS.documentBytes} bytes of JSON`);
  }

  static #fields(): never {
    return refuse(`a field's object holds more than ${LIMITS.objectFields} fields`);
  }

  /** What `value` adds to its JSON beside its items' and fields' values. */
  static #node(value: Value): number {
    if (value === null) return 4;
    switch (typeof value) {
      case "boolean":
        return value ? 4 : 5;
      case "bigint":
        return Fits.#tagged("$integer", 8);
      case "number":
        return Number.isFinite(value) && !Object.is(value, -0)
          ? String(value).length
          : Fits.#tagged("$float", 8);
      case "string":
        return Fits.#quoted(value);
    }
    if (value instanceof ArrayBuffer) return Fits.#tagged("$bytes", value.byteLength);
    if (value instanceof CommitTsPlaceholder) return 2 + Fits.#quoted("$commitTs") + 1 + 4;
    if (Array.isArray(value)) return 2 + Math.max(0, value.length - 1);
    let count = 0;
    let bytes = 2;
    for (const key in value)
      if (value[key] !== undefined) {
        count += 1;
        bytes += Fits.#quoted(key) + 1;
      }
    return bytes + Math.max(0, count - 1);
  }

  /** How many of an object's fields are present. */
  static #present(fields: Fields): number {
    let count = 0;
    for (const key in fields) if (fields[key] !== undefined) count += 1;
    return count;
  }

  /** `{"<tag>":"<base64 of len bytes>"}`. */
  static #tagged(tag: string, len: number): number {
    return 2 + Fits.#quoted(tag) + 1 + Math.ceil(len / 3) * 4 + 2;
  }

  /** A string's length as JSON: its quotes and each code unit's (`unit`). */
  static #quoted(text: string): number {
    let bytes = 2;
    let before = NaN;
    let unit = text.charCodeAt(0);
    for (let at = 0; at < text.length; at += 1) {
      const after = at + 1 < text.length ? text.charCodeAt(at + 1) : NaN;
      bytes += Fits.unit(unit, before, after);
      before = unit;
      unit = after;
    }
    return bytes;
  }

  /**
   * What code unit `unit` adds to its string's JSON, between the units `before` and `after` (`NaN`
   * at an end): its UTF-8 bytes or its escape; a surrogate pair is four bytes, two a unit, and a
   * lone surrogate the six-character escape a well-formed stringify writes. Summed over any cut of
   * a string, it is the string's JSON but its quotes, so a scan reading the string in pieces
   * measures it as it goes.
   */
  static unit(unit: number, before: number, after: number): number {
    if (unit >= 0x20 && unit < 0x80) return unit === 0x22 || unit === 0x5c ? 2 : 1;
    if (unit < 0x20)
      return unit === 0x08 || unit === 0x09 || unit === 0x0a || unit === 0x0c || unit === 0x0d
        ? 2
        : 6;
    if (unit < 0x800) return 2;
    if (unit >= 0xd800 && unit <= 0xdbff) return after >= 0xdc00 && after <= 0xdfff ? 2 : 6;
    if (unit >= 0xdc00 && unit <= 0xdfff) return before >= 0xd800 && before <= 0xdbff ? 2 : 6;
    return 3;
  }
}
