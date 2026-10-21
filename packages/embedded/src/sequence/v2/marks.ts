/**
 * Rich text marks (docs/laws/conflicts.md, Marks): a mark is a framed range of the text with a key
 * and a value; at the head one op per interval, each an assignment over the visible scalars it
 * covers.
 *
 * The mark view tree holds the maximal stretches of one key and value that render: leaves
 * `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)` keyed `scalar(first) ‖ lp(key)`,
 * ordered by (key, rank), so one key's stretches lie together in rank order. Each change finds the
 * keys whose stretches it meets by position (`Spans`: every stretch by where it starts, every key
 * at once), then each such key's stretches by one search of the view, works out the stretches it
 * leaves there (split, trimmed, joined) and replaces those leaves, so its cost is the keys it
 * meets, never every key. A rich text is held whole (docs/laws/fields.md), so the positions are
 * read off its stretches once, the first time an insert or a removal asks.
 * `crates/sequence/src/v2/marks.rs` writes the same leaves in the same order.
 *
 * A fold of an unsequenced record (placed at `FOLD` or past it) assigns with a claim, its fold seq,
 * beside each key, `0x0B ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ u64(claim) ‖ opt(value)`, a
 * retraction too, and an entry's assignment leaves a claimed scalar as the record set it.
 */
import type { Value } from "convex/values";

import type { Hasher } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { CLAIM, Digest, Grammar, MARK as LEAF } from "../digest";
import { ID, Id } from "../id";
import { Values } from "../values";
import type { Order } from "./order";
import { Assigned } from "./assigned";
import { Spans } from "./spans";
import type { Leaf } from "./view";
import { View } from "./view";

/** A stretch: visible ranks `from..to` holding `held` under its key. */
interface Stretch {
  readonly from: number;
  readonly to: number;
  readonly held: Assigned;
}

/** A stretch a leaf holds: its key, ends and what it holds. */
interface Held {
  readonly key: string;
  readonly first: Id;
  readonly last: Id;
  readonly held: Assigned;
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

/** A segment of a key's marks as a change rewrites it: ranks `from..to` and what it holds, if anything. */
type Piece = [number, number, Assigned | undefined];

const decoder = new TextDecoder("utf-8", { fatal: true });

const same = (a: Assigned | undefined, b: Assigned | undefined): boolean =>
  a === undefined ? b === undefined : b !== undefined && a.same(b);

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
  /** Every stretch by where it starts, once a change has asked. */
  #spans: Spans | undefined;

  constructor(
    public view: View,
    spans?: Spans,
  ) {
    this.#spans = spans;
  }

  static empty(this: void, container: number): Marks {
    return new Marks(View.of(container, "marks"));
  }

  /** Nodes the index of stretches has stepped onto so far. */
  get steps(): number {
    return this.#spans?.steps ?? 0;
  }

  clone(): Marks {
    return new Marks(this.view.clone(), this.#spans?.clone());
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
    let value: Value | undefined;
    if (leaf.data !== undefined) {
      const reader = new Reader(leaf.data);
      value = reader.value();
      reader.finish();
    }
    let claim = 0;
    if (bytes[0] === CLAIM) {
      if (bytes.length < at + 4 + len + 8)
        throw new EmbeddedInvariantError("sequence: a claimed mark leaf with no claim");
      claim = Number(
        new DataView(bytes.buffer, bytes.byteOffset + at + 4 + len, 8).getBigUint64(0),
      );
    }
    if (claim === 0 && value === undefined)
      throw new EmbeddedInvariantError("sequence: a mark leaf with no value");
    return { key: decoder.decode(key), first, last, held: new Assigned(value, claim) };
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
      held: held.held,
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
    const { value, claim } = stretch.held;
    const bytes = new Grammar();
    if (claim === 0) bytes.byte(LEAF).id(first).id(last).lp(name);
    else {
      const seq = new Uint8Array(8);
      new DataView(seq.buffer).setBigUint64(0, BigInt(claim));
      bytes
        .byte(CLAIM)
        .id(first)
        .id(last)
        .lp(name)
        .raw(seq)
        .byte(value === undefined ? 0 : 1);
    }
    if (value !== undefined) bytes.value(value);
    return new Marked(
      new Grammar().id(first).lp(name).bytes,
      1,
      bytes.bytes,
      value === undefined ? undefined : Values.encode(value),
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

  /** Every stretch by where it starts on `order`, read off the view the first time. */
  #positions(order: Order): Spans {
    this.#spans ??= Spans.of(this.#all(order).map(([from, to, key]) => [from, to, key] as const));
    return this.#spans;
  }

  /** Every stretch as `[from, to, key, held]`, claimed retractions too. */
  #all(order: Order): [number, number, string, Assigned][] {
    return this.view.all().map((leaf) => {
      const held = Marks.#held(leaf);
      const stretch = Marks.#ranked(order, held);
      return [stretch.from, stretch.to, held.key, held.held];
    });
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

  /** `pieces` in rank order with neighbours holding the same joined, the empty ones left out. */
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
    for (const [from, to, held] of joined) if (held !== undefined) out.push({ from, to, held });
    return out;
  }

  /**
   * Before scalars are inserted at visible rank `rank` of `order`: each stretch the insert lands
   * strictly inside, which `inserted` splits around the scalars it adds.
   */
  inserting(order: Order, rank: number): Cut[] {
    const cut: Cut[] = [];
    if (rank === 0) return cut;
    for (const key of this.#positions(order).meeting(rank, rank)) {
      const at = this.#find(order, key, rank);
      if (at === 0) continue;
      const held = this.#at(at - 1);
      if (held.key === key && Marks.#rank(order, held.last) + 1 > rank) cut.push({ held });
    }
    return cut;
  }

  /** `len` scalars inserted at visible rank `rank`, unmarked: each `cut` stretch split around them. */
  inserted(order: Order, rank: number, len: number, cut: readonly Cut[]): void {
    const spans = this.#spans;
    for (const { held } of cut) spans?.remove(Marks.#rank(order, held.first), held.key);
    spans?.shift(rank, len);
    for (const { held } of cut) {
      const from = Marks.#rank(order, held.first);
      const to = Marks.#rank(order, held.last) + 1;
      const at = this.#find(order, held.key, from);
      this.view.replace(at, at + 1, [
        Marks.#leaf(order, held.key, { from, to: rank, held: held.held }),
        Marks.#leaf(order, held.key, { from: rank + len, to, held: held.held }),
      ]);
      spans?.add(from, rank, held.key);
      spans?.add(rank + len, to, held.key);
    }
  }

  /**
   * Before visible ranks `from..to` of `order` are taken out: the stretches they touch, or that
   * touch them, leave the view, for `removed` to land what is left of them.
   */
  removing(order: Order, from: number, to: number): Touched[] {
    const lifted: Touched[] = [];
    const spans = this.#positions(order);
    for (const key of spans.meeting(Math.max(from - 1, 0), to + 1)) {
      const touched = this.#touching(order, key, Math.max(from - 1, 0), to + 1);
      if (touched.stretches.length === 0) continue;
      this.view.replace(touched.start, touched.start + touched.stretches.length, []);
      for (const stretch of touched.stretches) spans.remove(stretch.from, key);
      lifted.push(touched);
    }
    return lifted;
  }

  /** Visible ranks `from..to` taken out, the order already without them: what `lifted` leaves. */
  removed(order: Order, from: number, to: number, lifted: readonly Touched[]): void {
    const gone = to - from;
    this.#spans?.shift(to, -gone);
    for (const { key, stretches } of lifted) {
      const pieces: Piece[] = [];
      for (const stretch of stretches) {
        pieces.push([stretch.from, Math.min(stretch.to, from), stretch.held]);
        pieces.push([Math.max(stretch.from, to) - gone, stretch.to - gone, stretch.held]);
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
      for (const stretch of left) this.#spans?.add(stretch.from, stretch.to, key);
    }
  }

  /**
   * Visible ranks `from..to` of `order` take `value` under `key` (none retracts it): by an entry
   * (`claim` 0) where no unsequenced record's claim stands, else as record `claim`'s fold, claimed.
   */
  assign(
    order: Order,
    from: number,
    to: number,
    key: string,
    value: Value | undefined,
    claim: number,
  ): void {
    if (claim !== 0) {
      this.#set(order, from, to, key, new Assigned(value, claim));
      return;
    }
    const held = value === undefined ? undefined : new Assigned(value, 0);
    for (const [low, high] of this.#unclaimed(order, from, to, key))
      this.#set(order, low, high, key, held);
  }

  /** The parts of visible ranks `from..to` of `order` where no claim stands under `key`. */
  #unclaimed(order: Order, from: number, to: number, key: string): [number, number][] {
    const out: [number, number][] = [];
    let at = from;
    for (const stretch of this.#touching(order, key, from, to).stretches) {
      if (stretch.held.claim === 0) continue;
      if (stretch.from > at) out.push([at, stretch.from]);
      at = Math.min(stretch.to, to);
    }
    if (at < to) out.push([at, to]);
    return out;
  }

  /** Visible ranks `from..to` of `order` hold `held` under `key` (nothing when none). */
  #set(order: Order, from: number, to: number, key: string, held: Assigned | undefined): void {
    if (from >= to) return;
    const touched = this.#touching(order, key, Math.max(from - 1, 0), to + 1);
    const pieces: Piece[] = [[from, to, held]];
    for (const stretch of touched.stretches) {
      pieces.push([stretch.from, Math.min(stretch.to, from), stretch.held]);
      pieces.push([Math.max(stretch.from, to), stretch.to, stretch.held]);
    }
    const stretches = Marks.#stretches(pieces);
    this.view.replace(
      touched.start,
      touched.start + touched.stretches.length,
      stretches.map((stretch) => Marks.#leaf(order, key, stretch)),
    );
    const spans = this.#spans;
    for (const stretch of touched.stretches) spans?.remove(stretch.from, key);
    for (const stretch of stretches) spans?.add(stretch.from, stretch.to, key);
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
    for (const [from, to, key, held] of this.#all(order))
      if (held.value !== undefined) out.push([from, to, key, held.value]);
    return out.sort((a, b) => a[0] - b[0] || compare(a[2], b[2]));
  }
}
