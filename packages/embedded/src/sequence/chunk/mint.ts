import { EmbeddedInvariantError } from "../../lib/error";
import {
  type El,
  Key,
  type Run,
  elementPosition,
  incElement,
  offElement,
  rawOrder,
  runAuthor,
  runTie,
} from "./key";
import { type Author } from "./author";
import type { Router } from "./router";
import type { Tie } from "./tie";

export const MIN = -(2 ** 40);
const BOUNDARY = 16;

export interface Minted {
  readonly run: Run;
  readonly off: number;
}

export interface Counter {
  next: number;
}

const elements = (key: Key, from: number, to: number): El[] => {
  const out: El[] = [];
  for (let index = from; index < to; index++) {
    const element = key.at(index);
    if (element !== undefined) out.push(element);
  }
  return out;
};

export class Mint {
  static #max(level: number): number {
    return 2 ** (level >= 3 ? 28 : 7 * (level + 1));
  }

  static #dense(lo: number, hi: number, level: number, tie: Tie): number {
    const mixed =
      (Math.imul(tie.seed, 0x9e3779b1) + Math.imul((level + 1) >>> 0, 0x85ebca6b)) >>> 0;
    const jitter = mixed % Math.min(BOUNDARY, hi - lo - 1);
    return level % 2 === 0 ? lo + 1 + jitter : hi - 1 - jitter;
  }

  static #between(
    router: Router,
    left: Key,
    right: Key | undefined,
    author: Author,
    tie: Tie,
  ): Run {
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
      const lo = elementPosition(l) ?? -1;
      const hi = elementPosition(r) ?? Mint.#max(level);
      if (hi - lo >= 2) {
        prefix.push({ kind: "at", position: Mint.#dense(lo, hi, level, tie), author, tie });
        return prefix;
      }
      const down: El[] =
        l === undefined ? [{ kind: "escape", inc: 0 }, offElement(0)] : elements(left, at, at + 2);
      if (bounded && right !== undefined && r !== undefined) {
        if (rawOrder(down, elements(right, at, at + 2)) < 0) bounded = false;
      }
      prefix.push(...down);
    }
  }

  static run(
    this: void,
    left: Key | undefined,
    right: Key | undefined,
    len: number,
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
  ): Minted {
    const n = counter.next;
    counter.next += len;
    if (left !== undefined) {
      const fits = right === undefined || router.cmp(Key.char(left.run, n), right) < 0;
      if (fits && Mint.#same(left.run, author, tie)) return { run: left.run, off: n };
    }
    const first = -(n + len - 1);
    if (right !== undefined) {
      const fits = left === undefined || router.cmp(left, Key.char(right.run, first)) < 0;
      if (fits && Mint.#same(right.run, author, tie)) return { run: right.run, off: first };
    }
    let from = left;
    if (from === undefined) {
      const inc = right?.inc ?? router.first;
      if (inc === undefined)
        throw new EmbeddedInvariantError("sequence: a mint into a router with no incarnation");
      from = Key.char([incElement(inc)], MIN);
    }
    return { run: Mint.#between(router, from, right, author, tie), off: n };
  }

  static #same(run: Run, author: Author, tie: Tie): boolean {
    const own = runAuthor(run);
    return own !== undefined && own.order(author) === 0 && runTie(run)?.equal(tie) === true;
  }
}
