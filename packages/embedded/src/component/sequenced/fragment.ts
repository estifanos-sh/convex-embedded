import { convexToJson, jsonToConvex, type JSONValue, type Value } from "convex/values";

import { Hex } from "../../lib/digest";
import { hostedError } from "../../lib/error";
import { Id, Writer } from "../../sequence/id";
import { Ops, type Side } from "../../sequence/fold/row";
import type { Placed } from "../../sequence/fold/positions";
import { Seat } from "./seat";
import type { View } from "./view";
import { Values } from "../../sequence/values";
import type { Seat as SeatLaw } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Origins } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Asked, Edges, Runs } from "../../../../../docs/spec/fields/log.yaml";

const broken = (what: string) => hostedError("EMBEDDED_INVARIANT", what);

export interface Dot {
  readonly writer: string;
  readonly counter: number;
}

export type Known = (writer: string, counter: number) => boolean;

export interface Mark {
  readonly key: string;
  readonly stamp: number;
  readonly writer: string;
  readonly counter: number;
  readonly index: number;
  readonly value: Value | undefined;
}

export interface Deleter {
  readonly writer: string;
  readonly counter: number;
  readonly rise: number;
}

export interface Run {
  first: Id;
  len: number;
  text: string;
  anchor: Id | undefined;
  side: Side;
  down: boolean;
  readonly writer: string;
  counter: number;
  rise: number;
  deleters: Deleter[];
  marks: Mark[];
  page: number;
  placed: boolean;
  dead: boolean;
}

export type Stretch = readonly [from: number, to: number, key: string, value: Value];

const order = (a: Mark, b: Mark): number => {
  if (a.stamp !== b.stamp) return a.stamp - b.stamp;
  if (a.writer !== b.writer) return a.writer < b.writer ? -1 : 1;
  if (a.counter !== b.counter) return a.counter - b.counter;
  return a.index - b.index;
};

export class Scalars {
  static count(this: void, text: string): number {
    let count = text.length;
    for (let at = 0; at < text.length; at++) {
      const unit = text.charCodeAt(at);
      if (unit >= 0xdc00 && unit <= 0xdfff) {
        const lead = text.charCodeAt(at - 1);
        if (lead >= 0xd800 && lead <= 0xdbff) count--;
      }
    }
    return count;
  }

  static unit(this: void, text: string, rank: number): number {
    let at = 0;
    for (let left = rank; left > 0 && at < text.length; left--) {
      const unit = text.charCodeAt(at);
      at += unit >= 0xd800 && unit <= 0xdbff && at + 1 < text.length ? 2 : 1;
    }
    return at;
  }

  static slice(this: void, text: string, from: number, to?: number): string {
    const start = Scalars.unit(text, from);
    if (to === undefined) return text.slice(start);
    return text.slice(start, start + Scalars.unit(text.slice(start), to - from));
  }
}

interface Stored {
  readonly w: readonly string[];
  readonly r: readonly (readonly [
    writer: number,
    clock: number,
    len: number,
    anchorWriter: number,
    anchorClock: number,
    shape: number,
    dotWriter: number,
    counter: number,
    text: string,
    deleters?: readonly (readonly [number, number, number?])[],
    marks?: readonly (readonly [string, number, number, number, number, JSONValue | null])[],
    dead?: 0 | 1,
    rise?: number,
  ])[];
}

const LEFT = 1;
const DOWN = 2;

const prefix = (len: number, holds: (at: number) => boolean): number => {
  let [low, high] = [0, len];
  while (low < high) {
    const middle = (low + high) >>> 1;
    if (holds(middle)) low = middle + 1;
    else high = middle;
  }
  return low;
};

/** {@link Runs} */
const known = (
  writer: string,
  counter: number,
  rise: number,
  len: number,
  knows: Known,
): readonly [number, number] =>
  rise >= 0
    ? [0, prefix(len, (at) => knows(writer, counter + rise * at))]
    : [prefix(len, (at) => !knows(writer, counter + rise * at)), len];

const step = (
  [low, lowRise, lowLen]: readonly [number, number, number],
  [high, highRise, highLen]: readonly [number, number, number],
): number | undefined => {
  if (lowLen > 1 && highLen > 1 && lowRise !== highRise) return undefined;
  const rise = lowLen > 1 ? lowRise : highLen > 1 ? highRise : high - low;
  return high === low + rise * lowLen ? rise : undefined;
};

/** {@link SeatLaw}, {@link Runs} */
export class Fragment {
  readonly runs: Run[] = [];
  readonly #owned = new Map<string, Run[]>();

  static load(this: void, bodies: readonly string[]): Fragment {
    const fragment = new Fragment();
    for (const [page, body] of bodies.entries()) {
      const stored = JSON.parse(body) as Stored;
      const writers = stored.w.map((hex) => {
        const bytes = Hex.decode(hex);
        if (bytes === undefined) throw broken("a page names a writer that is not hex");
        return new Writer(bytes);
      });
      for (const [
        w,
        clock,
        len,
        aw,
        ac,
        shape,
        dw,
        counter,
        text,
        deleters,
        marks,
        dead,
        rise,
      ] of stored.r) {
        const owner = writers[w];
        if (owner === undefined) throw broken("a page names a writer it does not list");
        const anchorOwner = aw < 0 ? undefined : writers[aw];
        fragment.#add(fragment.runs.length, {
          first: new Id(owner, clock),
          len,
          text,
          anchor: anchorOwner === undefined ? undefined : new Id(anchorOwner, ac),
          side: (shape & LEFT) === LEFT ? "left" : "right",
          down: (shape & DOWN) === DOWN,
          writer: stored.w[dw] ?? "",
          counter,
          rise: rise ?? 0,
          deleters: (deleters ?? []).map(([at, by, moves]) => ({
            writer: stored.w[at] ?? "",
            counter: by,
            rise: moves ?? 0,
          })),
          marks: (marks ?? []).map(([key, stamp, at, by, index, value]) => ({
            key,
            stamp,
            writer: stored.w[at] ?? "",
            counter: by,
            index,
            value: value === null ? undefined : jsonToConvex(value),
          })),
          page,
          placed: false,
          dead: dead === 1,
        });
      }
    }
    return fragment;
  }

  #add(at: number, run: Run): void {
    this.runs.splice(at, 0, run);
    const hex = run.first.writer.hex;
    const owned = this.#owned.get(hex);
    if (owned === undefined) this.#owned.set(hex, [run]);
    else {
      let [low, high] = [0, owned.length];
      while (low < high) {
        const middle = (low + high) >>> 1;
        if ((owned[middle]?.first.clock ?? 0) > run.first.clock) high = middle;
        else low = middle + 1;
      }
      owned.splice(low, 0, run);
    }
  }

  /** `next`'s runs, the pages after this fragment's last, appended to it as pages from `page` on. */
  join(next: Fragment, page: number): void {
    this.#graft(this.runs.length, next, page);
  }

  /** `page`'s runs, a page read after its neighbours, set in straight after `after` as page `at`. */
  splice(after: Id | undefined, page: Fragment, at: number): void {
    const place =
      after === undefined ? 0 : this.#after(after, "a page's neighbour its fragment lacks");
    this.#graft(place, page, at);
  }

  #graft(at: number, from: Fragment, page: number): void {
    for (const run of from.runs) run.page += page;
    this.runs.splice(at, 0, ...from.runs);
    for (const [hex, added] of from.#owned) {
      const owned = this.#owned.get(hex) ?? [];
      const merged: Run[] = [];
      let [left, right] = [0, 0];
      while (left < owned.length || right < added.length) {
        const [a, b] = [owned[left], added[right]];
        if (b === undefined || (a !== undefined && a.first.clock <= b.first.clock)) {
          if (a !== undefined) merged.push(a);
          left++;
        } else {
          merged.push(b);
          right++;
        }
      }
      this.#owned.set(hex, merged);
    }
  }

  /** The page of the run holding `id`, a run placed since reading as the page before it. */
  page(id: Id): number {
    const found = this.#find(id);
    if (found === undefined) throw broken("an id its fragment does not hold");
    if (found[0].page >= 0) return found[0].page;
    for (let at = this.runs.indexOf(found[0]); at >= 0; at--) {
      const page = this.runs[at]?.page ?? -1;
      if (page >= 0) return page;
    }
    return 0;
  }

  /** The scalars `knows` shows from `first` through `last`. */
  shown(first: Id, last: Id, knows: Known): number {
    let scalars = 0;
    for (const run of this.#within(first, last)) {
      const [lo, hi] = Fragment.#shown(run, knows);
      scalars += hi - lo;
    }
    return scalars;
  }

  #drop(run: Run): void {
    this.runs.splice(this.runs.indexOf(run), 1);
    const owned = this.#owned.get(run.first.writer.hex);
    owned?.splice(owned.indexOf(run), 1);
  }

  #find(id: Id): readonly [Run, number] | undefined {
    const owned = this.#owned.get(id.writer.hex);
    if (owned === undefined) return undefined;
    let [low, high] = [0, owned.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const run = owned[middle];
      if (run === undefined) break;
      if (run.first.clock + run.len <= id.clock) low = middle + 1;
      else high = middle;
    }
    const run = owned[low];
    return run !== undefined && run.first.clock <= id.clock
      ? [run, id.clock - run.first.clock]
      : undefined;
  }

  holds(id: Id): boolean {
    return this.#find(id) !== undefined;
  }

  static #flip(this: void, run: Run, offset: number): number {
    return run.down ? run.len - 1 - offset : offset;
  }

  static #slice(this: void, run: Run, lo: number, hi: number): Run {
    const len = hi - lo;
    const [from, to] = run.down ? [run.len - hi, run.len - lo] : [lo, hi];
    return {
      ...run,
      first: run.first.add(lo),
      len,
      text: run.dead ? "" : Scalars.slice(run.text, from, to),
      anchor: lo === 0 ? run.anchor : run.first.add(lo - 1),
      side: lo === 0 ? run.side : run.down ? "left" : "right",
      down: len > 1 && run.down,
      counter: run.counter + run.rise * lo,
      rise: len > 1 ? run.rise : 0,
      deleters: run.deleters.map(({ writer, counter, rise }) => ({
        writer,
        counter: counter + rise * lo,
        rise: len > 1 ? rise : 0,
      })),
      marks: [...run.marks],
    };
  }

  static part(this: void, run: Run, from: number, to: number): Run {
    return run.down
      ? Fragment.#slice(run, run.len - to, run.len - from)
      : Fragment.#slice(run, from, to);
  }

  /** {@link Runs}: the part of `run` whose inserting dots `knows` lacks. */
  static past(this: void, run: Run, knows: Known): Run | undefined {
    const [lo, hi] = known(run.writer, run.counter, run.rise, run.len, knows);
    const [from, to] = run.rise >= 0 ? [hi, run.len] : [0, lo];
    if (from === to) return undefined;
    return from === 0 && to === run.len ? run : Fragment.#slice(run, from, to);
  }

  /** {@link Runs} */
  static cut(this: void, run: Run, views: readonly Known[]): Run[] {
    const cuts = new Set([0, run.len]);
    for (const { writer, counter, rise } of [run, ...run.deleters])
      for (const view of views)
        for (const at of known(writer, counter, rise, run.len, view)) cuts.add(at);
    const points = [...cuts].sort((a, b) => a - b);
    if (points.length === 2) return [run];
    return points.slice(1).map((hi, at) => Fragment.#slice(run, points[at] ?? 0, hi));
  }

  /** {@link Runs} */
  static kept(this: void, run: Run, keep: Known): Run | undefined {
    const [lo, hi] = known(run.writer, run.counter, run.rise, run.len, keep);
    if (lo === hi) return undefined;
    return lo === 0 && hi === run.len ? run : Fragment.#slice(run, lo, hi);
  }

  #split(run: Run, at: number): Run {
    const down = run.down;
    const high = Fragment.#slice(run, at, run.len);
    Object.assign(run, Fragment.#slice(run, 0, at));
    const index = this.runs.indexOf(run);
    this.#add(down ? index : index + 1, high);
    return high;
  }

  #cut(at: number, offset: number): void {
    const run = this.runs[at];
    if (run !== undefined) this.#split(run, run.down ? run.len - offset : offset);
  }

  #isolate(run: Run, lo: number, hi: number): Run {
    if (hi < run.len) this.#split(run, hi);
    return lo === 0 ? run : this.#split(run, lo);
  }

  #start(id: Id): number {
    const found = this.#find(id);
    if (found === undefined) throw broken("a position its fragment does not hold");
    const [run, offset] = found;
    const at = this.runs.indexOf(run);
    const place = Fragment.#flip(run, offset);
    if (place === 0) return at;
    this.#cut(at, place);
    return at + 1;
  }

  #after(id: Id, what: string): number {
    const found = this.#find(id);
    if (found === undefined) throw broken(what);
    const [run, offset] = found;
    const at = this.runs.indexOf(run);
    const place = Fragment.#flip(run, offset);
    if (place + 1 < run.len) this.#cut(at, place + 1);
    return at + 1;
  }

  static #joined(this: void, a: Run, b: Run, held: boolean): Run | undefined {
    if (a.writer !== b.writer || a.first.writer.hex !== b.first.writer.hex) return undefined;
    if (a.dead !== b.dead || a.marks.length > 0 || b.marks.length > 0) return undefined;
    if (held && (a.page !== b.page || a.placed !== b.placed)) return undefined;
    const up = a.first.clock + a.len === b.first.clock;
    if (!up && b.first.clock + b.len !== a.first.clock) return undefined;
    const [low, high] = up ? [a, b] : [b, a];
    if ((low.len > 1 && low.down === up) || (high.len > 1 && high.down === up)) return undefined;
    if (high.side !== (up ? "right" : "left")) return undefined;
    if (!low.first.add(low.len - 1).equals(high.anchor)) return undefined;
    const rise = step([low.counter, low.rise, low.len], [high.counter, high.rise, high.len]);
    if (rise === undefined || low.deleters.length !== high.deleters.length) return undefined;
    const deleters: Deleter[] = [];
    for (const [at, held] of low.deleters.entries()) {
      const next = high.deleters[at];
      if (next?.writer !== held.writer) return undefined;
      const moves = step([held.counter, held.rise, low.len], [next.counter, next.rise, high.len]);
      if (moves === undefined) return undefined;
      deleters.push({ writer: held.writer, counter: held.counter, rise: moves });
    }
    return { ...low, len: low.len + high.len, text: a.text + b.text, down: !up, rise, deleters };
  }

  /** {@link Runs}: `a` and `b`, the run after it in the text, as one run. */
  static joined(this: void, a: Run, b: Run): Run | undefined {
    return Fragment.#joined(a, b, false);
  }

  #join(at: number): void {
    const [a, b] = [this.runs[at], this.runs[at + 1]];
    if (a === undefined || b === undefined) return;
    const joined = Fragment.#joined(a, b, true);
    if (joined === undefined) return;
    const [low, high] = a.first.clock < b.first.clock ? [a, b] : [b, a];
    this.#drop(high);
    Object.assign(low, joined);
  }

  #settle(run: Run): void {
    const at = this.runs.indexOf(run);
    if (at < 0) return;
    this.#join(at);
    this.#join(at - 1);
  }

  /** {@link SeatLaw} */
  insert(
    [left, right, side]: readonly [Id | undefined, Id | undefined, Side],
    first: Id,
    text: string,
    dot: Dot,
  ): void {
    this.seat(
      {
        first,
        len: Scalars.count(text),
        text,
        anchor: Ops.anchor(side, left, right),
        side,
        down: false,
        writer: dot.writer,
        counter: dot.counter,
        rise: 0,
        deleters: [],
        marks: [],
        page: -1,
        placed: true,
        dead: false,
      },
      left,
      right,
    );
  }

  /** {@link SeatLaw} */
  seat(placed: Run, left: Id | undefined, right: Id | undefined): void {
    const { first, anchor, side } = placed;
    const from =
      left === undefined ? 0 : this.#after(left, "a left origin its fragment does not hold");
    const to = right === undefined ? this.runs.length : this.#start(right);
    if (from > to) throw broken("origins out of order in a fragment");
    const between: Placed[] = [];
    for (let at = from; at < to; at++) {
      const run = this.runs[at];
      if (run === undefined) continue;
      for (let place = 0; place < run.len; place++) {
        const offset = Fragment.#flip(run, place);
        between.push(
          offset === 0
            ? { id: run.first, anchor: run.anchor, side: run.side }
            : {
                id: run.first.add(offset),
                anchor: run.first.add(offset - 1),
                side: run.down ? "left" : "right",
              },
        );
      }
    }
    let seat = Seat.find(between, anchor, side, first);
    let at = from;
    while (seat > 0) {
      const run = this.runs[at];
      if (run === undefined) break;
      if (seat >= run.len) {
        seat -= run.len;
        at++;
      } else {
        this.#cut(at, seat);
        at++;
        seat = 0;
      }
    }
    const previous = this.runs[at - 1];
    const run: Run = {
      ...placed,
      deleters: [...placed.deleters],
      marks: [...placed.marks],
      page: previous === undefined ? (this.runs[at]?.page ?? -1) : previous.page,
      placed: true,
    };
    this.#add(at, run);
    this.#settle(run);
  }

  #within(first: Id, last: Id): Run[] {
    const start = this.#start(first);
    return this.runs.slice(start, this.#after(last, "a range end its fragment does not hold"));
  }

  delete(first: Id, last: Id, dot: Dot, knows: Known): void {
    const touched: Run[] = [];
    for (const run of this.#within(first, last)) {
      if (run.dead) continue;
      if (
        run.deleters.some(
          ({ writer, counter, rise }) =>
            writer === dot.writer && counter === dot.counter && rise === 0,
        )
      )
        continue;
      const [lo, hi] = known(run.writer, run.counter, run.rise, run.len, knows);
      if (lo === hi) continue;
      const held = this.#isolate(run, lo, hi);
      held.deleters.push({ writer: dot.writer, counter: dot.counter, rise: 0 });
      touched.push(held);
    }
    for (const run of touched) this.#settle(run);
  }

  mark(first: Id, last: Id, mark: Mark, knows: Known): void {
    for (const run of this.#within(first, last)) {
      if (run.marks.some((held) => order(held, mark) === 0)) continue;
      const [lo, hi] = Fragment.#shown(run, knows);
      if (lo === hi) continue;
      this.#isolate(run, lo, hi).marks.push(mark);
    }
  }

  /** {@link Asked} */
  static shows(this: void, run: Run, knows: Known): boolean {
    const [lo, hi] = Fragment.#seen(run, knows);
    return hi > lo;
  }

  static #shown(this: void, run: Run, knows: Known): readonly [number, number] {
    return run.dead ? [0, 0] : Fragment.#seen(run, knows);
  }

  /** {@link Runs} */
  static #seen(this: void, run: Run, knows: Known): readonly [number, number] {
    let [lo, hi] = known(run.writer, run.counter, run.rise, run.len, knows);
    for (const { writer, counter, rise } of run.deleters) {
      const [from, to] = known(writer, counter, rise, run.len, knows);
      if (rise >= 0) lo = Math.max(lo, to);
      else hi = Math.min(hi, from);
    }
    return hi > lo ? [lo, hi] : [0, 0];
  }

  /** {@link Edges} */
  static width(this: void, run: Run, knows: Known): number {
    const [lo, hi] = Fragment.#shown(run, knows);
    return hi - lo;
  }

  /** {@link Edges}: the UTF-16 units of what {@link width} counts. */
  static units(this: void, run: Run, knows: Known): number {
    const [lo, hi] = Fragment.#shown(run, knows);
    if (hi - lo === run.len) return run.text.length;
    if (run.text.length === run.len) return hi - lo;
    return (
      run.down
        ? Scalars.slice(run.text, run.len - hi, run.len - lo)
        : Scalars.slice(run.text, lo, hi)
    ).length;
  }

  /** {@link Edges} */
  static moved(this: void, run: Run, before: Known, after: Known, marked: boolean): boolean {
    const [lo, hi] = Fragment.#shown(run, before);
    const [from, to] = Fragment.#shown(run, after);
    return !(lo === from && hi === to && (lo === hi || !marked));
  }

  static order(this: void, a: Mark, b: Mark): number {
    return order(a, b);
  }

  render(
    known: Known,
    from = 0,
    to = this.runs.length,
    marks: (at: number) => Iterable<Mark> = (at) => this.runs[at]?.marks ?? [],
  ): readonly [text: string, stretches: Stretch[], scalars: number] {
    let text = "";
    let rank = 0;
    const stretches: Stretch[] = [];
    const open = new Map<string, readonly [number, Value]>();
    for (let at = from; at < Math.min(to, this.runs.length); at++) {
      const run = this.runs[at];
      if (run === undefined) continue;
      const [lo, hi] = Fragment.#shown(run, known);
      if (lo === hi) continue;
      const winners = new Map<string, Mark>();
      for (const mark of marks(at)) {
        if (!known(mark.writer, mark.counter)) continue;
        const held = winners.get(mark.key);
        if (held === undefined || order(held, mark) < 0) winners.set(mark.key, mark);
      }
      for (const [key, [from, value]] of open) {
        const next = winners.get(key)?.value;
        if (next === undefined || !Values.equal(next, value)) {
          open.delete(key);
          stretches.push([from, rank, key, value]);
        }
      }
      for (const [key, { value }] of winners)
        if (value !== undefined && !open.has(key)) open.set(key, [rank, value]);
      text +=
        hi - lo === run.len
          ? run.text
          : run.down
            ? Scalars.slice(run.text, run.len - hi, run.len - lo)
            : Scalars.slice(run.text, lo, hi);
      rank += hi - lo;
    }
    for (const [key, [from, value]] of open) stretches.push([from, rank, key, value]);
    stretches.sort((a, b) =>
      a[0] !== b[0] ? a[0] - b[0] : a[2] < b[2] ? -1 : a[2] > b[2] ? 1 : 0,
    );
    return [text, stretches, rank];
  }

  at(rank: number, known: Known): Id | undefined {
    let left = rank;
    for (const run of this.runs) {
      const [lo, hi] = Fragment.#shown(run, known);
      if (left < hi - lo) return run.first.add(run.down ? hi - 1 - left : lo + left);
      left -= hi - lo;
    }
    return undefined;
  }

  /** {@link Origins} */
  next(left: Id | undefined, knows: Known): Id | undefined {
    const from = left === undefined ? 0 : this.#after(left, "an origin its fragment does not hold");
    for (let at = from; at < this.runs.length; at++) {
      const run = this.runs[at];
      if (run === undefined) continue;
      const [lo, hi] = known(run.writer, run.counter, run.rise, run.len, knows);
      if (lo < hi) return run.first.add(run.down ? hi - 1 : lo);
    }
    return undefined;
  }

  /** {@link SeatLaw} */
  under(id: Id): readonly [Id | undefined, Side] | undefined {
    const found = this.#find(id);
    if (found === undefined) return undefined;
    const [run, offset] = found;
    return offset === 0
      ? [run.anchor, run.side]
      : [run.first.add(offset - 1), run.down ? "left" : "right"];
  }

  count(knows: Known): number {
    let scalars = 0;
    for (const run of this.runs) {
      const [lo, hi] = Fragment.#shown(run, knows);
      scalars += hi - lo;
    }
    return scalars;
  }

  /** {@link Runs} */
  static #stored(this: void, run: Run, keep: Known, floor: Known): Run[] {
    const cuts = new Set([0, run.len]);
    for (const [writer, counter, rise, views] of [
      [run.writer, run.counter, run.rise, [keep]] as const,
      ...run.deleters.map(
        ({ writer, counter, rise }) => [writer, counter, rise, [keep, floor]] as const,
      ),
    ])
      for (const view of views)
        for (const at of known(writer, counter, rise, run.len, view)) cuts.add(at);
    const points = [...cuts].sort((a, b) => a - b);
    const parts: Run[] = [];
    for (const [at, hi] of points.entries()) {
      const lo = points[at - 1];
      if (lo === undefined) continue;
      const part = points.length === 2 ? run : Fragment.#slice(run, lo, hi);
      if (!keep(part.writer, part.counter)) continue;
      const deleters = part.deleters.filter(({ writer, counter }) => keep(writer, counter));
      const buried = !part.dead && deleters.some(({ writer, counter }) => floor(writer, counter));
      const dead = part.dead || buried;
      parts.push({
        ...part,
        text: dead ? "" : part.text,
        deleters: buried ? [] : deleters,
        marks: dead ? [] : part.marks.filter(({ writer, counter }) => keep(writer, counter)),
        dead,
      });
    }
    return run.down ? parts.reverse() : parts;
  }

  static encode(
    this: void,
    runs: readonly Run[],
    keep: Known,
    floor: Known,
    deleted?: View,
  ): { body: string; n: number; vis: number; u: number; live: number } {
    const writers = new Map<string, number>();
    const name = (hex: string): number => {
      const held = writers.get(hex);
      if (held !== undefined) return held;
      writers.set(hex, writers.size);
      return writers.size - 1;
    };
    const parts: Run[] = [];
    for (const run of runs)
      for (const part of Fragment.#stored(run, keep, floor)) {
        const last = parts.at(-1);
        const joined = last === undefined ? undefined : Fragment.#joined(last, part, false);
        if (joined === undefined) parts.push(part);
        else parts[parts.length - 1] = joined;
      }
    let [n, vis, u, live] = [0, 0, 0, 0];
    const stored: Stored["r"][number][] = [];
    for (const run of parts) {
      n += run.len;
      if (!run.dead) live += run.len;
      if (!run.dead && run.deleters.length === 0) {
        vis += run.len;
        u += run.text.length;
      }
      if (!run.dead && deleted !== undefined)
        for (const { writer, counter, rise } of run.deleters)
          deleted.raise(writer, rise > 0 ? counter + rise * (run.len - 1) : counter);
      const held = [
        name(run.first.writer.hex),
        run.first.clock,
        run.len,
        run.anchor === undefined ? -1 : name(run.anchor.writer.hex),
        run.anchor?.clock ?? 0,
        (run.side === "left" ? LEFT : 0) | (run.down ? DOWN : 0),
        name(run.writer),
        run.counter,
        run.text,
      ] as const;
      const named = run.deleters.map(({ writer, counter, rise }) =>
        rise === 0 ? ([name(writer), counter] as const) : ([name(writer), counter, rise] as const),
      );
      const marks = run.marks.map(
        ({ key, stamp, writer, counter, index, value }) =>
          [
            key,
            stamp,
            name(writer),
            counter,
            index,
            value === undefined ? null : convexToJson(value),
          ] as const,
      );
      if (run.rise !== 0) stored.push([...held, named, marks, run.dead ? 1 : 0, run.rise]);
      else if (run.dead) stored.push([...held, named, marks, 1]);
      else if (marks.length > 0) stored.push([...held, named, marks]);
      else if (named.length > 0) stored.push([...held, named]);
      else stored.push(held);
    }
    return { body: JSON.stringify({ w: [...writers.keys()], r: stored }), n, vis, u, live };
  }
}
