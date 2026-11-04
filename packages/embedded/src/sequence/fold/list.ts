/** `crates/sequence/src/fold/list.rs` is the same. */ import type { Value } from "convex/values";

import type { Writer as Bytes } from "../../lib/writer";
import { Id } from "../id";
import { Positions, ROOT } from "./positions";
import type { Side } from "./row";
import type { Placed } from "./seat";
import { NONE, type Rows, type Seen } from "./rows";
import type { Work } from "./work";
import type { Filter } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Cycle,
  Origins,
  Placements,
  Retracted,
} from "../../../../../docs/spec/fields/conflicts.yaml";

export interface Place {
  readonly parent: Id | undefined;
  readonly key: Id;
}

interface Placement {
  readonly row: number;
  readonly index: number;
  readonly key: Id;
  readonly parent: Id | undefined;
}

export interface Item {
  readonly value: Value | undefined;
  placements: Placement[];
  retracts: number[];
}

interface Move {
  readonly row: number;
  readonly index: number;
  readonly item: Id;
  readonly key: Id;
  readonly parent: Id | undefined;
  prior: Place | undefined;
  skipped: boolean;
}

interface Sequence {
  readonly parent: Id | undefined;
  readonly positions: Positions;
}

const slot = (parent: Id | undefined): string => parent?.key ?? "";

const optId = (out: Bytes, id: Id | undefined): void => {
  if (id === undefined) out.byte(0);
  else {
    out.byte(1);
    out.raw(id.bytes);
  }
};

/** {@link Placements} */
export class List {
  readonly #sequences = new Map<string, Sequence>();
  readonly #keys = new Map<string, Id>();
  readonly items = new Map<string, readonly [Id, Item]>();
  #moves: Move[] = [];
  readonly #current = new Map<string, Place>();

  constructor(readonly tree: boolean) {}

  holdsKey(parent: Id | undefined, key: Id): boolean {
    return this.#sequences.get(slot(parent))?.positions.find(key) !== undefined;
  }

  fresh(key: Id): boolean {
    return !this.#keys.has(key.key) && !this.items.has(key.key);
  }

  get length(): number {
    return this.#keys.size;
  }

  place(
    rows: Rows,
    [parent, origin, side]: readonly [Id | undefined, Id | undefined, Side],
    key: Id,
    item: Id,
    [fresh, value]: readonly [boolean, Value | undefined],
    [row, index]: readonly [number, number],
    work: Work,
  ): void {
    let sequence = this.#sequences.get(slot(parent));
    if (sequence === undefined) {
      sequence = { parent, positions: new Positions() };
      this.#sequences.set(slot(parent), sequence);
    }
    const at = (origin === undefined ? undefined : sequence.positions.find(origin)) ?? ROOT;
    sequence.positions.insert(at, side, key, row, work);
    if (fresh) this.items.set(item.key, [item, { value, placements: [], retracts: [] }]);
    this.#keys.set(key.key, item);
    this.items.get(item.key)?.[1].placements.push({ row, index, key, parent });
    if (this.tree) {
      const at = this.#partition(
        this.#moves.length,
        (held) => rows.order(held.row, held.index, row, index) < 0,
      );
      this.#rewind(at, work);
      this.#moves.splice(at, 0, {
        row,
        index,
        item,
        key,
        parent,
        prior: undefined,
        skipped: false,
      });
      this.#replay(at, work);
    } else this.#newest(rows, item);
  }

  unplace(
    rows: Rows,
    key: Id,
    [row, index]: readonly [number, number],
    first: boolean,
    work: Work,
  ): boolean {
    const item = this.#keys.get(key.key);
    if (item === undefined) return true;
    const parent = this.items
      .get(item.key)?.[1]
      .placements.find((placement) => placement.key.equals(key))?.parent;
    const sequence = this.#sequences.get(slot(parent));
    if (sequence === undefined) return false;
    const node = sequence.positions.find(key);
    if (node === undefined) return false;
    if (!sequence.positions.leaf(node)) return false;
    sequence.positions.unlink(node);
    if (sequence.positions.length === 0) this.#sequences.delete(slot(parent));
    this.#keys.delete(key.key);
    const held = this.items.get(item.key)?.[1];
    if (held !== undefined)
      held.placements = held.placements.filter((placement) => !placement.key.equals(key));
    if (this.tree) {
      const at = this.#moves.findIndex(
        (move) => move.row === row && move.index === index && move.key.equals(key),
      );
      if (at >= 0) {
        this.#rewind(at, work);
        this.#moves.splice(at, 1);
        this.#replay(at, work);
      }
    } else this.#newest(rows, item);
    if (first) {
      this.items.delete(item.key);
      this.#current.delete(item.key);
    }
    return true;
  }

  #partition(end: number, before: (move: Move) => boolean): number {
    let [low, high] = [0, end];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const move = this.#moves[middle];
      if (move !== undefined && before(move)) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #newest(rows: Rows, item: Id): void {
    let newest: Placement | undefined;
    for (const placement of this.items.get(item.key)?.[1].placements ?? [])
      if (
        newest === undefined ||
        rows.order(placement.row, placement.index, newest.row, newest.index) >= 0
      )
        newest = placement;
    if (newest === undefined) this.#current.delete(item.key);
    else this.#current.set(item.key, { parent: newest.parent, key: newest.key });
  }

  #rewind(at: number, work: Work): void {
    for (let index = this.#moves.length - 1; index >= at; index--) {
      work.undone += 1;
      const held = this.#moves[index];
      if (held === undefined || held.skipped) continue;
      if (held.prior === undefined) this.#current.delete(held.item.key);
      else this.#current.set(held.item.key, held.prior);
    }
  }

  #replay(at: number, work: Work): void {
    for (let index = at; index < this.#moves.length; index++) {
      work.redone += 1;
      const held = this.#moves[index];
      if (held === undefined) continue;
      const prior = this.#current.get(held.item.key);
      const skipped = List.#cycles(this.#current, held.item, held.parent, work);
      if (!skipped) this.#current.set(held.item.key, { parent: held.parent, key: held.key });
      held.prior = prior;
      held.skipped = skipped;
    }
  }

  /** {@link Cycle} */
  static #cycles(
    current: ReadonlyMap<string, Place>,
    item: Id,
    parent: Id | undefined,
    work: Work,
  ): boolean {
    let at = parent;
    while (at !== undefined) {
      work.climbed += 1;
      if (at.equals(item)) return true;
      at = current.get(at.key)?.parent;
    }
    return false;
  }

  restamp(rows: Rows, touched: (row: number) => boolean, work: Work): void {
    if (this.tree) {
      const first = this.#moves.findIndex((held) => touched(held.row));
      if (first < 0) return;
      let earliest: Move | undefined;
      for (let index = first; index < this.#moves.length; index++) {
        const held = this.#moves[index];
        if (held === undefined || !touched(held.row)) continue;
        if (
          earliest === undefined ||
          rows.order(held.row, held.index, earliest.row, earliest.index) < 0
        )
          earliest = held;
      }
      const at =
        earliest === undefined
          ? first
          : this.#partition(
              first,
              (held) => rows.order(held.row, held.index, earliest.row, earliest.index) < 0,
            );
      this.#rewind(at, work);
      const tail = this.#moves.slice(at).sort((a, b) => rows.order(a.row, a.index, b.row, b.index));
      this.#moves = [...this.#moves.slice(0, at), ...tail];
      this.#replay(at, work);
    } else {
      for (const [, [id, held]] of this.items)
        if (held.placements.some((placement) => touched(placement.row))) this.#newest(rows, id);
    }
  }

  retract(items: readonly Id[], row: number): void {
    for (const item of items) this.items.get(item.key)?.[1].retracts.push(row);
  }

  unretract(items: readonly Id[], row: number): void {
    for (const item of items) {
      const held = this.items.get(item.key)?.[1];
      if (held !== undefined) held.retracts = held.retracts.filter((by) => by !== row);
    }
  }

  /** {@link Filter} */
  places(rows: Rows, seen: Seen, work: Work): ReadonlyMap<string, Place> {
    if (seen.whole) return this.#current;
    const current = new Map<string, Place>();
    if (this.tree) {
      for (const held of this.#moves) {
        if (!seen.knows(rows, held.row)) continue;
        work.replayed += 1;
        if (!List.#cycles(current, held.item, held.parent, work))
          current.set(held.item.key, { parent: held.parent, key: held.key });
      }
    } else {
      for (const [key, [, held]] of this.items) {
        let newest: Placement | undefined;
        for (const placement of held.placements) {
          if (!seen.knows(rows, placement.row)) continue;
          if (
            newest === undefined ||
            rows.order(placement.row, placement.index, newest.row, newest.index) >= 0
          )
            newest = placement;
        }
        if (newest !== undefined) current.set(key, { parent: newest.parent, key: newest.key });
      }
    }
    return current;
  }

  /** {@link Retracted} */
  gone(
    rows: Rows,
    seen: Seen,
    current: ReadonlyMap<string, Place>,
    item: Id,
    memo: Map<string, boolean>,
  ): boolean {
    const chain: string[] = [];
    let at: Id | undefined = item;
    let gone = false;
    while (at !== undefined) {
      const known = memo.get(at.key);
      if (known !== undefined) {
        gone = known;
        break;
      }
      chain.push(at.key);
      const held = this.items.get(at.key)?.[1];
      if (held === undefined || held.retracts.some((row) => seen.knows(rows, row))) {
        gone = true;
        break;
      }
      at = this.tree ? current.get(at.key)?.parent : undefined;
    }
    for (const node of chain) memo.set(node, gone);
    return gone;
  }

  rendered(
    rows: Rows,
    seen: Seen,
    current: ReadonlyMap<string, Place>,
    [parent, skip]: readonly [Id | undefined, Id | undefined],
    memo: Map<string, boolean>,
    work: Work,
    each: (node: number, item: Id) => boolean,
  ): void {
    const sequence = this.#sequences.get(slot(parent))?.positions;
    if (sequence === undefined) return;
    let at = sequence.after(ROOT, work);
    while (at !== NONE) {
      const node = sequence.node(at);
      const item = this.#keys.get(node.id.key);
      if (item !== undefined) {
        const shown =
          seen.knows(rows, node.row) &&
          !item.equals(skip) &&
          current.get(item.key)?.key.equals(node.id) === true &&
          !this.gone(rows, seen, current, item, memo);
        if (shown && !each(at, item)) return;
      }
      at = sequence.after(at, work);
    }
  }

  /** {@link Origins} */
  origin(
    rows: Rows,
    seen: Seen,
    [parent, skip]: readonly [Id | undefined, Id | undefined],
    rank: number,
    work: Work,
  ): readonly [Id | undefined, Id | undefined, Side] | undefined {
    const current = this.places(rows, seen, work);
    let left = ROOT;
    if (rank > 0) {
      let count = 0;
      let found = NONE;
      this.rendered(rows, seen, current, [parent, skip], new Map(), work, (node) => {
        count += 1;
        if (count !== rank) return true;
        found = node;
        return false;
      });
      if (found === NONE) return undefined;
      left = found;
    }
    const sequence = this.#sequences.get(slot(parent))?.positions;
    if (sequence === undefined) return [undefined, undefined, "right"];
    const [at, next, side] = sequence.origin(
      left,
      (node) => seen.knows(rows, sequence.node(node).row),
      work,
    );
    const id = (node: number): Id | undefined =>
      node === ROOT || node === NONE ? undefined : sequence.node(node).id;
    return [id(at), id(next), side];
  }

  placed(parent: Id | undefined): Placed[] {
    return this.#sequences.get(slot(parent))?.positions.placed ?? [];
  }

  shape(rows: Rows, out: Bytes, work: Work, dot: (out: Bytes, row: number) => void): void {
    const sequences = [...this.#sequences.values()].sort((a, b) =>
      a.parent === undefined
        ? b.parent === undefined
          ? 0
          : -1
        : b.parent === undefined
          ? 1
          : Id.compare(a.parent, b.parent),
    );
    for (const { parent, positions } of sequences) {
      optId(out, parent);
      let at = positions.after(ROOT, work);
      while (at !== NONE) {
        const node = positions.node(at);
        out.raw(node.id.bytes);
        out.raw(positions.node(node.parent).id.bytes);
        out.bool(node.side === "left");
        dot(out, node.row);
        optId(out, this.#keys.get(node.id.key));
        at = positions.after(at, work);
      }
    }
    const items = [...this.items.values()].sort(([a], [b]) => Id.compare(a, b));
    for (const [id, item] of items) {
      out.raw(id.bytes);
      if (item.value === undefined) out.byte(0);
      else {
        out.byte(1);
        out.value(item.value);
      }
      const retracts = item.retracts
        .map((row) => rows.dot(row))
        .sort(([a, at], [b, bt]) => (a.hex !== b.hex ? (a.hex < b.hex ? -1 : 1) : at - bt));
      for (const [writer, counter] of retracts) {
        out.raw(writer.bytes);
        out.count(counter);
      }
      const place = this.#current.get(id.key);
      if (place === undefined) out.byte(0);
      else {
        out.byte(1);
        optId(out, place.parent);
        out.raw(place.key.bytes);
      }
    }
    for (const held of this.#moves) {
      dot(out, held.row);
      out.u32(held.index);
      out.raw(held.key.bytes);
      out.bool(held.skipped);
    }
  }
}
