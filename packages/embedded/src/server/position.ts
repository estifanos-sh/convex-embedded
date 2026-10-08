import { record } from "../lib/record";
import { Value } from "../runtime/value";
import { IndexKey } from "./key";

/**
 * Where a page past a device's boundary stands in its index: a key, every field's value past the
 * read's equality prefix, and whether it is a row's own key. A row's own key stands at it, and
 * one the boundary named without its row before every row holding those values. A page that ends
 * at a row hands on that row's key, so its successor seeks past it as its first page sought past
 * the boundary, and a pin is a key the page reads through.
 */
export class Position {
  constructor(
    readonly key: readonly unknown[],
    readonly exact: boolean,
  ) {}

  /** The key a row sorts after when it stands past this position in `order`. */
  near(order: "asc" | "desc"): Uint8Array {
    const key = IndexKey.encode(this.key);
    if (order === "asc") return key;
    return this.exact ? IndexKey.below(key) : IndexKey.above(key);
  }

  encode(): string {
    return JSON.stringify({
      k: this.key.map((value) => (value === undefined ? [] : [Value.convexJson(value)])),
      x: this.exact,
    });
  }

  /** The position `text` names, or `undefined` for text that is not one. */
  static decode(text: string): Position | undefined {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      return undefined;
    }
    const fields = record(parsed);
    if (fields === undefined) return undefined;
    const { k: key, x: exact } = fields;
    if (!Array.isArray(key) || typeof exact !== "boolean") return undefined;
    const values: unknown[] = [];
    for (const entry of key) {
      if (!Array.isArray(entry) || entry.length > 1) return undefined;
      values.push(entry.length === 0 ? undefined : Value.convex(entry[0]));
    }
    return new Position(values, exact);
  }
}
