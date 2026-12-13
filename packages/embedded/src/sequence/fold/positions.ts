import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Id } from "../id";
import { WRITER } from "../writer";
import { Writer } from "../writer";
import { Sorted } from "../sorted";
import { Starts } from "../starts";
import { type At, type Kind, Tree } from "../tree";
import type { Writers } from "../codec";
import type { Side } from "./row";
import { FLOOR, NONE } from "./rows";
import type { Work } from "./work";
import type { Replaced, Seed } from "../../../../../docs/spec/fields/merge.yaml";
import type { Origins, Siblings } from "../../../../../docs/spec/fields/conflicts.yaml";

export const ROOT = 0;

export interface Placed {
  readonly id: Id;
  readonly anchor: Id | undefined;
  readonly side: Side;
}

export interface Node {
  readonly id: Id;
  parent: number;
  side: Side;
  row: number;
}

/** {@link Siblings} */
interface Kid {
  readonly parent: number;
  readonly side: Side;
  readonly id: Id;
  readonly node: number;
}

const SIDES: readonly Side[] = ["left", "right"];
const LEAST = new Id(new Writer(new Uint8Array(WRITER)), 0);
const MOST = new Id(new Writer(new Uint8Array(WRITER).fill(0xff)), Number.MAX_SAFE_INTEGER);

const kids = (a: Kid | undefined, b: Kid | undefined): number => {
  if (a === undefined || b === undefined) return a === b ? 0 : a === undefined ? -1 : 1;
  if (a.parent !== b.parent) return a.parent - b.parent;
  if (a.side !== b.side) return a.side === "left" ? -1 : 1;
  return Id.compare(a.id, b.id);
};

export interface Run {
  first: number;
  len: number;
  shown: boolean;
}

interface Count {
  items: number;
  shown: number;
}

const RUNS: Kind<Run, Count, false, number> = {
  cap: 16,
  tagged: false,
  key: (run) => run.first,
  last: (run) => run.first + run.len - 1,
  len: (run) => run.len,
  offset: (run, key) =>
    key >= run.first && key < run.first + run.len ? key - run.first : undefined,
  split(run, at) {
    const tail = { first: run.first + at, len: run.len - at, shown: run.shown };
    run.len = at;
    return tail;
  },
  continues: (run, next) => next.first === run.first + run.len && next.shown === run.shown,
  absorb(run, next) {
    run.len += next.len;
  },
  copy: (run) => ({ ...run }),
  load(into, run) {
    into.items = run.len;
    into.shown = run.shown ? run.len : 0;
  },
  assign(into, from) {
    into.items = from.items;
    into.shown = from.shown;
  },
  zero: () => ({ items: 0, shown: 0 }),
  add(into, other) {
    into.items += other.items;
    into.shown += other.shown;
  },
  items: (sum) => sum.items,
  none: () => false,
  copyTag: () => false,
  empty: () => true,
  absorbTag() {},
  apply() {},
  cover() {},
  index: () => new Starts(),
};

const missing = (): never => {
  throw new EmbeddedInvariantError("a position its sequence does not hold");
};

/** {@link Origins} */
export class Positions {
  static runs(): Tree<Run, Count, false, number> {
    return new Tree(RUNS);
  }

  readonly nodes: Node[] = [
    {
      id: new Id(new Writer(new Uint8Array(WRITER)), 0),
      parent: NONE,
      side: "right",
      row: NONE,
    },
  ];
  readonly #kids = new Sorted<Kid>(kids);
  readonly #ids = new Map<string, number>();
  readonly #order = new Tree(RUNS);
  readonly #free = new Map<number, number[]>();
  #freeing: readonly [number, number] = [0, 0];

  node(at: number): Node {
    return this.nodes[at] ?? missing();
  }

  /** {@link Seed} */
  sow(row: (node: number) => number): void {
    for (const run of this.#order.kept((sum) => sum.shown > 0))
      if (run.shown)
        for (let node = run.first; node < run.first + run.len; node++)
          this.node(node).row = row(node);
  }

  get stretches(): readonly Run[] {
    return this.#order.runs();
  }

  /** {@link Seed} */
  encode(out: Bytes, ids: Writers): void {
    const chains: [number, number][] = [];
    const stretches: number[] = [];
    let [before, showing, stretch] = [ROOT, true, 0];
    for (const run of this.stretches)
      for (let node = run.first; node < run.first + run.len; node++) {
        const held = this.node(node);
        const last = chains.at(-1);
        if (
          before !== ROOT &&
          last !== undefined &&
          held.parent === before &&
          held.side === "right" &&
          held.id.equals(this.node(before).id.add(1))
        )
          last[1] += 1;
        else chains.push([node, 1]);
        if (run.shown !== showing) {
          stretches.push(stretch);
          [showing, stretch] = [run.shown, 0];
        }
        stretch += 1;
        before = node;
      }
    stretches.push(stretch);
    out.count(chains.length);
    for (const [node, len] of chains) {
      const held = this.node(node);
      ids.optId(out, held.parent === ROOT ? undefined : this.node(held.parent).id);
      out.byte(held.side === "left" ? 0 : 1);
      ids.id(out, held.id);
      out.count(len);
    }
    out.count(stretches.length);
    for (const held of stretches) out.count(held);
  }

  static decode(reader: Reader, ids: Writers): Positions {
    const out = new Positions();
    const anchors: (readonly [number, Id | undefined, Side])[] = [];
    for (let chain = reader.count(); chain > 0; chain--) {
      const anchor = ids.readOptId(reader);
      const side: Side = reader.tag(2) === 0 ? "left" : "right";
      const first = ids.readId(reader);
      const len = reader.u32();
      const start = out.nodes.length;
      anchors.push([start, anchor, side]);
      for (let offset = 0; offset < len; offset++) {
        const id = first.add(offset);
        const node = start + offset;
        out.#ids.set(id.key, node);
        out.nodes.push({
          id,
          parent: offset === 0 ? ROOT : node - 1,
          side: offset === 0 ? side : "right",
          row: FLOOR,
        });
        if (offset > 0) out.#link(node - 1, "right", node);
      }
    }
    for (const [start, anchor, side] of anchors) {
      const parent =
        anchor === undefined ? ROOT : (out.find(anchor) ?? reader.refuse("a chain's anchor"));
      out.node(start).parent = parent;
      out.#link(parent, side, start);
    }
    let [first, shown] = [1, true];
    let place = out.#order.start();
    for (let stretch = reader.count(); stretch > 0; stretch--) {
      const len = reader.u32();
      if (len > 0) {
        const landed = out.#order.insert(place, { first, len, shown });
        place = out.#order.after({ ...landed, item: len - 1 });
        first += len;
      }
      shown = !shown;
    }
    if (first !== out.nodes.length) reader.refuse("a shown stretch per position");
    return out;
  }

  find(id: Id): number | undefined {
    return this.#ids.get(id.key);
  }

  live(node: number): boolean {
    const held = this.nodes[node];
    return held !== undefined && this.#ids.get(held.id.key) === node;
  }

  get length(): number {
    return this.#ids.size;
  }

  #shelve(): void {
    const [first, len] = this.#freeing;
    this.#freeing = [0, 0];
    if (len === 0) return;
    const held = this.#free.get(len);
    if (held === undefined) this.#free.set(len, [first]);
    else held.push(first);
  }

  #claim(len: number): number {
    this.#shelve();
    let fits: number | undefined;
    for (const held of this.#free.keys())
      if (held >= len && (fits === undefined || held < fits)) fits = held;
    const runs = fits === undefined ? undefined : this.#free.get(fits);
    const first = runs?.pop();
    if (fits === undefined || runs === undefined || first === undefined) return this.nodes.length;
    if (runs.length === 0) this.#free.delete(fits);
    if (fits > len) {
      const rest = this.#free.get(fits - len);
      if (rest === undefined) this.#free.set(fits - len, [first + len]);
      else rest.push(first + len);
    }
    return first;
  }

  #release(node: number): void {
    const [first, len] = this.#freeing;
    if (len > 0 && first === node + 1) this.#freeing = [node, len + 1];
    else {
      this.#shelve();
      this.#freeing = [node, 1];
    }
  }

  #handle(at: At): number {
    return this.#order.span(at).first + at.item;
  }

  #at(node: number, work: Work): At | undefined {
    work.sought += 1;
    return this.#order.find(node);
  }

  before(node: number, work: Work): readonly [number, number] {
    const at = this.#at(node, work);
    if (at === undefined) return [0, 0];
    const { before } = this.#order.prefix(at);
    const shown = this.#order.span(at).shown ? at.item : 0;
    return [before.items + at.item, before.shown + shown];
  }

  show(node: number, shown: boolean, work: Work): void {
    const held = this.#at(node, work);
    if (held === undefined || this.#order.span(held).shown === shown) return;
    const [at] = this.before(node, work);
    work.sought += 1;
    this.#order.write(at, at + 1, {
      kind: "change",
      change: (run) => {
        run.shown = shown;
      },
    });
  }

  seek(rank: number, work: Work): number | undefined {
    work.sought += 1;
    const found = this.#order.seek((sum) => sum.shown, rank);
    return found === undefined ? undefined : this.#handle(found);
  }

  next(node: number, work: Work): number {
    work.steps += 1;
    const held = node === ROOT ? this.#order.start() : this.#at(node, work);
    if (held === undefined) return NONE;
    const place = node === ROOT ? held : this.#order.after(held);
    const at = this.#order.item(place);
    return at === undefined ? NONE : this.#handle(at);
  }

  reached(known: (node: number) => boolean, work: Work): boolean {
    let reached = false;
    this.each(work, (node) => {
      reached = known(node);
      return !reached;
    });
    return reached;
  }

  each(work: Work, visit: (node: number, shown: boolean) => boolean): void {
    for (const run of this.#order.runs())
      for (let node = run.first; node < run.first + run.len; node++) {
        work.rendered += 1;
        if (!visit(node, run.shown)) return;
      }
  }

  #placedAt(at: number): Placed {
    const node = this.node(at);
    return {
      id: node.id,
      anchor: node.parent === ROOT ? undefined : this.node(node.parent).id,
      side: node.side,
    };
  }

  #link(parent: number, side: Side, node: number): void {
    this.#kids.add({ parent, side, id: this.node(node).id, node });
  }

  *#children(node: number, side: Side, above?: Id): Generator<number> {
    for (const kid of this.#kids.from({ parent: node, side, id: above ?? LEAST, node: NONE })) {
      if (kid.parent !== node || kid.side !== side) return;
      if (above === undefined || Id.compare(kid.id, above) > 0) yield kid.node;
    }
  }

  *#childrenBack(node: number, side: Side): Generator<number> {
    for (const kid of this.#kids.down({ parent: node, side, id: MOST, node: NONE })) {
      if (kid.parent !== node || kid.side !== side) return;
      yield kid.node;
    }
  }

  insert(
    [left, right, side]: readonly [number, number, Side],
    [first, len]: readonly [Id, number],
    [row, shown]: readonly [number, boolean],
    work: Work,
  ): number {
    const anchor = side === "left" ? right : left;
    const place = this.#seat([left, right, side], first, work);
    const start = this.#claim(len);
    let [parent, on]: [number, Side] = [anchor, side];
    for (let offset = 0; offset < len; offset++) {
      const node = start + offset;
      const id = first.add(offset);
      this.nodes[node] = { id, parent, side: on, row };
      this.#link(parent, on, node);
      this.#ids.set(id.key, node);
      [parent, on] = [node, "right"];
    }
    work.sought += 1;
    if (place !== undefined) this.#order.insert(place, { first: start, len, shown });
    return start;
  }

  #seat(
    [left, right, side]: readonly [number, number, Side],
    first: Id,
    work: Work,
  ): At | undefined {
    const anchor = side === "left" ? right : left;
    const after = (node: number): At | undefined => {
      if (node === ROOT) return this.#order.start();
      const at = this.#at(node, work);
      return at === undefined ? undefined : this.#order.after(at);
    };
    const ahead = (): At | undefined => (side === "left" ? this.#at(right, work) : after(left));
    if (this.#children(anchor, side).next().done === true) return ahead();
    const low = left === ROOT ? undefined : this.before(left, work)[0];
    const high = right === NONE ? undefined : this.before(right, work)[0];
    const inverted = low !== undefined && high !== undefined && low >= high;
    const [from, to] = [
      inverted && side === "left" ? undefined : low,
      inverted && side === "right" ? undefined : high,
    ];
    const between = (nodes: Iterable<number>): number | undefined => {
      for (const node of nodes) {
        work.steps += 1;
        const [rank] = this.before(node, work);
        if ((from === undefined || rank > from) && (to === undefined || rank < to)) return node;
      }
      return undefined;
    };
    const larger = between(this.#children(anchor, side, first));
    if (larger !== undefined) {
      let opening = larger;
      for (
        let inner = between(this.#children(opening, "left"));
        inner !== undefined;
        inner = between(this.#children(opening, "left"))
      )
        opening = inner;
      return this.#at(opening, work);
    }
    const last = side === "right" ? between(this.#childrenBack(anchor, side)) : undefined;
    if (last !== undefined) {
      let closing = last;
      for (
        let inner = between(this.#childrenBack(closing, "right"));
        inner !== undefined;
        inner = between(this.#childrenBack(closing, "right"))
      )
        closing = inner;
      return after(closing);
    }
    return ahead();
  }

  neighbours(node: number, len: number, work: Work): readonly [number, number] {
    const [rank] = this.before(node, work);
    const at = (seek: number): number => {
      work.sought += 1;
      const found = this.#order.seek((sum) => sum.items, seek);
      return found === undefined ? NONE : this.#handle(found);
    };
    return [rank === 0 ? ROOT : at(rank - 1), at(rank + len)];
  }

  unseat(node: number, work: Work): void {
    const { parent, side, id } = this.node(node);
    this.#kids.delete({ parent, side, id, node });
    const [at] = this.before(node, work);
    work.sought += 1;
    this.#order.write(at, at + 1, { kind: "remove" });
  }

  reseat(
    [left, right, side]: readonly [number, number, Side],
    first: Id,
    len: number,
    shown: boolean,
    work: Work,
  ): void {
    const start = this.find(first);
    if (start === undefined) return;
    const place = this.#seat([left, right, side], first, work);
    let [parent, on]: [number, Side] = [side === "left" ? right : left, side];
    for (let node = start; node < start + len; node++) {
      const held = this.node(node);
      held.parent = parent;
      held.side = on;
      this.#link(parent, on, node);
      [parent, on] = [node, "right"];
    }
    work.sought += 1;
    if (place !== undefined) this.#order.insert(place, { first: start, len, shown });
  }

  unlink(node: number, work: Work): void {
    const { id } = this.node(node);
    this.unseat(node, work);
    this.#ids.delete(id.key);
    this.#release(node);
  }

  bare(node: number, row: number): boolean {
    for (const side of SIDES)
      for (const child of this.#children(node, side))
        if (this.node(child).row !== row) return false;
    return true;
  }

  leaf(node: number): boolean {
    return (
      this.#children(node, "left").next().done === true &&
      this.#children(node, "right").next().done === true
    );
  }

  /** {@link Origins} */
  origin(
    left: number,
    known: (node: number) => boolean,
    work: Work,
  ): readonly [number, number, Side] {
    let right = this.next(left, work);
    while (right !== NONE && !known(right)) {
      work.passed += 1;
      right = this.next(right, work);
    }
    for (const child of this.#children(left, "right")) {
      if (known(child)) return [left, right, "left"];
      work.passed += 1;
    }
    return [left, right, "right"];
  }

  /** {@link Replaced} */
  range(from: number, to: number, work: Work, each: (run: Run) => void): void {
    if ((this.before(from, work)[0] ?? 0) > (this.before(to, work)[0] ?? 0)) return;
    let place = this.#at(from, work);
    while (place !== undefined) {
      const at = this.#order.item(place);
      if (at === undefined) return;
      const run = this.#order.span(at);
      const [start, end] = [run.first + at.item, run.first + run.len];
      work.walked += 1;
      if (to >= start && to < end) {
        each({ first: start, len: to + 1 - start, shown: run.shown });
        return;
      }
      each({ first: start, len: end - start, shown: run.shown });
      place = this.#order.past(at);
    }
  }

  get slots(): readonly [number, number] {
    return [this.nodes.length - 1, this.#ids.size];
  }

  get ordered(): number[] {
    const out: number[] = [];
    for (const run of this.#order.runs())
      for (let node = run.first; node < run.first + run.len; node++) out.push(node);
    return out;
  }

  get placed(): Placed[] {
    return this.ordered.map((node) => this.#placedAt(node));
  }
}
