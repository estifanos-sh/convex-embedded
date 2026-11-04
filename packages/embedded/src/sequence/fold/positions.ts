import { EmbeddedInvariantError } from "../../lib/error";
import { Id, WRITER, Writer } from "../id";
import { Starts } from "../starts";
import { type At, type Kind, Tree } from "../tree";
import type { Side } from "./row";
import { NONE } from "./rows";
import { type Placed, Seat } from "./seat";
import type { Work } from "./work";
import type { Filter } from "../../../../../docs/spec/fields/merge.yaml";
import type { Origins, Seat as SeatLaw } from "../../../../../docs/spec/fields/conflicts.yaml";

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

interface Run {
  first: number;
  len: number;
  shown: boolean;
}

interface Count {
  items: number;
  shown: number;
}

const RUNS: Kind<Run, Count, undefined, number> = {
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
  none: () => undefined,
  copyTag: () => undefined,
  empty: () => true,
  absorbTag() {},
  apply() {},
  cover() {},
  index: () => new Starts(),
};

export interface Shift {
  readonly items: number;
  readonly shown: number;
  readonly visible: boolean;
  readonly node: number;
}

const missing = (): never => {
  throw new EmbeddedInvariantError("a position its sequence does not hold");
};

/** {@link Origins} */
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
  readonly #order = new Tree(RUNS);
  readonly #free = new Map<number, number[]>();
  #freeing: readonly [number, number] = [0, 0];

  node(at: number): Node {
    return this.nodes[at] ?? missing();
  }

  find(id: Id): number | undefined {
    return this.#ids.get(id.key);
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

  shown(node: number, work: Work): boolean {
    const at = this.#at(node, work);
    return at !== undefined && this.#order.span(at).shown;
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

  shift(node: number, visible: boolean, work: Work): Shift | undefined {
    work.corrected += 1;
    if (this.shown(node, work) === visible) return undefined;
    const [items, shown] = this.before(node, work);
    return { items, shown, visible, node };
  }

  /** {@link Filter} */
  seekShifted(shifts: Shift[], rank: number, work: Work): number | undefined {
    shifts.sort((a, b) => a.items - b.items);
    let offset = 0;
    for (const shift of shifts) {
      const before = shift.shown + offset;
      if (rank < before) break;
      if (shift.visible) {
        if (rank === before) return shift.node;
        offset += 1;
      } else offset -= 1;
    }
    return rank - offset < 0 ? undefined : this.seek(rank - offset, work);
  }

  next(node: number, work: Work): number {
    work.steps += 1;
    const held = node === ROOT ? this.#order.start() : this.#at(node, work);
    if (held === undefined) return NONE;
    const place = node === ROOT ? held : this.#order.after(held);
    const at = this.#order.item(place);
    return at === undefined ? NONE : this.#handle(at);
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

  /** {@link SeatLaw} */
  insert(
    [left, right, side]: readonly [number, number, Side],
    [first, len]: readonly [Id, number],
    [row, shown]: readonly [number, boolean],
    work: Work,
  ): number {
    const anchor = side === "left" ? right : left;
    const between: number[] = [];
    let walked = this.next(left, work);
    while (walked !== NONE && walked !== right) {
      between.push(walked);
      walked = this.next(walked, work);
    }
    const seat = Seat.find(
      between.map((node) => this.#placedAt(node)),
      anchor === ROOT ? undefined : this.node(anchor).id,
      side,
      first,
    );
    const after = seat === 0 ? left : (between[seat - 1] ?? missing());
    const start = this.#claim(len);
    let [parent, on]: [number, Side] = [anchor, side];
    for (let offset = 0; offset < len; offset++) {
      const node = start + offset;
      const id = first.add(offset);
      const holder = this.node(parent);
      const next = on === "left" ? holder.left : holder.right;
      this.nodes[node] = { id, parent, side: on, left: NONE, right: NONE, next, row };
      if (on === "left") holder.left = node;
      else holder.right = node;
      this.#ids.set(id.key, node);
      [parent, on] = [node, "right"];
    }
    const held = after === ROOT ? this.#order.start() : this.#at(after, work);
    work.sought += 1;
    if (held !== undefined)
      this.#order.insert(after === ROOT ? held : this.#order.after(held), {
        first: start,
        len,
        shown,
      });
    return start;
  }

  unlink(node: number, work: Work): void {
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
    const [at] = this.before(node, work);
    work.sought += 1;
    this.#order.write(at, at + 1, { kind: "remove" });
    this.#ids.delete(id.key);
    this.#release(node);
  }

  leaf(node: number): boolean {
    const held = this.node(node);
    return held.left === NONE && held.right === NONE;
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
    let child = this.node(left).right;
    while (child !== NONE && !known(child)) {
      work.passed += 1;
      child = this.node(child).next;
    }
    return [left, right, child === NONE ? "right" : "left"];
  }

  range(from: number, to: number, work: Work, each: (node: number) => void): void {
    let at = from;
    while (at !== NONE) {
      work.walked += 1;
      each(at);
      if (at === to) return;
      at = this.next(at, work);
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
