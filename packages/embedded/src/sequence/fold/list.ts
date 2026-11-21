import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Id } from "../id";
import type { Writers } from "../codec";
import type { Covered } from "./keyed";
import { type Placed, Positions, ROOT } from "./positions";
import type { Side } from "./row";
import {
  FLOOR,
  compareOrder,
  type Lens,
  NONE,
  type Order,
  type Rows,
  type Scope,
  type Seen,
} from "./rows";
import { look, type Move, type Overlay, type Place, Stance } from "./stance";
import type { Work } from "./work";
import type { Filter, Pending, Purged, Seed } from "../../../../../docs/spec/fields/merge.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";
import type {
  Origins,
  Placements,
  Reflowed,
  Retracted,
} from "../../../../../docs/spec/fields/conflicts.yaml";

interface Placement {
  readonly row: number;
  readonly index: number;
  readonly key: Id;
  readonly parent: Id | undefined;
  skipped: boolean;
}

type Time = readonly [number, number, number];

interface Sweep {
  readonly at: number;
  readonly found: boolean;
  readonly end: number;
  readonly from: Id | undefined;
}

const compareSweep = (a: Sweep, b: Sweep): number =>
  a.at - b.at ||
  Number(a.found) - Number(b.found) ||
  a.end - b.end ||
  (a.from === undefined
    ? b.from === undefined
      ? 0
      : -1
    : b.from === undefined
      ? 1
      : Id.compare(a.from, b.from));

export interface Item {
  readonly value: Value | undefined;
  placements: Placement[];
  shown: Placement[];
  retracts: number[];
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

const NO_OVERLAY: Overlay = new Map();

const push = (heap: Sweep[], sweep: Sweep): void => {
  let at = heap.length;
  heap.push(sweep);
  while (at > 0) {
    const up = (at - 1) >>> 1;
    const parent = heap[up];
    if (parent === undefined || compareSweep(parent, sweep) <= 0) break;
    heap[at] = parent;
    at = up;
  }
  heap[at] = sweep;
};

const pop = (heap: Sweep[]): Sweep | undefined => {
  const top = heap[0];
  const last = heap.pop();
  if (top === undefined || last === undefined || heap.length === 0) return top;
  let at = 0;
  for (;;) {
    const [left, right] = [2 * at + 1, 2 * at + 2];
    const [a, b] = [heap[left], heap[right]];
    const child = b !== undefined && a !== undefined && compareSweep(b, a) < 0 ? right : left;
    const held = heap[child];
    if (held === undefined || compareSweep(last, held) <= 0) break;
    heap[at] = held;
    at = child;
  }
  heap[at] = last;
  return top;
};

const timed = (placement: Placement): Time => [placement.row, placement.index, placement.key.clock];

const earlier = (rows: Rows, placement: Placement, [row, index, clock]: Time): boolean =>
  (rows.order(placement.row, placement.index, row, index) || placement.key.clock - clock) < 0;

const seated = (placements: readonly Placement[], rows: Rows, time: Time): number => {
  let [low, high] = [0, placements.length];
  while (low < high) {
    const middle = (low + high) >>> 1;
    const placement = placements[middle];
    if (placement !== undefined && earlier(rows, placement, time)) low = middle + 1;
    else high = middle;
  }
  return low;
};

/** {@link Placements} */
export class List {
  readonly #sequences = new Map<string, Sequence>();
  readonly #keys = new Map<string, Id>();
  readonly items = new Map<string, readonly [Id, Item]>();
  readonly #moves: Move[] = [];
  readonly #current = new Map<string, Place>();
  readonly #touched = new Map<number, Id[]>();
  readonly #stances: Stance[] = [];
  readonly #dropped = new Set<string>();

  constructor(readonly tree: boolean) {}

  #standing(parent: Id | undefined, key: Id): Id | undefined {
    const item = this.#keys.get(key.key) ?? key;
    return same(this.#current.get(item.key), { parent, key }) ? item : undefined;
  }

  #written(item: Id, key: Id, out: Bytes, ids: Writers, shown: boolean): boolean {
    const own = item.equals(key);
    out.bool(own);
    if (!own) ids.id(out, item);
    const value = shown ? this.items.get(item.key)?.[1].value : undefined;
    out.bool(value !== undefined);
    if (value !== undefined) out.value(value);
    const parents = this.tree && this.#sequences.has(slot(item));
    if (this.tree) out.bool(parents);
    return parents;
  }

  /** {@link Seed} */
  encode(out: Bytes, ids: Writers): void {
    out.bool(this.#sequences.has(slot(undefined)));
    const queue: (Id | undefined)[] = [undefined];
    for (let at = 0; at < queue.length; at++) {
      const parent = queue[at];
      const positions = this.#sequences.get(slot(parent))?.positions;
      if (positions === undefined) continue;
      positions.encode(out, ids);
      const retired: [number, Id, Id][] = [];
      let hidden = 0;
      for (const run of positions.stretches)
        for (let node = run.first; node < run.first + run.len; node++) {
          const key = positions.node(node).id;
          if (run.shown) {
            const item = this.#keys.get(key.key) ?? key;
            if (this.#written(item, key, out, ids, true)) queue.push(item);
          } else {
            const item = this.#standing(parent, key);
            if (item !== undefined) retired.push([hidden, item, key]);
            hidden += 1;
          }
        }
      out.count(retired.length);
      let last = 0;
      for (const [rank, item, key] of retired) {
        out.u32(rank - last);
        last = rank;
        if (this.#written(item, key, out, ids, false)) queue.push(item);
      }
    }
  }

  #read(
    reader: Reader,
    ids: Writers,
    [parent, key, index]: readonly [Id | undefined, Id, number],
    retired: boolean,
  ): Id | undefined {
    const item = reader.bool() ? key : ids.readId(reader);
    const value = reader.bool() ? reader.value() : undefined;
    const placement = { row: FLOOR, index, key, parent, skipped: !this.tree };
    this.items.set(item.key, [
      item,
      {
        value,
        placements: [placement],
        shown: placement.skipped ? [] : [placement],
        retracts: retired ? [FLOOR] : [],
      },
    ]);
    this.#keys.set(key.key, item);
    this.#current.set(item.key, { parent, key });
    if (!this.tree) return undefined;
    this.#moves.push({ row: FLOOR, index, item, key, parent, prior: undefined, skipped: false });
    return reader.bool() ? item : undefined;
  }

  static decode(reader: Reader, ids: Writers, tree: boolean): List {
    const out = new List(tree);
    const queue: (Id | undefined)[] = reader.bool() ? [undefined] : [];
    let index = 0;
    for (let at = 0; at < queue.length; at++) {
      const parent = queue[at];
      const positions = Positions.decode(reader, ids);
      out.#sequences.set(slot(parent), { parent, positions });
      const [shown, hidden]: [Id[], Id[]] = [[], []];
      for (const run of positions.stretches)
        for (let node = run.first; node < run.first + run.len; node++)
          (run.shown ? shown : hidden).push(positions.node(node).id);
      for (const key of shown) {
        const item = out.#read(reader, ids, [parent, key, index], false);
        if (item !== undefined) queue.push(item);
        index += 1;
      }
      let rank = 0;
      for (let left = reader.count(); left > 0; left--) {
        rank += reader.u32();
        const key = hidden[rank] ?? reader.refuse("a hidden position");
        const item = out.#read(reader, ids, [parent, key, index], true);
        if (item !== undefined) queue.push(item);
        index += 1;
      }
      for (const key of hidden) if (!out.#keys.has(key.key)) out.#dropped.add(key.key);
    }
    return out;
  }

  /** {@link Seed}: whether `item` was retracted when this list was encoded, its fields gone. */
  stripped(item: Id): boolean {
    return this.items.get(item.key)?.[1].retracts.includes(FLOOR) === true;
  }

  /** {@link Seed}: whether a seed keeps `item` by its id alone. */
  retired(item: Id): boolean {
    return (this.items.get(item.key)?.[1].retracts.length ?? 0) > 0;
  }

  holdsKey(parent: Id | undefined, key: Id): boolean {
    return this.#sequences.get(slot(parent))?.positions.find(key) !== undefined;
  }

  fresh(key: Id): boolean {
    return !this.#keys.has(key.key) && !this.items.has(key.key) && !this.#dropped.has(key.key);
  }

  get length(): number {
    return this.#keys.size + this.#dropped.size;
  }

  forget(row: number): void {
    this.#touched.delete(row);
  }

  blur(): void {
    this.#stances.length = 0;
  }

  #stand(lenses: number): void {
    while (this.#stances.length < lenses) this.#stances.push(new Stance());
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

  #refreshed(rows: Rows, at: number, seen: Seen, item: Id, work: Work): void {
    const stance = this.#stances[at];
    if (stance === undefined) return;
    const held = this.items.get(item.key)?.[1];
    if (!this.tree) {
      let newest: Placement | undefined;
      for (const placement of held?.placements ?? []) {
        if (!seen.knows(rows.meta(placement.row))) continue;
        if (
          newest === undefined ||
          rows.order(placement.row, placement.index, newest.row, newest.index) >= 0
        )
          newest = placement;
      }
      const landed = newest === undefined ? undefined : { parent: newest.parent, key: newest.key };
      if (same(landed, this.#current.get(item.key))) stance.places.delete(item.key);
      else stance.places.set(item.key, landed);
    }
    if (held === undefined) return;
    const retracted = held.retracts.some((row) => seen.knows(rows.meta(row)));
    const landed = look(stance.places, this.#current, item.key);
    const current = this.#current.get(item.key);
    for (const { key, parent } of held.placements) {
      const sequence = this.#sequences.get(slot(parent))?.positions;
      const node = sequence?.find(key);
      if (sequence === undefined || node === undefined) continue;
      const flagged = same(current, { parent, key }) && held.retracts.length === 0;
      const visible =
        seen.knows(rows.meta(sequence.node(node).row)) &&
        landed?.key.equals(key) === true &&
        !retracted;
      stance
        .shifted(slot(parent))
        .set(sequence, [node, 1], visible === flagged ? undefined : visible, work);
    }
  }

  #refresh(item: Id, scope: Scope): void {
    this.#stand(scope.lenses.length);
    for (const [at, lens] of scope.lenses.entries())
      this.#refreshed(scope.rows, at, lens.seen, item, scope.work);
  }

  absorb(
    rows: Rows,
    [at, lens]: readonly [number, Lens],
    [entering, leaving]: readonly [readonly number[], readonly number[]],
    work: Work,
  ): void {
    this.#stand(at + 1);
    const items: Id[] = [];
    let lowest: number | undefined;
    for (const row of [...entering, ...leaving]) {
      const [low, high] = this.span(rows, row);
      if (low < high && (lowest === undefined || low < lowest)) lowest = low;
    }
    const stance = this.#stances[at];
    const move = lowest === undefined ? undefined : this.#moves[lowest];
    if (stance !== undefined && lowest !== undefined && move !== undefined) {
      const { row, index } = move;
      stance.lower(rows, this.#moves, this.#current, lowest);
      const from = stance.position(rows, row, index);
      stance.rewind(from, work);
      const gone = new Set(leaving);
      stance.rewrite(from, (above) => {
        const kept = above.filter((held) => !gone.has(held.row));
        for (const joining of entering) {
          const [low, high] = this.span(rows, joining);
          for (let place = low; place < high; place++) {
            const held = this.#moves[place];
            if (held !== undefined) kept.push({ ...held });
          }
        }
        return kept.sort((a, b) => rows.order(a.row, a.index, b.row, b.index));
      });
      stance.replay(from, this.#current, work);
      stance.dirty(from, items);
      stance.from(rows.key(row, index));
    }
    for (const row of [...entering, ...leaving])
      for (const item of this.#touched.get(row) ?? []) items.push(item);
    for (const item of items) this.#refreshed(rows, at, lens.seen, item, work);
  }

  #arrive(at: number, moved: readonly Move[], scope: Scope): Id[] {
    const dirty: Id[] = [];
    const head = moved[0];
    if (head === undefined) return dirty;
    const { rows, work } = scope;
    const key = rows.key(head.row, head.index);
    for (const [place, lens] of scope.lenses.entries()) {
      const stance = this.#stances[place];
      if (stance === undefined) continue;
      stance.lower(rows, this.#moves, this.#current, at);
      if (lens.seen.knows(rows.meta(head.row))) {
        const from = stance.position(rows, head.row, head.index);
        stance.rewind(from, work);
        stance.rewrite(from, (above) => moved.map((held) => ({ ...held })).concat(above));
        stance.replay(from, this.#current, work);
        stance.dirty(from, dirty);
      } else for (const held of moved) stance.hold(held, this.#current);
      stance.from(key);
    }
    return dirty;
  }

  #leave(at: number, [row, index, key]: readonly [number, number, Id], scope: Scope): Id[] {
    const dirty: Id[] = [];
    const { rows, work } = scope;
    for (const [place, lens] of scope.lenses.entries()) {
      const stance = this.#stances[place];
      if (stance === undefined) continue;
      stance.lower(rows, this.#moves, this.#current, at);
      if (!lens.seen.knows(rows.meta(row))) continue;
      const from = stance.position(rows, row, index);
      let offset = from;
      for (; offset < stance.log.length; offset++) {
        const held = stance.log[offset];
        if (held === undefined || held.row !== row || held.index !== index) {
          offset = -1;
          break;
        }
        if (held.key.equals(key)) break;
      }
      if (offset < 0 || offset >= stance.log.length) continue;
      stance.rewind(from, work);
      stance.log.splice(offset, 1);
      stance.replay(from, this.#current, work);
      stance.dirty(from, dirty);
    }
    return dirty;
  }

  place(
    [parent, left, right, side]: readonly [Id | undefined, Id | undefined, Id | undefined, Side],
    first: Id,
    placing: readonly Placing[],
    [row, index]: readonly [number, number],
    scope: Scope,
  ): void {
    this.#stand(scope.lenses.length);
    const { rows, work } = scope;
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
    let dirty: Id[] = [];
    if (at !== undefined) {
      const moved = placing.map(([item], offset): Move => ({
        row,
        index,
        item,
        key: first.add(offset),
        parent,
        prior: undefined,
        skipped: true,
      }));
      dirty = this.#arrive(at, moved, scope);
      this.#moves.splice(at, 0, ...moved);
    }
    for (const [offset, [item, fresh, value]] of placing.entries()) {
      const key = first.add(offset);
      if (fresh)
        this.items.set(item.key, [item, { value, placements: [], shown: [], retracts: [] }]);
      this.#keys.set(key.key, item);
      const held = this.items.get(item.key)?.[1];
      const placement: Placement = { row, index, key, parent, skipped: true };
      held?.placements.splice(seated(held.placements, rows, timed(placement)), 0, placement);
      this.#touch(row, item);
      if (at === undefined) this.#newest(rows, item, work);
      dirty.push(item);
    }
    if (at !== undefined) this.#reflow(rows, [at, at + placing.length], undefined, dirty, work);
    if (scope.lenses.length > 0) for (const item of dirty) this.#refresh(item, scope);
  }

  bare(key: Id, row: number): boolean {
    const item = this.#keys.get(key.key);
    if (item === undefined) return true;
    const held = this.items.get(item.key)?.[1];
    const parent = held?.placements.find((placement) => placement.key.equals(key))?.parent;
    const sequence = this.#sequences.get(slot(parent))?.positions;
    const node = sequence?.find(key);
    return sequence !== undefined && node !== undefined && sequence.bare(node, row);
  }

  unplace(key: Id, [row, index]: readonly [number, number], first: boolean, scope: Scope): boolean {
    const { rows, work } = scope;
    const item = this.#keys.get(key.key);
    if (item === undefined) return true;
    const held = this.items.get(item.key)?.[1];
    const parent = held?.placements.find((placement) => placement.key.equals(key))?.parent;
    const sequence = this.#sequences.get(slot(parent))?.positions;
    const node = sequence?.find(key);
    if (sequence === undefined || node === undefined || !sequence.leaf(node)) return false;
    this.#stand(scope.lenses.length);
    for (const stance of this.#stances) stance.shifts.get(slot(parent))?.drop(node);
    let dirty: Id[] = [];
    if (this.tree) {
      const [low, high] = this.span(rows, row);
      for (let at = high - 1; at >= low; at--) {
        const move = this.#moves[at];
        if (move?.index === index && move.key.equals(key)) {
          dirty = this.#leave(at, [row, index, key], scope);
          this.#reflow(rows, [0, 0], at, dirty, work);
          this.#moves.splice(at, 1);
          break;
        }
      }
    }
    if (held !== undefined) {
      held.placements = held.placements.filter((placement) => !placement.key.equals(key));
      held.shown = held.shown.filter((placement) => !placement.key.equals(key));
    }
    if (!this.tree) this.#newest(rows, item, work);
    if (first) {
      this.#set(item, undefined, work);
      this.items.delete(item.key);
    }
    sequence.unlink(node, work);
    if (sequence.length === 0) {
      this.#sequences.delete(slot(parent));
      for (const stance of this.#stances) stance.shifts.delete(slot(parent));
    }
    this.#keys.delete(key.key);
    if (scope.lenses.length > 0) {
      dirty.push(item);
      for (const moved of dirty) this.#refresh(moved, scope);
    }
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

  #time(at: number): Time | undefined {
    const held = this.#moves[at];
    return held === undefined ? undefined : [held.row, held.index, held.key.clock];
  }

  #logged(rows: Rows, [row, index, clock]: Time): number {
    return this.#partition(
      0,
      this.#moves.length,
      (held) => (rows.order(held.row, held.index, row, index) || held.key.clock - clock) < 0,
    );
  }

  #stood(rows: Rows, item: Id, time: Time | undefined, work: Work): Place | undefined {
    const held = this.items.get(item.key)?.[1];
    if (held === undefined) return undefined;
    if (time === undefined || seated(held.placements, rows, time) === held.placements.length)
      return this.#current.get(item.key);
    work.climbed += 1;
    const placement = held.shown[seated(held.shown, rows, time) - 1];
    return placement === undefined ? undefined : { parent: placement.parent, key: placement.key };
  }

  #closes(rows: Rows, item: Id, parent: Id | undefined, time: Time, work: Work): boolean {
    let at = parent;
    while (at !== undefined) {
      work.climbed += 1;
      if (at.equals(item)) return true;
      at = this.#stood(rows, at, time, work)?.parent;
    }
    return false;
  }

  #nextEvent(
    rows: Rows,
    from: Id | undefined,
    [start, end]: readonly [number, number],
    work: Work,
  ): number | undefined {
    if (start >= end) return undefined;
    const time = this.#time(start);
    if (time === undefined) return undefined;
    let best: Time | undefined;
    let at = from;
    while (at !== undefined) {
      work.climbed += 1;
      const placements = this.items.get(at.key)?.[1].placements;
      const placement = placements?.[seated(placements, rows, time)];
      if (placement !== undefined) {
        const found = timed(placement);
        if (
          best === undefined ||
          (rows.order(found[0], found[1], best[0], best[1]) || found[2] - best[2]) < 0
        )
          best = found;
      }
      at = this.#stood(rows, at, time, work)?.parent;
    }
    if (best === undefined) return undefined;
    const event = this.#logged(rows, best);
    return event < end ? event : undefined;
  }

  #moved(
    rows: Rows,
    item: Id,
    [from, was, now]: readonly [number, Place | undefined, Place | undefined],
    [sweeps, dirty]: readonly [Sweep[], Id[]],
    work: Work,
  ): void {
    if (same(was, now)) return;
    const time = this.#time(from);
    const shown = this.items.get(item.key)?.[1].shown ?? [];
    const next = time === undefined ? undefined : shown[seated(shown, rows, time)];
    let end = this.#moves.length;
    if (next !== undefined) {
      end = this.#logged(rows, timed(next));
      const held = this.#moves[end];
      if (held !== undefined) held.prior = now;
    } else {
      this.#set(item, now, work);
      dirty.push(item);
    }
    const [old, fresh] = [was?.parent, now?.parent];
    if (old === undefined ? fresh === undefined : old.equals(fresh)) return;
    for (const parent of [old, fresh])
      if (parent !== undefined) push(sweeps, { at: from, found: false, end, from: parent });
  }

  /** {@link Reflowed} */
  #reflow(
    rows: Rows,
    [start, stop]: readonly [number, number],
    leaving: number | undefined,
    dirty: Id[],
    work: Work,
  ): void {
    const sweeps: Sweep[] = [];
    for (let event = start; event < stop; event++)
      push(sweeps, { at: event, found: true, end: event, from: undefined });
    const gone = leaving === undefined ? undefined : this.#moves[leaving];
    if (leaving !== undefined && gone !== undefined && !gone.skipped) {
      this.#flip(rows, leaving, true);
      const now = this.#stood(rows, gone.item, this.#time(leaving), work);
      this.#moved(
        rows,
        gone.item,
        [leaving + 1, { parent: gone.parent, key: gone.key }, now],
        [sweeps, dirty],
        work,
      );
    }
    let last: number | undefined;
    for (let sweep = pop(sweeps); sweep !== undefined; sweep = pop(sweeps)) {
      if (!sweep.found) {
        const at = this.#nextEvent(rows, sweep.from, [sweep.at, sweep.end], work);
        if (at !== undefined) push(sweeps, { ...sweep, at, found: true });
        continue;
      }
      if (last !== sweep.at) {
        last = sweep.at;
        work.redone += 1;
        const held = this.#moves[sweep.at];
        if (held !== undefined) {
          const time: Time = [held.row, held.index, held.key.clock];
          const skipped = this.#closes(rows, held.item, held.parent, time, work);
          if (skipped !== held.skipped) {
            const prior = this.#stood(rows, held.item, time, work);
            const placed = { parent: held.parent, key: held.key };
            this.#flip(rows, sweep.at, skipped);
            held.prior = prior;
            this.#moved(
              rows,
              held.item,
              [sweep.at + 1, skipped ? placed : prior, skipped ? prior : placed],
              [sweeps, dirty],
              work,
            );
          }
        }
      }
      if (sweep.at + 1 < sweep.end) push(sweeps, { ...sweep, at: sweep.at + 1, found: false });
    }
  }

  /** {@link Reflowed} */
  #flip(rows: Rows, at: number, skipped: boolean): void {
    const held = this.#moves[at];
    if (held === undefined) return;
    const item = this.items.get(held.item.key)?.[1];
    const placement = item?.placements.find((placed) => placed.key.equals(held.key));
    if (item === undefined || placement === undefined) return;
    held.skipped = skipped;
    placement.skipped = skipped;
    if (skipped) item.shown = item.shown.filter((shown) => !shown.key.equals(held.key));
    else item.shown.splice(seated(item.shown, rows, timed(placement)), 0, placement);
  }

  span(rows: Rows, row: number): readonly [number, number] {
    if (!this.tree) return [0, 0];
    const length = this.#moves.length;
    return [
      this.#partition(0, length, (held) => rows.order(held.row, held.index, row, 0) < 0),
      this.#partition(0, length, (held) => rows.order(held.row, held.index, row, NONE) <= 0),
    ];
  }

  unlog(row: number, stamp: number, scope: Scope): readonly [Move[], Id[]] {
    const { rows, work } = scope;
    const [low, high] = this.span(rows, row);
    const dirty: Id[] = [];
    if (low === high) return [[], dirty];
    const [, writer, counter] = rows.key(row, 0);
    const landing: Order = [stamp, writer, counter, 0];
    const into = this.#partition(
      0,
      this.#moves.length,
      (held) => compareOrder(rows.key(held.row, held.index), landing) < 0,
    );
    if (scope.lenses.length > 0) {
      this.#stand(scope.lenses.length);
      for (const [place, lens] of scope.lenses.entries()) {
        const stance = this.#stances[place];
        if (stance === undefined) continue;
        stance.lower(rows, this.#moves, this.#current, Math.min(into, low));
        if (!lens.seen.knows(rows.meta(row))) continue;
        const from = stance.position(rows, row, 0);
        stance.rewind(from, work);
        stance.rewrite(from, (above) => above.filter((held) => held.row !== row));
        stance.replay(from, this.#current, work);
      }
    }
    if (into === low || into === high) return [[], dirty];
    const block = this.#moves.slice(low, high).map((held) => ({ ...held }));
    for (let at = high - 1; at >= low; at--) {
      this.#reflow(rows, [0, 0], at, dirty, work);
      const [gone] = this.#moves.splice(at, 1);
      const item = gone === undefined ? undefined : this.items.get(gone.item.key)?.[1];
      if (item !== undefined && gone !== undefined) {
        item.placements = item.placements.filter((placement) => !placement.key.equals(gone.key));
        item.shown = item.shown.filter((placement) => !placement.key.equals(gone.key));
      }
    }
    return [block, dirty];
  }

  /** {@link Pending} */
  restamp(row: number, [block, dirty]: readonly [Move[], Id[]], scope: Scope): void {
    const { rows, work } = scope;
    if (!this.tree) {
      for (const item of this.#touched.get(row) ?? []) {
        this.#newest(rows, item, work);
        this.#refresh(item, scope);
      }
      return;
    }
    if (block.length > 0) {
      const at = this.#partition(
        0,
        this.#moves.length,
        (held) => rows.order(held.row, held.index, row, 0) < 0,
      );
      for (const held of block) {
        const placements = this.items.get(held.item.key)?.[1].placements;
        const placement: Placement = {
          row: held.row,
          index: held.index,
          key: held.key,
          parent: held.parent,
          skipped: true,
        };
        placements?.splice(seated(placements, rows, timed(placement)), 0, placement);
      }
      this.#moves.splice(
        at,
        0,
        ...block.map((held): Move => ({ ...held, prior: undefined, skipped: true })),
      );
      this.#reflow(rows, [at, at + block.length], undefined, dirty, work);
    }
    this.#relog(row, dirty, scope);
  }

  #relog(row: number, dirty: Id[], scope: Scope): void {
    if (scope.lenses.length === 0) return;
    const { rows, work } = scope;
    const [low, high] = this.span(rows, row);
    const block = this.#moves.slice(low, high);
    for (const held of block) dirty.push(held.item);
    if (low < high) {
      const key = rows.key(row, 0);
      for (const [place, lens] of scope.lenses.entries()) {
        const stance = this.#stances[place];
        if (stance === undefined) continue;
        stance.from(key);
        if (!lens.seen.knows(rows.meta(row))) continue;
        const from = stance.position(rows, row, 0);
        stance.rewind(from, work);
        stance.rewrite(from, (above) => block.map((held) => ({ ...held })).concat(above));
        stance.replay(from, this.#current, work);
        stance.dirty(from, dirty);
      }
    }
    for (const item of dirty) this.#refresh(item, scope);
  }

  placer(item: Id): number | undefined {
    return this.items.get(item.key)?.[1].placements.find((placement) => placement.key.equals(item))
      ?.row;
  }

  minter(parent: Id | undefined, id: Id): number | undefined {
    const positions = this.#sequences.get(slot(parent))?.positions;
    const node = positions?.find(id);
    return node === undefined ? undefined : positions?.node(node).row;
  }

  unseat(parent: Id | undefined, first: Id, length: number, work: Work): boolean {
    const positions = this.#sequences.get(slot(parent))?.positions;
    if (positions === undefined) return false;
    for (let offset = length - 1; offset >= 0; offset--) {
      const node = positions.find(first.add(offset));
      if (node === undefined || !positions.leaf(node)) return false;
      for (const stance of this.#stances) stance.shifts.get(slot(parent))?.drop(node);
      positions.unseat(node, work);
    }
    return true;
  }

  reseat(
    [parent, left, right, side]: readonly [Id | undefined, Id | undefined, Id | undefined, Side],
    first: Id,
    length: number,
    scope: Scope,
  ): void {
    this.#stand(scope.lenses.length);
    const positions = this.#sequences.get(slot(parent))?.positions;
    if (positions === undefined) return;
    positions.reseat(
      [
        (left === undefined ? undefined : positions.find(left)) ?? ROOT,
        (right === undefined ? undefined : positions.find(right)) ?? NONE,
        side,
      ],
      first,
      length,
      false,
      scope.work,
    );
    for (let offset = 0; offset < length; offset++) {
      const key = first.add(offset);
      const item = this.#keys.get(key.key);
      if (item === undefined) continue;
      const shown =
        same(this.#current.get(item.key), { parent, key }) &&
        this.items.get(item.key)?.[1].retracts.length === 0;
      if (shown) this.#flag({ parent, key }, true, scope.work);
      this.#refresh(item, scope);
    }
  }

  retract(items: readonly Id[], row: number, scope: Scope): void {
    for (const item of items) {
      const held = this.items.get(item.key)?.[1];
      if (held === undefined) continue;
      held.retracts.push(row);
      if (held.retracts.length === 1) {
        const place = this.#current.get(item.key);
        if (place !== undefined) this.#flag(place, false, scope.work);
      }
      this.#touch(row, item);
      this.#refresh(item, scope);
    }
  }

  unretract(items: readonly Id[], row: number, scope: Scope): void {
    for (const item of items) {
      const held = this.items.get(item.key)?.[1];
      if (held === undefined) continue;
      held.retracts = held.retracts.filter((by) => by !== row);
      if (held.retracts.length === 0) {
        const place = this.#current.get(item.key);
        if (place !== undefined) this.#flag(place, true, scope.work);
      }
      this.#refresh(item, scope);
    }
  }

  /** {@link Filter} */
  /** {@link Depth} */
  level(item: Id, work: Work): number {
    let level = 0;
    for (let at = this.#current.get(item.key)?.parent; at !== undefined;) {
      work.climbed += 1;
      level += 1;
      at = this.#current.get(at.key)?.parent;
    }
    return level;
  }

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
        if (held === undefined || !seen.knows(rows.meta(held.row))) continue;
        work.replayed += 1;
        if (!Stance.cycles(overlay, this.#current, held.item, held.parent, work))
          overlay.set(held.item.key, { parent: held.parent, key: held.key });
      }
      return overlay;
    }
    for (const row of seen.unknown)
      for (const item of this.#touched.get(row) ?? []) {
        work.corrected += 1;
        let newest: Placement | undefined;
        for (const placement of this.items.get(item.key)?.[1].placements ?? []) {
          if (!seen.knows(rows.meta(placement.row))) continue;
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
    return held === undefined || held.retracts.some((row) => seen.knows(rows.meta(row)));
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
      seen.knows(rows.meta(held.row)) &&
      look(overlay, this.#current, item.key)?.key.equals(held.id) === true &&
      !this.#retracted(rows, seen, item.key);
    return shown ? item : undefined;
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    const root = this.#sequences.get(slot(undefined));
    return (
      root?.positions.reached(
        (node) => seen.knows(rows.meta(root.positions.node(node).row)),
        work,
      ) === true
    );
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
    stance: Stance | undefined,
    [parent, rank, skip]: readonly [Id | undefined, number, Id | undefined],
    work: Work,
  ): number | undefined {
    const sequence = this.#sequences.get(slot(parent))?.positions;
    if (sequence === undefined) return undefined;
    const shifts = stance?.shifts.get(slot(parent));
    const places = stance?.places ?? NO_OVERLAY;
    const place = skip === undefined ? undefined : look(places, this.#current, skip.key);
    const under = place !== undefined && slot(place.parent) === slot(parent);
    const node = under ? sequence.find(place.key) : undefined;
    let wanted = rank;
    if (node !== undefined && this.#shows(rows, seen, places, node, sequence) !== undefined) {
      const held =
        shifts === undefined ? sequence.before(node, work)[1] : shifts.rank(sequence, node, work);
      if (held <= rank) wanted += 1;
    }
    return shifts === undefined ? sequence.seek(wanted, work) : shifts.seek(sequence, wanted, work);
  }

  /** {@link Origins} */
  origin(
    rows: Rows,
    [seen, lens]: readonly [Seen, number | undefined],
    [parent, rank, skip]: readonly [Id | undefined, number, Id | undefined],
    work: Work,
  ): readonly [Id | undefined, Id | undefined, Side] | undefined {
    const stance = lens === undefined ? undefined : this.#stances[lens];
    const places = stance?.places ?? NO_OVERLAY;
    const gone = parent !== undefined && this.gone(rows, seen, places, parent, new Map());
    let left = ROOT;
    if (rank > 0) {
      if (gone) return undefined;
      const found = this.#nth(rows, seen, stance, [parent, rank - 1, skip], work);
      if (found === undefined) return undefined;
      left = found;
    }
    const sequence = this.#sequences.get(slot(parent))?.positions;
    if (sequence === undefined) return [undefined, undefined, "right"];
    const [at, next, side] = sequence.origin(
      left,
      (node) => seen.knows(rows.meta(sequence.node(node).row)),
      work,
    );
    const id = (node: number): Id | undefined =>
      node === ROOT || node === NONE ? undefined : sequence.node(node).id;
    return [id(at), id(next), side];
  }

  /** Only the items a row covered since the last purge touched can change. {@link Purged} */
  purge(rows: Rows, covered: Covered, work: Work): void {
    const touched = new Set<string>();
    for (const [row, items] of this.#touched)
      if (covered(row)) {
        for (const item of items) touched.add(item.key);
        this.#touched.delete(row);
      }
    if (this.tree) return;
    for (const item of touched) {
      work.walked += 1;
      const held = this.items.get(item)?.[1];
      if (held === undefined) continue;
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
