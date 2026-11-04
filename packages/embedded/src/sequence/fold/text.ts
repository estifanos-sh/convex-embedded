import type { Value } from "convex/values";

import type { Writer as Bytes } from "../../lib/writer";
import type { Rendered } from "../diff";
import type { Id } from "../id";
import { Values } from "../values";
import { type Covered, type Entry, Register } from "./keyed";
import { Positions, ROOT, type Shift } from "./positions";
import type { Side } from "./row";
import { NONE, type Rows, type Seen } from "./rows";
import type { Work } from "./work";
import type { Marks, Origins } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Filter, Purged } from "../../../../../docs/spec/fields/merge.yaml";

export type Lifted = (readonly [number, string, Entry[]])[];

/** {@link Marks} */
export class Text {
  readonly pos = new Positions();
  readonly #scalars: string[] = ["\0"];
  readonly #deleters = new Map<number, number[]>();
  readonly #marks = new Map<number, Map<string, Register>>();
  readonly #touched = new Map<number, [number, number][]>();

  #deleted(rows: Rows, seen: Seen, node: number): boolean {
    return (this.#deleters.get(node) ?? []).some((row) => seen.knows(rows, row));
  }

  #visible(rows: Rows, seen: Seen, node: number): boolean {
    return seen.knows(rows, this.pos.node(node).row) && !this.#deleted(rows, seen, node);
  }

  holds(id: Id): boolean {
    return this.pos.find(id) !== undefined;
  }

  #touch(row: number, node: number, length: number): void {
    const spans = this.#touched.get(row);
    if (spans === undefined) {
      this.#touched.set(row, [[node, length]]);
      return;
    }
    const last = spans.at(-1);
    if (last !== undefined && last[0] + last[1] === node) last[1] += length;
    else spans.push([node, length]);
  }

  insert(
    [left, right, side]: readonly [Id | undefined, Id | undefined, Side],
    first: Id,
    text: string,
    row: number,
    work: Work,
  ): void {
    const scalars = Array.from(text);
    const start = this.pos.insert(
      [
        (left === undefined ? undefined : this.pos.find(left)) ?? ROOT,
        (right === undefined ? undefined : this.pos.find(right)) ?? NONE,
        side,
      ],
      [first, scalars.length],
      [row, true],
      work,
    );
    for (const [offset, scalar] of scalars.entries()) this.#scalars[start + offset] = scalar;
    this.#touch(row, start, scalars.length);
  }

  uninsert(first: Id, length: number, row: number, work: Work): boolean {
    for (let offset = length - 1; offset >= 0; offset--) {
      const node = this.pos.find(first.add(offset));
      if (node === undefined) continue;
      if (!this.pos.leaf(node)) return false;
      this.pos.unlink(node, work);
      this.#deleters.delete(node);
      this.#marks.delete(node);
    }
    this.#touched.delete(row);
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
      if (held === undefined) {
        this.#deleters.set(node, [row]);
        this.pos.show(node, false, work);
      } else held.push(row);
      this.#touch(row, node, 1);
    }
  }

  undelete(first: Id, last: Id, row: number, work: Work): void {
    for (const node of this.#range(first, last, work)) {
      const held = this.#deleters.get(node);
      if (held === undefined) continue;
      const kept = held.filter((by) => by !== row);
      if (kept.length === 0) {
        this.#deleters.delete(node);
        this.pos.show(node, true, work);
      } else this.#deleters.set(node, kept);
    }
    this.#touched.delete(row);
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
      let held = this.#marks.get(node);
      if (held === undefined) {
        held = new Map();
        this.#marks.set(node, held);
      }
      let register = held.get(key);
      if (register === undefined) {
        register = new Register();
        held.set(key, register);
      }
      register.push(rows, row, index, value);
    }
  }

  unmark(
    rows: Rows,
    first: Id,
    last: Id,
    [row, index]: readonly [number, number],
    work: Work,
  ): void {
    for (const node of this.#range(first, last, work)) {
      const held = this.#marks.get(node);
      if (held === undefined) continue;
      for (const [key, register] of held) {
        register.drop(rows, row, index);
        if (register.empty) held.delete(key);
      }
      if (held.size === 0) this.#marks.delete(node);
    }
  }

  lift(rows: Rows, row: number, first: Id, last: Id, work: Work): Lifted {
    const lifted: Lifted = [];
    for (const node of this.#range(first, last, work))
      for (const [key, register] of this.#marks.get(node) ?? []) {
        const taken = register.take(rows, row);
        if (taken.length > 0) lifted.push([node, key, taken]);
      }
    return lifted;
  }

  land(rows: Rows, lifted: Lifted): void {
    for (const [node, key, entries] of lifted) {
      let held = this.#marks.get(node);
      if (held === undefined) {
        held = new Map();
        this.#marks.set(node, held);
      }
      let register = held.get(key);
      if (register === undefined) {
        register = new Register();
        held.set(key, register);
      }
      register.put(rows, entries);
    }
  }

  /** {@link Filter} */
  at(rows: Rows, seen: Seen, rank: number, work: Work): number | undefined {
    if (seen.whole) return this.pos.seek(rank, work);
    const nodes = new Set<number>();
    for (const row of seen.unknown)
      for (const [first, length] of this.#touched.get(row) ?? [])
        for (let node = first; node < first + length; node++) nodes.add(node);
    const shifts: Shift[] = [];
    for (const node of [...nodes].sort((a, b) => a - b)) {
      const shift = this.pos.shift(node, this.#visible(rows, seen, node), work);
      if (shift !== undefined) shifts.push(shift);
    }
    return this.pos.seekShifted(shifts, rank, work);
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

  rendered(rows: Rows, seen: Seen, rich: boolean, work: Work): readonly [string, Rendered[]] {
    let text = "";
    const stretches: Rendered[] = [];
    const open = new Map<string, readonly [number, Value]>();
    let rank = 0;
    const whole = seen.whole;
    this.pos.each(work, (at, shown) => {
      if (!(whole ? shown : this.#visible(rows, seen, at))) return true;
      text += this.#scalars[at] ?? "";
      if (rich) {
        const winners = this.#winners(rows, seen, at, work);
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
      return true;
    });
    for (const [key, [from, held]] of open) stretches.push([from, rank, key, held]);
    stretches.sort((a, b) => (a[0] !== b[0] ? a[0] - b[0] : Values.compare(a[2], b[2])));
    return [text, stretches];
  }

  value(rows: Rows, seen: Seen, rich: boolean, work: Work): Value {
    const [text, stretches] = this.rendered(rows, seen, rich, work);
    if (!rich) return text;
    return {
      marks: stretches.map(([from, to, key, value]) => ({ from, key, to, value })),
      text,
    };
  }

  #winners(rows: Rows, seen: Seen, node: number, work: Work): Map<string, Value> {
    const out = new Map<string, Value>();
    for (const [key, register] of this.#marks.get(node) ?? []) {
      const value = register.value(rows, seen, work);
      if (value !== undefined) out.set(key, value);
    }
    return out;
  }

  /** {@link Purged} */
  purge(covered: Covered): void {
    for (const row of this.#touched.keys()) if (covered(row)) this.#touched.delete(row);
    for (const [node, deleters] of this.#deleters) {
      const kept = deleters.find(covered);
      if (kept !== undefined)
        this.#deleters.set(
          node,
          deleters.filter((row) => row === kept || !covered(row)),
        );
    }
    for (const marks of this.#marks.values())
      for (const register of marks.values()) register.purge(covered);
  }

  shape(rows: Rows, out: Bytes, dot: (out: Bytes, row: number) => void): void {
    const compare = (
      a: readonly [string, number, ...unknown[]],
      b: readonly [string, number, ...unknown[]],
    ): number => (a[0] !== b[0] ? (a[0] < b[0] ? -1 : 1) : a[1] - b[1]);
    for (const at of this.pos.ordered) {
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
      const marks = [...(this.#marks.get(at) ?? [])]
        .flatMap(([key, register]) =>
          register.entries.map((entry) => {
            const [writer, counter] = rows.dot(entry.row);
            return { dot: [writer.hex, counter] as const, writer, key, entry };
          }),
        )
        .sort((a, b) => compare(a.dot, b.dot) || a.entry.index - b.entry.index);
      out.count(marks.length);
      for (const { dot: held, writer, key, entry } of marks) {
        out.raw(writer.bytes);
        out.count(held[1]);
        out.u32(entry.index);
        out.str(key);
        if (entry.value === undefined) out.byte(0);
        else {
          out.byte(1);
          out.value(entry.value);
        }
      }
    }
  }
}
