/**
 * Rich text marks (architecture v2 §4.2): a mark is a framed range of the text with a key and a
 * value; at the head one op per interval, each an assignment over the visible scalars it covers.
 *
 * The mark view tree holds the maximal stretches of one key and value that render (protocol §2.5):
 * leaves `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)` keyed
 * `scalar(first) ‖ lp(key)`, ordered by (key, rank), so one key's stretches lie together in rank
 * order. Each change finds the keys whose stretches it meets by position (`Shown`: what renders at
 * each scalar, every key at once), then each such key's stretches by one search of the view, works
 * out the stretches it leaves there (split, trimmed, joined) and replaces those leaves, so its cost
 * is the keys it meets, never every key. A rich text is held whole (docs/laws/fields.md), so the
 * positions are read off its stretches once, the first time an insert or a removal asks.
 * `crates/sequence/src/v2/marks.rs` writes the same leaves in the same order.
 */
import type { Value } from "convex/values";

import type { Hasher } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Digest, Grammar, MARK as LEAF } from "../digest";
import { ID, Id } from "../id";
import { Values } from "../values";
import { Codec } from "./codec";
import type { Order } from "./order";
import type { Interval, Range } from "./resolve";
import { Shown } from "./shown";
import type { Leaf } from "./view";
import { View } from "./view";

export const MARK = 0x03;

/** `0x03 range lp(key) opt(value)`: the scalars its author marked. */
export class MarkEdit {
  constructor(
    readonly range: Range,
    readonly key: string,
    readonly value: Value | undefined,
  ) {}

  write(out: Bytes): void {
    out.byte(MARK);
    Codec.range(out, this.range);
    out.str(this.key);
    Codec.optValue(out, this.value);
  }

  static read(reader: Reader): MarkEdit {
    const range = Codec.readRange(reader);
    const key = reader.str();
    return new MarkEdit(range, key, Codec.readOptValue(reader));
  }
}

/** `0x03 interval lp(key) opt(value)`: one head interval of a mark. */
export class MarkOp {
  constructor(
    readonly interval: Interval,
    readonly key: string,
    readonly value: Value | undefined,
  ) {}

  write(out: Bytes): void {
    out.byte(MARK);
    Codec.interval(out, this.interval);
    out.str(this.key);
    Codec.optValue(out, this.value);
  }

  static read(reader: Reader): MarkOp {
    const interval = Codec.readInterval(reader);
    const key = reader.str();
    return new MarkOp(interval, key, Codec.readOptValue(reader));
  }
}

/** A stretch: visible ranks `from..to` rendering `value` under its key. */
interface Stretch {
  readonly from: number;
  readonly to: number;
  readonly value: Value;
}

/** A stretch a leaf holds: its key, ends and value. */
interface Held {
  readonly key: string;
  readonly first: Id;
  readonly last: Id;
  readonly value: Value;
}

/** A key's stretches a change touches: where in the view they start, and each, ranked. */
interface Touched {
  readonly key: string;
  readonly start: number;
  readonly stretches: readonly Stretch[];
}

/** A stretch an insert cuts in two: its leaf and the rank the insert lands at. */
export interface Cut {
  readonly held: Held;
}

/** A segment of a key's marks as a change rewrites it: ranks `from..to` and a value, or none. */
type Piece = [number, number, Value | undefined];

const decoder = new TextDecoder("utf-8", { fatal: true });

const same = (a: Value | undefined, b: Value | undefined): boolean =>
  a === undefined ? b === undefined : b !== undefined && Values.equal(a, b);

/** Keys in byte order. */
const compare = (a: string, b: string): number => Values.bytes(Values.utf8(a), Values.utf8(b));

/** A mark view leaf: one stretch, with the value it renders kept beside its bytes, unhashed. */
class Marked implements Leaf {
  #level: number | undefined;

  constructor(
    readonly key: Uint8Array,
    readonly weight: number,
    readonly bytes: Uint8Array,
    readonly data: Uint8Array | undefined,
  ) {}

  level(hasher: Hasher): number {
    this.#level ??= Digest.level(this.key, hasher);
    return this.#level;
  }
}

/** A text's marks: the mark view over their stretches, read where a change lands. */
export class Marks {
  /** What renders at each visible scalar, once a change has asked. */
  #shown: Shown | undefined;

  constructor(
    public view: View,
    shown?: Shown,
  ) {
    this.#shown = shown;
  }

  static empty(this: void, container: number): Marks {
    return new Marks(View.of(container, "marks"));
  }

  clone(): Marks {
    return new Marks(this.view.clone(), this.#shown?.clone());
  }

  /** The marks a version's mark view holds: nothing is read until a change or a render. */
  static open(this: void, view: View): Marks {
    return new Marks(view);
  }

  /** The stretch a leaf holds. */
  static #held(this: void, leaf: Leaf): Held {
    const bytes = leaf.bytes;
    const first = Id.decode(bytes.subarray(1, 1 + ID));
    const last = Id.decode(bytes.subarray(1 + ID, 1 + 2 * ID));
    if (first === undefined || last === undefined)
      throw new EmbeddedInvariantError("sequence: a mark leaf with no scalar");
    const at = 1 + 2 * ID;
    if (bytes.length < at + 4)
      throw new EmbeddedInvariantError("sequence: a mark leaf with no key");
    const len = new DataView(bytes.buffer, bytes.byteOffset + at, 4).getUint32(0);
    const key = bytes.subarray(at + 4, at + 4 + len);
    if (key.length !== len) throw new EmbeddedInvariantError("sequence: a mark leaf with no key");
    const data = leaf.data;
    if (data === undefined) throw new EmbeddedInvariantError("sequence: a mark leaf with no value");
    const reader = new Reader(data);
    const value = reader.value();
    reader.finish();
    return { key: decoder.decode(key), first, last, value };
  }

  static #rank(this: void, order: Order, id: Id): number {
    const spot = order.locate(id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a mark on a scalar the text does not hold");
    return spot.visible;
  }

  /** The stretch `held` names, ranked on `order`. */
  static #ranked(this: void, order: Order, held: Held): Stretch {
    return {
      from: Marks.#rank(order, held.first),
      to: Marks.#rank(order, held.last) + 1,
      value: held.value,
    };
  }

  static #leaf(this: void, order: Order, key: string, stretch: Stretch): Leaf {
    const at = (rank: number): Id => {
      const spot = order.seekVisible(rank);
      if (spot === undefined) throw new EmbeddedInvariantError("sequence: a stretch past the text");
      return spot.id;
    };
    const first = at(stretch.from);
    const last = at(stretch.to - 1);
    const name = Values.utf8(key);
    return new Marked(
      new Grammar().id(first).lp(name).bytes,
      1,
      new Grammar().byte(LEAF).id(first).id(last).lp(name).value(stretch.value).bytes,
      Values.encode(stretch.value),
    );
  }

  /** Leaf `index` of the view. */
  #at(index: number): Held {
    const read: Leaf[] = [];
    this.view.span(index, index + 1, read);
    const leaf = read[0];
    if (leaf === undefined) throw new EmbeddedInvariantError("sequence: a mark leaf past the view");
    return Marks.#held(leaf);
  }

  /**
   * The view's first leaf at or after (`key`, `rank`): keys by their bytes, ranks read off `order`
   * by each leaf's first scalar, both read from the leaf's key (`scalar(first) ‖ lp(key)`). With no
   * rank, the first leaf past every one of `key`. One descent of the view.
   */
  #find(order: Order, key: string, rank: number | undefined): number {
    const name = Values.utf8(key);
    return this.view.search((leaf) => {
      const held = Values.bytes(leaf.subarray(ID + 4), name);
      if (held !== 0) return held < 0;
      if (rank === undefined) return true;
      const first = Id.decode(leaf.subarray(0, ID));
      if (first === undefined)
        throw new EmbeddedInvariantError("sequence: a mark leaf with no scalar");
      return Marks.#rank(order, first) < rank;
    });
  }

  /** What renders at each visible scalar of `order`, read off the stretches the first time. */
  #positions(order: Order): Shown {
    this.#shown ??= Shown.of(order.visible, this.render(order));
    return this.#shown;
  }

  /** `key`'s stretches meeting visible ranks `low..high`, and where in the view they start. */
  #touching(order: Order, key: string, low: number, high: number): Touched {
    let start = this.#find(order, key, low);
    const stretches: Stretch[] = [];
    if (start > 0) {
      const prior = this.#at(start - 1);
      if (prior.key === key) {
        const stretch = Marks.#ranked(order, prior);
        if (stretch.to > low) {
          start -= 1;
          stretches.push(stretch);
        }
      }
    }
    for (let at = start + stretches.length; at < this.view.leaves; at++) {
      const held = this.#at(at);
      if (held.key !== key) break;
      const stretch = Marks.#ranked(order, held);
      if (stretch.from >= high) break;
      stretches.push(stretch);
    }
    return { key, start, stretches };
  }

  /** `pieces` in rank order with neighbours of one value joined, the unmarked ones left out. */
  static #stretches(this: void, pieces: Piece[]): Stretch[] {
    pieces.sort((a, b) => a[0] - b[0]);
    const joined: Piece[] = [];
    for (const piece of pieces) {
      if (piece[1] <= piece[0]) continue;
      const last = joined.at(-1);
      if (last !== undefined && last[1] === piece[0] && same(last[2], piece[2])) last[1] = piece[1];
      else joined.push([...piece]);
    }
    const out: Stretch[] = [];
    for (const [from, to, value] of joined) if (value !== undefined) out.push({ from, to, value });
    return out;
  }

  /**
   * Before scalars are inserted at visible rank `rank` of `order`: each stretch the insert lands
   * strictly inside, which `inserted` splits around the scalars it adds.
   */
  inserting(order: Order, rank: number): Cut[] {
    const cut: Cut[] = [];
    if (rank === 0) return cut;
    const shown = this.#positions(order);
    const before = shown.at(rank - 1);
    const after = shown.at(rank);
    if (before === undefined || after === undefined) return cut;
    for (const [key, value] of before) {
      if (!after.has(key) || !Values.equal(value, after.get(key))) continue;
      const at = this.#find(order, key, rank);
      if (at === 0) continue;
      const held = this.#at(at - 1);
      if (held.key === key && Marks.#rank(order, held.last) + 1 > rank) cut.push({ held });
    }
    return cut;
  }

  /** `len` scalars inserted at visible rank `rank`, unmarked: each `cut` stretch split around them. */
  inserted(order: Order, rank: number, len: number, cut: readonly Cut[]): void {
    this.#shown?.insert(rank, len);
    for (const { held } of cut) {
      const from = Marks.#rank(order, held.first);
      const to = Marks.#rank(order, held.last) + 1;
      const at = this.#find(order, held.key, from);
      this.view.replace(at, at + 1, [
        Marks.#leaf(order, held.key, { from, to: rank, value: held.value }),
        Marks.#leaf(order, held.key, { from: rank + len, to, value: held.value }),
      ]);
    }
  }

  /**
   * Before visible ranks `from..to` of `order` are taken out: the stretches they touch, or that
   * touch them, leave the view, for `removed` to land what is left of them.
   */
  removing(order: Order, from: number, to: number): Touched[] {
    const lifted: Touched[] = [];
    const shown = this.#positions(order);
    for (const key of shown.keys(Math.max(from - 1, 0), Math.min(to + 1, shown.total))) {
      const touched = this.#touching(order, key, Math.max(from - 1, 0), to + 1);
      if (touched.stretches.length === 0) continue;
      this.view.replace(touched.start, touched.start + touched.stretches.length, []);
      lifted.push(touched);
    }
    return lifted;
  }

  /** Visible ranks `from..to` taken out, the order already without them: what `lifted` leaves. */
  removed(order: Order, from: number, to: number, lifted: readonly Touched[]): void {
    this.#shown?.remove(from, to);
    const gone = to - from;
    for (const { key, stretches } of lifted) {
      const pieces: Piece[] = [];
      for (const stretch of stretches) {
        pieces.push([stretch.from, Math.min(stretch.to, from), stretch.value]);
        pieces.push([Math.max(stretch.from, to) - gone, stretch.to - gone, stretch.value]);
      }
      const left = Marks.#stretches(pieces);
      const first = left[0];
      if (first === undefined) continue;
      const at = this.#find(order, key, first.from);
      this.view.replace(
        at,
        at,
        left.map((stretch) => Marks.#leaf(order, key, stretch)),
      );
    }
  }

  /** Visible ranks `from..to` of `order` take `value` under `key` (none retracts it). */
  assign(order: Order, from: number, to: number, key: string, value: Value | undefined): void {
    if (from >= to) return;
    this.#shown?.assign(from, to, key, value);
    const touched = this.#touching(order, key, Math.max(from - 1, 0), to + 1);
    const pieces: Piece[] = [[from, to, value]];
    for (const stretch of touched.stretches) {
      pieces.push([stretch.from, Math.min(stretch.to, from), stretch.value]);
      pieces.push([Math.max(stretch.from, to), stretch.to, stretch.value]);
    }
    this.view.replace(
      touched.start,
      touched.start + touched.stretches.length,
      Marks.#stretches(pieces).map((stretch) => Marks.#leaf(order, key, stretch)),
    );
  }

  /** The marks as they render: each stretch as `[from, to, key, value]`, by `from`, then key. */
  /** The scalars every mark's ends stand on, which its render ranks. */
  ends(): Id[] {
    return this.view.all().flatMap((leaf) => {
      const held = Marks.#held(leaf);
      return [held.first, held.last];
    });
  }

  render(order: Order): [number, number, string, Value][] {
    const out: [number, number, string, Value][] = [];
    for (const leaf of this.view.all()) {
      const held = Marks.#held(leaf);
      const stretch = Marks.#ranked(order, held);
      out.push([stretch.from, stretch.to, held.key, held.value]);
    }
    return out.sort((a, b) => a[0] - b[0] || compare(a[2], b[2]));
  }
}
