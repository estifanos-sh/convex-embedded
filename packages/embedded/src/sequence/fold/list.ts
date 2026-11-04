import type { Value } from "convex/values";

import type { Writer as Bytes } from "../../lib/writer";
import { Id } from "../id";
import type { Covered } from "./keyed";
import { Positions, ROOT, type Shift } from "./positions";
import type { Side } from "./row";
import type { Placed } from "./seat";
import { NONE, type Rows, type Seen } from "./rows";
import type { Work } from "./work";
import type { Filter, Pending, Purged } from "../../../../../docs/spec/fields/merge.yaml";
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

export type Overlay = Map<string, Place | undefined>;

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

export type Placing = readonly [Id, boolean, Value | undefined];

const slot = (parent: Id | undefined): string => parent?.key ?? "";

const optId = (out: Bytes, id: Id | undefined): void => {
  if (id === undefined) out.byte(0);
  else {
    out.byte(1);
    out.raw(id.bytes);
  }
};

const same = (a: Place | undefined, b: Place | undefined): boolean =>
  a === undefined || b === undefined
    ? a === b
    : a.key.equals(b.key) &&
      (a.parent === undefined ? b.parent === undefined : a.parent.equals(b.parent));

const look = (
  overlay: Overlay,
  current: ReadonlyMap<string, Place>,
  item: string,
): Place | undefined => (overlay.has(item) ? overlay.get(item) : current.get(item));

const NO_OVERLAY: Overlay = new Map();

/** {@link Placements} */
export class List {
  readonly #sequences = new Map<string, Sequence>();
  readonly #keys = new Map<string, Id>();
  readonly items = new Map<string, readonly [Id, Item]>();
  readonly #moves: Move[] = [];
  readonly #current = new Map<string, Place>();
  readonly #touched = new Map<number, Id[]>();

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

  #flag(place: Place, shown: boolean, work: Work): void {
    const sequence = this.#sequences.get(slot(place.parent))?.positions;
    const node = sequence?.find(place.key);
    if (node !== undefined) sequence?.show(node, shown, work);
  }

  #set(item: Id, place: Place | undefined, work: Work): void {
    const old = this.#current.get(item.key);
    if (place === undefined) this.#current.delete(item.key);
    else this.#current.set(item.key, place);
    if (same(old, place)) return;
    if (old !== undefined) this.#flag(old, false, work);
    if (place !== undefined && this.items.get(item.key)?.[1].retracts.length === 0)
      this.#flag(place, true, work);
  }

  #touch(row: number, item: Id): void {
    const items = this.#touched.get(row);
    if (items === undefined) this.#touched.set(row, [item]);
    else if (items.at(-1)?.equals(item) !== true) items.push(item);
  }

  place(
    rows: Rows,
    [parent, left, right, side]: readonly [Id | undefined, Id | undefined, Id | undefined, Side],
    first: Id,
    placing: readonly Placing[],
    [row, index]: readonly [number, number],
    work: Work,
  ): void {
    let sequence = this.#sequences.get(slot(parent));
    if (sequence === undefined) {
      sequence = { parent, positions: new Positions() };
      this.#sequences.set(slot(parent), sequence);
    }
    const { positions } = sequence;
    positions.insert(
      [
        (left === undefined ? undefined : positions.find(left)) ?? ROOT,
        (right === undefined ? undefined : positions.find(right)) ?? NONE,
        side,
      ],
      [first, placing.length],
      [row, false],
      work,
    );
    const at = this.tree
      ? this.#partition(
          0,
          this.#moves.length,
          (held) => rows.order(held.row, held.index, row, index) < 0,
        )
      : undefined;
    if (at !== undefined) this.#rewind(at, work);
    for (const [offset, [item, fresh, value]] of placing.entries()) {
      const key = first.add(offset);
      if (fresh) this.items.set(item.key, [item, { value, placements: [], retracts: [] }]);
      this.#keys.set(key.key, item);
      this.items.get(item.key)?.[1].placements.push({ row, index, key, parent });
      this.#touch(row, item);
      if (at === undefined) this.#newest(rows, item, work);
      else
        this.#moves.splice(at + offset, 0, {
          row,
          index,
          item,
          key,
          parent,
          prior: undefined,
          skipped: false,
        });
    }
    if (at !== undefined) this.#replay(at, work);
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
    const held = this.items.get(item.key)?.[1];
    const parent = held?.placements.find((placement) => placement.key.equals(key))?.parent;
    const sequence = this.#sequences.get(slot(parent))?.positions;
    const node = sequence?.find(key);
    if (sequence === undefined || node === undefined || !sequence.leaf(node)) return false;
    if (held !== undefined)
      held.placements = held.placements.filter((placement) => !placement.key.equals(key));
    if (this.tree) {
      const [low, high] = this.span(rows, row);
      for (let at = high - 1; at >= low; at--) {
        const move = this.#moves[at];
        if (move?.index === index && move.key.equals(key)) {
          this.#rewind(at, work);
          this.#moves.splice(at, 1);
          this.#replay(at, work);
          break;
        }
      }
    } else this.#newest(rows, item, work);
    if (first) {
      this.#set(item, undefined, work);
      this.items.delete(item.key);
    }
    sequence.unlink(node, work);
    if (sequence.length === 0) this.#sequences.delete(slot(parent));
    this.#keys.delete(key.key);
    this.#touched.delete(row);
    return true;
  }

  #partition(start: number, end: number, before: (move: Move) => boolean): number {
    let [low, high] = [start, end];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const move = this.#moves[middle];
      if (move !== undefined && before(move)) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #newest(rows: Rows, item: Id, work: Work): void {
    let newest: Placement | undefined;
    for (const placement of this.items.get(item.key)?.[1].placements ?? [])
      if (
        newest === undefined ||
        rows.order(placement.row, placement.index, newest.row, newest.index) >= 0
      )
        newest = placement;
    this.#set(item, newest === undefined ? undefined : newest, work);
  }

  #rewind(at: number, work: Work): void {
    for (let index = this.#moves.length - 1; index >= at; index--) {
      work.undone += 1;
      const held = this.#moves[index];
      if (held !== undefined && !held.skipped) this.#set(held.item, held.prior, work);
    }
  }

  #replay(at: number, work: Work): void {
    for (let index = at; index < this.#moves.length; index++) {
      work.redone += 1;
      const held = this.#moves[index];
      if (held === undefined) continue;
      const prior = this.#current.get(held.item.key);
      const skipped = List.#cycles(NO_OVERLAY, this.#current, held.item, held.parent, work);
      if (!skipped) this.#set(held.item, { parent: held.parent, key: held.key }, work);
      held.prior = prior;
      held.skipped = skipped;
    }
  }

  /** {@link Cycle} */
  static #cycles(
    overlay: Overlay,
    current: ReadonlyMap<string, Place>,
    item: Id,
    parent: Id | undefined,
    work: Work,
  ): boolean {
    let at = parent;
    while (at !== undefined) {
      work.climbed += 1;
      if (at.equals(item)) return true;
      at = look(overlay, current, at.key)?.parent;
    }
    return false;
  }

  span(rows: Rows, row: number): readonly [number, number] {
    if (!this.tree) return [0, 0];
    const length = this.#moves.length;
    return [
      this.#partition(0, length, (held) => rows.order(held.row, held.index, row, 0) < 0),
      this.#partition(0, length, (held) => rows.order(held.row, held.index, row, NONE) <= 0),
    ];
  }

  /** {@link Pending} */
  restamp(rows: Rows, row: number, [low, high]: readonly [number, number], work: Work): void {
    if (!this.tree) {
      for (const item of this.#touched.get(row) ?? []) this.#newest(rows, item, work);
      return;
    }
    if (low === high) return;
    const order = (held: Move): number => rows.order(held.row, held.index, row, 0);
    const before = this.#moves[low - 1];
    const after = this.#moves[high];
    if ((before === undefined || order(before) < 0) && (after === undefined || order(after) > 0))
      return;
    const into = this.#partition(0, low, (held) => order(held) < 0);
    const past = this.#partition(high, this.#moves.length, (held) => order(held) < 0);
    this.#rewind(into, work);
    const block = this.#moves.splice(low, high - low);
    const landing = past > high ? past - (high - low) : into;
    this.#moves.splice(landing, 0, ...block);
    this.#replay(Math.min(into, landing), work);
  }

  retract(items: readonly Id[], row: number, work: Work): void {
    for (const item of items) {
      const held = this.items.get(item.key)?.[1];
      if (held === undefined) continue;
      held.retracts.push(row);
      if (held.retracts.length === 1) {
        const place = this.#current.get(item.key);
        if (place !== undefined) this.#flag(place, false, work);
      }
      this.#touch(row, item);
    }
  }

  unretract(items: readonly Id[], row: number, work: Work): void {
    for (const item of items) {
      const held = this.items.get(item.key)?.[1];
      if (held === undefined) continue;
      held.retracts = held.retracts.filter((by) => by !== row);
      if (held.retracts.length === 0) {
        const place = this.#current.get(item.key);
        if (place !== undefined) this.#flag(place, true, work);
      }
    }
    this.#touched.delete(row);
  }

  /** {@link Filter} */
  overlay(rows: Rows, seen: Seen, work: Work): Overlay {
    const overlay: Overlay = new Map();
    if (seen.whole) return overlay;
    if (this.tree) {
      let start: number | undefined;
      for (const row of seen.unknown) {
        const [low, high] = this.span(rows, row);
        if (low < high && (start === undefined || low < start)) start = low;
      }
      if (start === undefined) return overlay;
      for (let at = this.#moves.length - 1; at >= start; at--) {
        work.undone += 1;
        const held = this.#moves[at];
        if (held !== undefined && !held.skipped) overlay.set(held.item.key, held.prior);
      }
      for (let at = start; at < this.#moves.length; at++) {
        const held = this.#moves[at];
        if (held === undefined || !seen.knows(rows, held.row)) continue;
        work.replayed += 1;
        if (!List.#cycles(overlay, this.#current, held.item, held.parent, work))
          overlay.set(held.item.key, { parent: held.parent, key: held.key });
      }
      return overlay;
    }
    for (const row of seen.unknown)
      for (const item of this.#touched.get(row) ?? []) {
        work.corrected += 1;
        let newest: Placement | undefined;
        for (const placement of this.items.get(item.key)?.[1].placements ?? []) {
          if (!seen.knows(rows, placement.row)) continue;
          if (
            newest === undefined ||
            rows.order(placement.row, placement.index, newest.row, newest.index) >= 0
          )
            newest = placement;
        }
        overlay.set(item.key, newest);
      }
    return overlay;
  }

  #retracted(rows: Rows, seen: Seen, item: string): boolean {
    const held = this.items.get(item)?.[1];
    return held === undefined || held.retracts.some((row) => seen.knows(rows, row));
  }

  /** {@link Retracted} */
  gone(rows: Rows, seen: Seen, overlay: Overlay, item: Id, memo: Map<string, boolean>): boolean {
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
      if (this.#retracted(rows, seen, at.key)) {
        gone = true;
        break;
      }
      at = this.tree ? look(overlay, this.#current, at.key)?.parent : undefined;
    }
    for (const node of chain) memo.set(node, gone);
    return gone;
  }

  #shows(
    rows: Rows,
    seen: Seen,
    overlay: Overlay,
    node: number,
    sequence: Positions,
  ): Id | undefined {
    const held = sequence.node(node);
    const item = this.#keys.get(held.id.key);
    if (item === undefined) return undefined;
    const shown =
      seen.knows(rows, held.row) &&
      look(overlay, this.#current, item.key)?.key.equals(held.id) === true &&
      !this.#retracted(rows, seen, item.key);
    return shown ? item : undefined;
  }

  rendered(
    rows: Rows,
    seen: Seen,
    overlay: Overlay,
    parent: Id | undefined,
    memo: Map<string, boolean>,
    work: Work,
    each: (item: Id) => boolean,
  ): void {
    if (parent !== undefined && this.gone(rows, seen, overlay, parent, memo)) return;
    const sequence = this.#sequences.get(slot(parent))?.positions;
    if (sequence === undefined) return;
    const whole = seen.whole;
    sequence.each(work, (node, flagged) => {
      const item = whole
        ? flagged
          ? this.#keys.get(sequence.node(node).id.key)
          : undefined
        : this.#shows(rows, seen, overlay, node, sequence);
      return item === undefined || each(item);
    });
  }

  #nth(
    rows: Rows,
    seen: Seen,
    overlay: Overlay,
    [parent, rank, skip]: readonly [Id | undefined, number, Id | undefined],
    work: Work,
  ): number | undefined {
    const sequence = this.#sequences.get(slot(parent))?.positions;
    if (sequence === undefined) return undefined;
    const items = new Set<string>(overlay.keys());
    for (const row of seen.unknown)
      for (const item of this.#touched.get(row) ?? []) items.add(item.key);
    if (skip !== undefined) items.add(skip.key);
    const nodes = new Set<number>();
    const under = (place: Place | undefined): void => {
      if (place === undefined) return;
      if (place.parent === undefined ? parent !== undefined : !place.parent.equals(parent)) return;
      const node = sequence.find(place.key);
      if (node !== undefined) nodes.add(node);
    };
    for (const item of items) {
      under(this.#current.get(item));
      under(look(overlay, this.#current, item));
    }
    const shifts: Shift[] = [];
    for (const node of [...nodes].sort((a, b) => a - b)) {
      const item = this.#shows(rows, seen, overlay, node, sequence);
      const visible = item !== undefined && !item.equals(skip);
      const shift = sequence.shift(node, visible, work);
      if (shift !== undefined) shifts.push(shift);
    }
    return sequence.seekShifted(shifts, rank, work);
  }

  /** {@link Origins} */
  origin(
    rows: Rows,
    seen: Seen,
    [parent, rank, skip]: readonly [Id | undefined, number, Id | undefined],
    work: Work,
  ): readonly [Id | undefined, Id | undefined, Side] | undefined {
    const overlay = this.overlay(rows, seen, work);
    const gone = parent !== undefined && this.gone(rows, seen, overlay, parent, new Map());
    let left = ROOT;
    if (rank > 0) {
      if (gone) return undefined;
      const found = this.#nth(rows, seen, overlay, [parent, rank - 1, skip], work);
      if (found === undefined) return undefined;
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

  /** {@link Purged} */
  purge(rows: Rows, covered: Covered): void {
    for (const row of this.#touched.keys()) if (covered(row)) this.#touched.delete(row);
    if (this.tree) return;
    for (const [, held] of this.items.values()) {
      let newest: Placement | undefined;
      for (const placement of held.placements) {
        if (!covered(placement.row)) continue;
        if (
          newest === undefined ||
          rows.order(placement.row, placement.index, newest.row, newest.index) >= 0
        )
          newest = placement;
      }
      held.placements = held.placements.filter(
        (placement) =>
          !covered(placement.row) ||
          (placement.row === newest?.row && placement.index === newest.index),
      );
      const kept = held.retracts.find(covered);
      if (kept !== undefined)
        held.retracts = held.retracts.filter((row) => row === kept || !covered(row));
    }
  }

  get slots(): readonly [number, number] {
    let [all, used] = [0, 0];
    for (const { positions } of this.#sequences.values()) {
      const [more, live] = positions.slots;
      all += more;
      used += live;
    }
    return [all, used];
  }

  placed(parent: Id | undefined): Placed[] {
    return this.#sequences.get(slot(parent))?.positions.placed ?? [];
  }

  shape(rows: Rows, out: Bytes, dot: (out: Bytes, row: number) => void): void {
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
      for (const at of positions.ordered) {
        const node = positions.node(at);
        out.raw(node.id.bytes);
        out.raw(positions.node(node.parent).id.bytes);
        out.bool(node.side === "left");
        dot(out, node.row);
        optId(out, this.#keys.get(node.id.key));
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
