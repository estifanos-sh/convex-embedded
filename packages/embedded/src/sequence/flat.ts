/**
 * A tree's written value: one array of nodes, each naming its parent by the `_id` of another node
 * of the write or by that node's index in it, a root naming none ({@link Diff}: `tree`). Both
 * engines place a parent before its children and siblings in the write's order, so the nodes are
 * taken in pre-order. `crates/sequence/src/flat.rs` is the same.
 */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError } from "../lib/error";
import { Values } from "./values";
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";

/** A written node and its parent's place in the pre-order, none for a root. */
export type Placed = readonly [node: Value, parent: number | undefined];

export class Flat {
  /** `written`'s nodes in pre-order: refused when a node's `parent` names no node of the write,
   * names the node itself, or is on a cycle. */
  static decode(written: readonly Value[]): Placed[] {
    const named = new Map<string, number>();
    written.forEach((node, at) => {
      const id = Values.get(node, "_id");
      if (typeof id === "string" && !named.has(id)) named.set(id, at);
    });
    const roots: number[] = [];
    const children: number[][] = written.map(() => []);
    written.forEach((node, at) => {
      const parent = Flat.#parent(Values.get(node, "parent"), named, written.length);
      if (parent === undefined) roots.push(at);
      else if (parent === at)
        throw new EmbeddedInvalidArgumentError("a tree node naming itself as its parent");
      else children[parent]?.push(at);
    });
    const out: Placed[] = [];
    const stack: [number, number | undefined][] = [];
    for (let at = roots.length - 1; at >= 0; at--) stack.push([roots[at] ?? 0, undefined]);
    for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
      const [at, parent] = next;
      const node = written[at];
      if (node === undefined) continue;
      const placed = out.length;
      out.push([node, parent]);
      const below = children[at] ?? [];
      for (let child = below.length - 1; child >= 0; child--)
        stack.push([below[child] ?? 0, placed]);
    }
    if (out.length !== written.length)
      throw new EmbeddedInvalidArgumentError("a cycle of tree nodes' parents");
    return out;
  }

  static #parent(
    parent: Value | undefined,
    named: ReadonlyMap<string, number>,
    length: number,
  ): number | undefined {
    if (parent === undefined) return undefined;
    const at =
      typeof parent === "string"
        ? named.get(parent)
        : typeof parent === "number" && Number.isInteger(parent) && parent >= 0 && parent < length
          ? parent
          : typeof parent === "number"
            ? undefined
            : Flat.#unparented();
    if (at === undefined)
      throw new EmbeddedInvalidArgumentError("a tree node's parent names no node of the write");
    return at;
  }

  static #unparented(): never {
    throw new EmbeddedInvalidArgumentError(
      "a tree node's parent is the _id or the index of a node of the write",
    );
  }
}
