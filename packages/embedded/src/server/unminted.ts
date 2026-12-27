import type { Value } from "convex/values";

import { digest } from "../component/chunked/version";
import { record } from "../lib/record";
import type { Kind } from "../sequence/schema";
import type { Prepared } from "../../../../docs/spec/fields/log.yaml";
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";

/** docs/spec/fields/kinds.yaml, Opaque */
const UNINDEXED = /^d(?:n0|1073741824)\./;

/** {@link Prepared}, {@link Diff} */
export class Unminted {
  readonly #held = new Set<string>();
  #taken = false;

  constructor(
    private readonly kind: Kind,
    held: unknown,
  ) {
    this.#gather(kind, held);
  }

  /** docs/spec/fields/log.yaml, Prepared */
  static held(kind: Kind, written: Value, merged: Value, writer: number): Value {
    const own = new Unminted(kind, merged);
    const indexed = own.#indexed(kind, written, writer);
    return own.written(indexed) ?? indexed;
  }

  #indexed(kind: Kind, value: Value, writer: number): Value;
  #indexed(kind: Kind, value: unknown, writer: number): unknown;
  #indexed(kind: Kind, value: unknown, writer: number): unknown {
    if (kind.kind === "map") {
      const fields = record(value);
      if (fields === undefined || value instanceof ArrayBuffer) return value;
      const out: Record<string, unknown> = { ...fields };
      for (const [key, inner] of kind.fields)
        if (out[key] !== undefined) out[key] = this.#indexed(inner, out[key], writer);
      return out;
    }
    if ((kind.kind !== "list" && kind.kind !== "tree") || !Array.isArray(value)) return value;
    const named = (id: unknown): unknown =>
      typeof id === "string" ? id.replace(UNINDEXED, `d${writer}.`) : id;
    return value.map((item: unknown) => {
      const inner = this.#indexed(kind.item, item, writer);
      const fields = record(inner);
      if (fields === undefined || inner instanceof ArrayBuffer) return inner;
      return {
        ...fields,
        ...(fields._id === undefined ? {} : { _id: named(fields._id) }),
        ...(kind.kind !== "tree" || fields.parent === undefined
          ? {}
          : { parent: named(fields.parent) }),
      };
    });
  }

  holds(id: string): boolean {
    return this.#held.has(id);
  }

  written<Held extends Value | undefined>(expected: Held): Held | undefined;
  written(expected: unknown): unknown;
  written(expected: unknown): unknown {
    this.#taken = false;
    const written = this.#strip(this.kind, expected);
    return this.#taken ? written : undefined;
  }

  /** {@link Diff}; docs/spec/fields/merge.yaml, Assigned: `written` with each item it leaves
   * without an `_id` under that of an item new in `expected`, one alike first, then in order. */
  named<Held extends Value>(written: Held, expected: Value): Held;
  named(written: unknown, expected: unknown): unknown {
    return this.#name(this.kind, written, expected);
  }

  #name(kind: Kind, written: unknown, expected: unknown): unknown {
    switch (kind.kind) {
      case "map": {
        const fields = record(written);
        if (fields === undefined || written instanceof ArrayBuffer) return written;
        const held = record(expected);
        let out: Record<string, unknown> | undefined;
        for (const [key, inner] of kind.fields) {
          const at = fields[key];
          if (at === undefined) continue;
          const named = this.#name(inner, at, held?.[key]);
          if (named === at) continue;
          out ??= { ...fields };
          out[key] = named;
        }
        return out ?? written;
      }
      case "list":
      case "tree": {
        if (!Array.isArray(written) || !Array.isArray(expected)) return written;
        return this.#paired(kind, written, expected);
      }
      default:
        return written;
    }
  }

  #paired(
    kind: Extract<Kind, { kind: "list" | "tree" }>,
    written: readonly unknown[],
    expected: readonly unknown[],
  ): unknown {
    const items = new Map<string, unknown>();
    for (const item of expected) {
      const id = record(item)?._id;
      if (typeof id === "string") items.set(id, item);
    }
    const ids = written.map((item) => {
      const id = record(item)?._id;
      return typeof id === "string" ? id : undefined;
    });
    const fresh = new Set([...items.keys()].filter((id) => !this.#held.has(id)));
    for (const id of ids) if (id !== undefined) fresh.delete(id);
    const unnamed = written.flatMap((item, at) =>
      ids[at] === undefined && record(item) !== undefined && !(item instanceof ArrayBuffer)
        ? [at]
        : [],
    );
    const alike = new Map<string, string[]>();
    for (const id of fresh) {
      const key = this.#content(kind, items.get(id));
      const queue = alike.get(key);
      if (queue === undefined) alike.set(key, [id]);
      else queue.push(id);
    }
    for (const at of unnamed) {
      const id = alike.get(this.#content(kind, written[at]))?.shift();
      if (id === undefined) continue;
      ids[at] = id;
      fresh.delete(id);
    }
    const rest = fresh.values();
    for (const at of unnamed) ids[at] ??= rest.next().value;
    return written.map((item, at) => {
      const id = ids[at];
      const inner = this.#name(kind.item, item, id === undefined ? undefined : items.get(id));
      const fields = record(inner);
      if (fields === undefined || inner instanceof ArrayBuffer) return inner;
      const parent = kind.kind === "tree" ? fields.parent : undefined;
      const placed = typeof parent === "number" ? ids[parent] : undefined;
      if (placed === undefined && fields._id === id) return inner;
      return {
        ...fields,
        ...(id === undefined ? {} : { _id: id }),
        ...(placed === undefined ? {} : { parent: placed }),
      };
    });
  }

  /** What two new items share whatever their `_id`s, a tree node's new parent aside. */
  #content(kind: Extract<Kind, { kind: "list" | "tree" }>, item: unknown): string {
    const stripped = this.#strip(kind.item, item);
    const { _id, parent, ...rest } = record(stripped) ?? {};
    const placed =
      parent !== undefined &&
      (kind.kind !== "tree" || (typeof parent === "string" && this.#held.has(parent)));
    return digest(placed ? { ...rest, parent } : rest);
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
