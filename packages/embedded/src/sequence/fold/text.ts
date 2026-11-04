/** `crates/sequence/src/fold/text.rs` is the same. */ import type { Value } from "convex/values";

import type { Writer as Bytes } from "../../lib/writer";
import type { Id } from "../id";
import { Values } from "../values";
import { Positions, ROOT } from "./positions";
import type { Side } from "./row";
import { NONE, type Rows, type Seen } from "./rows";
import type { Work } from "./work";
import type { Marks, Origins } from "../../../../../docs/spec/fields/conflicts.yaml";

interface Mark {
  readonly key: string;
  readonly row: number;
  readonly index: number;
  readonly value: Value | undefined;
}

type Stretch = readonly [number, number, string, Value];

/** {@link Marks} */
export class Text {
  readonly pos = new Positions();
  readonly #scalars: string[] = ["\0"];
  readonly #deleters = new Map<number, number[]>();
  readonly #marks = new Map<number, Mark[]>();

  #deleted(rows: Rows, seen: Seen, node: number): boolean {
    return (this.#deleters.get(node) ?? []).some((row) => seen.knows(rows, row));
  }

  #visible(rows: Rows, seen: Seen, node: number): boolean {
    return seen.knows(rows, this.pos.node(node).row) && !this.#deleted(rows, seen, node);
  }

  holds(id: Id): boolean {
    return this.pos.find(id) !== undefined;
  }

  insert(
    parent: Id | undefined,
    side: Side,
    first: Id,
    text: string,
    row: number,
    work: Work,
  ): void {
    let at = (parent === undefined ? undefined : this.pos.find(parent)) ?? ROOT;
    let placed = side;
    let offset = 0;
    for (const scalar of text) {
      at = this.pos.insert(at, placed, first.add(offset), row, work);
      placed = "right";
      this.#scalars[at] = scalar;
      offset += 1;
    }
  }

  uninsert(first: Id, length: number): boolean {
    for (let offset = length - 1; offset >= 0; offset--) {
      const node = this.pos.find(first.add(offset));
      if (node === undefined) continue;
      if (!this.pos.leaf(node)) return false;
      this.pos.unlink(node);
      this.#deleters.delete(node);
      this.#marks.delete(node);
      this.#scalars.length = this.pos.nodes.length;
    }
    return true;
  }

  #range(first: Id, last: Id, work: Work): number[] {
    const [from, to] = [this.pos.find(first), this.pos.find(last)];
    if (from === undefined || to === undefined) return [];
    const nodes: number[] = [];
    this.pos.range(from, to, work, (node) => nodes.push(node));
    return nodes;
  }

  delete(rows: Rows, seen: Seen, first: Id, last: Id, row: number, work: Work): void {
    for (const node of this.#range(first, last, work)) {
      if (!seen.knows(rows, this.pos.node(node).row)) continue;
      const held = this.#deleters.get(node);
      if (held === undefined) this.#deleters.set(node, [row]);
      else held.push(row);
    }
  }

  undelete(first: Id, last: Id, row: number, work: Work): void {
    for (const node of this.#range(first, last, work)) {
      const held = this.#deleters.get(node);
      if (held === undefined) continue;
      const kept = held.filter((by) => by !== row);
      if (kept.length === 0) this.#deleters.delete(node);
      else this.#deleters.set(node, kept);
    }
  }

  mark(
    rows: Rows,
    seen: Seen,
    [first, last]: readonly [Id, Id],
    key: string,
    value: Value | undefined,
    [row, index]: readonly [number, number],
    work: Work,
  ): void {
    for (const node of this.#range(first, last, work)) {
      if (!this.#visible(rows, seen, node)) continue;
      const mark = { key, row, index, value };
      const held = this.#marks.get(node);
      if (held === undefined) this.#marks.set(node, [mark]);
      else held.push(mark);
    }
  }

  unmark(first: Id, last: Id, row: number, index: number, work: Work): void {
    for (const node of this.#range(first, last, work)) {
      const held = this.#marks.get(node);
      if (held === undefined) continue;
      const kept = held.filter((mark) => mark.row !== row || mark.index !== index);
      if (kept.length === 0) this.#marks.delete(node);
      else this.#marks.set(node, kept);
    }
  }

  at(rows: Rows, seen: Seen, rank: number, work: Work): number | undefined {
    let at = this.pos.after(ROOT, work);
    let counted = 0;
    while (at !== NONE) {
      if (this.#visible(rows, seen, at)) {
        if (counted === rank) return at;
        counted += 1;
      }
      at = this.pos.after(at, work);
    }
    return undefined;
  }

  /** {@link Origins} */
  origin(
    rows: Rows,
    seen: Seen,
    rank: number,
    work: Work,
  ): readonly [Id | undefined, Id | undefined, Side] | undefined {
    const at = rank === 0 ? ROOT : this.at(rows, seen, rank - 1, work);
    if (at === undefined) return undefined;
    const [left, right, side] = this.pos.origin(
      at,
      (node) => seen.knows(rows, this.pos.node(node).row),
      work,
    );
    const id = (node: number): Id | undefined =>
      node === ROOT || node === NONE ? undefined : this.pos.node(node).id;
    return [id(left), id(right), side];
  }

  id(node: number): Id {
    return this.pos.node(node).id;
  }

  value(rows: Rows, seen: Seen, rich: boolean, work: Work): Value {
    let text = "";
    const stretches: Stretch[] = [];
    const open = new Map<string, readonly [number, Value]>();
    let rank = 0;
    let at = this.pos.after(ROOT, work);
    while (at !== NONE) {
      if (this.#visible(rows, seen, at)) {
        text += this.#scalars[at] ?? "";
        if (rich) {
          const winners = this.#winners(rows, seen, at);
          for (const [key, [from, held]] of open) {
            const value = winners.get(key);
            if (value === undefined || !Values.equal(value, held)) {
              open.delete(key);
              stretches.push([from, rank, key, held]);
            }
          }
          for (const [key, value] of winners) if (!open.has(key)) open.set(key, [rank, value]);
        }
        rank += 1;
      }
      at = this.pos.after(at, work);
    }
    if (!rich) return text;
    for (const [key, [from, held]] of open) stretches.push([from, rank, key, held]);
    stretches.sort((a, b) => (a[0] !== b[0] ? a[0] - b[0] : Values.compare(a[2], b[2])));
    return {
      marks: stretches.map(([from, to, key, value]) => ({ from, key, to, value })),
      text,
    };
  }

  #winners(rows: Rows, seen: Seen, node: number): Map<string, Value> {
    const best = new Map<string, Mark>();
    for (const mark of this.#marks.get(node) ?? []) {
      if (!seen.knows(rows, mark.row)) continue;
      const held = best.get(mark.key);
      if (held === undefined || rows.order(mark.row, mark.index, held.row, held.index) > 0)
        best.set(mark.key, mark);
    }
    const out = new Map<string, Value>();
    for (const [key, mark] of best) if (mark.value !== undefined) out.set(key, mark.value);
    return out;
  }

  shape(rows: Rows, out: Bytes, work: Work, dot: (out: Bytes, row: number) => void): void {
    const compare = (
      a: readonly [string, number, ...unknown[]],
      b: readonly [string, number, ...unknown[]],
    ): number => (a[0] !== b[0] ? (a[0] < b[0] ? -1 : 1) : a[1] - b[1]);
    let at = this.pos.after(ROOT, work);
    while (at !== NONE) {
      const node = this.pos.node(at);
      out.raw(node.id.bytes);
      out.raw(this.pos.node(node.parent).id.bytes);
      out.bool(node.side === "left");
      dot(out, node.row);
      const deleters = (this.#deleters.get(at) ?? [])
        .map((row) => {
          const [writer, counter] = rows.dot(row);
          return [writer.hex, counter, writer] as const;
        })
        .sort(compare);
      out.count(deleters.length);
      for (const [, counter, writer] of deleters) {
        out.raw(writer.bytes);
        out.count(counter);
      }
      const marks = (this.#marks.get(at) ?? [])
        .map((mark) => {
          const [writer, counter] = rows.dot(mark.row);
          return { dot: [writer.hex, counter] as const, writer, mark };
        })
        .sort((a, b) => compare(a.dot, b.dot) || a.mark.index - b.mark.index);
      out.count(marks.length);
      for (const { dot: held, writer, mark } of marks) {
        out.raw(writer.bytes);
        out.count(held[1]);
        out.u32(mark.index);
        out.str(mark.key);
        if (mark.value === undefined) out.byte(0);
        else {
          out.byte(1);
          out.value(mark.value);
        }
      }
      at = this.pos.after(at, work);
    }
  }
}
