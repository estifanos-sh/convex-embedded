/**
 * The causal graph: every event's parents, stored as runs of events each standing on the one
 * before it. Its diff and conflict walks are those of Eg-walker's reference implementation
 * (`josephg/eg-walker-reference`, `src/causal-graph.ts`, BSD-2-Clause). `crates/walker/src/graph.rs`
 * is the same graph.
 */
import { Heap } from "./heap";

/** Which frontier's history an event is in, during a walk back from two. */
export const Side = { A: 0, B: 1, Shared: 2 } as const;
export type Side = (typeof Side)[keyof typeof Side];

/** Events `start..end`, each standing on the one before it; the first on `parents`. */
interface Entry {
  readonly start: number;
  end: number;
  readonly parents: readonly number[];
}

/** A frontier being walked back, highest version first. */
interface Point {
  readonly versions: number[];
  side: Side;
}

function comparePoints(a: Point, b: Point): number {
  for (let at = 0; at < a.versions.length; at++) {
    const theirs = b.versions[at];
    if (theirs === undefined) return 1;
    const difference = (a.versions[at] as number) - theirs;
    if (difference !== 0) return difference;
  }
  if (a.versions.length < b.versions.length) return -1;
  return a.side - b.side;
}

const descending = (versions: readonly number[]): number[] => [...versions].sort((a, b) => b - a);

/** Push `start..end` onto a list of ranges built from the highest down. */
function pushReversed(list: [number, number][], start: number, end: number): void {
  const last = list.at(-1);
  if (last !== undefined && last[0] === end) last[0] = start;
  else list.push([start, end]);
}

const sameVersions = (a: readonly number[], b: readonly number[]): boolean =>
  a.length === b.length && a.every((version, at) => version === b[at]);

export class Graph {
  readonly #entries: Entry[] = [];
  #heads: number[] = [];

  /** The next event's version. */
  get next(): number {
    return this.#entries.at(-1)?.end ?? 0;
  }

  get heads(): readonly number[] {
    return this.#heads;
  }

  /** Every entry's events and the parents its first stands on, in log order. */
  get entries(): readonly Entry[] {
    return this.#entries;
  }

  /** Add `len` events, the first standing on `parents`; answers the first's version. */
  add(len: number, parents: readonly number[]): number {
    const start = this.next;
    const end = start + len;
    const last = this.#entries.at(-1);
    if (
      last !== undefined &&
      parents.length === 1 &&
      parents[0] === start - 1 &&
      last.end === start
    )
      last.end = end;
    else this.#entries.push({ start, end, parents: [...parents] });
    this.#heads = this.#heads.filter((head) => !parents.includes(head));
    this.#heads.push(end - 1);
    this.#heads.sort((a, b) => a - b);
    return start;
  }

  #entry(version: number): Entry {
    const entries = this.#entries;
    let low = 0;
    let high = entries.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((entries[middle] as Entry).end <= version) low = middle + 1;
      else high = middle;
    }
    return entries[Math.min(low, entries.length - 1)] as Entry;
  }

  /** The pieces of `start..end` that each stand on one set of parents, in order. */
  pieces(
    start: number,
    end: number,
    visit: (from: number, to: number, parents: readonly number[]) => void,
  ): void {
    let at = start;
    while (at < end) {
      const entry = this.#entry(at);
      const stop = Math.min(entry.end, end);
      visit(at, stop, at === entry.start ? entry.parents : [at - 1]);
      at = stop;
    }
  }

  /** The events only `a` holds and only `b` holds, as ascending ranges. */
  diff(
    a: readonly number[],
    b: readonly number[],
  ): { readonly onlyA: [number, number][]; readonly onlyB: [number, number][] } {
    if (sameVersions(a, b)) return { onlyA: [], onlyB: [] };
    const sides = new Map<number, Side>();
    const queue = new Heap<number>((x, y) => x - y);
    let shared = 0;
    const enqueue = (version: number, side: Side): void => {
      const held = sides.get(version);
      if (held === undefined) {
        queue.push(version);
        sides.set(version, side);
        if (side === Side.Shared) shared++;
      } else if (held !== side && held !== Side.Shared) {
        sides.set(version, Side.Shared);
        shared++;
      }
    };
    for (const version of a) enqueue(version, Side.A);
    for (const version of b) enqueue(version, Side.B);
    const onlyA: [number, number][] = [];
    const onlyB: [number, number][] = [];
    const mark = (start: number, last: number, side: Side): void => {
      if (side === Side.A) pushReversed(onlyA, start, last + 1);
      else if (side === Side.B) pushReversed(onlyB, start, last + 1);
    };
    while (queue.size > shared) {
      let version = queue.pop();
      if (version === undefined) break;
      let side = sides.get(version);
      if (side === undefined) break;
      sides.delete(version);
      if (side === Side.Shared) shared--;
      const entry = this.#entry(version);
      for (;;) {
        const next = queue.peek();
        if (next === undefined || next < entry.start) break;
        queue.pop();
        const theirs = sides.get(next);
        if (theirs === undefined) continue;
        sides.delete(next);
        if (theirs === Side.Shared) shared--;
        if (theirs !== side) {
          mark(next + 1, version, side);
          version = next;
          side = Side.Shared;
        }
      }
      mark(entry.start, version, side);
      for (const parent of entry.parents) enqueue(parent, side);
    }
    onlyA.reverse();
    onlyB.reverse();
    return { onlyA, onlyB };
  }

  /**
   * Walk back from `a` and `b` to their latest common version, visiting every range on the way,
   * highest first, with the side whose history holds it. Answers the common version.
   */
  conflicting(
    a: readonly number[],
    b: readonly number[],
    visit: (start: number, end: number, side: Side) => void,
  ): number[] {
    const queue = new Heap<Point>(comparePoints);
    queue.push({ versions: descending(a), side: Side.A });
    queue.push({ versions: descending(b), side: Side.B });
    for (;;) {
      const point = queue.pop();
      if (point === undefined || point.versions.length === 0) return [];
      const versions = point.versions;
      let side = point.side;
      for (;;) {
        const peek = queue.peek();
        if (peek === undefined || !sameVersions(peek.versions, versions)) break;
        if (peek.side !== side) side = Side.Shared;
        queue.pop();
      }
      if (queue.size === 0) return versions.reverse();
      for (const version of versions.slice(1)) queue.push({ versions: [version], side });
      const last = versions[0] as number;
      const entry = this.#entry(last);
      const start = entry.start;
      let end = last + 1;
      for (;;) {
        const peek = queue.peek();
        if (peek === undefined) return [end - 1];
        const first = peek.versions[0];
        if (first !== undefined && first >= start) {
          queue.pop();
          if (first + 1 < end) {
            visit(first + 1, end, side);
            end = first + 1;
          }
          if (peek.side !== side) side = Side.Shared;
          for (const version of peek.versions.slice(1))
            queue.push({ versions: [version], side: peek.side });
        } else {
          visit(start, end, side);
          queue.push({ versions: descending(entry.parents), side });
          break;
        }
      }
    }
  }

  /**
   * Whether `version` (a frontier) holds event `target`: a walk back from the frontier that stops
   * at the first entry reaching down to it.
   */
  contains(version: readonly number[], target: number): boolean {
    if (version.includes(target)) return true;
    const queue = new Heap<number>((x, y) => x - y);
    for (const held of version) if (held > target) queue.push(held);
    for (;;) {
      const held = queue.pop();
      if (held === undefined) return false;
      const entry = this.#entry(held);
      if (entry.start <= target) return true;
      for (;;) {
        const next = queue.peek();
        if (next === undefined || next < entry.start) break;
        queue.pop();
      }
      for (const parent of entry.parents) {
        if (parent === target) return true;
        if (parent > target) queue.push(parent);
      }
    }
  }

  /**
   * The minimal frontier of the union of `versions`: one walk back from them all, in which an
   * input reached from a later one is dominated.
   */
  dominators(versions: readonly number[]): number[] {
    const sorted = [...new Set(versions)].sort((a, b) => a - b);
    if (sorted.length <= 1) return sorted;
    if (sorted.length === 2) {
      const [low, high] = sorted as [number, number];
      return this.contains([high], low) ? [high] : sorted;
    }
    // An input is encoded even, a version reached from one odd, so the two order together.
    const queue = new Heap<number>((x, y) => x - y);
    for (const version of sorted) queue.push(version * 2);
    let remaining = sorted.length;
    const out: number[] = [];
    while (remaining > 0) {
      const encoded = queue.pop();
      if (encoded === undefined) break;
      const version = Math.floor(encoded / 2);
      if (encoded % 2 === 0) {
        out.push(version);
        remaining--;
      }
      const entry = this.#entry(version);
      for (;;) {
        const next = queue.peek();
        if (next === undefined || next < entry.start * 2) break;
        queue.pop();
        if (next % 2 === 0) remaining--;
      }
      for (const parent of entry.parents) queue.push(parent * 2 + 1);
    }
    return out.reverse();
  }
}
