/**
 * Rich text marks (docs/laws/conflicts.md, Marks): a mark is a framed range of the text with a key
 * and a value; at the head one op per interval, each an assignment over the visible scalars it
 * covers.
 *
 * The mark view tree holds the maximal stretches of one key and value that render: leaves
 * `0x0A ‖ scalar(first) ‖ scalar(last) ‖ u64(len) ‖ lp(key) ‖ val(value)` keyed
 * `scalar(first) ‖ lp(key)`, ordered by the visible rank they start at, then by key. A leaf's weight
 * is how far past the stretch before it its stretch starts, so the weight before a leaf places it,
 * and each item carries how far its stretches reach (`View.stab`): the view is an interval tree its
 * pages persist. A change finds the stretches it meets by one stab of the view, which reads the
 * pages on the paths to them and the items it steps over, never every stretch or every key, and no
 * rank is read off the order; it lifts their leaves, moves the first leaf past it by the scalars it
 * adds or takes out, and lands the stretches it leaves at their (rank, key) place.
 * `crates/sequence/src/v2/marks.rs` writes the same leaves in the same order.
 *
 * A fold of an unsequenced record (placed at `FOLD` or past it) assigns with a claim, its fold seq,
 * beside each key, `0x0B ‖ scalar(first) ‖ scalar(last) ‖ u64(len) ‖ lp(key) ‖ u64(claim) ‖
 * opt(value)`, a retraction too, and an entry's assignment leaves a claimed scalar as the record set
 * it.
 */
import type { Value } from "convex/values";

import type { Hasher } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { CLAIM, Digest, Grammar, MARK as LEAF } from "../digest";
import { ID } from "../id";
import { Values } from "../values";
import type { Order } from "./order";
import { Assigned } from "./assigned";
import type { Leaf } from "./view";
import { View } from "./view";

/** Where a leaf's key starts in its bytes: after its tag, its two scalars and its length. */
const KEYED = 9 + 2 * ID;

/** A stretch: visible ranks `from..to` holding `held` under its key. */
interface Stretch {
  readonly from: number;
  readonly to: number;
  readonly held: Assigned;
}

/** A stretch a change meets: its leaf's index in the view, its key and its ranks. */
interface Found {
  readonly index: number;
  readonly key: string;
  readonly stretch: Stretch;
}

/** A key's stretches an insert cuts, or a removal leaves, to land once the order holds the change. */
export type Landing = (readonly [string, readonly Stretch[]])[];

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
  constructor(public view: View) {}

  static empty(this: void, container: number): Marks {
    return new Marks(View.of(container, "marks"));
  }

  clone(): Marks {
    return new Marks(this.view.clone());
  }

  /** The marks a version's mark view holds: nothing is read until a change or a render. */
  static open(this: void, view: View): Marks {
    return new Marks(view);
  }

  /** The key a leaf names. */
  static #key(this: void, leaf: Leaf): string {
    const bytes = leaf.bytes;
    if (bytes.length < KEYED + 4)
      throw new EmbeddedInvariantError("sequence: a mark leaf with no key");
    const len = new DataView(bytes.buffer, bytes.byteOffset + KEYED, 4).getUint32(0);
    const key = bytes.subarray(KEYED + 4, KEYED + 4 + len);
    if (key.length !== len) throw new EmbeddedInvariantError("sequence: a mark leaf with no key");
    return decoder.decode(key);
  }

  /** What a leaf's stretch holds: a value, or (a claimed leaf) a value or none, and its claim. */
  static #held(this: void, leaf: Leaf): Assigned {
    const bytes = leaf.bytes;
    let value: Value | undefined;
    if (leaf.data !== undefined) {
      const reader = new Reader(leaf.data);
      value = reader.value();
      reader.finish();
    }
    let claim = 0;
    if (bytes[0] === CLAIM) {
      if (bytes.length < KEYED + 4)
        throw new EmbeddedInvariantError("sequence: a mark leaf with no key");
      const at = KEYED + 4 + new DataView(bytes.buffer, bytes.byteOffset + KEYED, 4).getUint32(0);
      if (bytes.length < at + 8)
        throw new EmbeddedInvariantError("sequence: a claimed mark leaf with no claim");
      claim = Number(new DataView(bytes.buffer, bytes.byteOffset + at, 8).getBigUint64(0));
    }
    if (claim === 0 && value === undefined)
      throw new EmbeddedInvariantError("sequence: a mark leaf with no value");
    return new Assigned(value, claim);
  }

  /** `key`'s leaf for `stretch`, weighing `weight`. */
  static #leaf(this: void, order: Order, key: string, stretch: Stretch, weight = 0): Marked {
    const at = (rank: number) => {
      const spot = order.seekVisible(rank);
      if (spot === undefined) throw new EmbeddedInvariantError("sequence: a stretch past the text");
      return spot.id;
    };
    const first = at(stretch.from);
    const last = at(stretch.to - 1);
    const len = new Uint8Array(8);
    new DataView(len.buffer).setBigUint64(0, BigInt(stretch.to - stretch.from));
    const name = Values.utf8(key);
    const { value, claim } = stretch.held;
    const bytes = new Grammar();
    if (claim === 0) bytes.byte(LEAF).id(first).id(last).raw(len).lp(name);
    else {
      const seq = new Uint8Array(8);
      new DataView(seq.buffer).setBigUint64(0, BigInt(claim));
      bytes
        .byte(CLAIM)
        .id(first)
        .id(last)
        .raw(len)
        .lp(name)
        .raw(seq)
        .byte(value === undefined ? 0 : 1);
    }
    if (value !== undefined) bytes.value(value);
    return new Marked(
      new Grammar().id(first).lp(name).bytes,
      weight,
      bytes.bytes,
      value === undefined ? undefined : Values.encode(value),
    );
  }

  /** `leaf` weighing `weight` instead. */
  static #weighed(this: void, leaf: Leaf, weight: number): Leaf {
    return new Marked(leaf.key, weight, leaf.bytes, leaf.data);
  }

  /**
   * The stretches meeting visible ranks `low..high`, `key`'s alone when given, in the view's order:
   * one stab of it, which decodes only the leaves it keeps.
   */
  #meeting(low: number, high: number, key?: string): Found[] {
    const name = key === undefined ? undefined : new Grammar().lp(Values.utf8(key)).bytes;
    const keep = (leaf: Leaf): boolean =>
      name === undefined || Values.bytes(leaf.key.subarray(ID), name) === 0;
    return this.view.stab(low, high, keep).map(([index, start, leaf]) => ({
      index,
      key: Marks.#key(leaf),
      stretch: {
        from: start,
        to: start + View.extent("marks", leaf),
        held: Marks.#held(leaf),
      },
    }));
  }

  /** `key`'s stretches meeting visible ranks `low..high`, in rank order. */
  #touching(key: string, low: number, high: number): Found[] {
    return this.#meeting(low, high, key);
  }

  /** Leaf `at` and the weight before it, none past the last. */
  #at(at: number): [number, Leaf] | undefined {
    if (at >= this.view.leaves) return undefined;
    const read: Leaf[] = [];
    const before = this.view.span(at, at + 1, read);
    const leaf = read[0];
    return leaf === undefined ? undefined : [before, leaf];
  }

  /** Where leaf `at` starts; past the last leaf, where the last starts. */
  #start(at: number): number {
    const held = this.#at(at);
    return held === undefined ? this.view.weight : held[0] + held[1].weight;
  }

  /**
   * Leaves `from..to` replaced by `leaves`, each with the rank it starts at, in order: each weighed
   * from the one before it, and the leaf after them weighed again from the last, so every other leaf
   * keeps where it starts.
   */
  #put(from: number, to: number, leaves: readonly (readonly [number, Leaf])[]): void {
    let last = from === 0 ? 0 : this.#start(from - 1);
    const placed: Leaf[] = [];
    for (const [start, leaf] of leaves) {
      if (start < last)
        throw new EmbeddedInvariantError("sequence: a mark landing before the one ahead of it");
      placed.push(Marks.#weighed(leaf, start - last));
      last = start;
    }
    let end = to;
    const next = this.#at(to);
    if (next !== undefined) {
      const [before, leaf] = next;
      const weight = before + leaf.weight - last;
      if (weight < 0)
        throw new EmbeddedInvariantError("sequence: a mark landing past the one after it");
      if (weight !== leaf.weight) {
        placed.push(Marks.#weighed(leaf, weight));
        end += 1;
      }
    }
    this.view.replace(from, end, placed);
  }

  /**
   * Take the leaves of `lifted` out of the view and land `landed`, each with the rank it starts at,
   * at its (rank, key) place: each run of neighbouring changes is one replace, the last first, so a
   * stretch landing where one left rewrites its pages once.
   */
  #change(lifted: readonly Found[], landed: readonly (readonly [number, Leaf])[]): void {
    const edits: [number, number, (readonly [number, Leaf])[]][] = lifted.map((found) => [
      found.index,
      found.index + 1,
      [],
    ]);
    for (const [start, leaf] of landed) {
      const at = this.view.place(start, leaf.key);
      edits.push([at, at, [[start, leaf]]]);
    }
    edits.sort((a, b) => {
      if (a[0] !== b[0]) return a[0] - b[0];
      if (a[1] !== b[1]) return a[1] - b[1];
      const x = a[2][0];
      const y = b[2][0];
      if (x === undefined || y === undefined) return 0;
      return x[0] - y[0] || Values.bytes(x[1].key, y[1].key);
    });
    const runs: [number, number, (readonly [number, Leaf])[]][] = [];
    for (const [from, to, leaves] of edits) {
      const run = runs.at(-1);
      if (run !== undefined && from <= run[1]) {
        run[1] = Math.max(run[1], to);
        run[2].push(...leaves);
      } else runs.push([from, to, leaves]);
    }
    for (let at = runs.length - 1; at >= 0; at--) {
      const [from, to, leaves] = runs[at] as [number, number, (readonly [number, Leaf])[]];
      this.#put(from, to, leaves);
    }
  }

  /**
   * The stretches starting at visible rank `at` or past it move by `by` scalars, the first of them
   * weighed again: none starts within `by` of `at` when it is negative.
   */
  #shift(at: number, by: number): void {
    const index = at === 0 ? 0 : this.view.locate(at - 1);
    if (index === undefined) return;
    const held = this.#at(index);
    if (held === undefined) return;
    const weight = held[1].weight + by;
    if (weight < 0)
      throw new EmbeddedInvariantError("sequence: a mark moved before the one ahead of it");
    this.view.replace(index, index + 1, [Marks.#weighed(held[1], weight)]);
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

  /** The leaves of `landing`'s stretches, each with the rank it starts at. */
  static #leaves(this: void, order: Order, landing: Landing): [number, Leaf][] {
    const out: [number, Leaf][] = [];
    for (const [key, stretches] of landing)
      for (const stretch of stretches) out.push([stretch.from, Marks.#leaf(order, key, stretch)]);
    return out;
  }

  /** `key`'s stretches meeting visible ranks `from..to`, each cut to them. */
  #within(key: string, from: number, to: number): Stretch[] {
    return this.#touching(key, from, to).map(({ stretch }) => ({
      from: Math.max(stretch.from, from),
      to: Math.min(stretch.to, to),
      held: stretch.held,
    }));
  }

  /**
   * Before scalars are inserted at visible rank `rank`: each stretch the insert lands strictly
   * inside leaves the view, for `inserted` to land its halves. Answers them.
   */
  inserting(rank: number): Landing {
    if (rank === 0) return [];
    const found = this.#meeting(rank - 1, rank).filter((found) => found.stretch.to > rank);
    this.#change(found, []);
    return found.map((found) => [found.key, [found.stretch]] as const);
  }

  /**
   * `len` scalars inserted at visible rank `rank`, unmarked: the stretches past them move along, and
   * `cut`, the stretches `inserting` lifted, land again split around them.
   */
  inserted(order: Order, rank: number, len: number, cut: Landing): void {
    this.#shift(rank, len);
    const halves: Landing = cut.map(([key, stretches]) => [
      key,
      stretches.flatMap((stretch) => [
        { from: stretch.from, to: rank, held: stretch.held },
        { from: rank + len, to: stretch.to + len, held: stretch.held },
      ]),
    ]);
    this.#change([], Marks.#leaves(order, halves));
  }

  /**
   * Before visible ranks `from..to` are taken out: the stretches they touch, or that touch them,
   * leave the view, and those past them move back. Answers what is left of those that left, for
   * `removed` to land.
   */
  removing(from: number, to: number): Landing {
    const gone = to - from;
    const found = this.#meeting(Math.max(from - 1, 0), to + 1);
    this.#change(found, []);
    this.#shift(to, -gone);
    const keyed = new Map<string, Piece[]>();
    for (const { key, stretch } of found) {
      let pieces = keyed.get(key);
      if (pieces === undefined) {
        pieces = [];
        keyed.set(key, pieces);
      }
      pieces.push([stretch.from, Math.min(stretch.to, from), stretch.held]);
      if (stretch.to > to)
        pieces.push([Math.max(stretch.from, to) - gone, stretch.to - gone, stretch.held]);
    }
    return [...keyed].map(([key, pieces]) => [key, Marks.#stretches(pieces)] as const);
  }

  /** Visible ranks taken out, the order already without them: `left` lands. */
  removed(order: Order, left: Landing): void {
    this.#change([], Marks.#leaves(order, left));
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
    for (const [low, high] of this.#unclaimed(from, to, key))
      this.#set(order, low, high, key, held);
  }

  /** The parts of visible ranks `from..to` where no claim stands under `key`. */
  #unclaimed(from: number, to: number, key: string): [number, number][] {
    const out: [number, number][] = [];
    let at = from;
    for (const stretch of this.#within(key, from, to)) {
      if (stretch.held.claim === 0) continue;
      if (stretch.from > at) out.push([at, stretch.from]);
      at = stretch.to;
    }
    if (at < to) out.push([at, to]);
    return out;
  }

  /** Visible ranks `from..to` of `order` hold `held` under `key` (nothing when none). */
  #set(order: Order, from: number, to: number, key: string, held: Assigned | undefined): void {
    if (from >= to) return;
    const touched = this.#touching(key, Math.max(from - 1, 0), to + 1);
    const pieces: Piece[] = [[from, to, held]];
    for (const { stretch } of touched) {
      pieces.push([stretch.from, Math.min(stretch.to, from), stretch.held]);
      pieces.push([Math.max(stretch.from, to), stretch.to, stretch.held]);
    }
    this.#change(touched, Marks.#leaves(order, [[key, Marks.#stretches(pieces)]]));
  }

  /**
   * The marks as they render: each stretch as `[from, to, key, value]`, by `from`, then key, each
   * placed by the weights before it.
   */
  render(): [number, number, string, Value][] {
    const out: [number, number, string, Value][] = [];
    let start = 0;
    for (const leaf of this.view.all()) {
      start += leaf.weight;
      const { value } = Marks.#held(leaf);
      if (value !== undefined)
        out.push([start, start + View.extent("marks", leaf), Marks.#key(leaf), value]);
    }
    return out.sort((a, b) => a[0] - b[0] || compare(a[2], b[2]));
  }
}
