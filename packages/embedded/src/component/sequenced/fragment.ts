import { convexToJson, jsonToConvex, type JSONValue, type Value } from "convex/values";

import { Hex } from "../../lib/digest";
import { hostedError } from "../../lib/error";
import { Id, Writer } from "../../sequence/id";
import { Ops, type Side } from "../../sequence/fold/row";
import type { Placed } from "../../sequence/fold/positions";
import { Seat } from "./seat";
import { Values } from "../../sequence/values";
import type { Seat as SeatLaw } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Origins } from "../../../../../docs/spec/fields/conflicts.yaml";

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

export interface Run {
  first: Id;
  len: number;
  text: string;
  anchor: Id | undefined;
  side: Side;
  readonly writer: string;
  readonly counter: number;
  deleters: Dot[];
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
    left: 0 | 1,
    dotWriter: number,
    counter: number,
    text: string,
    deleters?: readonly (readonly [number, number])[],
    marks?: readonly (readonly [string, number, number, number, number, JSONValue | null])[],
    dead?: 1,
  ])[];
}

/** {@link SeatLaw} */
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
        left,
        dw,
        counter,
        text,
        deleters,
        marks,
        dead,
      ] of stored.r) {
        const owner = writers[w];
        if (owner === undefined) throw broken("a page names a writer it does not list");
        const anchorOwner = aw < 0 ? undefined : writers[aw];
        fragment.#add(fragment.runs.length, {
          first: new Id(owner, clock),
          len,
          text,
          anchor: anchorOwner === undefined ? undefined : new Id(anchorOwner, ac),
          side: left === 1 ? "left" : "right",
          writer: stored.w[dw] ?? "",
          counter,
          deleters: (deleters ?? []).map(([at, by]) => ({
            writer: stored.w[at] ?? "",
            counter: by,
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
      let place = owned.length;
      while (place > 0 && (owned[place - 1]?.first.clock ?? 0) > run.first.clock) place--;
      owned.splice(place, 0, run);
    }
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

  #start(id: Id): number {
    const found = this.#find(id);
    if (found === undefined) throw broken("a position its fragment does not hold");
    const [run, offset] = found;
    const at = this.runs.indexOf(run);
    if (offset === 0) return at;
    this.#cut(at, offset);
    return at + 1;
  }

  #cut(at: number, offset: number): void {
    const run = this.runs[at];
    if (run === undefined) return;
    const tail: Run = {
      ...run,
      first: run.first.add(offset),
      len: run.len - offset,
      text: Scalars.slice(run.text, offset),
      anchor: run.first.add(offset - 1),
      side: "right",
      deleters: [...run.deleters],
      marks: [...run.marks],
    };
    run.text = Scalars.slice(run.text, 0, offset);
    run.len = offset;
    this.#add(at + 1, tail);
  }

  /** {@link SeatLaw} */
  insert(
    [left, right, side]: readonly [Id | undefined, Id | undefined, Side],
    first: Id,
    text: string,
    dot: Dot,
  ): void {
    let from = 0;
    if (left !== undefined) {
      const found = this.#find(left);
      if (found === undefined) throw broken("a left origin its fragment does not hold");
      const after = left.add(1);
      const [run, offset] = found;
      from = this.runs.indexOf(run) + 1;
      if (offset + 1 < run.len) from = this.#start(after);
    }
    const to = right === undefined ? this.runs.length : this.#start(right);
    if (from > to) throw broken("origins out of order in a fragment");
    const between: Placed[] = [];
    for (let at = from; at < to; at++) {
      const run = this.runs[at];
      if (run === undefined) continue;
      for (let offset = 0; offset < run.len; offset++)
        between.push(
          offset === 0
            ? { id: run.first, anchor: run.anchor, side: run.side }
            : { id: run.first.add(offset), anchor: run.first.add(offset - 1), side: "right" },
        );
    }
    let seat = Seat.find(between, Ops.anchor(side, left, right), side, first);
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
    this.#add(at, {
      first,
      len: Scalars.count(text),
      text,
      anchor: Ops.anchor(side, left, right),
      side,
      writer: dot.writer,
      counter: dot.counter,
      deleters: [],
      marks: [],
      page: previous === undefined ? (this.runs[at]?.page ?? -1) : previous.page,
      placed: true,
      dead: false,
    });
  }

  *#range(first: Id, last: Id): Generator<Run> {
    let at = this.#start(first);
    const end = this.#find(last);
    if (end === undefined) throw broken("a range end its fragment does not hold");
    const [ending, offset] = end;
    if (offset + 1 < ending.len) this.#cut(this.runs.indexOf(ending), offset + 1);
    for (; at < this.runs.length; at++) {
      const run = this.runs[at];
      if (run === undefined) return;
      yield run;
      if (run === ending) return;
    }
  }

  delete(first: Id, last: Id, dot: Dot, knows: Known): void {
    for (const run of this.#range(first, last)) {
      if (run.dead || !knows(run.writer, run.counter)) continue;
      if (
        run.deleters.some(({ writer, counter }) => writer === dot.writer && counter === dot.counter)
      )
        continue;
      run.deleters.push(dot);
    }
  }

  mark(first: Id, last: Id, mark: Mark, knows: Known): void {
    for (const run of this.#range(first, last)) {
      if (!Fragment.shown(run, knows)) continue;
      if (run.marks.some((held) => order(held, mark) === 0)) continue;
      run.marks.push(mark);
    }
  }

  static shown(this: void, run: Run, known: Known): boolean {
    return (
      !run.dead &&
      known(run.writer, run.counter) &&
      !run.deleters.some(({ writer, counter }) => known(writer, counter))
    );
  }

  render(known: Known): readonly [text: string, stretches: Stretch[], scalars: number] {
    let text = "";
    let rank = 0;
    const stretches: Stretch[] = [];
    const open = new Map<string, readonly [number, Value]>();
    for (const run of this.runs) {
      if (!Fragment.shown(run, known)) continue;
      const winners = new Map<string, Mark>();
      for (const mark of run.marks) {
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
      text += run.text;
      rank += run.len;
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
      if (!Fragment.shown(run, known)) continue;
      if (left < run.len) return run.first.add(left);
      left -= run.len;
    }
    return undefined;
  }

  /** {@link Origins} */
  origin(left: Id | undefined, known: Known): readonly [Id | undefined, Id | undefined, Side] {
    let from = 0;
    if (left !== undefined) {
      const after = left.add(1);
      const found = this.#find(left);
      if (found === undefined) throw broken("an origin its fragment does not hold");
      const [run, offset] = found;
      from = offset + 1 < run.len ? this.#start(after) : this.runs.indexOf(run) + 1;
    }
    let right: Id | undefined;
    for (let at = from; at < this.runs.length && right === undefined; at++) {
      const run = this.runs[at];
      if (run !== undefined && known(run.writer, run.counter)) right = run.first;
    }
    if (left === undefined) return [undefined, right, right === undefined ? "right" : "left"];
    const child = this.runs
      .slice(from)
      .some(
        (run) => known(run.writer, run.counter) && run.side === "right" && left.equals(run.anchor),
      );
    return [left, right, child ? "left" : "right"];
  }

  static encode(
    this: void,
    runs: readonly Run[],
    keep: Known,
    floor: Known,
  ): { body: string; n: number; vis: number; live: number } {
    const writers = new Map<string, number>();
    const name = (hex: string): number => {
      const held = writers.get(hex);
      if (held !== undefined) return held;
      writers.set(hex, writers.size);
      return writers.size - 1;
    };
    let [n, vis, live] = [0, 0, 0];
    const stored: Stored["r"][number][] = [];
    for (const run of runs) {
      if (!keep(run.writer, run.counter)) continue;
      const deleters = run.deleters.filter(({ writer, counter }) => keep(writer, counter));
      const marks = run.marks.filter(({ writer, counter }) => keep(writer, counter));
      const dead = run.dead || deleters.some(({ writer, counter }) => floor(writer, counter));
      n += run.len;
      if (!dead) live += run.len;
      if (!dead && deleters.length === 0) vis += run.len;
      const last = stored.at(-1);
      const w = name(run.first.writer.hex);
      const dw = name(run.writer);
      const a = run.anchor === undefined ? -1 : name(run.anchor.writer.hex);
      const plain = deleters.length === 0 && marks.length === 0;
      const follows =
        last !== undefined &&
        last[0] === w &&
        last[6] === dw &&
        last[7] === run.counter &&
        last[1] + last[2] === run.first.clock &&
        run.side === "right" &&
        a === w &&
        run.anchor?.clock === run.first.clock - 1;
      if (dead) {
        if (follows && last[11] === 1) {
          stored[stored.length - 1] = [
            last[0],
            last[1],
            last[2] + run.len,
            last[3],
            last[4],
            last[5],
            last[6],
            last[7],
            "",
            [],
            [],
            1,
          ];
          continue;
        }
        stored.push([
          w,
          run.first.clock,
          run.len,
          a,
          run.anchor?.clock ?? 0,
          run.side === "left" ? 1 : 0,
          dw,
          run.counter,
          "",
          [],
          [],
          1,
        ]);
        continue;
      }
      if (follows && plain && last[9] === undefined && last[10] === undefined) {
        stored[stored.length - 1] = [
          last[0],
          last[1],
          last[2] + run.len,
          last[3],
          last[4],
          last[5],
          last[6],
          last[7],
          last[8] + run.text,
        ];
        continue;
      }
      const held = [
        w,
        run.first.clock,
        run.len,
        a,
        run.anchor?.clock ?? 0,
        run.side === "left" ? 1 : 0,
        dw,
        run.counter,
        run.text,
      ] as const;
      const named = deleters.map(({ writer, counter }) => [name(writer), counter] as const);
      if (plain) stored.push(held);
      else if (marks.length === 0) stored.push([...held, named]);
      else
        stored.push([
          ...held,
          named,
          marks.map(
            ({ key, stamp, writer, counter, index, value }) =>
              [
                key,
                stamp,
                name(writer),
                counter,
                index,
                value === undefined ? null : convexToJson(value),
              ] as const,
          ),
        ]);
    }
    return { body: JSON.stringify({ w: [...writers.keys()], r: stored }), n, vis, live };
  }
}
