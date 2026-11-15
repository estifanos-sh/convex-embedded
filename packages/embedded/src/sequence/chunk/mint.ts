/**
 * K2's mint (keys.md): a run is a path and its author, and a char's offset is its author's own
 * counter, negated to go before. Text typed directly after a char of the author's own run joins
 * that run, text typed directly before one joins it at a negative offset, and anything else takes
 * a dense position between its neighbours or a level under the left one. Each rule is taken only
 * if the key sorts between the two neighbours the minter sees. `source:` LogootSplit (André et al.,
 * 2013) for the run and offset; LSEQ (Nédelec et al., 2013) for the base that grows with depth, the
 * boundary and the alternating ends. `crates/sequence/src/chunk/mint.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { type Author, type El, Element, Key, type Run, Runs } from "./key";
import type { Router } from "./router";

/** The offset a mint with no left neighbour hangs its run under, before every char of its
 * incarnation. */
export const MIN = -(2 ** 40);
const BOUNDARY = 16;

/** A minted insert: its run, and the offset of its first char there. */
export interface Minted {
  readonly run: Run;
  readonly off: number;
}

/** An author's counter, which a mint advances by the chars it mints. */
export interface Counter {
  next: number;
}

const raw = (a: readonly El[], b: readonly El[]): number => {
  for (let index = 0; index < Math.min(a.length, b.length); index++) {
    const x = a[index];
    const y = b[index];
    if (x === undefined || y === undefined) break;
    const order = Element.order(x, y);
    if (order !== 0) return order;
  }
  return a.length - b.length;
};

const elements = (key: Key, from: number, to: number): El[] => {
  const out: El[] = [];
  for (let index = from; index < to; index++) {
    const element = key.at(index);
    if (element !== undefined) out.push(element);
  }
  return out;
};

export class Mint {
  /** The positions a level holds: 7 more bits a level, to 28. */
  static #max(level: number): number {
    return 2 ** (level >= 3 ? 28 : 7 * (level + 1));
  }

  /** A position strictly between `lo` and `hi`, near alternating ends, jittered by its author. */
  static #dense(lo: number, hi: number, level: number, author: Author): number {
    const mixed =
      (Math.imul(author.seed, 0x9e3779b1) + Math.imul((level + 1) >>> 0, 0x85ebca6b)) >>> 0;
    const jitter = mixed % Math.min(BOUNDARY, hi - lo - 1);
    return level % 2 === 0 ? lo + 1 + jitter : hi - 1 - jitter;
  }

  /** A run strictly between two char keys: the shallowest level with room, else under the left
   * key. */
  static #between(router: Router, left: Key, right: Key | undefined, author: Author): Run {
    const prefix = elements(left, 0, 2);
    let bounded = right !== undefined;
    if (right !== undefined) {
      const ahead = new Key(elements(right, 0, 2), undefined);
      if (router.cmp(ahead, new Key(prefix, undefined)) > 0) bounded = false;
    }
    for (let level = 0; ; level++) {
      const at = 2 + 2 * level;
      const l = left.at(at);
      const r = bounded ? right?.at(at) : undefined;
      const lo = Element.position(l) ?? -1;
      const hi = Element.position(r) ?? Mint.#max(level);
      if (hi - lo >= 2) {
        prefix.push({ kind: "at", position: Mint.#dense(lo, hi, level, author), author });
        return prefix;
      }
      const down: El[] =
        l === undefined ? [{ kind: "escape", inc: 0 }, Element.off(0)] : elements(left, at, at + 2);
      if (bounded && right !== undefined && r !== undefined) {
        if (raw(down, elements(right, at, at + 2)) < 0) bounded = false;
      }
      prefix.push(...down);
    }
  }

  /** Mints `len` chars between the chars `left` and `right` its minter sees under `author`'s
   * `counter`, which advances by `len`. */
  static run(
    this: void,
    left: Key | undefined,
    right: Key | undefined,
    len: number,
    author: Author,
    counter: Counter,
    router: Router,
  ): Minted {
    const n = counter.next;
    counter.next += len;
    if (left !== undefined) {
      const fits = right === undefined || router.cmp(Key.char(left.run, n), right) < 0;
      if (fits && Mint.#same(Runs.author(left.run), author)) return { run: left.run, off: n };
    }
    const first = -(n + len - 1);
    if (right !== undefined) {
      const fits = left === undefined || router.cmp(left, Key.char(right.run, first)) < 0;
      if (fits && Mint.#same(Runs.author(right.run), author)) return { run: right.run, off: first };
    }
    let from = left;
    if (from === undefined) {
      const inc = right?.inc ?? router.first;
      if (inc === undefined)
        throw new EmbeddedInvariantError("sequence: a mint into a router with no incarnation");
      from = Key.char([Element.inc(inc)], MIN);
    }
    return { run: Mint.#between(router, from, right, author), off: n };
  }

  static #same(a: Author | undefined, b: Author): boolean {
    return a !== undefined && a.order(b) === 0;
  }
}
