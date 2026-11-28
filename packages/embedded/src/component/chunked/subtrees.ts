/**
 * A tree's correction reduced to what it changes (Principle 7): between the head's value and the
 * handler's, each sibling array that differs is taken from the last node of its common prefix to
 * the first of its common suffix, with its parent; each node whose own value changed is taken; and
 * every taken node's ancestors are taken to carry it. The diff then reads the index entries of the
 * taken nodes alone, never the rest of the tree, and an untaken node keeps its key, its parent and
 * its value, as the whole diff would leave it ({@link Diff}: `tree`).
 */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import type { Fold } from "../../sequence/chunk/fold";
import { ItemId } from "../../sequence/chunk/items";
import { Flat } from "../../sequence/flat";
import type { Standing } from "../../sequence/chunk/tree";
import { Values } from "../../sequence/values";
import type { Diff } from "../../../../../docs/spec/fields/kinds.yaml";

/** A node of the head's value: its id's text, its value without `_id` and `parent`, and its place
 * in pre-order. */
interface Was {
  readonly id: string;
  readonly value: Value;
  readonly at: number;
}

/** A node of the handler's value: the id its `_id` names (none for a new node), its value
 * without `_id` and `parent`, its parent and its children. */
interface Now {
  readonly id: ItemId | undefined;
  readonly value: Readonly<Record<string, Value>>;
  readonly parent: Now | undefined;
  readonly children: Now[];
}

const ROOT = "";

export class Subtrees {
  readonly #was = new Map<string, Was>();
  readonly #under = new Map<string, string[]>();
  readonly #roots: Now[];
  readonly #viewed = new Set<string>();
  readonly #taken = new Set<Now>();

  constructor(old: Value, now: Value) {
    this.#old(Subtrees.#items(old, "a tree's value is an array"));
    this.#roots = Subtrees.#now(Subtrees.#items(now, "a tree's value is an array"));
    const arrays: [string | undefined, Now | undefined, readonly Now[]][] = [
      [ROOT, undefined, this.#roots],
    ];
    for (let at = 0; at < arrays.length; at++) {
      const [parent, node, children] = arrays[at] ?? [undefined, undefined, []];
      for (const child of children) arrays.push([child.id?.text, child, child.children]);
      this.#stretch(parent === undefined ? [] : (this.#under.get(parent) ?? []), node, children);
      if (node?.id !== undefined) {
        const was = this.#was.get(node.id.text);
        if (was !== undefined && !Values.equal(was.value, node.value)) this.#take(node);
      }
    }
    for (const node of this.#taken)
      for (let up = node.parent; up !== undefined && !this.#taken.has(up); up = up.parent)
        this.#take(up);
  }

  /** The taken nodes' standing, in the head's pre-order: each one's key and parent its index
   * entry's, read through `fold`. */
  standing(fold: Fold): Standing[] {
    const out: Standing[] = [];
    const viewed = [...this.#viewed]
      .map((text) => this.#was.get(text))
      .filter((was) => was !== undefined)
      .sort((a, b) => a.at - b.at);
    for (const was of viewed) {
      const id = ItemId.decode(was.id);
      const placed = id === undefined ? undefined : fold.placed(id);
      if (id === undefined || placed === undefined)
        throw new EmbeddedInvariantError("chunked: a tree's node the index does not hold");
      out.push({
        key: placed.key,
        item: { id, value: was.value },
        parent: placed.node?.parent,
      });
    }
    return out;
  }

  /** The taken nodes of the handler's value as a flat write in pre-order, each naming its
   * parent by its place. */
  get written(): Value[] {
    const out: Value[] = [];
    const places = new Map<Now, number>();
    const walk = (nodes: readonly Now[]): void => {
      for (const node of nodes) {
        if (this.#taken.has(node)) {
          const parent = node.parent === undefined ? undefined : places.get(node.parent);
          if (node.parent !== undefined && parent === undefined)
            throw new EmbeddedInvariantError("chunked: a taken node's parent untaken");
          places.set(node, out.length);
          const written: Record<string, Value> = { ...node.value };
          if (node.id !== undefined) written._id = node.id.text;
          if (parent !== undefined) written.parent = parent;
          out.push(written);
        }
        walk(node.children);
      }
    };
    walk(this.#roots);
    return out;
  }

  #take(node: Now): void {
    this.#taken.add(node);
    if (node.id !== undefined) this.#viewed.add(node.id.text);
  }

  /** One sibling array, the head's ids `olds` and the handler's `nows` under `parent` (none: the
   * root): when they differ, the stretch between their common prefix and suffix, a kept node on
   * each side, and the parent, whose drops of the array's nodes need it kept. */
  #stretch(olds: readonly string[], parent: Now | undefined, nows: readonly Now[]): void {
    const same = (was: string | undefined, now: Now | undefined): boolean =>
      was !== undefined && now?.id?.text === was;
    let prefix = 0;
    while (prefix < olds.length && prefix < nows.length && same(olds[prefix], nows[prefix]))
      prefix += 1;
    if (prefix === olds.length && prefix === nows.length) return;
    let suffix = 0;
    while (
      suffix < Math.min(olds.length, nows.length) - prefix &&
      same(olds[olds.length - 1 - suffix], nows[nows.length - 1 - suffix])
    )
      suffix += 1;
    const from = Math.max(0, prefix - 1);
    for (const id of olds.slice(from, Math.min(olds.length, olds.length - suffix + 1)))
      this.#viewed.add(id);
    for (const node of nows.slice(from, Math.min(nows.length, nows.length - suffix + 1)))
      this.#take(node);
    if (parent !== undefined) this.#take(parent);
  }

  /** The head's nodes, rendered in pre-order, each naming its parent but a root. */
  #old(nodes: readonly Value[]): void {
    for (const node of nodes) {
      const fields = Values.object(node);
      const id = fields?._id;
      if (fields === undefined || typeof id !== "string")
        throw new EmbeddedInvariantError("chunked: a tree's node with no _id");
      const parent = typeof fields.parent === "string" ? fields.parent : ROOT;
      this.#was.set(id, { id, value: Subtrees.#own(fields), at: this.#was.size });
      const siblings = this.#under.get(parent);
      if (siblings === undefined) this.#under.set(parent, [id]);
      else siblings.push(id);
    }
  }

  /** The handler's nodes as roots, each holding its children in the write's order. */
  static #now(nodes: readonly Value[]): Now[] {
    const roots: Now[] = [];
    const placed: Now[] = [];
    for (const [node, at] of Flat.decode(nodes)) {
      const fields = Values.object(node);
      if (fields === undefined)
        throw new EmbeddedInvalidArgumentError("an object list's item is an object");
      const named = fields._id;
      let id: ItemId | undefined;
      if (typeof named === "string") {
        id = ItemId.decode(named);
        if (id === undefined)
          throw new EmbeddedInvalidArgumentError(`an _id the field does not hold: ${named}`);
      } else if (named !== undefined)
        throw new EmbeddedInvalidArgumentError("an _id is the string a read gave");
      const parent = at === undefined ? undefined : placed[at];
      const out: Now = { id, value: Subtrees.#own(fields), parent, children: [] };
      placed.push(out);
      (parent === undefined ? roots : parent.children).push(out);
    }
    return roots;
  }

  static #own(fields: Readonly<Record<string, Value | undefined>>): Record<string, Value> {
    const value: Record<string, Value> = {};
    for (const [key, held] of Object.entries(fields))
      if (held !== undefined && key !== "_id" && key !== "parent") value[key] = held;
    return value;
  }

  static #items(value: Value, refusal: string): readonly Value[] {
    if (!Array.isArray(value)) throw new EmbeddedInvalidArgumentError(refusal);
    return value;
  }
}
