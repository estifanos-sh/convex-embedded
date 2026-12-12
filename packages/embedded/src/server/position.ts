import { record } from "../lib/record";
import { Value } from "../client/value";
import { IndexKey } from "./key";
import type { Stand } from "../../../../docs/spec/sync/pages.yaml";
import type { Seeked } from "../../../../docs/spec/queries/pagination.yaml";

/** {@link Seeked} */
export class Position {
  constructor(
    readonly key: readonly unknown[],
    readonly exact: boolean,
  ) {}

  near(order: "asc" | "desc"): Uint8Array {
    const key = IndexKey.encode(this.key);
    if (order === "asc") return key;
    return this.exact ? IndexKey.below(key) : IndexKey.above(key);
  }

  encode(): string {
    return JSON.stringify({ k: this.#key(), x: this.exact });
  }

  /** {@link Stand} */
  static handed(cursor: string, stand: Position | undefined): string {
    return JSON.stringify(stand === undefined ? { e: cursor } : { k: stand.#key(), e: cursor });
  }

  #key(): unknown[] {
    return this.key.map((value) => (value === undefined ? [] : [Value.convexJson(value)]));
  }

  static decode(text: string): Position | undefined {
    try {
      const fields = record(JSON.parse(text));
      if (fields === undefined) return undefined;
      const { k: key, x: exact } = fields;
      if (!Array.isArray(key) || typeof exact !== "boolean") return undefined;
      const values: unknown[] = [];
      for (const entry of key) {
        if (!Array.isArray(entry) || entry.length > 1) return undefined;
        values.push(entry.length === 0 ? undefined : Value.convex(entry[0]));
      }
      return new Position(values, exact);
    } catch {
      return undefined;
    }
  }
}
