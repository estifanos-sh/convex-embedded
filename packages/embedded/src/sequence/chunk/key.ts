/**
 * K2 keys with K4's incarnations (arch/writers keys.md, k4fix.md): a key is a list of elements
 * compared one by one, a prefix before its extensions. A run is `inc (off place)*`: its chunk's
 * incarnation, then for each level the offset of the char it hangs under and its place there. A
 * char is its run and its own offset. Only the first element is compared through the router
 * (fix 4); an escape's old incarnation is compared as a number.
 * `crates/sequence/src/chunk/key.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Tie } from "./tie";
import type { Named as Table } from "../../../../../docs/spec/fields/ids.yaml";

/** A chunk's incarnation, a counter of its field. 0 is never minted: it names the floor a run
 * descends through where no position is left under a char. */
export type Inc = number;

/** Who minted a run: its writer under its own counter, or the deployment for that writer
 * (spikes-review F2). A device's run sorts before the deployment's at one writer's position. */
export type Minter = "device" | "deployment";

/** A writer as a key names it: its index in the field's dictionary (`writers.ts`), or a name,
 * place `named` of the name table of the call that carries the key, a writer the field had not
 * indexed when the call's author minted it (arch/p2p-h/design.md §2). Place 0 is the call's own
 * writer ({@link OWN}), the push's; the places past it are the other writers its rows name, which
 * a session's rows do ({@link Table}). A key reads its names only once every other element of it
 * is equal (`lean/Embedded/Named.lean`, `who_free`), which is one writer under its two names:
 * there an index sorts before a name, its landed chars before its pending ones, and names sort by
 * place. */
export type Who = number | Named;

export interface Named {
  readonly named: number;
}

/** The call's own writer before the field gave it an index. */
export const OWN: Named = { named: 0 };

/** The first index the writer dictionary never gives: a device holds its session's members at it
 * and above, so an item `_id` naming one is never kept (docs/spec/fields/merge.yaml, Born).
 * `crates/sequence/src/chunk/fold.rs` (`DICTIONARY`) is the same. */
export const DICTIONARY = 2 ** 31;

const named = (who: Who): number | undefined => (typeof who === "number" ? undefined : who.named);

export class Author {
  constructor(
    readonly who: Who,
    readonly minter: Minter,
  ) {}

  static device(who: Who): Author {
    return new Author(who, "device");
  }

  static deployment(who: Who): Author {
    return new Author(who, "deployment");
  }

  /** The order of ids: name, then minter. */
  order(other: Author): number {
    const a = this.who;
    const b = other.who;
    if (typeof a === "number" && typeof b === "number") {
      if (a !== b) return a < b ? -1 : 1;
    } else if (typeof a === "number") return -1;
    else if (typeof b === "number") return 1;
    else if (a.named !== b.named) return a.named < b.named ? -1 : 1;
    return this.minter === other.minter ? 0 : this.minter === "device" ? -1 : 1;
  }

  /** Whether it names the call's own writer by name. */
  get own(): boolean {
    return named(this.who) === 0;
  }

  /** The author with a name read as the index `names` gives its place: the index the fold gave
   * each place of the call's table. A name past the table is refused. */
  resolved(names: readonly number[]): Author {
    const place = named(this.who);
    if (place === undefined) return this;
    const index = names[place];
    if (index === undefined)
      throw new EmbeddedInvariantError(`sequence: a name at place ${place}, past its call's table`);
    return new Author(index, this.minter);
  }
}

/** One element of a key. Index 0 is an `inc`, odd indices an `off`, even ones a place: `at` a
 * position, its author and its writer's tie, or `escape`, the place under which a re-key keeps a
 * key of the old incarnation it replaced, sorting before every position. */
export type El =
  | { readonly kind: "inc"; readonly inc: Inc }
  | { readonly kind: "off"; readonly off: number }
  | { readonly kind: "escape"; readonly inc: Inc }
  | {
      readonly kind: "at";
      readonly position: number;
      readonly author: Author;
      readonly tie: Tie;
    };

/** A run: shared by every segment and map entry that holds its chars. */
export type Run = readonly El[];

const RANK = { inc: 0, off: 1, escape: 2, at: 3 } as const;
const MINTERS = { device: 0, deployment: 1 } as const;

const sign = (a: number, b: number): number => (a < b ? -1 : a > b ? 1 : 0);

const who = (a: Who, b: Who): number => {
  if (typeof a === "number") return typeof b === "number" ? sign(a, b) : -1;
  return typeof b === "number" ? 1 : sign(a.named, b.named);
};

export class Element {
  static inc(this: void, inc: Inc): El {
    return { kind: "inc", inc };
  }

  static off(this: void, off: number): El {
    return { kind: "off", off };
  }

  /** A place as the position the allocation reads: an escape is -1, below every position. */
  static position(this: void, element: El | undefined): number | undefined {
    if (element?.kind === "at") return element.position;
    return element?.kind === "escape" ? -1 : undefined;
  }

  /** Two elements at one index, the first excepted, without their names: a place by position,
   * tie, then minter. */
  static order(this: void, a: El, b: El): number {
    if (a.kind === "off" && b.kind === "off") return sign(a.off, b.off);
    if ((a.kind === "inc" && b.kind === "inc") || (a.kind === "escape" && b.kind === "escape"))
      return sign(a.inc, b.inc);
    if (a.kind === "at" && b.kind === "at")
      return (
        sign(a.position, b.position) ||
        a.tie.order(b.tie) ||
        sign(MINTERS[a.author.minter], MINTERS[b.author.minter])
      );
    return sign(RANK[a.kind], RANK[b.kind]);
  }

  /** Two places' names, read only once every element of two keys is equal without them. */
  static names(this: void, a: El, b: El): number {
    return a.kind === "at" && b.kind === "at" ? who(a.author.who, b.author.who) : 0;
  }

  static equal(this: void, a: El, b: El): boolean {
    return a.kind === b.kind && Element.order(a, b) === 0 && Element.names(a, b) === 0;
  }

  /** Two element sequences in key order: without names, then by length, a prefix before its
   * extensions, then by their names in order (`lean/Embedded/Named.lean`, `last_keeps`). */
  static raw(this: void, a: readonly (El | undefined)[], b: readonly (El | undefined)[]): number {
    const n = Math.min(a.length, b.length);
    for (let index = 0; index < n; index++) {
      const x = a[index];
      const y = b[index];
      if (x === undefined || y === undefined) break;
      const order = Element.order(x, y);
      if (order !== 0) return order;
    }
    if (a.length !== b.length) return sign(a.length, b.length);
    for (let index = 0; index < n; index++) {
      const x = a[index];
      const y = b[index];
      if (x === undefined || y === undefined) break;
      const order = Element.names(x, y);
      if (order !== 0) return order;
    }
    return 0;
  }
}

/** A char's key, its run and offset, or a whole key spelled as elements. */
export class Key {
  constructor(
    readonly run: Run,
    readonly off: number | undefined,
  ) {}

  static char(run: Run, off: number): Key {
    return new Key(run, off);
  }

  get length(): number {
    return this.run.length + (this.off === undefined ? 0 : 1);
  }

  /** The element at `index`, the offset after the run. */
  at(index: number): El | undefined {
    const element = this.run[index];
    if (element !== undefined) return element;
    return index === this.run.length && this.off !== undefined ? Element.off(this.off) : undefined;
  }

  get inc(): Inc | undefined {
    const first = this.run[0];
    return first?.kind === "inc" ? first.inc : undefined;
  }

  /** The two keys element by element past the first, names last (`Element.raw`): their
   * incarnations are equal, or the caller ranked them already. */
  raw(other: Key): number {
    const n = Math.min(this.length, other.length);
    for (let index = 1; index < n; index++) {
      const a = this.at(index);
      const b = other.at(index);
      if (a === undefined || b === undefined) break;
      const order = Element.order(a, b);
      if (order !== 0) return order;
    }
    if (this.length !== other.length) return sign(this.length, other.length);
    for (let index = 1; index < n; index++) {
      const a = this.at(index);
      const b = other.at(index);
      if (a === undefined || b === undefined) break;
      const order = Element.names(a, b);
      if (order !== 0) return order;
    }
    return 0;
  }
}

export class Runs {
  static equal(this: void, a: Run, b: Run): boolean {
    if (a === b) return true;
    if (a.length !== b.length) return false;
    for (let index = 0; index < a.length; index++) {
      const x = a[index];
      const y = b[index];
      if (x === undefined || y === undefined || !Element.equal(x, y)) return false;
    }
    return true;
  }

  /** The author of a run's last level: none for a run of a re-key or an escape. */
  static author(this: void, run: Run): Author | undefined {
    const last = run[run.length - 1];
    return last?.kind === "at" && run.length >= 3 ? last.author : undefined;
  }

  /** The tie of a run's last level's writer, where {@link Runs.author} names one. */
  static tie(this: void, run: Run): Tie | undefined {
    const last = run[run.length - 1];
    return last?.kind === "at" && run.length >= 3 ? last.tie : undefined;
  }

  /** A run's levels: 1 for an incarnation's own run, and one for each place under it. */
  static levels(this: void, run: Run): number {
    return 1 + Math.floor(run.length / 2);
  }

  /** `run` with each name read as the index `names` gives its place ({@link Author.resolved});
   * the run itself when it names none. */
  static resolve(this: void, run: Run, names: readonly number[]): Run {
    if (!run.some((element) => element.kind === "at" && named(element.author.who) !== undefined))
      return run;
    return run.map((element) =>
      element.kind === "at"
        ? {
            kind: "at",
            position: element.position,
            author: element.author.resolved(names),
            tie: element.tie,
          }
        : element,
    );
  }

  /** Whether `key` is a char of `run` or under one. */
  static within(this: void, key: Key, run: Run): boolean {
    if (key.length <= run.length) return false;
    for (let index = 0; index < run.length; index++) {
      const a = key.run[index];
      const b = run[index];
      if (a === undefined || b === undefined || !Element.equal(a, b)) return false;
    }
    return true;
  }
}
