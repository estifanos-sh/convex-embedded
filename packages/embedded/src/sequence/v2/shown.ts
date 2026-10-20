/**
 * What renders at each visible scalar of a rich text, every key at once: a run tree of segments,
 * each a run of scalars rendering one set of marks. A change finds the keys whose stretches it meets
 * by position, one descent, however many keys the text holds. `crates/sequence/src/v2/marks.rs`
 * keeps the same runs (`Marks::runs`).
 */
import { type At, type Index, type Kind, Tree } from "../tree";
import { Assigned } from "./assigned";

/** The marks a run of scalars holds, by key. */
type Marked = ReadonlyMap<string, Assigned>;

interface Segment {
  len: number;
  marks: Marked | undefined;
}

class Count {
  n = 0;
}

/** A tree no key names a run of: nothing is filed. */
class Unfiled implements Index<number> {
  floor(): number | undefined {
    return undefined;
  }

  set(): void {}

  refile(): void {}

  unfile(): void {}

  clone(): Unfiled {
    return this;
  }
}

const alike = (a: Marked | undefined, b: Marked | undefined): boolean => {
  if (a === undefined || b === undefined) return a === b;
  if (a.size !== b.size) return false;
  for (const [key, held] of a) {
    const other = b.get(key);
    if (other === undefined || !held.same(other)) return false;
  }
  return true;
};

const SEGMENTS: Kind<Segment, Count, null, number> = {
  cap: 64,
  tagged: false,
  key: () => 0,
  last: () => 0,
  len: (segment) => segment.len,
  offset: () => undefined,
  split(segment, at) {
    const tail = { len: segment.len - at, marks: segment.marks };
    segment.len = at;
    return tail;
  },
  continues: (segment, next) => alike(segment.marks, next.marks),
  absorb(segment, next) {
    segment.len += next.len;
  },
  copy: (segment) => ({ len: segment.len, marks: segment.marks }),
  load(into, segment) {
    into.n = segment.len;
  },
  assign(into, from) {
    into.n = from.n;
  },
  zero: () => new Count(),
  add(into, other) {
    into.n += other.n;
  },
  items: (sum) => sum.n,
  none: () => null,
  copyTag: () => null,
  empty: () => true,
  absorbTag() {},
  apply() {},
  cover() {},
  index: () => new Unfiled(),
};

const scalars = (sum: Count): number => sum.n;

export class Shown {
  #runs: Tree<Segment, Count, null, number>;

  private constructor(runs: Tree<Segment, Count, null, number>) {
    this.#runs = runs;
  }

  /** The runs `stretches` (each `[from, to, key, held]`) hold over `total` scalars. */
  static of(
    this: void,
    total: number,
    stretches: readonly (readonly [number, number, string, Assigned])[],
  ): Shown {
    const ends: (readonly [number, boolean, string, Assigned])[] = [];
    for (const [from, to, key, value] of stretches) {
      ends.push([from, true, key, value]);
      ends.push([to, false, key, value]);
    }
    // At one rank, the stretches ending there leave before those starting there arrive.
    ends.sort((a, b) => a[0] - b[0] || Number(a[1]) - Number(b[1]));
    const shown = new Shown(new Tree(SEGMENTS));
    const open = new Map<string, Assigned>();
    let at = 0;
    for (const [rank, start, key, value] of ends) {
      if (rank > at) {
        shown.#append(rank - at, open.size === 0 ? undefined : new Map(open));
        at = rank;
      }
      if (start) open.set(key, value);
      else open.delete(key);
    }
    shown.#append(total - at, undefined);
    return shown;
  }

  clone(): Shown {
    return new Shown(this.#runs.clone());
  }

  get total(): number {
    return this.#runs.total().n;
  }

  #append(len: number, marks: Marked | undefined): void {
    if (len > 0) this.#runs.insert(this.#place(this.total), { len, marks });
  }

  /** The insertion point before visible rank `rank`. */
  #place(rank: number): At {
    if (rank === 0) return this.#runs.start();
    const found = this.#runs.seek(scalars, rank - 1);
    return found === undefined ? this.#runs.start() : this.#runs.after(found);
  }

  /** The marks visible rank `rank` holds. */
  at(rank: number): Marked | undefined {
    const found = this.#runs.seek(scalars, rank);
    return found === undefined ? undefined : this.#runs.span(found).marks;
  }

  /** The keys held anywhere in visible ranks `from..to`, in no order. */
  keys(from: number, to: number): Set<string> {
    const out = new Set<string>();
    if (from >= to) return out;
    const found = this.#runs.seek(scalars, from);
    if (found === undefined) return out;
    let start = found.before.n;
    let at: At | undefined = { leaf: found.leaf, span: found.span, item: 0 };
    while (at !== undefined && start < to) {
      const segment = this.#runs.span(at);
      for (const key of segment.marks?.keys() ?? []) out.add(key);
      start += segment.len;
      at = this.#runs.item(this.#runs.past(at));
    }
    return out;
  }

  /** The parts of visible ranks `from..to` where no claim stands under `key`. */
  unclaimed(from: number, to: number, key: string): [number, number][] {
    const out: [number, number][] = [];
    if (from >= to) return out;
    const found = this.#runs.seek(scalars, from);
    if (found === undefined) return out;
    let start = found.before.n;
    let at: At | undefined = { leaf: found.leaf, span: found.span, item: 0 };
    while (at !== undefined && start < to) {
      const segment = this.#runs.span(at);
      const low = Math.max(start, from);
      const high = Math.min(start + segment.len, to);
      const claim = segment.marks?.get(key)?.claim ?? 0;
      const last = out.at(-1);
      if (claim === 0) {
        if (last !== undefined && last[1] === low) last[1] = high;
        else out.push([low, high]);
      }
      start += segment.len;
      at = this.#runs.item(this.#runs.past(at));
    }
    return out;
  }

  /** `len` unmarked scalars inserted at visible rank `rank`. */
  insert(rank: number, len: number): void {
    if (len > 0) this.#runs.insert(this.#place(rank), { len, marks: undefined });
  }

  /** Visible ranks `from..to` taken out. */
  remove(from: number, to: number): void {
    if (from < to) this.#runs.write(from, to, { kind: "remove" });
  }

  /** Visible ranks `from..to` hold `held` under `key` (nothing when none). */
  assign(from: number, to: number, key: string, held: Assigned | undefined): void {
    if (from >= to) return;
    this.#runs.write(from, to, {
      kind: "change",
      change(segment) {
        const marks = new Map(segment.marks ?? []);
        if (held === undefined) marks.delete(key);
        else marks.set(key, held);
        segment.marks = marks.size === 0 ? undefined : marks;
      },
    });
  }
}
