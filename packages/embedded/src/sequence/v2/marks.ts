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
 * An assignment finds its own key's stretches by the starts, a second view tree of one leaf a
 * stretch, `0x0C ‖ lp(key) ‖ scalar(first)` keyed `lp(key) ‖ scalar(first)`, ordered by key and
 * then by the rank of the stretch's first scalar, read off the order: a stab of the mark view would
 * step over every other key's stretch reaching into its range. It holds no rank, so an insert or a
 * removal moves none of its leaves; only a stretch whose first scalar changes moves its leaf, and
 * a stretch an insert cuts in two adds its right half's.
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
import { CLAIM, Digest, Grammar, MARK as LEAF, START } from "../digest";
import { ID, Id } from "../id";
import { Values } from "../values";
import type { Order } from "./order";
import { Assigned } from "./assigned";
import type { Leaf } from "./view";
import { View } from "./view";

/** Where a leaf's key starts in its bytes: after its tag, its two scalars and its length. */
const KEYED = 9 + 2 * ID;

/**
 * A stretch: visible ranks `from..to` holding `held` under its key, with its first and last
 * scalars where a stretch it was cut from already named them.
 */
interface Stretch {
  readonly from: number;
  readonly to: number;
  readonly held: Assigned;
  readonly first?: Id | undefined;
  readonly last?: Id | undefined;
}

/** A stretch a change meets: its leaf's index in the view, its key and its ranks. */
interface Found {
  readonly index: number;
  readonly key: string;
  readonly stretch: Stretch;
}

/** A key's stretches an insert cuts, or a removal leaves, to land once the order holds the change. */
export type Landing = (readonly [string, readonly Stretch[]])[];

/**
 * A segment of a key's marks as a change rewrites it: ranks `from..to`, what it holds, if anything,
 * and its first and last scalars where known.
 */
type Piece = [number, number, Assigned | undefined, Id | undefined, Id | undefined];

/** A stretch's leaf as it lands: where it starts, its key, and its first scalar, new to the starts or not. */
interface Landed {
  readonly start: number;
  readonly leaf: Leaf;
  readonly key: string;
  readonly first: Id;
  readonly fresh: boolean;
}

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
  constructor(
    public view: View,
    public starts: View,
  ) {}

  static empty(this: void, container: number): Marks {
    return new Marks(View.of(container, "marks"), View.of(container, "starts"));
  }

  clone(): Marks {
    return new Marks(this.view.clone(), this.starts.clone());
  }

  /** The marks a version's mark view and starts hold: nothing is read until a change or a render. */
  static open(this: void, view: View, starts: View): Marks {
    return new Marks(view, starts);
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

  /** `key`'s leaf for `stretch`, from scalar `first` to `last`, weighing `weight`. */
  static #leaf(this: void, key: string, stretch: Stretch, first: Id, last: Id, weight = 0): Marked {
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

  /** The stretch leaf `leaf` holds, starting at visible rank `start`. */
  static #stretch(this: void, start: number, leaf: Leaf): Stretch {
    const scalar = (at: number): Id => {
      const id = Id.decode(leaf.bytes.subarray(at, at + ID));
      if (id === undefined)
        throw new EmbeddedInvariantError("sequence: a mark leaf with no scalars");
      return id;
    };
    return {
      from: start,
      to: start + View.extent("marks", leaf),
      held: Marks.#held(leaf),
      first: scalar(1),
      last: scalar(1 + ID),
    };
  }

  /** The stretches of every key meeting visible ranks `low..high`, in the view's order: one stab of it. */
  #meeting(low: number, high: number): Found[] {
    return this.view
      .stab(low, high, () => true)
      .map(([index, start, leaf]) => ({
        index,
        key: Marks.#key(leaf),
        stretch: Marks.#stretch(start, leaf),
      }));
  }

  /** The visible rank of the first scalar a starts leaf's key ends with. */
  static #rank(this: void, order: Order, entry: Uint8Array): number {
    const id = Id.decode(entry.subarray(entry.length - ID));
    const spot = id === undefined ? undefined : order.locate(id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: a mark start not in the text");
    return spot.visible;
  }

  /**
   * The index in the starts of the first leaf at or past `name` (`lp(key)`) starting at `rank`: one
   * descent, ranking only the first scalars of `name`'s own leaves it compares against.
   */
  #seek(order: Order, name: Uint8Array, rank: number): number {
    return this.starts.search((entry) => {
      const named = Values.bytes(entry.subarray(0, entry.length - ID), name);
      return named === 0 ? Marks.#rank(order, entry) < rank : named < 0;
    });
  }

  /**
   * `key`'s stretches meeting visible ranks `low..high`, in rank order: its starts from the one
   * before `low`, each read off the mark view where it starts, so no other key's stretch is read.
   */
  #touching(order: Order, key: string, low: number, high: number): Found[] {
    const name = new Grammar().lp(Values.utf8(key)).bytes;
    const out: Found[] = [];
    const from = this.#seek(order, name, low);
    let at = Math.max(from - 1, 0);
    this.starts.walk(at, ({ key: entry }) => {
      const index = at;
      at += 1;
      if (Values.bytes(entry.subarray(0, entry.length - ID), name) !== 0) return index < from;
      const start = Marks.#rank(order, entry);
      if (start >= high) return false;
      const placed = this.view.place(
        start,
        new Grammar().raw(entry.subarray(entry.length - ID)).raw(name).bytes,
      );
      const held = this.#at(placed);
      if (held === undefined || held[0] + held[1].weight !== start)
        throw new EmbeddedInvariantError("sequence: a mark start the mark view does not hold");
      const stretch = Marks.#stretch(start, held[1]);
      if (stretch.to > low) out.push({ index: placed, key, stretch });
      return true;
    });
    return out;
  }

  /** `key` and scalar `first` as one string. */
  static #named(this: void, key: string, first: Id): string {
    return `${first.writer.hex}:${first.clock}:${key}`;
  }

  /** `key`'s starts leaf for first scalar `first`. */
  static #entry(this: void, key: string, first: Id): Marked {
    const name = new Grammar().lp(Values.utf8(key)).id(first).bytes;
    return new Marked(name, 0, new Grammar().byte(START).raw(name).bytes, undefined);
  }

  /**
   * The starts after a change: the leaves of `lifted` stretches no stretch of `kept` still starts
   * on leave, and those of `landed` stretches starting on a scalar none started on come in. Each is
   * found by one descent while the order ranks the scalars it names, and they are spliced in at
   * once (`View.rewrite`).
   */
  #restart(order: Order, lifted: readonly Found[], kept: Landing, landed: readonly Landed[]): void {
    const carried = new Set<string>();
    for (const [key, stretches] of kept)
      for (const { first } of stretches)
        if (first !== undefined) carried.add(Marks.#named(key, first));
    const edits: { from: number; to: number; leaves: Leaf[]; rank: number }[] = [];
    const gone: Uint8Array[] = [];
    for (const { key, stretch } of lifted) {
      const first = stretch.first;
      if (first === undefined || carried.has(Marks.#named(key, first))) continue;
      const at = this.#seek(order, new Grammar().lp(Values.utf8(key)).bytes, stretch.from);
      edits.push({ from: at, to: at + 1, leaves: [], rank: stretch.from });
      gone.push(Marks.#entry(key, first).key);
    }
    for (const { start, key, first, fresh } of landed) {
      if (!fresh) continue;
      const at = this.#seek(order, new Grammar().lp(Values.utf8(key)).bytes, start);
      edits.push({ from: at, to: at, leaves: [Marks.#entry(key, first)], rank: start });
    }
    if (edits.length === 0) return;
    edits.sort((x, y) => {
      if (x.from !== y.from || x.to !== y.to) return x.from - y.from || x.to - y.to;
      const p = x.leaves[0]?.key;
      const q = y.leaves[0]?.key;
      if (p === undefined || q === undefined) return 0;
      return (
        Values.bytes(p.subarray(0, p.length - ID), q.subarray(0, q.length - ID)) || x.rank - y.rank
      );
    });
    const took = this.starts
      .rewrite(edits)
      .map((leaf) => leaf.key)
      .sort((a, b) => Values.bytes(a, b));
    gone.sort((a, b) => Values.bytes(a, b));
    const matches = (key: Uint8Array, at: number): boolean => {
      const other = gone[at];
      return other !== undefined && Values.bytes(key, other) === 0;
    };
    if (took.length !== gone.length || !took.every(matches))
      throw new EmbeddedInvariantError("sequence: a mark start the starts do not hold");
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
  #change(lifted: readonly Found[], landed: readonly Landed[]): void {
    const edits: [number, number, (readonly [number, Leaf])[]][] = lifted.map((found) => [
      found.index,
      found.index + 1,
      [],
    ]);
    for (const { start, leaf } of landed) {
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
      if (last !== undefined && last[1] === piece[0] && same(last[2], piece[2])) {
        last[1] = piece[1];
        last[4] = piece[4];
      } else joined.push([...piece]);
    }
    const out: Stretch[] = [];
    for (const [from, to, held, first, last] of joined)
      if (held !== undefined) out.push({ from, to, held, first, last });
    return out;
  }

  /**
   * The leaves of `landing`'s stretches, each with the rank it starts at: an end scalar no stretch
   * named is read off the order, once a rank.
   */
  static #leaves(this: void, order: Order, landing: Landing): Landed[] {
    const read = new Map<number, Id>();
    const at = (rank: number): Id => {
      let id = read.get(rank);
      if (id === undefined) {
        id = order.seekVisible(rank)?.id;
        if (id === undefined) throw new EmbeddedInvariantError("sequence: a stretch past the text");
        read.set(rank, id);
      }
      return id;
    };
    const out: Landed[] = [];
    for (const [key, stretches] of landing)
      for (const stretch of stretches) {
        const first = stretch.first ?? at(stretch.from);
        const last = stretch.last ?? at(stretch.to - 1);
        out.push({
          start: stretch.from,
          leaf: Marks.#leaf(key, stretch, first, last),
          key,
          first,
          fresh: stretch.first === undefined,
        });
      }
    return out;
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
        { from: stretch.from, to: rank, held: stretch.held, first: stretch.first },
        { from: rank + len, to: stretch.to + len, held: stretch.held, last: stretch.last },
      ]),
    ]);
    const landed = Marks.#leaves(order, halves);
    this.#change([], landed);
    this.#restart(order, [], [], landed);
  }

  /**
   * Before visible ranks `from..to` are taken out: the stretches they touch, or that touch them,
   * leave the view, and those past them move back. Answers what is left of those that left, for
   * `removed` to land.
   */
  removing(order: Order, from: number, to: number): Landing {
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
      pieces.push([
        stretch.from,
        Math.min(stretch.to, from),
        stretch.held,
        stretch.first,
        stretch.to <= from ? stretch.last : undefined,
      ]);
      if (stretch.to > to)
        pieces.push([
          Math.max(stretch.from, to) - gone,
          stretch.to - gone,
          stretch.held,
          stretch.from >= to ? stretch.first : undefined,
          stretch.last,
        ]);
    }
    const left: Landing = [...keyed].map(
      ([key, pieces]) => [key, Marks.#stretches(pieces)] as const,
    );
    this.#restart(order, found, left, []);
    return left;
  }

  /** Visible ranks taken out, the order already without them: `left` lands. */
  removed(order: Order, left: Landing): void {
    const landed = Marks.#leaves(order, left);
    this.#change([], landed);
    this.#restart(order, [], [], landed);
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
    let touched: Found[] | undefined = this.#touching(order, key, Math.max(from - 1, 0), to + 1);
    for (const [low, high] of Marks.#unclaimed(touched, from, to)) {
      this.#set(order, low, high, key, held, touched);
      touched = undefined;
    }
  }

  /** The parts of visible ranks `from..to` where no claim of `touched` stands. */
  static #unclaimed(
    this: void,
    touched: readonly Found[],
    from: number,
    to: number,
  ): [number, number][] {
    const out: [number, number][] = [];
    let at = from;
    for (const { stretch } of touched) {
      if (stretch.held.claim === 0 || stretch.to <= from || stretch.from >= to) continue;
      if (stretch.from > at) out.push([at, stretch.from]);
      at = Math.min(stretch.to, to);
    }
    if (at < to) out.push([at, to]);
    return out;
  }

  /**
   * Visible ranks `from..to` of `order` hold `held` under `key` (nothing when none), `touched` the
   * stretches of `key` meeting them or beside them, when already found: those it finds past them
   * land again as they were.
   */
  #set(
    order: Order,
    from: number,
    to: number,
    key: string,
    held: Assigned | undefined,
    found?: readonly Found[],
  ): void {
    if (from >= to) return;
    const touched = found ?? this.#touching(order, key, Math.max(from - 1, 0), to + 1);
    const pieces: Piece[] = [[from, to, held, undefined, undefined]];
    for (const { stretch } of touched) {
      pieces.push([
        stretch.from,
        Math.min(stretch.to, from),
        stretch.held,
        stretch.first,
        stretch.to <= from ? stretch.last : undefined,
      ]);
      pieces.push([
        Math.max(stretch.from, to),
        stretch.to,
        stretch.held,
        stretch.from >= to ? stretch.first : undefined,
        stretch.last,
      ]);
    }
    const landing: Landing = [[key, Marks.#stretches(pieces)]];
    const landed = Marks.#leaves(order, landing);
    this.#change(touched, landed);
    this.#restart(order, touched, landing, landed);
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
