import { sha256Digest } from "../../lib/sha";
import { binary, concat, IdentityError, unbinary } from "../../merge/identity";
import type { MergeScalar, Operation, Priority } from "../../merge/model";
import { ByteReader } from "../../merge/bytes";
import { Refusal } from "../../merge/refusal";
import { currency } from "../../merge/state";
import { decodeValue, encodeValue } from "../../merge/value";
import { comparePriority } from "../../merge/priority";
import { Held } from "./held";
import { Key, TAG } from "./key";
import type { Lookup } from "./lookup";
import { Finding, Tree, type TreeRead } from "./tree";
import { Window } from "./marks";
import { Measure } from "./measure";
import {
  decodeScalarText,
  idText,
  operationGroup,
  scalar,
  operationAt,
  operationOrdinal,
  scalarInsertion,
  scalarOffset,
  scalarText,
} from "../../merge/frame.js";
import { groupActor, groupAt, groupCounter } from "../../merge/identity.js";
import { Packer } from "./packer";
import { Unpacker } from "./unpacker";

const encoder = new TextEncoder();

/**
 * Bits of a key's hash per level: a key's level is its hash's leading zero bits over this, so one
 * key in `2 ** FANOUT` starts a page at each level and a page holds that many entries on average.
 */
const FANOUT = 5;
/** The key of the first page at every level, which no item starts. */
const START = "^";
/** Bytes of an item's hash that key the pages it starts; two that collide are a finding. */
const NAME = 6;
/**
 * Scalars one text item holds at most: an insertion is cut into items at every multiple of this
 * from its start, so a leaf holds a bounded share of the text however long one insertion is.
 */
const CHUNK = 256;
/**
 * JSON bytes of an element's value (`Measure.scalar`) past which its items do not carry it: a leaf
 * holds about `2 ** FANOUT` items, so this bounds a leaf's bytes, and a larger value is read from
 * its insert's values entry instead.
 */
const INLINE = 512;
/** Bytes of an operation's id and a scalar's id. */
const OPERATION = 26;
const SCALAR = 28;
const ORDER = encoder.encode("order\0");
/** The sides a mark is bounded at an anchor by: starting beside it, at it, or ending through it. */
const SIDES = ["s", "a", "e"] as const;
type Side = (typeof SIDES)[number];
/** What an element's entry holds, as its flags spell it. */
const INSERTED = 1;
const RETRACTED = 2;
const PLACED = 4;
/** What a leaf item carries past its id and height, as the flags its page spells it with. */
const RUN = 1;
const VALUE = 2;
const SHOWN = 4;
/** Its id follows the item before's: the next ordinal of its group, or the rest of its insertion. */
const NEXT = 8;
/** Its id is the first operation of the group after the item before's, by the same actor. */
const STEP = 16;
/** It was placed at the same height as the item before. */
const LEVEL = 32;
const HIDDEN = 64;
const ELEMENT = 128;
const MARKED = 256;
const SIZE = 512;
const HOMED = 1024;
/** Its value is not a string, and is kept in the merge value codec. */
const SHAPED = 2048;
const FLAGS = 4095;

/**
 * A container's top: its level, the digest its top page was read at, and whether any mark is
 * bounded in it, so an insertion into a text no mark has touched reads no bounds.
 */
interface Top {
  readonly level: number;
  readonly stored?: string;
  readonly marked?: true;
}

/** A priority as the order keeps it: the height its group was placed at, and its operation. */
type Stamp = readonly [string, string];

/**
 * Retracted offsets `[from, to)` of a run, and the retractions that named each of them, sorted by
 * identity: a mark's author held a retracted scalar unless it saw one of them.
 */
type Span = [number, number, readonly string[]];

interface Run {
  readonly op: string;
  readonly start: number;
  end: number;
  /** Retracted offsets, as sorted disjoint spans whose neighbours differ in their retractions. */
  hidden: Span[];
  /** The rendered scalars, in offset order. */
  text: string;
}

/** One item of a container's walk: a sequence placement, or a run of one text insertion. */
interface Item {
  readonly id: string;
  readonly height: string;
  items: number;
  shown: number;
  /** A placement's element, when it is not the placement itself (a move's). */
  readonly element?: string;
  /**
   * The element's value, when it fits `INLINE`: an insert carries its own, and a move carries its
   * element's while it renders it, so a rendered item holds what it renders.
   */
  value?: MergeScalar;
  /** The JSON bytes the element renders as, when the item renders it without carrying it. */
  size?: number;
  readonly run?: Run;
  /** The marks whose windows hold this item whole but not the page it sits in, sorted. */
  marks?: string[];
  /** The leaf this item was placed in, while a split keeps it in another: its spot's scope. */
  home?: string;
}

/** One child of an interior page: its key, digest, and subtree totals. */
interface Child {
  readonly key: string;
  /** Empty for a page this update made, until it is written. */
  digest: string;
  total: number;
  shown: number;
  /** The JSON bytes its rendered items add to the container's projection. */
  bytes: number;
  lowest: Stamp | null;
}

interface Page {
  readonly container: string;
  readonly level: number;
  readonly key: string;
  up: string | null;
  items: Item[];
  children: Child[];
  /** The marks whose windows hold this page's subtree whole but not its parent's, sorted. */
  marks: string[];
  /** The digest of the bytes it was read as; absent for a page this update made. */
  readonly stored?: string;
}

/** Placements of one element: the winning one, whether an insert introduces it, and retraction. */
interface Element {
  best: string | null;
  height: string | null;
  inserted: boolean;
  retracted: boolean;
}

/**
 * Where a placement sits: the leaf it was placed in (its home, which its operation's entry keeps),
 * the leaf it sits in now, and for an insert whose element a move or a retraction has touched,
 * that element's placements.
 */
interface Spot {
  readonly home: string;
  readonly leaf: string;
  readonly element?: Element;
}

/** What an operation's entry keeps of its place: a placement's spot, or a text insertion's runs. */
type Place =
  | { readonly kind: "home"; readonly home: string; readonly element?: Element }
  | { readonly kind: "runs"; readonly length: number; readonly starts: [number, string][] };

/** Where an item this order placed or moved now sits, and the home its spot is scoped under. */
interface Moved {
  readonly container: string;
  readonly leaf: string;
  readonly home: string;
  /** Whether a spot entry held it away from home before this order moved it. */
  readonly away: boolean;
}

/** One scalar of a text's walk: the insertion that wrote it, and what retracted it, if anything. */
export interface Unit {
  readonly scalar: string;
  readonly op: string;
  readonly retractions?: readonly string[];
}

/** An ordering operation names something the index does not hold: it cannot keep this history. */
export class Unindexable extends Error {}

/**
 * What a fold leaves of the order: the pages it writes, the values entries of its own it changes,
 * and the place each operation it moved or placed now holds.
 */
export interface OrderUpdate {
  readonly pages: ReadonlyMap<string, Uint8Array>;
  readonly entries: ReadonlyMap<string, Uint8Array | undefined>;
  readonly places: ReadonlyMap<string, Uint8Array>;
}

const priorityOf = ([height, op]: Stamp): Priority => {
  const group = operationGroup(op);
  return [BigInt(height), groupActor(group), groupCounter(group), BigInt(operationOrdinal(op))];
};
const below = (left: Stamp, right: Stamp) =>
  comparePriority(priorityOf(left), priorityOf(right)) < 0;
const lowest = (left: Stamp | null, right: Stamp | null): Stamp | null =>
  left === null ? right : right === null ? left : below(right, left) ? right : left;
const stampOf = (item: Item): Stamp => [item.height, item.run?.op ?? item.id];

/** A scalar as its insertion and offset. */
const scalarOf = (scalar: string): { op: string; offset: number } => {
  if (decodeScalarText(scalar) === undefined) throw new Unindexable(`scalar ${idText(scalar)}`);
  return { op: scalarInsertion(scalar), offset: scalarOffset(scalar) };
};

/** The offset of a run's `index`th rendered scalar. */
const offsetOf = (run: Run, index: number) => {
  let offset = run.start;
  let remaining = index;
  for (const [from, to] of run.hidden) {
    if (offset + remaining < from) break;
    remaining -= from - offset;
    offset = to;
  }
  return offset + remaining;
};

/** Rendered offsets among the first `count` of a run's offsets from its start. */
const shownBefore = (run: Run, count: number) => {
  const end = run.start + count;
  let hidden = 0;
  for (const [from, to] of run.hidden) {
    if (from >= end) break;
    hidden += Math.min(to, end) - from;
  }
  return count - hidden;
};

/** `marks` with `mark`, sorted and once. */
const sortedWith = (marks: readonly string[], mark: string): string[] =>
  marks.includes(mark) ? [...marks] : [...marks, mark].toSorted();

/** `spans` sorted, with neighbours that touch and share their retractions joined. */
const joined = (spans: readonly Span[]): Span[] => {
  const out: Span[] = [];
  for (const [from, to, by] of spans.toSorted((left, right) => left[0] - right[0])) {
    const last = out.at(-1);
    if (last !== undefined && last[1] === from && last[2].join() === by.join()) last[1] = to;
    else out.push([from, to, by]);
  }
  return out;
};

/** Of `offsets`, ascending, those `run` renders. */
const shownAmong = (run: Run, offsets: readonly number[]): number[] => {
  const out: number[] = [];
  let span = 0;
  for (const offset of offsets) {
    while ((run.hidden[span]?.[1] ?? Infinity) <= offset) span += 1;
    const at = run.hidden[span];
    if (at === undefined || offset < at[0]) out.push(offset);
  }
  return out;
};

/** `run`'s spans with each of `offsets`, ascending and once each, retracted by `retraction` too. */
const retractedAll = (run: Run, offsets: readonly number[], retraction: string): Span[] => {
  const out: Span[] = [];
  let next = 0;
  for (const [from, to, by] of run.hidden) {
    let at = from;
    for (; next < offsets.length && (offsets[next] ?? to) < to; next += 1) {
      const offset = offsets[next] ?? to;
      if (offset < from) {
        out.push([offset, offset + 1, [retraction]]);
        continue;
      }
      if (at < offset) out.push([at, offset, by]);
      out.push([offset, offset + 1, [...new Set([...by, retraction])].toSorted()]);
      at = offset + 1;
    }
    if (at < to) out.push([at, to, by]);
  }
  for (; next < offsets.length; next += 1) {
    const offset = offsets[next] ?? 0;
    out.push([offset, offset + 1, [retraction]]);
  }
  return joined(out);
};

/** The start of the run of `starts`, ascending, that holds `offset`. */
const homeOf = (starts: readonly (readonly [number, string])[], offset: number): number => {
  let low = 0;
  let high = starts.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((starts[middle]?.[0] ?? Infinity) <= offset) low = middle + 1;
    else high = middle;
  }
  return starts[low - 1]?.[0] ?? -1;
};

/** The retractions that named the scalar at `offset` of `run`, or `undefined` if it renders. */
const retractionsOf = (run: Run, offset: number): readonly string[] | undefined =>
  run.hidden.find(([from, to]) => offset >= from && offset < to)?.[2];

const runItem = (
  op: string,
  height: string,
  start: number,
  end: number,
  hidden: Span[],
  text: string,
): Item => {
  const items = end - start;
  return {
    id: scalarText(op, start),
    height,
    items,
    shown: items - hidden.reduce((total, [from, to]) => total + to - from, 0),
    run: { op, start, end, hidden, text },
  };
};

/**
 * The walk order of every sequence and text container, as the arena keeps it: each container's
 * placements and text runs, in the order `State` walks them, paged by rank. A placement lands
 * where `State`'s walk puts it: after its anchor, before the first item whose priority is lower
 * (every item between descends from a sibling that outranks it). A text insertion is cut into
 * runs of at most `CHUNK` scalars at fixed offsets, and a run splits where a later insertion
 * anchors inside it; each run keeps the text of its rendered scalars, so a range of the rendered
 * text reads the pages on the paths to it and nothing hidden or elsewhere.
 *
 * Pages form a B-tree over rank whose shape is a function of the item set alone: an item whose
 * identity hashes to level `k` starts a page at every level below `k`, so a page holds about
 * `2 ** FANOUT` entries, siblings in order share it, and a walk reads one page per level. Each
 * page is keyed by a hash of the item that starts it and names its parent; an interior page keeps
 * each child's digest, items, rendered items and lowest priority. The values index holds the
 * rest, so its root names the order too: the entry of each operation that places an item keeps
 * the leaf it was placed in, its home (a text insertion, each of its runs'), written once; an item
 * a split moved out of its home keeps its leaf in an `s` entry scoped under that home, which its
 * page names beside it; an insert's entry keeps its element's winning placement once a move or
 * retraction touches it (an `e` entry, for an element no insert in the container introduces), and
 * each container's top level and digest is an `o` entry. A rank costs one leaf and its
 * ancestors; an insertion, a split and a rendered count cost the pages on one path and the spots
 * of the items a split moves, under the homes they share.
 */
export class Order {
  /** The values-index tags whose entries are the order's, never an operation's. */
  static readonly tags: ReadonlySet<number> = new Set([TAG.top, TAG.element, TAG.bound, TAG.spot]);

  /** Whether `operation` changes a container's order. */
  static ordering(this: void, operation: Operation): boolean {
    switch (operation.type) {
      case "sequenceInsert":
      case "sequenceMove":
      case "sequenceRetract":
      case "textInsert":
      case "textRetract":
        return true;
      default:
        return false;
    }
  }

  /**
   * The values entries folding `operation` reads before it learns anything from the order: its
   * container's top, the place and element of what it anchors after or names, and a mark's own
   * entry.
   */
  static reads(this: void, operation: Operation): string[] {
    const place = (id: string) => Key.operation(id);
    switch (operation.type) {
      case "sequenceInsert":
      case "sequenceMove":
        return [
          Key.top(operation.containerId),
          ...(operation.afterPositionId === null ? [] : [place(operation.afterPositionId)]),
          ...(operation.type === "sequenceMove"
            ? [place(operation.elementId), Key.element(operation.containerId, operation.elementId)]
            : []),
        ];
      case "sequenceRetract":
        return [
          Key.top(operation.containerId),
          place(operation.elementId),
          Key.element(operation.containerId, operation.elementId),
        ];
      case "textInsert":
        return [
          Key.top(operation.containerId),
          ...(operation.afterScalarId === null
            ? []
            : [place(scalarOf(operation.afterScalarId).op)]),
        ];
      case "textRetract":
        return [
          Key.top(operation.containerId),
          ...operation.scalarIds.map((scalar) => place(scalarOf(scalar).op)),
        ];
      case "textMarkAssign":
      case "textMarkRetract":
        return [
          Key.top(operation.containerId),
          Key.mark(operation.containerId, operation.id),
          ...operation.scalarIds.map((scalar) => place(scalarOf(scalar).op)),
        ];
      default:
        return [];
    }
  }

  readonly #pages = new Map<string, Page>();
  readonly #dirty = new Set<Page>();
  readonly #entries = new Map<string, Uint8Array | undefined>();
  readonly #places = new Map<string, Uint8Array>();
  /**
   * The leaf each item this order placed or moved sits in, by item. A spot is written back only
   * when the order is flushed, so a judgment that walks a tail never reads the spots a split
   * moves.
   */
  readonly #moved = new Map<string, Moved>();
  /** Items this order placed: their entries keep the leaves they were placed in, their homes. */
  readonly #created = new Set<string>();
  /** Operations whose items this order placed: their values entries hold no place yet. */
  readonly #fresh = new Set<string>();
  /** Each container's top level, and the digest its top page was read at. */
  readonly #tops = new Map<string, Top | null>();
  readonly #names = new Map<string, { level: number; name: string }>();
  /** The windows of the marks this order placed, whose values entries are not written yet. */
  readonly #windows = new Map<string, Window>();

  constructor(
    private readonly values: Lookup,
    private readonly read: TreeRead,
  ) {}

  static #position(container: string, level: number, key: string) {
    return `${container}/${level}/${key}`;
  }

  /** An item's level, and the key of every page it starts: a prefix of its hash. */
  #name(id: string): { level: number; name: string } {
    const held = this.#names.get(id);
    if (held !== undefined) return held;
    const digest = sha256Digest(concat(ORDER, unbinary(id)));
    let zeros = 0;
    for (const byte of digest) {
      zeros += byte === 0 ? 8 : Math.clz32(byte) - 24;
      if (byte !== 0) break;
    }
    const named = { level: Math.floor(zeros / FANOUT), name: binary(digest.subarray(0, NAME)) };
    this.#names.set(id, named);
    return named;
  }

  /**
   * How `item`'s id follows the item before it on a page: `NEXT` when it is the next ordinal of
   * that item's group (a placement) or the rest of that item's insertion (a run), `STEP` when it
   * is the first operation of the same actor's next group, and `0` when it names itself.
   */
  static #follows(before: Item | undefined, item: Item): number {
    if (before === undefined || (before.run === undefined) !== (item.run === undefined)) return 0;
    const run = item.run;
    if (run === undefined) {
      if (item.id === Order.#next(before.id)) return NEXT;
      return item.id === Order.#step(before.id) ? STEP : 0;
    }
    if (before.run === undefined) return 0;
    if (item.id === scalarText(before.run.op, before.run.end)) return NEXT;
    return item.id === scalarText(Order.#step(before.run.op), 0) ? STEP : 0;
  }

  /** The id `#follows` spelled `NEXT` or `STEP` after `before`. */
  static #successor(
    this: void,
    before: Item,
    run: boolean,
    step: boolean,
    malformed: () => Finding,
  ): string {
    if (run !== (before.run !== undefined)) throw malformed();
    if (before.run === undefined) return step ? Order.#step(before.id) : Order.#next(before.id);
    return step
      ? scalarText(Order.#step(before.run.op), 0)
      : scalarText(before.run.op, before.run.end);
  }

  /** The operation after `operation` in its group. */
  static #next(this: void, operation: string): string {
    return operationAt(operationGroup(operation), operationOrdinal(operation) + 1);
  }

  /** The first operation of the group its actor wrote after `operation`'s. */
  static #step(this: void, operation: string): string {
    const group = operationGroup(operation);
    return operationAt(groupAt(groupActor(group), groupCounter(group) + 1n), 0);
  }

  /**
   * A page's key as a page or entry spells it: `START` as one byte, any other as its hash bytes,
   * and a run's home not placed yet (`""`, which a fold fills in before it flushes) as `3`.
   */
  static #packKey(page: Packer, key: string): void {
    if (key === START) page.byte(0);
    else if (key === "") page.byte(3);
    else if (key.length === NAME) page.byte(1).raw(unbinary(key));
    else throw new Finding("order key is malformed");
  }

  static #unpackKey(page: Unpacker, malformed: () => Finding, tag = page.byte()): string {
    if (tag === 0) return START;
    if (tag === 1) return binary(page.raw(NAME));
    if (tag === 3) return "";
    throw malformed();
  }

  /** An entry the order keeps in the values index, read by `read`; `malformed` names it. */
  static #entry<T>(bytes: Uint8Array, malformed: () => Finding, read: (entry: Unpacker) => T): T {
    const entry = new Unpacker(bytes, malformed);
    const value = read(entry);
    entry.end();
    return value;
  }

  /**
   * A page as bytes: its actors, its parent's key (or none, `2`), then a leaf's items or an
   * interior page's children, and its marks. An id it names (an item, an element, a mark, a
   * retraction, a child's lowest) is its actor's index among the page's actors and its counter,
   * ordinal and, for a scalar, offset: the ids and values an order holds, and little beside them.
   */
  static #encode(page: Page): Uint8Array {
    const body = new Packer();
    const id = (named: string, width = OPERATION) => {
      if (named.length !== width) throw new Finding("order id is malformed");
      body.id(named);
    };
    const ids = (named: readonly string[]) => {
      body.count(named.length);
      for (const each of named) id(each);
    };
    if (page.up === null) body.byte(2);
    else Order.#packKey(body, page.up);
    if (page.level === 0) {
      body.count(page.items.length);
      let before: Item | undefined;
      for (const item of page.items) {
        const { run } = item;
        const follows = Order.#follows(before, item);
        const height = BigInt(item.height);
        const rise = before === undefined ? height : height - BigInt(before.height);
        const flags =
          (run === undefined ? 0 : RUN) |
          (item.value === undefined ? 0 : VALUE) |
          (item.value === undefined || item.value.type === "string" ? 0 : SHAPED) |
          (run === undefined && item.shown === 1 ? SHOWN : 0) |
          follows |
          (before !== undefined && rise === 0n ? LEVEL : 0) |
          (run === undefined || run.hidden.length === 0 ? 0 : HIDDEN) |
          (item.element === undefined ? 0 : ELEMENT) |
          (item.marks === undefined || item.marks.length === 0 ? 0 : MARKED) |
          (item.size === undefined ? 0 : SIZE) |
          (item.home === undefined ? 0 : HOMED);
        body.count(flags);
        if (follows === 0) id(item.id, run === undefined ? OPERATION : SCALAR);
        if ((flags & LEVEL) === 0) body.counter(rise < 0n ? -2n * rise - 1n : 2n * rise);
        if (run === undefined) {
          if (item.element !== undefined) id(item.element);
          if (item.value?.type === "string") body.text(item.value.value);
          else if (item.value !== undefined) body.framed(encodeValue(currency(item.value)));
          if (item.size !== undefined) body.count(item.size);
        } else {
          body.count(run.end - run.start);
          if (run.hidden.length > 0) {
            body.count(run.hidden.length);
            for (const [from, to, by] of run.hidden) {
              body.count(from - run.start).count(to - from);
              ids(by);
            }
          }
          body.text(run.text);
        }
        if (item.marks !== undefined && item.marks.length > 0) ids(item.marks);
        if (item.home !== undefined) Order.#packKey(body, item.home);
        before = item;
      }
    } else {
      body.count(page.children.length);
      for (const { key, digest, total, shown, bytes, lowest } of page.children) {
        if (digest.length !== 32) throw new Finding("order child has no digest");
        Order.#packKey(body, key);
        body.raw(unbinary(digest)).count(total).count(shown).count(bytes);
        if (lowest === null) body.byte(0);
        else {
          body.byte(1).counter(BigInt(lowest[0]));
          id(lowest[1]);
        }
      }
    }
    ids(page.marks);
    return body.bytes;
  }

  /** A value an item carries in the merge value codec, as its page keeps a value not a string. */
  static #value(bytes: Uint8Array, malformed: () => Finding): MergeScalar {
    try {
      const reader = new ByteReader(bytes);
      const value = decodeValue(reader);
      if (reader.rest.length === 0) return scalar(value);
    } catch (error) {
      if (!(error instanceof Refusal || error instanceof IdentityError)) throw error;
    }
    throw malformed();
  }

  /** `value` when an item carries it: within `INLINE` bytes. */
  static #inline(value: MergeScalar): MergeScalar | undefined {
    return Measure.scalar(value) <= INLINE ? value : undefined;
  }

  static #decode(container: string, level: number, key: string, bytes: ArrayBuffer): Page {
    const malformed = () =>
      new Finding(`order page ${idText(Order.#position(container, level, key))}`);
    const view = new Uint8Array(bytes);
    const read = new Unpacker(view, malformed);
    const tag = read.byte();
    const up = tag === 2 ? null : Order.#unpackKey(read, malformed, tag);
    const op = () => read.operation();
    const scalarAt = () => read.scalar();
    const ops = () => Array.from({ length: read.count() }, op);
    const height = () => `${read.counter()}`;
    const page: Page = {
      container,
      level,
      key,
      up,
      items: [],
      children: [],
      marks: [],
      stored: Tree.digest(view),
    };
    if (level > 0) {
      for (let length = read.count(); length > 0; length -= 1) {
        const child = Order.#unpackKey(read, malformed);
        const digest = binary(read.raw(32));
        const total = read.count();
        const shown = read.count();
        const size = read.count();
        const lowest = read.byte();
        if (lowest > 1) throw malformed();
        page.children.push({
          key: child,
          digest,
          total,
          shown,
          bytes: size,
          lowest: lowest === 0 ? null : [height(), op()],
        });
      }
    } else {
      let before: Item | undefined;
      for (let length = read.count(); length > 0; length -= 1) {
        const flags = read.count();
        const run = (flags & RUN) !== 0;
        if (
          flags > FLAGS ||
          (flags & NEXT & STEP) !== 0 ||
          ((flags & (NEXT | STEP | LEVEL)) !== 0 && before === undefined) ||
          (run && (flags & (VALUE | SHAPED | SHOWN | ELEMENT | SIZE)) !== 0) ||
          (!run && (flags & HIDDEN) !== 0) ||
          ((flags & SHAPED) !== 0 && (flags & VALUE) === 0)
        )
          throw malformed();
        const name =
          before !== undefined && (flags & (NEXT | STEP)) !== 0
            ? Order.#successor(before, run, (flags & STEP) !== 0, malformed)
            : run
              ? scalarAt()
              : op();
        let at = before === undefined ? 0n : BigInt(before.height);
        if ((flags & LEVEL) === 0) {
          const rise = read.counter();
          at += rise % 2n === 0n ? rise / 2n : -(rise + 1n) / 2n;
        }
        if (at < 0n) throw malformed();
        let item: Item;
        if (!run) {
          const element = (flags & ELEMENT) === 0 ? undefined : op();
          let value: MergeScalar | undefined;
          if ((flags & SHAPED) !== 0) {
            value = Order.#value(read.framed(), malformed);
            if (value.type === "string") throw malformed();
          } else if ((flags & VALUE) !== 0) value = { type: "string", value: read.text() };
          const size = (flags & SIZE) === 0 ? undefined : read.count();
          if (value !== undefined && size !== undefined) throw malformed();
          item = {
            id: name,
            height: `${at}`,
            items: 1,
            shown: (flags & SHOWN) === 0 ? 0 : 1,
            ...(element === undefined ? {} : { element }),
            ...(value === undefined ? {} : { value }),
            ...(size === undefined ? {} : { size }),
          };
        } else {
          const { op: insertion, offset: start } = scalarOf(name);
          const end = start + read.count();
          const hidden =
            (flags & HIDDEN) === 0
              ? []
              : Array.from({ length: read.count() }, (): Span => {
                  const from = start + read.count();
                  return [from, from + read.count(), ops()];
                });
          item = runItem(insertion, `${at}`, start, end, hidden, read.text());
          if (
            item.items <= 0 ||
            end > 0xff_ff + 1 ||
            Array.from(item.run?.text ?? "").length !== item.shown
          ) {
            throw malformed();
          }
        }
        if ((flags & MARKED) !== 0) {
          const marks = ops();
          if (marks.length === 0) throw malformed();
          item.marks = marks;
        }
        if ((flags & HOMED) !== 0) item.home = Order.#unpackKey(read, malformed);
        page.items.push(item);
        before = item;
      }
    }
    page.marks = ops();
    read.end();
    return page;
  }

  async #place(key: string): Promise<Uint8Array | undefined> {
    if (this.#entries.has(key)) return this.#entries.get(key);
    return await this.values.get(key);
  }

  async #top(container: string): Promise<Top | null> {
    const held = this.#tops.get(container);
    if (held !== undefined) return held;
    const payload = await this.#place(Key.top(container));
    let top: Top | null = null;
    if (payload !== undefined) {
      const malformed = () => new Finding(`order top of ${idText(container)} is malformed`);
      top = Order.#entry(payload, malformed, (entry): Top => {
        const level = entry.count();
        const stored = binary(entry.raw(32));
        const marked = entry.byte();
        if (marked > 1) throw malformed();
        return { level, stored, ...(marked === 1 ? { marked: true } : {}) };
      });
    }
    this.#tops.set(container, top);
    return top;
  }

  async #topPage(container: string): Promise<Page | undefined> {
    const top = await this.#top(container);
    return top === null ? undefined : await this.#page(container, top.level, START);
  }

  #made(container: string, level: number, key: string, up: string | null): Page {
    const page: Page = { container, level, key, up, items: [], children: [], marks: [] };
    this.#pages.set(Order.#position(container, level, key), page);
    this.#dirty.add(page);
    return page;
  }

  async #page(container: string, level: number, key: string): Promise<Page> {
    const page = await this.#held(container, level, key);
    if (page === undefined) {
      throw new Finding(`order page ${idText(Order.#position(container, level, key))} is missing`);
    }
    return page;
  }

  /** The page at `level` keyed `key` if one is stored, checked against its parent's digest. */
  async #held(container: string, level: number, key: string): Promise<Page | undefined> {
    const position = Order.#position(container, level, key);
    const held = this.#pages.get(position);
    if (held !== undefined) return held;
    const bytes = (await this.read([[position, position]])).get(position);
    if (bytes === undefined) return undefined;
    const page = Order.#decode(container, level, key, bytes);
    this.#pages.set(position, page);
    const check = (named: string | undefined, digest: string | undefined) => {
      if (named !== undefined && named !== "" && digest !== undefined && named !== digest) {
        throw new Finding(`order page ${idText(position)} is corrupt`);
      }
    };
    if (page.up === null) {
      const top = await this.#top(container);
      if (top?.level !== level || key !== START)
        throw new Finding(`order page ${idText(position)} is loose`);
      check(top.stored, page.stored);
    } else {
      const parent = this.#pages.get(Order.#position(container, level + 1, page.up));
      check(parent?.children.find((child) => child.key === key)?.digest, page.stored);
    }
    for (const child of page.children) {
      check(
        child.digest,
        this.#pages.get(Order.#position(container, level - 1, child.key))?.stored,
      );
    }
    return page;
  }

  async #child(page: Page, child: Child): Promise<Page> {
    const below = await this.#page(page.container, page.level - 1, child.key);
    if (below.up !== page.key)
      throw new Finding(`order page ${idText(child.key)} names another parent`);
    return below;
  }

  async #parent(page: Page): Promise<{ parent: Page; at: number } | undefined> {
    if (page.up === null) return undefined;
    const parent = await this.#page(page.container, page.level + 1, page.up);
    const at = parent.children.findIndex(({ key }) => key === page.key);
    if (at < 0) throw new Finding(`order page ${idText(page.key)} is not its parent's`);
    return { parent, at };
  }

  static #sum(page: Page): { total: number; shown: number; bytes: number; lowest: Stamp | null } {
    let total = 0;
    let shown = 0;
    let bytes = 0;
    let least: Stamp | null = null;
    if (page.level === 0) {
      for (const item of page.items) {
        total += item.items;
        shown += item.shown;
        bytes += Order.#bytes(item);
        least = lowest(least, stampOf(item));
      }
    } else {
      for (const child of page.children) {
        total += child.total;
        shown += child.shown;
        bytes += child.bytes;
        least = lowest(least, child.lowest);
      }
    }
    return { total, shown, bytes, lowest: least };
  }

  /**
   * The JSON bytes an item adds to its container's projection: a run's rendered text, and a
   * rendered placement its element's value and separator.
   */
  static #bytes(item: Item): number {
    if (item.run !== undefined) return Measure.text(item.run.text);
    if (item.shown === 0) return 0;
    return item.value === undefined ? (item.size ?? 0) : Measure.element(item.value);
  }

  /** Mark `page` changed and carry its totals to every ancestor. */
  async #refresh(page: Page): Promise<void> {
    this.#dirty.add(page);
    for (let at = page; ;) {
      const found = await this.#parent(at);
      if (found === undefined) return;
      const child = found.parent.children[found.at];
      if (child === undefined) return;
      Object.assign(child, Order.#sum(at));
      this.#dirty.add(found.parent);
      at = found.parent;
    }
  }

  /** Items and rendered items before the item at `index` of `leaf` in the walk. */
  async #before(leaf: Page, index: number): Promise<{ items: number; shown: number }> {
    let items = 0;
    let shown = 0;
    for (const item of leaf.items.slice(0, index)) {
      items += item.items;
      shown += item.shown;
    }
    for (let at = leaf; ;) {
      const found = await this.#parent(at);
      if (found === undefined) return { items, shown };
      for (const child of found.parent.children.slice(0, found.at)) {
        items += child.total;
        shown += child.shown;
      }
      at = found.parent;
    }
  }

  /**
   * The item `id` in the leaf keyed `leaf` of `container`, and its index there: `undefined` when
   * that leaf does not hold it, as for an item of another container, which keys its own leaves.
   */
  async #found(
    container: string,
    leaf: string,
    id: string,
  ): Promise<{ page: Page; at: number } | undefined> {
    const page = await this.#held(container, 0, leaf);
    const at = page?.items.findIndex((item) => item.id === id) ?? -1;
    return page === undefined || at < 0 ? undefined : { page, at };
  }

  /** The place the operation `id` holds: this fold's, else what its values entry keeps. */
  async #placeOf(id: string): Promise<Uint8Array | undefined> {
    const held = this.#places.get(id);
    if (held !== undefined || this.#fresh.has(id)) return held;
    const payload = await this.values.get(Key.operation(id));
    return payload === undefined ? undefined : Held.place(payload, id);
  }

  /**
   * The leaf item `id` of `container` sits in, placed in `home`: where this order moved it, else
   * its home while that page holds it, else where its spot entry keeps it. Most items sit at home,
   * and their page is the one a caller reads next, so only an item a split moved reads a spot.
   */
  async #leafOf(container: string, id: string, home: string): Promise<string> {
    const moved = this.#moved.get(id);
    if (moved !== undefined) return moved.leaf;
    if ((await this.#found(container, home, id)) !== undefined) return home;
    const spot = await this.#place(Key.spot(container, home, id));
    if (spot === undefined)
      throw new Finding(`order item ${idText(id)} left ${idText(home)} without a spot`);
    const malformed = () => new Finding(`order spot of ${idText(id)} is malformed`);
    return Order.#entry(spot, malformed, (entry) => Order.#unpackKey(entry, malformed));
  }

  /**
   * A place as its operation's entry keeps it: a placement's home (`0`), with its element's
   * placements once a move or retraction touches it (`1`), or a text insertion's runs (`2`).
   */
  static #placed(this: void, place: Uint8Array, id: string): Place {
    const malformed = () => new Finding(`order place of ${idText(id)} is malformed`);
    return Order.#entry(place, malformed, (entry): Place => {
      const kind = entry.byte();
      if (kind === 2) {
        const length = entry.count();
        const starts = Array.from({ length: entry.count() }, (): [number, string] => [
          entry.count(),
          Order.#unpackKey(entry, malformed),
        ]);
        return { kind: "runs", length, starts };
      }
      if (kind > 1) throw malformed();
      const home = Order.#unpackKey(entry, malformed);
      if (kind === 0) return { kind: "home", home };
      const best = entry.operation();
      const height = `${entry.counter()}`;
      const retracted = entry.byte();
      if (retracted > 1) throw malformed();
      return {
        kind: "home",
        home,
        element: { best, height, inserted: true, retracted: retracted === 1 },
      };
    });
  }

  /** The spot a placement's operation keeps; `undefined` for any other operation. */
  async #spot(container: string, id: string): Promise<Spot | undefined> {
    const place = await this.#placeOf(id);
    const moved = this.#moved.get(id);
    if (place === undefined)
      return moved === undefined ? undefined : { home: moved.home, leaf: moved.leaf };
    const placed = Order.#placed(place, id);
    if (placed.kind === "runs") return undefined;
    return {
      home: placed.home,
      leaf: await this.#leafOf(container, id, placed.home),
      ...(placed.element === undefined ? {} : { element: placed.element }),
    };
  }

  #setSpot(id: string, { home, element }: Omit<Spot, "leaf">) {
    const place = new Packer().byte(element === undefined ? 0 : 1);
    Order.#packKey(place, home);
    if (element !== undefined) {
      if (element.best === null || element.height === null)
        throw new Finding(`order element of ${idText(id)} has no placement`);
      place
        .id(element.best)
        .counter(BigInt(element.height))
        .byte(element.retracted ? 1 : 0);
    }
    this.#places.set(id, place.bytes);
  }

  /** The placement `id` of `container`, if the order holds it. */
  async #placement(container: string, id: string) {
    const spot = await this.#spot(container, id);
    const found = spot === undefined ? undefined : await this.#found(container, spot.leaf, id);
    return found?.page.items[found.at]?.run === undefined ? found : undefined;
  }

  /** The insert of element `id` in `container`, if one introduces it there. */
  async #inserted(container: string, id: string) {
    const found = await this.#placement(container, id);
    const item = found?.page.items[found.at];
    return item === undefined || item.element !== undefined ? undefined : item;
  }

  async #runs(op: string): Promise<{ length: number; starts: [number, string][] } | undefined> {
    const payload = await this.#placeOf(op);
    if (payload === undefined) return undefined;
    const placed = Order.#placed(payload, op);
    if (placed.kind !== "runs") throw new Finding(`order runs of ${idText(op)} are malformed`);
    return { length: placed.length, starts: placed.starts };
  }

  #setRuns(op: string, length: number, starts: readonly [number, string][]) {
    const place = new Packer().byte(2).count(length).count(starts.length);
    for (const [start, home] of starts.toSorted(([left], [right]) => left - right))
      Order.#packKey(place.count(start), home);
    this.#places.set(op, place.bytes);
  }

  /**
   * Record that `item`, which sat in the leaf keyed `from`, now sits in `leaf`. Its home is the
   * leaf it was placed in, whichever update moves it later, so the index is the same however its
   * history is cut into updates.
   */
  #home(container: string, item: Item, from: string, leaf: string): void {
    const held = this.#moved.get(item.id);
    const home = item.home ?? held?.home ?? from;
    const away = held?.away ?? item.home !== undefined;
    if (home === leaf) delete item.home;
    else item.home = home;
    this.#moved.set(item.id, { container, leaf, home, away });
  }

  /**
   * The leaf where an item lands once `rank` items precede it — the one holding the item it
   * follows, since a page starts at the item that keys it; the first leaf at rank 0 — and the
   * index it takes there.
   */
  async #leafAt(container: string, rank: number): Promise<{ page: Page; at: number }> {
    let page = await this.#topPage(container);
    if (page === undefined) throw new Unindexable(`order of ${idText(container)} is empty`);
    // The last unit of the item the new one follows.
    let remaining = rank - 1;
    while (page.level > 0) {
      const child =
        remaining < 0
          ? page.children[0]
          : page.children.find((each) => {
              if (remaining < each.total) return true;
              remaining -= each.total;
              return false;
            });
      if (child === undefined)
        throw new Unindexable(`order rank ${rank} is past ${idText(container)}`);
      page = await this.#child(page, child);
    }
    if (remaining < 0) return { page, at: 0 };
    for (const [at, item] of page.items.entries()) {
      if (remaining >= item.items) {
        remaining -= item.items;
        continue;
      }
      if (remaining !== item.items - 1) {
        throw new Unindexable(`order rank ${rank} falls inside an item`);
      }
      return { page, at: at + 1 };
    }
    throw new Unindexable(`order rank ${rank} is past ${idText(container)}`);
  }

  /** Insert `item` so that `rank` items precede it, splitting a page at each level it starts one. */
  async #insert(container: string, rank: number, item: Item): Promise<void> {
    if ((await this.#top(container)) === null) {
      this.#made(container, 0, START, null);
      this.#tops.set(container, { level: 0 });
    }
    const marked = (await this.#top(container))?.marked;
    let { page, at } = await this.#leafAt(container, rank);
    page.items.splice(at, 0, item);
    const { level, name } = this.#name(item.id);
    const leaf = level > 0 ? name : page.key;
    const touched: Page[] = [page];
    for (let depth = 0; depth < level; depth += 1) {
      // Two items of one container whose names collide would key one page: never trusted.
      if ((await this.#held(container, depth, name)) !== undefined) {
        throw new Finding(
          `order page ${idText(Order.#position(container, depth, name))} is ended twice`,
        );
      }
      const right = this.#made(container, depth, name, page.up);
      // A mark holding a page whole holds each half of it.
      right.marks = [...page.marks];
      if (depth === 0) {
        right.items = page.items.splice(at);
        for (const moved of right.items) {
          if (moved !== item) this.#home(container, moved, page.key, name);
        }
      } else {
        right.children = page.children.splice(at);
        for (const child of right.children) {
          const moved = await this.#page(container, depth - 1, child.key);
          moved.up = name;
          this.#dirty.add(moved);
        }
      }
      let parent: Page;
      if (page.up === null) {
        parent = this.#made(container, depth + 1, START, null);
        parent.children.push({ key: page.key, digest: "", ...Order.#sum(page) });
        // A mark that held the old top holds the new one whole, so it moves up to it.
        parent.marks = page.marks;
        page.marks = [];
        right.marks = [];
        page.up = START;
        right.up = START;
        this.#tops.set(container, { level: depth + 1, ...(marked ? { marked } : {}) });
      } else parent = await this.#page(container, depth + 1, page.up);
      const index = parent.children.findIndex(({ key }) => key === page.key) + 1;
      parent.children.splice(index, 0, { key: name, digest: "", ...Order.#sum(right) });
      touched.push(right);
      page = parent;
      at = index;
    }
    this.#created.add(item.id);
    this.#home(container, item, leaf, leaf);
    for (const each of touched) await this.#refresh(each);
    // A split can leave a page whose every item or child a mark holds: it holds the page instead.
    for (const each of touched) await this.#lift(each);
  }

  /**
   * Hold on `page` itself every mark each of its items (or children) holds, so a mark is held only
   * where its parent is not held whole; carried up while the parent's every child then holds it.
   */
  async #lift(page: Page): Promise<void> {
    let lifted: Set<string>;
    if (page.level === 0) {
      lifted = Order.#common(page.items.map((item) => item.marks ?? []));
      if (lifted.size === 0) return;
      for (const item of page.items) {
        const marks = (item.marks ?? []).filter((mark) => !lifted.has(mark));
        item.marks = marks.length === 0 ? undefined : marks;
      }
    } else {
      const children = await Promise.all(page.children.map((child) => this.#child(page, child)));
      lifted = Order.#common(children.map((child) => child.marks));
      if (lifted.size === 0) return;
      for (const child of children) {
        child.marks = child.marks.filter((mark) => !lifted.has(mark));
        this.#dirty.add(child);
      }
    }
    const held = new Set(page.marks);
    const added = [...lifted].filter((mark) => !held.has(mark));
    page.marks = added.length === 0 ? [...page.marks] : [...page.marks, ...added].toSorted();
    this.#dirty.add(page);
    const parent = await this.#parent(page);
    if (parent !== undefined) await this.#lift(parent.parent);
  }

  /** The marks every one of `held` holds, met in one pass over each list. */
  static #common(this: void, held: readonly (readonly string[])[]): Set<string> {
    const [first, ...rest] = held;
    let common = new Set(first);
    for (const marks of rest) {
      if (common.size === 0) break;
      const next = new Set<string>();
      for (const mark of marks) if (common.has(mark)) next.add(mark);
      common = next;
    }
    return common;
  }

  /** The rank of the first item at or after `from` whose priority is below `stamp`. */
  async #firstBelow(container: string, from: number, stamp: Stamp): Promise<number> {
    const top = await this.#topPage(container);
    if (top === undefined) return 0;
    const search = async (page: Page, start: number): Promise<number | undefined> => {
      let at = start;
      if (page.level === 0) {
        for (const item of page.items) {
          if (at >= from && below(stampOf(item), stamp)) return at;
          at += item.items;
        }
        return undefined;
      }
      for (const child of page.children) {
        if (child.lowest !== null && below(child.lowest, stamp) && from < at + child.total) {
          const found = await search(await this.#child(page, child), at);
          if (found !== undefined) return found;
        }
        at += child.total;
      }
      return undefined;
    };
    return (await search(top, 0)) ?? Order.#sum(top).total;
  }

  /**
   * The rendered items of `container` from the `from`th on, `count` of them, as spans of the items
   * holding them: each item's rendered units past `skip`, `take` of them. Only the pages on the
   * paths to those items are read.
   */
  async #rendered(
    container: string,
    from: number,
    count: number,
  ): Promise<{ item: Item; skip: number; take: number }[]> {
    const out: { item: Item; skip: number; take: number }[] = [];
    let skip = from;
    let left = count;
    const visit = async (page: Page): Promise<void> => {
      if (page.level === 0) {
        for (const item of page.items) {
          if (left === 0) return;
          if (item.shown <= skip) {
            skip -= item.shown;
            continue;
          }
          const take = Math.min(item.shown - skip, left);
          out.push({ item, skip, take });
          skip = 0;
          left -= take;
        }
        return;
      }
      for (const child of page.children) {
        if (left === 0) return;
        if (child.shown <= skip) {
          skip -= child.shown;
          continue;
        }
        await visit(await this.#child(page, child));
      }
    };
    const top = await this.#topPage(container);
    if (count > 0 && top !== undefined) await visit(top);
    if (left > 0)
      throw new Unindexable(`order of ${idText(container)} renders fewer than ${from + count}`);
    return out;
  }

  /**
   * Hold the mark `mark` on the text `container` where its `window` holds the walk whole: the
   * highest pages and items inside it, an item boundary cut at each end. A mark naming only what
   * it names holds each named scalar alone. Each anchor it starts beside or ends through records
   * it (a `b` entry), so an insertion there finds the marks its place moves.
   */
  async place(
    container: string,
    mark: string,
    window: Window,
    named: readonly string[],
  ): Promise<void> {
    if (window.kind === "skip") return;
    this.#windows.set(mark, window);
    if (window.kind === "named") {
      for (const scalar of named) {
        const rank = await this.rank(container, scalar);
        if (rank === undefined) continue;
        await this.#bound(container, scalar, mark, "a");
        await this.#bound(container, scalar, mark, "e");
        await this.#cover(container, mark, rank, rank + 1, true);
      }
      return;
    }
    const [start, startHeld] = window.start;
    const [end, endHeld] = window.end;
    if (!startHeld) await this.#bound(container, start ?? START, mark, "s");
    if (startHeld && start !== null) await this.#bound(container, start, mark, "a");
    if (endHeld && end !== null) await this.#bound(container, end, mark, "e");
    const span = await window.ranks(this, container);
    if (span !== undefined) await this.#cover(container, mark, span[0], span[1], true);
  }

  /**
   * The marks of `container` bounded at `anchor`, each with how: starting beside it (`s`) or at it
   * (`a`), or ending through it (`e`).
   */
  async #bounds(container: string, anchor: string): Promise<[string, Side][]> {
    if ((await this.#top(container))?.marked !== true) return [];
    const payload = await this.#place(Key.bound(container, anchor));
    if (payload === undefined) return [];
    const malformed = () => new Finding(`order bounds of ${idText(anchor)} are malformed`);
    return Order.#entry(payload, malformed, (entry) =>
      Array.from({ length: entry.count() }, (): [string, Side] => {
        const mark = entry.operation();
        const side = SIDES[entry.byte()];
        if (side === undefined) throw malformed();
        return [mark, side];
      }),
    );
  }

  async #bound(container: string, anchor: string, mark: string, side: Side): Promise<void> {
    const top = await this.#top(container);
    if (top?.marked !== true) {
      // The top records that a mark is bounded here, so it is written however little else moved.
      if (top === null) this.#made(container, 0, START, null);
      else this.#dirty.add(await this.#page(container, top.level, START));
      this.#tops.set(container, { ...(top ?? { level: 0 }), marked: true });
    }
    const held = await this.#bounds(container, anchor);
    if (held.some(([each, at]) => each === mark && at === side)) return;
    const bounds: [string, Side][] = [...held, [mark, side]];
    bounds.sort(([left, a], [right, b]) =>
      left === right ? (a < b ? -1 : 1) : left < right ? -1 : 1,
    );
    const entry = new Packer().count(bounds.length);
    for (const [each, at] of bounds) entry.id(each).byte(SIDES.indexOf(at));
    this.#entries.set(Key.bound(container, anchor), entry.bytes);
  }

  /**
   * Hold (or, `add` false, release) `mark` over the units `[from, to)` of `container`: on each
   * page or item inside them whole whose parent is not. A page or item that holds a mark has no
   * descendant that does, so a release stops at a holder; below a page that holds it nowhere, an
   * insertion may have left it on the page's items, so a release looks there too.
   */
  async #cover(
    container: string,
    mark: string,
    from: number,
    to: number,
    add: boolean,
  ): Promise<void> {
    if (from >= to) return;
    if (add) {
      await this.#align(container, from);
      await this.#align(container, to);
    }
    const top = await this.#topPage(container);
    if (top !== undefined) await this.#hold(top, 0, from, to, mark, add);
  }

  /** Cut the run holding the units at `rank - 1` and `rank` there, so an item starts at `rank`. */
  async #align(container: string, rank: number): Promise<void> {
    if (rank <= 0 || rank >= (await this.total(container))) return;
    const unit = await this.#unit(container, rank - 1);
    if (decodeScalarText(unit) !== undefined) await this.#scalar(container, unit, true);
  }

  async #hold(
    page: Page,
    start: number,
    from: number,
    to: number,
    mark: string,
    add: boolean,
  ): Promise<void> {
    const whole = from <= start && start + Order.#sum(page).total <= to;
    const held = page.marks.includes(mark);
    if (add ? whole : held) {
      page.marks = add ? sortedWith(page.marks, mark) : page.marks.filter((each) => each !== mark);
      this.#dirty.add(page);
      return;
    }
    let at = start;
    if (page.level === 0) {
      for (const item of page.items) {
        if (from <= at && at + item.items <= to) {
          const marks = add
            ? sortedWith(item.marks ?? [], mark)
            : (item.marks ?? []).filter((each) => each !== mark);
          item.marks = marks.length === 0 ? undefined : marks;
          this.#dirty.add(page);
        }
        at += item.items;
      }
      return;
    }
    for (const child of page.children) {
      if (at < to && at + child.total > from) {
        await this.#hold(await this.#child(page, child), at, from, to, mark, add);
      }
      at += child.total;
    }
  }

  /** The marks held on `unit`'s path: its item's, and every page's above it. */
  async #holding(container: string, unit: string): Promise<{ item: string[]; pages: string[] }> {
    const found = await this.#scalar(container, unit, false);
    const item = found?.page.items[found.at];
    if (found === undefined || item === undefined) return { item: [], pages: [] };
    const pages = [...found.page.marks];
    for (
      let at = await this.#parent(found.page);
      at !== undefined;
      at = await this.#parent(at.parent)
    ) {
      pages.push(...at.parent.marks);
    }
    return { item: item.marks ?? [], pages };
  }

  /**
   * Carry the marks across an insertion of the items `placed` between the units `after` and
   * `before` (`null` at either edge): they lie inside every window holding `after` that does not
   * end through it, and every window starting beside `after`. A mark held on a page above them
   * whose window ends through `after` or starts at `before` no longer holds that page whole, and
   * one the items lie inside that holds no page above them (they may start a page of their own)
   * does not hold them yet: each is held again from its anchors, at what it holds whole.
   */
  async #carry(
    container: string,
    after: string | null,
    before: string | null,
    placed: readonly Item[],
  ): Promise<void> {
    const bounds = await this.#bounds(container, after ?? START);
    const through = new Set(bounds.flatMap(([mark, side]) => (side === "e" ? [mark] : [])));
    const at = before === null ? [] : await this.#bounds(container, before);
    const outside = new Set([
      ...through,
      ...at.flatMap(([mark, side]) => (side === "a" ? [mark] : [])),
    ]);
    const held = after === null ? undefined : await this.#holding(container, after);
    const inside = [
      ...[...(held?.item ?? []), ...(held?.pages ?? [])].filter((mark) => !through.has(mark)),
      ...bounds.flatMap(([mark, side]) => (side === "s" ? [mark] : [])),
    ];
    const recovered = new Set<string>();
    for (const item of placed) {
      const { pages } = await this.#holding(container, item.id);
      for (const mark of inside) if (!pages.includes(mark)) recovered.add(mark);
      for (const mark of pages) if (outside.has(mark)) recovered.add(mark);
    }
    for (const mark of recovered) await this.#recover(container, mark);
  }

  /** The window of `mark`: placed by this order, or as its values entry keeps it. */
  async #window(container: string, mark: string): Promise<Window> {
    const placed = this.#windows.get(mark);
    if (placed !== undefined) return placed;
    const payload = await this.values.get(Key.mark(container, mark));
    const held = payload === undefined ? undefined : Held.decode(payload)[0];
    if (held?.window === undefined) throw new Finding(`order mark ${idText(mark)} is not held`);
    return Window.decode(held.window);
  }

  /** Release `mark` from where it is held and hold it again from its window's anchors. */
  async #recover(container: string, mark: string): Promise<void> {
    const span = await (await this.#window(container, mark)).ranks(this, container);
    if (span === undefined) return;
    await this.#cover(container, mark, span[0], span[1], false);
    await this.#cover(container, mark, span[0], span[1], true);
  }

  /**
   * The rendered scalars of the text `container` from the `from`th on, `count` of them, each
   * with the marks held on its path. Only the pages on the paths to them are read.
   */
  async marked(
    container: string,
    from: number,
    count: number,
  ): Promise<{ scalar: string; op: string; marks: readonly string[] }[]> {
    const out: { scalar: string; op: string; marks: readonly string[] }[] = [];
    let skip = from;
    let left = count;
    const visit = async (page: Page, above: readonly string[]): Promise<void> => {
      const marks = [...above, ...page.marks];
      if (page.level === 0) {
        for (const item of page.items) {
          if (left === 0) return;
          if (item.shown <= skip) {
            skip -= item.shown;
            continue;
          }
          const take = Math.min(item.shown - skip, left);
          const { run } = item;
          if (run !== undefined) {
            const held = [...marks, ...(item.marks ?? [])];
            for (let at = 0; at < take; at += 1) {
              out.push({
                scalar: scalarText(run.op, offsetOf(run, skip + at)),
                op: run.op,
                marks: held,
              });
            }
          }
          skip = 0;
          left -= take;
        }
        return;
      }
      for (const child of page.children) {
        if (left === 0) return;
        if (child.shown <= skip) {
          skip -= child.shown;
          continue;
        }
        await visit(await this.#child(page, child), marks);
      }
    };
    const top = await this.#topPage(container);
    if (count > 0 && top !== undefined) await visit(top, []);
    if (left > 0)
      throw new Unindexable(`order of ${idText(container)} renders fewer than ${from + count}`);
    return out;
  }

  /** How many units `container` walks, rendered or not: scalars for a text. */
  async total(container: string): Promise<number> {
    const top = await this.#topPage(container);
    return top === undefined ? 0 : Order.#sum(top).total;
  }

  /** How many of the first `rank` units `container` walks render. */
  async shownBefore(container: string, rank: number): Promise<number> {
    let page = await this.#topPage(container);
    let remaining = rank;
    let shown = 0;
    while (page !== undefined && page.level > 0) {
      let next: Child | undefined;
      for (const child of page.children) {
        if (remaining < child.total) {
          next = child;
          break;
        }
        remaining -= child.total;
        shown += child.shown;
      }
      if (next === undefined) return shown;
      page = await this.#child(page, next);
    }
    for (const item of page?.items ?? []) {
      if (remaining <= 0) break;
      if (remaining >= item.items) {
        remaining -= item.items;
        shown += item.shown;
        continue;
      }
      shown +=
        item.run === undefined ? Math.min(item.shown, remaining) : shownBefore(item.run, remaining);
      remaining = 0;
    }
    return shown;
  }

  /** The rank of the scalar `scalar` among every unit `container` walks, rendered or not. */
  async rank(container: string, scalar: string): Promise<number | undefined> {
    const found = await this.#scalar(container, scalar, false);
    const run = found?.page.items[found.at]?.run;
    if (found === undefined || run === undefined) return undefined;
    return (await this.#before(found.page, found.at)).items + found.offset - run.start;
  }

  /**
   * The rank of each of `scalars` in the text `container` walks, and whether it renders; one the
   * text does not hold is absent. The scalars are read grouped by the insertion that wrote them
   * and the run item that holds them, so each insertion's runs, each leaf and the path above it
   * are read once, however many of the scalars they hold.
   */
  async placed(
    container: string,
    scalars: Iterable<string>,
  ): Promise<Map<string, { readonly rank: number; readonly shown: boolean }>> {
    const byOp = new Map<string, { scalar: string; offset: number }[]>();
    for (const scalar of scalars) {
      const { op, offset } = scalarOf(scalar);
      const wanted = byOp.get(op);
      if (wanted === undefined) byOp.set(op, [{ scalar, offset }]);
      else wanted.push({ scalar, offset });
    }
    const out = new Map<string, { rank: number; shown: boolean }>();
    const prefixes = new Map<Page, number[]>();
    for (const [op, wanted] of byOp) {
      const runs = await this.#runs(op);
      if (runs === undefined) continue;
      const byHome = new Map<
        number,
        { home: string; wanted: { scalar: string; offset: number }[] }
      >();
      // The wanted offsets ascending, merged against the run starts, ascending too: each
      // offset's home is the last start at or before it, found with one cursor over both.
      const { starts } = runs;
      let at = -1;
      for (const each of wanted.toSorted((left, right) => left.offset - right.offset)) {
        if (each.offset >= runs.length) break;
        while (at + 1 < starts.length && (starts[at + 1]?.[0] ?? Infinity) <= each.offset) at += 1;
        const home = starts[at];
        if (home === undefined) throw new Finding(`order runs of ${idText(op)} start past 0`);
        const grouped = byHome.get(home[0]);
        if (grouped === undefined) byHome.set(home[0], { home: home[1], wanted: [each] });
        else grouped.wanted.push(each);
      }
      for (const [start, { home, wanted: held }] of byHome) {
        const id = scalarText(op, start);
        const found = await this.#found(container, await this.#leafOf(container, id, home), id);
        const run = found?.page.items[found.at]?.run;
        if (found === undefined || run === undefined) continue;
        let prefix = prefixes.get(found.page);
        if (prefix === undefined) {
          const { items: before } = await this.#before(found.page, 0);
          prefix = [before];
          for (const item of found.page.items) prefix.push((prefix.at(-1) ?? 0) + item.items);
          prefixes.set(found.page, prefix);
        }
        const base = (prefix[found.at] ?? 0) - run.start;
        const offsets = held.map(({ offset }) => offset).toSorted((left, right) => left - right);
        const shown = new Set(shownAmong(run, offsets));
        for (const { scalar, offset } of held)
          out.set(scalar, { rank: base + offset, shown: shown.has(offset) });
      }
    }
    return out;
  }

  /**
   * The scalars of the text `container` walks from rank `from` up to `to`, rendered or not, in
   * walk order: each with the insertion that wrote it and, when retracted, the retractions that
   * named it. Only the pages on the paths to them are read.
   */
  async units(container: string, from: number, to: number): Promise<Unit[]> {
    const out: Unit[] = [];
    const visit = async (page: Page, start: number): Promise<void> => {
      let at = start;
      if (page.level === 0) {
        for (const item of page.items) {
          const { run } = item;
          if (run !== undefined && at + item.items > from && at < to) {
            for (let unit = Math.max(at, from); unit < Math.min(at + item.items, to); unit += 1) {
              const offset = run.start + unit - at;
              const retractions = retractionsOf(run, offset);
              out.push({
                scalar: scalarText(run.op, offset),
                op: run.op,
                ...(retractions === undefined ? {} : { retractions }),
              });
            }
          }
          at += item.items;
        }
        return;
      }
      for (const child of page.children) {
        if (at + child.total > from && at < to) await visit(await this.#child(page, child), at);
        at += child.total;
      }
    };
    const top = await this.#topPage(container);
    if (top !== undefined && from < to) await visit(top, 0);
    return out;
  }

  /** How many items `container` renders: scalars for a text. */
  async length(container: string): Promise<number> {
    const top = await this.#topPage(container);
    return top === undefined ? 0 : Order.#sum(top).shown;
  }

  /** The items `container` renders and the JSON bytes they add to its projection. */
  async size(container: string): Promise<{ items: number; bytes: number }> {
    const top = await this.#topPage(container);
    if (top === undefined) return { items: 0, bytes: 0 };
    const { shown, bytes } = Order.#sum(top);
    return { items: shown, bytes };
  }

  /**
   * The unit the order walks last, rendered or not: a scalar as `op/offset`, a placement by its
   * id; `null` for an empty container. What an insertion at the container's end follows.
   */
  async last(container: string): Promise<string | null> {
    const top = await this.#topPage(container);
    const total = top === undefined ? 0 : Order.#sum(top).total;
    return total === 0 ? null : await this.#unit(container, total - 1);
  }

  /**
   * The unit the order walks just before `anchor` (a scalar `op/offset`, or a placement), rendered
   * or not: what an insertion before `anchor` follows. `null` at the start; `undefined` where the
   * order does not hold `anchor`.
   */
  async preceding(
    container: string,
    anchor: string,
    text: boolean,
  ): Promise<string | null | undefined> {
    const found = text
      ? await this.#scalar(container, anchor, false)
      : await this.#placement(container, anchor).then((placed) =>
          placed === undefined ? undefined : { ...placed, offset: 0 },
        );
    const item = found?.page.items[found.at];
    if (found === undefined || item === undefined) return undefined;
    const within = item.run === undefined ? 0 : found.offset - item.run.start;
    const { items } = await this.#before(found.page, found.at);
    const rank = items + within;
    return rank === 0 ? null : await this.#unit(container, rank - 1);
  }

  /** The unit at `rank` among every unit the order walks, rendered or not. */
  async #unit(container: string, rank: number): Promise<string> {
    let page = await this.#topPage(container);
    let remaining = rank;
    while (page !== undefined && page.level > 0) {
      const child = page.children.find((each) => {
        if (remaining < each.total) return true;
        remaining -= each.total;
        return false;
      });
      if (child === undefined) break;
      page = await this.#child(page, child);
    }
    for (const item of page?.items ?? []) {
      if (remaining >= item.items) {
        remaining -= item.items;
        continue;
      }
      return item.run === undefined ? item.id : scalarText(item.run.op, item.run.start + remaining);
    }
    throw new Unindexable(`order rank ${rank} is past ${idText(container)}`);
  }

  /** The identities of the rendered items `from` onward, `count` of them. */
  async scalars(container: string, from: number, count: number): Promise<string[]> {
    return (await this.#rendered(container, from, count)).flatMap(({ item, skip, take }) => {
      const { run } = item;
      if (run === undefined) return [item.id];
      return Array.from({ length: take }, (_, at) => scalarText(run.op, offsetOf(run, skip + at)));
    });
  }

  /**
   * The elements the rendered placements of `container` from the `from`th on hold, `count` of
   * them, each with its value when its item carries it.
   */
  async elements(
    container: string,
    from: number,
    count: number,
  ): Promise<
    { readonly element: string; readonly placement: string; readonly value?: MergeScalar }[]
  > {
    return (await this.#rendered(container, from, count)).map(({ item }) => ({
      element: item.element ?? item.id,
      placement: item.id,
      ...(item.value === undefined ? {} : { value: item.value }),
    }));
  }

  /** The rendered text of `container` from its `from`th scalar on, `count` of them. */
  async text(container: string, from: number, count: number): Promise<string> {
    return (await this.#rendered(container, from, count))
      .map(({ item: { run }, skip, take }) =>
        run === undefined
          ? ""
          : Array.from(run.text)
              .slice(skip, skip + take)
              .join(""),
      )
      .join("");
  }

  /**
   * An element's placements: kept by its insert's spot, where an element no move or retraction
   * touched is implicit (its insert wins and renders), or, for an element no insert in this
   * container introduces, by an `e` entry.
   */
  async #element(container: string, id: string): Promise<Element> {
    const insert = await this.#inserted(container, id);
    if (insert !== undefined) {
      const spot = await this.#spot(container, id);
      return spot?.element ?? { best: id, height: insert.height, inserted: true, retracted: false };
    }
    const payload = await this.#place(Key.element(container, id));
    if (payload === undefined)
      return { best: null, height: null, inserted: false, retracted: false };
    const malformed = () => new Finding(`order element ${idText(id)} is malformed`);
    return Order.#entry(payload, malformed, (entry): Element => {
      const flags = entry.byte();
      if (flags > (INSERTED | RETRACTED | PLACED)) throw malformed();
      const placed = (flags & PLACED) !== 0;
      return {
        best: placed ? entry.operation() : null,
        height: placed ? `${entry.counter()}` : null,
        inserted: (flags & INSERTED) !== 0,
        retracted: (flags & RETRACTED) !== 0,
      };
    });
  }

  async #setElement(container: string, id: string, element: Element) {
    const spot =
      (await this.#inserted(container, id)) === undefined
        ? undefined
        : await this.#spot(container, id);
    if (spot !== undefined) {
      const implicit = element.best === id && !element.retracted;
      this.#setSpot(id, { home: spot.home, ...(implicit ? {} : { element }) });
      return;
    }
    const { best, height } = element;
    const placed = best !== null && height !== null;
    const entry = new Packer().byte(
      (element.inserted ? INSERTED : 0) |
        (element.retracted ? RETRACTED : 0) |
        (placed ? PLACED : 0),
    );
    if (placed) entry.id(best).counter(BigInt(height));
    this.#entries.set(Key.element(container, id), entry.bytes);
  }

  /** Render a placement exactly while it wins its element, the element is inserted and live. */
  async #show(container: string, placement: string | null, element: Element) {
    if (placement === null) return;
    const placed = await this.#placement(container, placement);
    const item = placed?.page.items[placed.at];
    if (placed === undefined || item === undefined) return;
    const shown = item.id === element.best && element.inserted && !element.retracted ? 1 : 0;
    if (item.shown === shown) return;
    item.shown = shown;
    if (item.element !== undefined) {
      const inserted = shown === 1 ? await this.#inserted(container, item.element) : undefined;
      if (inserted?.value === undefined) delete item.value;
      else item.value = inserted.value;
      if (inserted?.size === undefined) delete item.size;
      else item.size = inserted.size;
    }
    await this.#refresh(placed.page);
  }

  /** The run holding scalar `op/offset`, splitting it so the scalar ends its run when `split`. */
  async #scalar(
    container: string,
    scalar: string,
    split: boolean,
  ): Promise<{ page: Page; at: number; offset: number } | undefined> {
    const { op, offset } = scalarOf(scalar);
    const runs = await this.#runs(op);
    if (runs === undefined || offset >= runs.length) return undefined;
    let home: [number, string] | undefined;
    for (const each of runs.starts) if (each[0] <= offset) home = each;
    if (home === undefined) throw new Finding(`order runs of ${idText(op)} start past 0`);
    const id = scalarText(op, home[0]);
    const found = await this.#found(container, await this.#leafOf(container, id, home[1]), id);
    const item = found?.page.items[found.at];
    const run = item?.run;
    if (found === undefined || item === undefined || run === undefined) return undefined;
    if (!split || offset + 1 >= run.end) return { ...found, offset };
    const cut = offset + 1;
    const { items: rank } = await this.#before(found.page, found.at);
    const scalars = Array.from(run.text);
    const kept = shownBefore(run, cut - run.start);
    const tail = runItem(
      op,
      item.height,
      cut,
      run.end,
      run.hidden.flatMap(([from, to, by]): Span[] =>
        Math.max(from, cut) < to ? [[Math.max(from, cut), to, by]] : [],
      ),
      scalars.slice(kept).join(""),
    );
    if (item.marks !== undefined) tail.marks = [...item.marks];
    run.end = cut;
    run.text = scalars.slice(0, kept).join("");
    run.hidden = run.hidden.flatMap(([from, to, by]): Span[] =>
      from < Math.min(to, cut) ? [[from, Math.min(to, cut), by]] : [],
    );
    item.items = cut - run.start;
    item.shown = shownBefore(run, item.items);
    await this.#refresh(found.page);
    this.#setRuns(op, runs.length, [...runs.starts, [cut, ""]]);
    await this.#insert(container, rank + item.items, tail);
    const moved = await this.#found(container, await this.#leafOf(container, id, home[1]), id);
    if (moved === undefined) throw new Finding(`order run ${idText(item.id)} left its leaf`);
    return { ...moved, offset };
  }

  /** Apply one ordering operation of a group placed at `height` to its container's order. */
  async apply(operation: Operation, height: bigint): Promise<void> {
    const stamp: Stamp = [`${height}`, operation.id];
    switch (operation.type) {
      case "sequenceInsert":
      case "sequenceMove": {
        const container = operation.containerId;
        let after = 0;
        if (operation.afterPositionId !== null) {
          const anchor = await this.#placement(container, operation.afterPositionId);
          if (anchor === undefined)
            throw new Unindexable(`anchor ${idText(operation.afterPositionId)}`);
          after = (await this.#before(anchor.page, anchor.at)).items + 1;
        }
        const at = await this.#firstBelow(container, after, stamp);
        this.#fresh.add(operation.id);
        // An insert introduces its element: no earlier placement can name it, so it wins and
        // renders, and its element stays implicit.
        if (operation.type === "sequenceInsert" && operation.elementId === operation.id) {
          const value = Order.#inline(operation.value);
          await this.#insert(container, at, {
            id: operation.id,
            height: stamp[0],
            items: 1,
            shown: 1,
            ...(value === undefined ? { size: Measure.element(operation.value) } : { value }),
          });
          return;
        }
        await this.#insert(container, at, {
          id: operation.id,
          height: stamp[0],
          items: 1,
          shown: 0,
          element: operation.elementId,
        });
        const element: Element =
          operation.type === "sequenceInsert"
            ? { best: null, height: null, inserted: true, retracted: false }
            : await this.#element(container, operation.elementId);
        const previous = element.best;
        if (element.height === null || below([element.height, element.best ?? ""], stamp)) {
          element.best = operation.id;
          element.height = stamp[0];
        }
        await this.#setElement(container, operation.elementId, element);
        await this.#show(container, previous, element);
        await this.#show(container, element.best, element);
        return;
      }
      case "sequenceRetract": {
        const container = operation.containerId;
        const element = await this.#element(container, operation.elementId);
        element.retracted = true;
        await this.#setElement(container, operation.elementId, element);
        await this.#show(container, element.best, element);
        return;
      }
      case "textInsert": {
        const container = operation.containerId;
        const scalars = Array.from(operation.text);
        const { length } = scalars;
        if (length === 0) return;
        let after = 0;
        if (operation.afterScalarId !== null) {
          const anchor = await this.#scalar(container, operation.afterScalarId, true);
          if (anchor === undefined)
            throw new Unindexable(`anchor ${idText(operation.afterScalarId)}`);
          const item = anchor.page.items[anchor.at];
          after = (await this.#before(anchor.page, anchor.at)).items + (item?.items ?? 0);
        }
        const at = await this.#firstBelow(container, after, stamp);
        const previous = at === 0 ? null : await this.#unit(container, at - 1);
        const starts: [number, string][] = [];
        for (let start = 0; start < length; start += CHUNK) starts.push([start, ""]);
        this.#setRuns(operation.id, length, starts);
        this.#fresh.add(operation.id);
        const placed: Item[] = [];
        for (const [start] of starts) {
          const end = Math.min(length, start + CHUNK);
          const chunk = scalars.slice(start, end).join("");
          const item = runItem(operation.id, stamp[0], start, end, [], chunk);
          placed.push(item);
          await this.#insert(container, at + start, item);
        }
        const next =
          at + length < (await this.total(container))
            ? await this.#unit(container, at + length)
            : null;
        await this.#carry(container, previous, next, placed);
        return;
      }
      case "textRetract": {
        const container = operation.containerId;
        // Each run is rebuilt once for every offset of it the retraction names, and each leaf
        // refreshed once, so a retraction costs its scalars and the runs they fall in.
        const runs = new Map<string, { length: number; starts: [number, string][] } | undefined>();
        const groups = new Map<string, { scalar: string; offsets: Set<number> }>();
        for (const scalar of operation.scalarIds) {
          const { op, offset } = scalarOf(scalar);
          if (!runs.has(op)) runs.set(op, await this.#runs(op));
          const held = runs.get(op);
          if (held === undefined || offset >= held.length) continue;
          const key = `${op}:${homeOf(held.starts, offset)}`;
          const group = groups.get(key);
          if (group === undefined) groups.set(key, { scalar, offsets: new Set([offset]) });
          else group.offsets.add(offset);
        }
        const pages = new Set<Page>();
        for (const { scalar, offsets } of groups.values()) {
          const found = await this.#scalar(container, scalar, false);
          const item = found?.page.items[found.at];
          const run = item?.run;
          if (found === undefined || item === undefined || run === undefined) continue;
          const sorted = [...offsets].toSorted((left, right) => left - right);
          const removed = new Set(
            shownAmong(run, sorted).map((offset) => shownBefore(run, offset - run.start)),
          );
          if (removed.size > 0) {
            run.text = Array.from(run.text)
              .filter((_, index) => !removed.has(index))
              .join("");
            item.shown -= removed.size;
          }
          run.hidden = retractedAll(run, sorted, operation.id);
          pages.add(found.page);
        }
        for (const page of pages) await this.#refresh(page);
        return;
      }
      default:
        return;
    }
  }

  /**
   * Every page this order changed, with each digest carried to its parent and each container's
   * top, and every values entry it changed.
   */
  async flush(): Promise<OrderUpdate> {
    // An item a split moved keeps its leaf in a spot under its home, and its own entry is never
    // read; an item this order placed keeps its home in its own entry.
    for (const [id, { container, leaf, home, away }] of this.#moved) {
      if (home !== leaf || away) {
        const spot = new Packer();
        Order.#packKey(spot, leaf);
        this.#entries.set(Key.spot(container, home, id), home === leaf ? undefined : spot.bytes);
      }
      if (!this.#created.has(id)) continue;
      if (decodeScalarText(id) === undefined) {
        const spot = await this.#spot(container, id);
        if (spot !== undefined) this.#setSpot(id, { home, element: spot.element });
        continue;
      }
      const op = scalarInsertion(id);
      const runs = await this.#runs(op);
      const start = scalarOffset(id);
      if (runs !== undefined) {
        this.#setRuns(
          op,
          runs.length,
          runs.starts.map(([at, held]): [number, string] => [at, at === start ? home : held]),
        );
      }
    }
    const pages = new Map<string, Uint8Array>();
    const tops = new Map<string, Uint8Array>();
    for (const page of [...this.#dirty]) {
      for (
        let at = await this.#parent(page);
        at !== undefined;
        at = await this.#parent(at.parent)
      ) {
        this.#dirty.add(at.parent);
      }
    }
    for (const page of [...this.#dirty].toSorted((left, right) => left.level - right.level)) {
      const bytes = Order.#encode(page);
      const digest = Tree.digest(bytes);
      if (digest !== page.stored) {
        pages.set(Order.#position(page.container, page.level, page.key), bytes);
      }
      if (page.up === null) {
        const marked = (await this.#top(page.container))?.marked === true;
        tops.set(
          page.container,
          new Packer()
            .count(page.level)
            .raw(unbinary(digest))
            .byte(marked ? 1 : 0).bytes,
        );
        continue;
      }
      const found = await this.#parent(page);
      const child = found?.parent.children[found.at];
      if (found === undefined || child === undefined) continue;
      child.digest = digest;
    }
    for (const [container, top] of tops) this.#entries.set(Key.top(container), top);
    return { pages, entries: this.#entries, places: this.#places };
  }
}
