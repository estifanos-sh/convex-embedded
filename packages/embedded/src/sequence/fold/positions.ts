/** `crates/sequence/src/fold/positions.rs` is the same. */ import { EmbeddedInvariantError } from "../../lib/error";
import { Id, WRITER, Writer } from "../id";
import type { Side } from "./row";
import { NONE } from "./rows";
import type { Placed } from "./seat";
import { Work } from "./work";
import type { Origins, Siblings } from "../../../../../docs/spec/fields/conflicts.yaml";

export const ROOT = 0;

export interface Node {
  readonly id: Id;
  readonly parent: number;
  readonly side: Side;
  left: number;
  right: number;
  next: number;
  readonly row: number;
}

const missing = (): never => {
  throw new EmbeddedInvariantError("a position its sequence does not hold");
};

export class Positions {
  readonly nodes: Node[] = [
    {
      id: new Id(new Writer(new Uint8Array(WRITER)), 0),
      parent: NONE,
      side: "right",
      left: NONE,
      right: NONE,
      next: NONE,
      row: NONE,
    },
  ];
  readonly #ids = new Map<string, number>();

  node(at: number): Node {
    return this.nodes[at] ?? missing();
  }

  find(id: Id): number | undefined {
    return this.#ids.get(id.key);
  }

  get length(): number {
    return this.#ids.size;
  }

  /** {@link Siblings} */
  insert(parent: number, side: Side, id: Id, row: number, work: Work): number {
    const node = this.nodes.length;
    const held = this.node(parent);
    let [before, at] = [NONE, side === "left" ? held.left : held.right];
    while (at !== NONE && Id.compare(this.node(at).id, id) < 0) {
      work.compares += 1;
      before = at;
      at = this.node(at).next;
    }
    this.nodes.push({ id, parent, side, left: NONE, right: NONE, next: at, row });
    if (before === NONE) {
      if (side === "left") held.left = node;
      else held.right = node;
    } else this.node(before).next = node;
    this.#ids.set(id.key, node);
    return node;
  }

  /** Takes out a node no other node stands under. */
  unlink(node: number): void {
    const { id, parent, side, next } = this.node(node);
    const held = this.node(parent);
    const head = side === "left" ? held.left : held.right;
    if (head === node) {
      if (side === "left") held.left = next;
      else held.right = next;
    } else {
      let at = head;
      while (at !== NONE && this.node(at).next !== node) at = this.node(at).next;
      if (at !== NONE) this.node(at).next = next;
    }
    this.#ids.delete(id.key);
    if (node + 1 === this.nodes.length) this.nodes.pop();
  }

  leaf(node: number): boolean {
    const held = this.node(node);
    return held.left === NONE && held.right === NONE;
  }

  #leftmost(node: number, work: Work): number {
    let at = node;
    while (this.node(at).left !== NONE) {
      work.steps += 1;
      at = this.node(at).left;
    }
    return at;
  }

  after(node: number, work: Work): number {
    work.steps += 1;
    const right = this.node(node).right;
    return right === NONE ? this.#up(node, work) : this.#leftmost(right, work);
  }

  #up(node: number, work: Work): number {
    let at = node;
    for (;;) {
      const held = this.node(at);
      if (held.parent === NONE) return NONE;
      if (held.next !== NONE) return this.#leftmost(held.next, work);
      if (held.side === "left") return held.parent;
      work.steps += 1;
      at = held.parent;
    }
  }

  #within(node: number, left: number, work: Work): readonly [number, boolean] {
    work.steps += 1;
    const right = this.node(node).right;
    if (right !== NONE) return [this.#leftmost(right, work), true];
    let at = node;
    for (;;) {
      const held = this.node(at);
      if (held.next !== NONE) return [this.#leftmost(held.next, work), true];
      if (held.side === "left") return [held.parent, true];
      work.steps += 1;
      at = held.parent;
      if (at === left) return [this.#up(left, work), false];
    }
  }

  /** {@link Origins} */
  origin(
    left: number,
    present: (node: number) => boolean,
    work: Work,
  ): readonly [number, number, Side] {
    const right = this.node(left).right;
    let [next, inside] =
      right === NONE ? [this.#up(left, work), false] : [this.#leftmost(right, work), true];
    while (next !== NONE && !present(next)) {
      work.passed += 1;
      if (inside) [next, inside] = this.#within(next, left, work);
      else next = this.after(next, work);
    }
    return [left, next, next !== NONE && inside ? "left" : "right"];
  }

  get placed(): Placed[] {
    const work = new Work();
    const out: Placed[] = [];
    for (let at = this.after(ROOT, work); at !== NONE; at = this.after(at, work)) {
      const node = this.node(at);
      out.push({
        id: node.id,
        anchor: node.parent === ROOT ? undefined : this.node(node.parent).id,
        side: node.side,
      });
    }
    return out;
  }

  range(from: number, to: number, work: Work, each: (node: number) => void): void {
    let at = from;
    while (at !== NONE) {
      work.walked += 1;
      each(at);
      if (at === to) return;
      at = this.after(at, work);
    }
  }
}
