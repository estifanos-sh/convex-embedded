import type { Value } from "convex/values";

import { record } from "../lib/record";
import type { Kind } from "../sequence/schema";
import type { Prepared } from "../../../../docs/spec/fields/log.yaml";
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";

/**
 * {@link Prepared}: `render(S + ops)` as a handler writes it. The render names each list item and
 * tree node by its `_id`, the ones the record's ops added by the ids they minted, which the
 * handler's run never saw: it wrote those items new, without an `_id` ({@link Diff}), and a new
 * node's parent by its index in the write. `held` is `render(S)`, whose ids are every item the
 * record found.
 */
export class Unminted {
  readonly #held = new Set<string>();
  #taken = false;

  constructor(
    private readonly kind: Kind,
    held: unknown,
  ) {
    this.#gather(kind, held);
  }

  /** `expected` with each item `render(S)` does not hold written new; none where it holds none,
   * so a write is judged by one digest unless a record added an item. */
  written<Held extends Value | undefined>(expected: Held): Held | undefined;
  written(expected: unknown): unknown {
    this.#taken = false;
    const written = this.#strip(this.kind, expected);
    return this.#taken ? written : undefined;
  }

  #gather(kind: Kind, value: unknown): void {
    switch (kind.kind) {
      case "map": {
        const fields = record(value);
        if (fields !== undefined)
          for (const [key, inner] of kind.fields) this.#gather(inner, fields[key]);
        return;
      }
      case "list":
      case "tree":
        if (!Array.isArray(value)) return;
        for (const item of value) {
          const id = record(item)?._id;
          if (typeof id === "string") this.#held.add(id);
          this.#gather(kind.item, item);
        }
        return;
      default:
        return;
    }
  }

  #strip(kind: Kind, value: unknown): unknown {
    switch (kind.kind) {
      case "map": {
        const fields = record(value);
        if (fields === undefined || value instanceof ArrayBuffer) return value;
        let out: Record<string, unknown> | undefined;
        for (const [key, inner] of kind.fields) {
          const at = fields[key];
          if (at === undefined) continue;
          const stripped = this.#strip(inner, at);
          if (stripped === at) continue;
          out ??= { ...fields };
          out[key] = stripped;
        }
        return out ?? value;
      }
      case "list":
      case "tree": {
        if (!Array.isArray(value)) return value;
        const fresh = new Map<string, number>();
        for (const [at, item] of value.entries()) {
          const id = record(item)?._id;
          if (typeof id === "string" && !this.#held.has(id)) fresh.set(id, at);
        }
        if (fresh.size > 0) this.#taken = true;
        return value.map((item) => {
          const inner = this.#strip(kind.item, item);
          const fields = record(inner);
          if (fields === undefined || inner instanceof ArrayBuffer) return inner;
          const id = fields._id;
          const parent = kind.kind === "tree" ? fields.parent : undefined;
          const placed = typeof parent === "string" ? fresh.get(parent) : undefined;
          const unnamed = typeof id === "string" && fresh.has(id);
          if (!unnamed && placed === undefined) return inner;
          const { _id, ...rest } = fields;
          return {
            ...rest,
            ...(unnamed || _id === undefined ? {} : { _id }),
            ...(placed === undefined ? {} : { parent: placed }),
          };
        });
      }
      default:
        return value;
    }
  }
}
