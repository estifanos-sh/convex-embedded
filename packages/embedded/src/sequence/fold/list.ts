import type { Value } from "convex/values";

import type { Writer as Bytes } from "../../lib/writer";
import { Id } from "../id";
import type { Covered } from "./keyed";
import { Positions, ROOT } from "./positions";
import type { Side } from "./row";
import type { Placed } from "./seat";
import {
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
import type { Filter, Pending, Purged } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Origins,
  Placements,
  Retracted,
} from "../../../../../docs/spec/fields/conflicts.yaml";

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

/** {@link Placements} */
export class List {
  readonly #sequences = new Map<string, Sequence>();
  readonly #keys = new Map<string, Id>();
  readonly items = new Map<string, readonly [Id, Item]>();
  readonly #moves: Move[] = [];
  readonly #current = new Map<string, Place>();
  readonly #touched = new Map<number, Id[]>();
  readonly #stances: Stance[] = [];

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
        if (!seen.knows(rows, placement.row)) continue;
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
    const retracted = held.retracts.some((row) => seen.knows(rows, row));
    const landed = look(stance.places, this.#current, item.key);
    const current = this.#current.get(item.key);
    for (const { key, parent } of held.placements) {
      const sequence = this.#sequences.get(slot(parent))?.positions;
      const node = sequence?.find(key);
      if (sequence === undefined || node === undefined) continue;
      const flagged = same(current, { parent, key }) && held.retracts.length === 0;
      const visible =
        seen.knows(rows, sequence.node(node).row) && landed?.key.equals(key) === true && !retracted;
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
      if (lens.seen.knows(rows, head.row)) {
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
      if (!lens.seen.knows(rows, row)) continue;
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

  #places(from: number, lenses: number): (readonly [Id, Place | undefined])[] {
    if (lenses === 0) return [];
    const before: (readonly [Id, Place | undefined])[] = [];
    for (let at = from; at < this.#moves.length; at++) {
      const held = this.#moves[at];
      if (held !== undefined) before.push([held.item, this.#current.get(held.item.key)]);
    }
    return before;
  }

  #changed(before: readonly (readonly [Id, Place | undefined])[], scope: Scope): void {
    for (const [item, place] of before)
      if (!same(this.#current.get(item.key), place)) this.#refresh(item, scope);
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
    let before: (readonly [Id, Place | undefined])[] = [];
    if (at !== undefined) {
      const moved = placing.map(([item], offset): Move => ({
        row,
        index,
        item,
        key: first.add(offset),
        parent,
        prior: undefined,
        skipped: false,
      }));
      dirty = this.#arrive(at, moved, scope);
      before = this.#places(at, scope.lenses.length);
      this.#rewind(at, work);
      this.#moves.splice(at, 0, ...moved);
    }
    for (const [offset, [item, fresh, value]] of placing.entries()) {
      const key = first.add(offset);
      if (fresh) this.items.set(item.key, [item, { value, placements: [], retracts: [] }]);
      this.#keys.set(key.key, item);
      this.items.get(item.key)?.[1].placements.push({ row, index, key, parent });
      this.#touch(row, item);
      if (at === undefined) this.#newest(rows, item, work);
      dirty.push(item);
    }
    if (at !== undefined) this.#replay(at, work);
    this.#changed(before, scope);
    if (scope.lenses.length > 0) for (const item of dirty) this.#refresh(item, scope);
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
    if (held !== undefined)
      held.placements = held.placements.filter((placement) => !placement.key.equals(key));
    let dirty: Id[] = [];
    let before: (readonly [Id, Place | undefined])[] = [];
    if (this.tree) {
      const [low, high] = this.span(rows, row);
      for (let at = high - 1; at >= low; at--) {
        const move = this.#moves[at];
        if (move?.index === index && move.key.equals(key)) {
          dirty = this.#leave(at, [row, index, key], scope);
          before = this.#places(at, scope.lenses.length);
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
    if (sequence.length === 0) {
      this.#sequences.delete(slot(parent));
      for (const stance of this.#stances) stance.shifts.delete(slot(parent));
    }
    this.#keys.delete(key.key);
    this.#changed(before, scope);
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
      const skipped = Stance.cycles(NO_OVERLAY, this.#current, held.item, held.parent, work);
      if (!skipped) this.#set(held.item, { parent: held.parent, key: held.key }, work);
      held.prior = prior;
      held.skipped = skipped;
    }
  }

  span(rows: Rows, row: number): readonly [number, number] {
    if (!this.tree) return [0, 0];
    const length = this.#moves.length;
    return [
      this.#partition(0, length, (held) => rows.order(held.row, held.index, row, 0) < 0),
      this.#partition(0, length, (held) => rows.order(held.row, held.index, row, NONE) <= 0),
    ];
  }

  unlog(row: number, stamp: number, scope: Scope): void {
    const { rows, work } = scope;
    const [low, high] = this.span(rows, row);
    if (low === high || scope.lenses.length === 0) return;
    this.#stand(scope.lenses.length);
    const [, writer, counter] = rows.key(row, 0);
    const landing: Order = [stamp, writer, counter, 0];
    const into = this.#partition(
      0,
      this.#moves.length,
      (held) => compareOrder(rows.key(held.row, held.index), landing) < 0,
    );
    for (const [place, lens] of scope.lenses.entries()) {
      const stance = this.#stances[place];
      if (stance === undefined) continue;
      stance.lower(rows, this.#moves, this.#current, Math.min(into, low));
      if (!lens.seen.knows(rows, row)) continue;
      const from = stance.position(rows, row, 0);
      stance.rewind(from, work);
      stance.rewrite(from, (above) => above.filter((held) => held.row !== row));
      stance.replay(from, this.#current, work);
    }
  }

  /** {@link Pending} */
  restamp(row: number, [low, high]: readonly [number, number], scope: Scope): void {
    const { rows, work } = scope;
    if (!this.tree) {
      for (const item of this.#touched.get(row) ?? []) {
        this.#newest(rows, item, work);
        this.#refresh(item, scope);
      }
      return;
    }
    if (low === high) return;
    const order = (held: Move): number => rows.order(held.row, held.index, row, 0);
    const before = this.#moves[low - 1];
    const after = this.#moves[high];
    if (
      !((before === undefined || order(before) < 0) && (after === undefined || order(after) > 0))
    ) {
      const into = this.#partition(0, low, (held) => order(held) < 0);
      const past = this.#partition(high, this.#moves.length, (held) => order(held) < 0);
      const earlier = this.#places(into, scope.lenses.length);
      this.#rewind(into, work);
      const block = this.#moves.splice(low, high - low);
      const landing = past > high ? past - (high - low) : into;
      this.#moves.splice(landing, 0, ...block);
      this.#replay(Math.min(into, landing), work);
      this.#changed(earlier, scope);
    }
    this.#relog(row, scope);
  }

  #relog(row: number, scope: Scope): void {
    if (scope.lenses.length === 0) return;
    const { rows, work } = scope;
    const [low, high] = this.span(rows, row);
    if (low === high) return;
    const block = this.#moves.slice(low, high);
    const dirty = block.map((held) => held.item);
    const key = rows.key(row, 0);
    for (const [place, lens] of scope.lenses.entries()) {
      const stance = this.#stances[place];
      if (stance === undefined) continue;
      stance.from(key);
      if (!lens.seen.knows(rows, row)) continue;
      const from = stance.position(rows, row, 0);
      stance.rewind(from, work);
      stance.rewrite(from, (above) => block.map((held) => ({ ...held })).concat(above));
      stance.replay(from, this.#current, work);
      stance.dirty(from, dirty);
    }
    for (const item of dirty) this.#refresh(item, scope);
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

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    return this.#sequences.get(slot(undefined))?.positions.reached(rows, seen, work) === true;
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
