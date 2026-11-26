/**
 * A tree's value as the gates edit it, each node with its `children`, and as the engines take and
 * render it, one array of nodes naming their parents ({@link Diff}: `tree`): the gates' random
 * edits are unchanged by the value's shape, so their figures stay comparable.
 * `crates/bench-trace/src/nested.rs` is the same.
 */
import { CommitTsPlaceholder, type Value } from "convex/values";

import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";

type Fields = { [key: string]: Value | undefined };

export class Nested {
  /** `nested`'s nodes in pre-order, each naming its parent by `_id`, or by its index in the write
   * for a parent the write places new. */
  static flat(nested: Value | undefined): Value[] {
    const out: Value[] = [];
    if (!Array.isArray(nested)) return out;
    const stack: [Value, number | undefined][] = [];
    for (let at = nested.length - 1; at >= 0; at--) stack.push([nested[at] ?? null, undefined]);
    for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
      const [node, parent] = next;
      const fields = Nested.#object(node);
      if (fields === undefined) {
        out.push(node);
        continue;
      }
      const flat: Fields = {};
      for (const [key, held] of Object.entries(fields)) if (key !== "children") flat[key] = held;
      if (parent !== undefined) {
        const id = Nested.#object(out[parent])?.["_id"];
        flat["parent"] = typeof id === "string" ? id : parent;
      }
      const placed = out.length;
      out.push(flat);
      const children = fields["children"];
      if (Array.isArray(children))
        for (let at = children.length - 1; at >= 0; at--)
          stack.push([children[at] ?? null, placed]);
    }
    return out;
  }

  /** `flat`'s nodes, each holding its children in order, a node naming no node of `flat` a root;
   * a value already nested is kept. */
  static outline(flat: Value | undefined): Value {
    if (!Array.isArray(flat)) return flat ?? null;
    const named = new Map<string, number>();
    flat.forEach((node, at) => {
      const id = Nested.#object(node)?.["_id"];
      if (typeof id === "string") named.set(id, at);
    });
    const children: number[][] = flat.map(() => []);
    const roots: number[] = [];
    flat.forEach((node, at) => {
      const parent = Nested.#object(node)?.["parent"];
      const under =
        typeof parent === "string"
          ? named.get(parent)
          : typeof parent === "number" && Number.isInteger(parent) && parent >= 0
            ? parent
            : undefined;
      const siblings = under === undefined ? undefined : children[under];
      if (siblings === undefined) roots.push(at);
      else siblings.push(at);
    });
    const built = (at: number): Value => {
      const node = flat[at] ?? null;
      const fields = Nested.#object(node);
      if (fields === undefined) return node;
      const out: Fields = {};
      for (const [key, held] of Object.entries(fields)) if (key !== "parent") out[key] = held;
      const below = (children[at] ?? []).map(built);
      if (below.length > 0 || !("children" in fields)) out["children"] = below;
      return out;
    };
    return roots.map(built);
  }

  static #object(value: Value | undefined): Fields | undefined {
    return value === null ||
      value === undefined ||
      typeof value !== "object" ||
      Array.isArray(value) ||
      value instanceof ArrayBuffer ||
      value instanceof CommitTsPlaceholder
      ? undefined
      : value;
  }
}
