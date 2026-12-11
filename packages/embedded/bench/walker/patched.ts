/**
 * The patch gates of `walker publish` ({@link Shared}), over the `Patch` the worker and the page
 * land a watch's edits with:
 *
 * - `splices`: the elements the array methods and iterators move while one `Patch.apply` lands
 *   `rows / 100` scattered splices on an answer of `rows` rows, addressed as the core's `rows`
 *   (`crates/kernel/src/edits.rs`) addresses them, each in the positions the ones before it leave,
 *   at `rows` and `10 rows`: at most twice the rows and what the splices put.
 * - `keyed`: the entries the array methods, iterators and `Object.entries`, `keys` and
 *   `fromEntries` touch while one `Patch.apply` adds `keys` new keys to one object, ascending as
 *   the core sends them ({@link Ordered}), at `keys` and `10 keys`: linear in the keys.
 * - `landed`: random splice, set, new key and text edits on random answers, interleaved in any order,
 *   landed by `Patch.apply` and by a from-scratch apply of each edit in turn: the same values, every
 *   container no edit reaches kept by reference, every one an edit reaches new, the answer handed
 *   in left as it was.
 * - `chained`: random chains of such patches landed in place, each over the last, through one
 *   set of the containers the landing owns, as the worker lands them for its leader: the same
 *   values as a from-scratch apply, and neither the answer first handed in nor any patch changed.
 */
import { Patch, type WatchEdit } from "../../src/client/patch";
import { Value } from "../../src/client/value";
import type { Ordered, Shared } from "../../../../docs/spec/queries/watches.yaml";

type Node = unknown;

export class PatchCost {
  private seed = 7_919;

  /** Elements moved landing `rows / 100` splices on `rows` rows, and what the bound allows. */
  static splices(rows: number): { moved: number; bound: number } {
    const value = Array.from({ length: rows }, (_, index) => ({ _id: `r${index}`, title: "t" }));
    const splices = rows / 100;
    const step = rows / splices;
    let put = 0;
    const edits = Array.from({ length: splices }, (_, splice): WatchEdit => {
      const insert = Array.from({ length: 1 + (splice % 2) }, (_, item) => ({
        _id: `n${splice}.${item}`,
        title: "n",
      }));
      const at = splice * step + put - splice;
      put += insert.length;
      return { path: [], at, cut: 1, insert };
    });
    const moved = PatchCost.moved(() => Patch.apply(value, { edits }));
    return { moved, bound: 2 * (rows + put) };
  }

  /** Entries touched landing `keys` new keys on one object, in one patch. */
  static keyed(keys: number): number {
    const width = String(keys).length;
    const edits = Array.from({ length: keys }, (_, at): WatchEdit => ({
      path: [`k${String(at).padStart(width, "0")}`],
      value: at,
    }));
    const { entries, keys: named, fromEntries } = Object;
    let touched = 0;
    Object.entries = (value: object) => {
      const out = entries(value);
      touched += out.length;
      return out;
    };
    Object.keys = (value: object) => {
      const out = named(value);
      touched += out.length;
      return out;
    };
    Object.fromEntries = (items: Iterable<readonly [PropertyKey, unknown]>) => {
      const out = fromEntries(items);
      touched += named(out).length;
      return out;
    };
    try {
      return touched + PatchCost.moved(() => Patch.apply({}, { edits }));
    } finally {
      Object.assign(Object, { entries, keys: named, fromEntries });
    }
  }

  /** Cases of random edits whose landing differs from a from-scratch apply of each in turn. */
  static landed(cases: number): number {
    const draws = new PatchCost();
    let differ = 0;
    for (let at = 0; at < cases; at++) if (!draws.case()) differ += 1;
    return differ;
  }

  /**
   * Cases of random chains of patches, each landed in place over the last as the worker lands
   * them, whose value differs from a from-scratch apply of every edit in turn, or that changed the
   * answer first handed in or anything a patch carries, which the worker posts on after landing it.
   */
  static chained(cases: number): number {
    const draws = new PatchCost();
    let differ = 0;
    for (let at = 0; at < cases; at++) if (!draws.chain()) differ += 1;
    return differ;
  }

  private chain(): boolean {
    const base: Node = Array.from({ length: this.draw(24) }, (_, index) => this.row(`r${index}`));
    const handed = [JSON.stringify(base)];
    const carried: WatchEdit[][] = [];
    const owned = new WeakSet<object>();
    let landed = base;
    let current = base;
    let same = true;
    for (let patches = 1 + this.draw(5); patches > 0 && same; patches--) {
      const edits: WatchEdit[] = [];
      for (let count = 1 + this.draw(8); count > 0; count--) {
        const edit = this.edit(current);
        if (edit === undefined) continue;
        edits.push(edit);
        current = PatchCost.scratch(current, edit, 0);
      }
      carried.push(edits);
      handed.push(JSON.stringify(edits));
      landed = Patch.apply(landed, { edits }, owned);
      same = JSON.stringify(landed) === JSON.stringify(current);
    }
    return (
      same &&
      [JSON.stringify(base), ...carried.map((edits) => JSON.stringify(edits))].every(
        (text, at) => text === handed[at],
      )
    );
  }

  private case(): boolean {
    const base: Node = Array.from({ length: this.draw(24) }, (_, index) => this.row(`r${index}`));
    const before = JSON.stringify(base);
    const held = PatchCost.containers(base, new Set());
    const edits: WatchEdit[] = [];
    let current = base;
    for (let count = 1 + this.draw(12); count > 0; count--) {
      const edit = this.edit(current);
      if (edit === undefined) continue;
      edits.push(edit);
      if ("insert" in edit && Array.isArray(edit.insert)) PatchCost.containers(edit.insert, held);
      if ("value" in edit) PatchCost.containers(edit.value, held);
      current = PatchCost.scratch(current, edit, 0);
    }
    const landed = Patch.apply(base, { edits });
    return JSON.stringify(base) === before && PatchCost.same(landed, current, held);
  }

  private edit(current: Node): WatchEdit | undefined {
    if (!Array.isArray(current)) return undefined;
    const length = current.length;
    const pick = this.draw(5);
    if (pick <= 1 || length === 0) {
      const at = this.draw(length + 1);
      const cut = this.draw(length - at + 1);
      const insert = Array.from({ length: this.draw(4) }, () => this.row(`n${this.draw(1_000)}`));
      return { path: [], at, cut, insert };
    }
    const row = String(this.draw(length));
    const held: unknown = current[Number(row)];
    const tags: unknown = Reflect.get(Object(held), "tags");
    const title: unknown = Reflect.get(Object(held), "title");
    if (pick === 2)
      return this.draw(2) === 0
        ? { path: [row, "title"], value: `v${this.draw(1_000)}` }
        : { path: [row, `k${this.draw(1_000)}`], value: this.draw(1_000) };
    if (pick === 3 && typeof title === "string") {
      const at = this.draw(title.length + 1);
      return { path: [row, "title"], at, cut: this.draw(title.length - at + 1), insert: "x" };
    }
    if (!Array.isArray(tags)) return undefined;
    const at = this.draw(tags.length + 1);
    const cut = this.draw(tags.length - at + 1);
    return { path: [row, "tags"], at, cut, insert: [`g${this.draw(1_000)}`] };
  }

  private row(id: string): Node {
    return {
      _id: id,
      tags: Array.from({ length: this.draw(4) }, (_, tag) => `t${tag}`),
      title: `title ${id}`,
    };
  }

  private draw(below: number): number {
    this.seed = (Math.imul(this.seed, 1_103_515_245) + 12_345) >>> 0;
    return (this.seed >>> 8) % below;
  }

  /** One edit landed alone, copying every container on its path, as a host lands it from scratch. */
  private static scratch(node: Node, edit: WatchEdit, depth: number): Node {
    if (depth === edit.path.length) {
      if (!("insert" in edit)) return node;
      if (typeof node === "string" && typeof edit.insert === "string")
        return node.slice(0, edit.at) + edit.insert + node.slice(edit.at + edit.cut);
      if (!Array.isArray(node) || !Array.isArray(edit.insert)) return node;
      const copy = [...node];
      copy.splice(edit.at, edit.cut, ...edit.insert);
      return copy;
    }
    const key = String(edit.path[depth]);
    const copy: object = Array.isArray(node) ? [...node] : { ...Object(node) };
    if (depth === edit.path.length - 1 && !("insert" in edit)) {
      if (!("value" in edit)) return copy;
      if (Array.isArray(copy) || Object.hasOwn(copy, key)) Reflect.set(copy, key, edit.value);
      else return PatchCost.ordered(copy, key, edit.value);
      return copy;
    }
    Reflect.set(copy, key, PatchCost.scratch(Reflect.get(copy, key), edit, depth + 1));
    return copy;
  }

  /** `fields` with `key` placed among its keys from scratch ({@link Ordered}). */
  private static ordered(fields: object, key: string, value: unknown): object {
    const held = Object.entries(fields);
    const at = held.findIndex(([name]) => Value.compare(key, name) < 0);
    held.splice(at === -1 ? held.length : at, 0, [key, value]);
    return Object.fromEntries(held);
  }

  /**
   * Whether `landed` holds `expected`'s values with its keys in its order, a container `expected`
   * shares with the answer or an edit being that container, and one it made being none of them.
   */
  private static same(landed: unknown, expected: unknown, held: ReadonlySet<object>): boolean {
    if (typeof expected !== "object" || expected === null) return landed === expected;
    if (typeof landed !== "object" || landed === null) return false;
    if (held.has(expected) !== (landed === expected) || held.has(landed) !== held.has(expected))
      return false;
    if (Array.isArray(expected) !== Array.isArray(landed)) return false;
    const keys = Object.keys(expected);
    const got = Object.keys(landed);
    return (
      keys.length === got.length &&
      keys.every(
        (key, at) =>
          got[at] === key &&
          PatchCost.same(Reflect.get(landed, key), Reflect.get(expected, key), held),
      )
    );
  }

  private static containers(value: unknown, into: Set<object>): Set<object> {
    if (typeof value !== "object" || value === null) return into;
    into.add(value);
    for (const item of Object.values(value)) PatchCost.containers(item, into);
    return into;
  }

  /** Elements `run` moved through the array methods and the array iterator. */
  static moved(run: () => unknown): number {
    let moved = 0;
    const array = Array.prototype;
    const { slice, push, splice, concat } = array;
    const iterator = Object.getPrototypeOf([][Symbol.iterator]());
    const next: (this: Iterator<unknown>) => IteratorResult<unknown> = iterator.next;
    array.slice = function (this: unknown[], ...args: [number?, number?]) {
      const out = slice.apply(this, args);
      moved += out.length;
      return out;
    };
    array.push = function (this: unknown[], ...items: unknown[]) {
      moved += items.length;
      return push.apply(this, items);
    };
    array.splice = function (this: unknown[], ...args: [number, number, ...unknown[]]) {
      const out = splice.apply(this, args);
      moved += out.length + Math.max(this.length - args[0], 0);
      return out;
    };
    array.concat = function (this: unknown[], ...items: unknown[]) {
      const out = concat.apply(this, items);
      moved += out.length;
      return out;
    };
    iterator.next = function (this: Iterator<unknown>) {
      const step = next.call(this);
      if (step.done !== true) moved += 1;
      return step;
    };
    try {
      run();
    } finally {
      Object.assign(array, { slice, push, splice, concat });
      iterator.next = next;
    }
    return moved;
  }
}
