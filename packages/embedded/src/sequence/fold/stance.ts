import type { Id } from "../id";
import { compareOrder, type Order, type Rows } from "./rows";
import { Shifts } from "./shifts";
import type { Work } from "./work";

export interface Place {
  readonly parent: Id | undefined;
  readonly key: Id;
}

export type Overlay = Map<string, Place | undefined>;

export interface Move {
  readonly row: number;
  readonly index: number;
  readonly item: Id;
  readonly key: Id;
  readonly parent: Id | undefined;
  prior: Place | undefined;
  skipped: boolean;
}

export const look = (
  overlay: Overlay,
  current: ReadonlyMap<string, Place>,
  item: string,
): Place | undefined => (overlay.has(item) ? overlay.get(item) : current.get(item));

const earlier = (moves: readonly Move[], before: (move: Move) => boolean): number => {
  let [low, high] = [0, moves.length];
  while (low < high) {
    const middle = (low + high) >>> 1;
    const move = moves[middle];
    if (move !== undefined && before(move)) low = middle + 1;
    else high = middle;
  }
  return low;
};

export class Stance {
  readonly places: Overlay = new Map();
  readonly shifts = new Map<string, Shifts>();
  log: Move[] = [];
  #start: Order | undefined;

  static cycles(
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

  shifted(parent: string): Shifts {
    let held = this.shifts.get(parent);
    if (held === undefined) {
      held = new Shifts();
      this.shifts.set(parent, held);
    }
    return held;
  }

  lower(rows: Rows, moves: readonly Move[], current: ReadonlyMap<string, Place>, at: number): void {
    const start = this.#start;
    const end =
      start === undefined
        ? moves.length
        : earlier(moves, (held) => compareOrder(rows.key(held.row, held.index), start) < 0);
    if (at >= end) return;
    const taken = moves.slice(at, end).map((held) => ({ ...held }));
    for (const held of taken) this.hold(held, current);
    this.log = taken.concat(this.log);
    const first = taken[0];
    if (first !== undefined) this.#start = rows.key(first.row, first.index);
  }

  hold(held: Move, current: ReadonlyMap<string, Place>): void {
    if (!this.places.has(held.item.key)) this.places.set(held.item.key, current.get(held.item.key));
  }

  from(key: Order): void {
    if (this.#start === undefined || compareOrder(key, this.#start) < 0) this.#start = key;
  }

  rewind(at: number, work: Work): void {
    for (let index = this.log.length - 1; index >= at; index--) {
      work.undone += 1;
      const held = this.log[index];
      if (held !== undefined && !held.skipped) this.places.set(held.item.key, held.prior);
    }
  }

  replay(at: number, current: ReadonlyMap<string, Place>, work: Work): void {
    for (let index = at; index < this.log.length; index++) {
      work.replayed += 1;
      const held = this.log[index];
      if (held === undefined) continue;
      const prior = look(this.places, current, held.item.key);
      const skipped = Stance.cycles(this.places, current, held.item, held.parent, work);
      this.places.set(held.item.key, skipped ? prior : { parent: held.parent, key: held.key });
      held.prior = prior;
      held.skipped = skipped;
    }
  }

  position(rows: Rows, row: number, index: number): number {
    return earlier(this.log, (held) => rows.order(held.row, held.index, row, index) < 0);
  }

  rewrite(from: number, kept: (above: Move[]) => Move[]): void {
    this.log = this.log.slice(0, from).concat(kept(this.log.slice(from)));
  }

  dirty(from: number, into: Id[]): void {
    for (let at = from; at < this.log.length; at++) {
      const held = this.log[at];
      if (held !== undefined) into.push(held.item);
    }
  }
}
