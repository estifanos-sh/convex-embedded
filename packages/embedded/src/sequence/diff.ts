/**
 * The write law ({@link DiffLaw}): the edits a written value authors against its base, per
 * kind, for the device's record and the deployment's compile alike, so model A compares bytes.
 * A list of plain values is its own identity: the k-th written occurrence of a value is the k-th
 * the base holds (by Convex's index key), then the list law runs over them. A written value that
 * would render past a Convex document's bounds is refused `limitExceeded` (`Fits`);
 * `recordCommands` bounds a device's record, not a diff. `crates/sequence/src/diff.rs` is the same
 * law, step for step.
 */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";
import { Fits } from "./fits";
import { Id, type Writer } from "./id";
import { Key } from "./key";
import { type Change, child, type Edit, minted, type Path } from "./op";
import { type Kind, Schema } from "./schema";
import { advance, scalars, type Text } from "./text/delta";
import { Values } from "./values";
import { Members } from "./v2/keyed";
import type { Leaf } from "./v2/view";
import type { Diff as DiffLaw, Omitted, Unwritten } from "../../../../docs/spec/fields/kinds.yaml";
import type { Removed } from "../../../../docs/spec/fields/log.yaml";

export interface Prose {
  render(): string;
  readonly rich: { render(): readonly Rendered[] } | undefined;
  readonly order: { pieces(from: number, to: number): Iterable<readonly [Id, number]> };
}

/**
 * What the write law reads of the base a write stands on, a container at a time by its path: a
 * field's own containers (`v2/field.ts`). An absent container reads as its kind's empty value.
 * `crates/sequence/src/diff.rs` `Base` is the same.
 */
export interface Base {
  readonly kind: Kind;
  /**
   * A text: its content, its marks as they render and the ids of its visible scalars, read where
   * the write touches them; none when the base holds no text there.
   */
  text(path: Path): Prose | undefined;
  count(path: Path): number;
  /** A cell's value, once one is assigned. */
  cell(path: Path): Value | undefined;
  /** A set's members as its leaves hold them, in order of their keys (their Convex index keys). */
  set(path: Path): readonly Leaf[];
  /** A map's plain keys. */
  map(path: Path): ReadonlyMap<string, Value>;
  /** Visit the items a list holds under `parent` (none: the list, or a tree's root), in order. */
  each(path: Path, parent: Id | undefined, visit: (item: Id) => void): void;
  /** Visit the values a plain-value list renders, in the order `each` gives its items. */
  values(path: Path, visit: (value: Value) => void): void;
  /**
   * Whether the container at `path` renders `written`, told without building anything: false
   * whenever it cannot tell cheaply, since then the law runs and finds the answer.
   */
  same(path: Path, written: Value): boolean;
  /** Whether item `item` of the list at `path` renders `written` but its `_id` and `children`. */
  sameItem(path: Path, item: Id, written: Value): boolean;
  /** {@link Unwritten} */
  unreached?(path: Path): boolean;
  /** {@link Omitted} */
  unset?(path: Path): boolean | undefined;
  /** {@link Removed} */
  removed?(): boolean;
}

/** A count of present slots below each slot. */
class Fenwick {
  readonly #tree: Int32Array;

  constructor(len: number) {
    this.#tree = new Int32Array(len + 1);
  }

  add(at: number, delta: number): void {
    for (let index = at + 1; index < this.#tree.length; index += index & -index)
      this.#tree[index] = (this.#tree[index] ?? 0) + delta;
  }

  /** Present slots before `at`. */
  before(at: number): number {
    let sum = 0;
    for (let index = at; index > 0; index -= index & -index) sum += this.#tree[index] ?? 0;
    return sum;
  }
}

/** No item: the root of a list or tree among the base's items, or no node among the written. */
const NONE = -1;

/** The longest strictly increasing run of `keys`, as indices (the earliest tail kept on ties). */
export function lis(keys: readonly number[]): number[] {
  const tails: number[] = [];
  const before = new Int32Array(keys.length).fill(NONE);
  keys.forEach((value, at) => {
    let low = 0;
    let high = tails.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((keys[tails[middle] ?? 0] ?? 0) < value) low = middle + 1;
      else high = middle;
    }
    before[at] = low === 0 ? NONE : (tails[low - 1] ?? NONE);
    if (low === tails.length) tails.push(at);
    else tails[low] = at;
  });
  const out: number[] = [];
  for (let at = tails.at(-1) ?? NONE; at !== NONE; at = before[at] ?? NONE) out.push(at);
  return out.reverse();
}

/**
 * The base's lists of one list or tree, read once: each item named by its index in `ids`, and
 * every list a reached parent holds laid end to end as those indices, with where each parent's
 * lies.
 */
class Lists {
  readonly ids: Id[] = [];
  readonly #index = new Map<string, number>();
  readonly #items: number[] = [];
  /** The items, once read. */
  #flat = new Int32Array(0);
  /** Where each item's own list lies in the items, once read: its start and end. */
  readonly #at: (readonly [number, number] | undefined)[] = [];
  #root: readonly [number, number] | undefined;

  static read(this: void, base: Base, path: Path, tree: boolean): Lists {
    const lists = new Lists();
    const parents: number[] = [NONE];
    for (;;) {
      const parent = parents.pop();
      if (parent === undefined) break;
      if (lists.#span(parent) !== undefined) continue;
      const start = lists.#items.length;
      base.each(path, lists.id(parent), (id) => {
        let item = lists.#index.get(id.key);
        if (item === undefined) {
          item = lists.ids.length;
          lists.#index.set(id.key, item);
          lists.ids.push(id);
          lists.#at.push(undefined);
        }
        lists.#items.push(item);
      });
      const span = [start, lists.#items.length] as const;
      if (parent === NONE) lists.#root = span;
      else lists.#at[parent] = span;
      if (tree)
        for (let at = start; at < lists.#items.length; at++) parents.push(lists.#items[at] ?? 0);
    }
    lists.#flat = Int32Array.from(lists.#items);
    return lists;
  }

  #span(parent: number): readonly [number, number] | undefined {
    return parent === NONE ? this.#root : this.#at[parent];
  }

  of(parent: number): Int32Array {
    const span = this.#span(parent);
    return this.#flat.subarray(span?.[0] ?? 0, span?.[1] ?? 0);
  }

  /** The id item `item` is, none for the root. */
  id(item: number): Id | undefined {
    return item === NONE ? undefined : this.ids[item];
  }

  find(id: Id): number | undefined {
    return this.#index.get(id.key);
  }
}

/**
 * A written node: the base item it names (`NONE` for one it places), its parent among the written
 * nodes (`NONE` for the root), and its value.
 */
interface Node {
  readonly id: number;
  readonly parent: number;
  readonly value: Value;
}

/**
 * Each written node's children, by its index (the root's under `NONE`), laid end to end in
 * pre-order.
 */
class Children {
  readonly #indices: Int32Array;
  /** Where each parent's children start: the root's at 0, node `i`'s at `i + 1`. */
  readonly #starts: Int32Array;

  constructor(nodes: readonly Node[]) {
    const starts = new Int32Array(nodes.length + 2);
    for (const node of nodes) starts[node.parent + 2] = (starts[node.parent + 2] ?? 0) + 1;
    for (let at = 1; at < starts.length; at++)
      starts[at] = (starts[at] ?? 0) + (starts[at - 1] ?? 0);
    const next = starts.slice();
    const indices = new Int32Array(nodes.length);
    nodes.forEach((node, index) => {
      const slot = node.parent + 1;
      const at = next[slot] ?? 0;
      indices[at] = index;
      next[slot] = at + 1;
    });
    this.#indices = indices;
    this.#starts = starts;
  }

  of(parent: number): Int32Array {
    const slot = parent + 1;
    return this.#indices.subarray(this.#starts[slot] ?? 0, this.#starts[slot + 1] ?? 0);
  }
}

/**
 * The written value's shape a list's layout reads, by item and by written node: each node's
 * children, the node each kept item is, and each reached item's parent.
 */
interface Shape {
  readonly written: Children;
  readonly kept: Int32Array;
  readonly parent: Int32Array;
  readonly reached: Uint8Array;
}

/** Whether the base's render reaches `item` under `parent`. */
const under = (shape: Shape, item: number, parent: number): boolean =>
  shape.reached[item] === 1 && shape.parent[item] === parent;

/**
 * The base's lists of one list or tree laid out for the moves into and out of them, one per list a
 * move or retraction touches: per gap between the items that stay in order, the written items that
 * land there, then the base's items there that leave or move. A slot is kept by item and by
 * written node, so every list shares one table of each.
 */
class Layouts {
  /** Each laid-out list's present slots, by its parent. */
  readonly by = new Map<number, Fenwick>();
  /** Each base item's slot in the list of its parent (`Shape.parent`). */
  readonly old: Int32Array;
  /** Each written node's slot in the list it lands in. */
  readonly fresh: Int32Array;
  /** The items each list keeps in order, marked under their parent. */
  readonly #anchor: Uint8Array;
  /** Scratch by item: its position in the list being laid out. */
  readonly #at: Int32Array;

  constructor(
    private readonly lists: Lists,
    private readonly nodes: readonly Node[],
    private readonly shape: Shape,
  ) {
    const count = lists.ids.length;
    this.old = new Int32Array(count);
    this.#anchor = new Uint8Array(count);
    this.#at = new Int32Array(count);
    this.fresh = new Int32Array(nodes.length);
  }

  anchored(item: number): boolean {
    return this.#anchor[item] === 1;
  }

  /** The slots of the list `parent` holds, laid out once. */
  slots(parent: number): Fenwick {
    this.lay(parent);
    const slots = this.by.get(parent);
    if (slots === undefined) throw new EmbeddedInvariantError("sequence: a list without a layout");
    return slots;
  }

  /**
   * Lay out the list `parent` holds in the base, once: per gap between the items it keeps in order
   * (the longest run the value keeps, `lis`), the written items there, the base's items there,
   * then the gap's anchor.
   */
  lay(parent: number): void {
    if (this.by.has(parent)) return;
    const { lists, nodes, shape } = this;
    const old = lists.of(parent);
    const index = parent === NONE ? NONE : (shape.kept[parent] ?? NONE);
    const written: Int32Array =
      parent !== NONE && index === NONE ? new Int32Array(0) : shape.written.of(index);
    // The items the value keeps where the base holds them, counted from either end, extend every
    // increasing run of the items between, and `lis` over the whole list picks them with its pick
    // over the items between, so only those are ranked.
    const held = (at: number, item: number): boolean => {
      const id = nodes[at]?.id ?? NONE;
      return id === item && under(shape, id, parent);
    };
    const limit = Math.min(written.length, old.length);
    let front = 0;
    while (front < limit && held(written[front] ?? 0, old[front] ?? 0)) front++;
    let back = 0;
    while (
      back < limit - front &&
      held(written[written.length - 1 - back] ?? 0, old[old.length - 1 - back] ?? 0)
    )
      back++;
    for (let at = 0; at < front; at++) this.#anchor[old[at] ?? 0] = 1;
    for (let at = old.length - back; at < old.length; at++) this.#anchor[old[at] ?? 0] = 1;
    for (let at = front; at < old.length - back; at++) this.#at[old[at] ?? 0] = at;
    const staying: number[] = [];
    for (const at of written.subarray(front, written.length - back)) {
      const id = nodes[at]?.id ?? NONE;
      if (id !== NONE && under(shape, id, parent)) staying.push(at);
    }
    const keys = staying.map((at) => this.#at[nodes[at]?.id ?? 0] ?? 0);
    for (const at of lis(keys)) this.#anchor[nodes[staying[at] ?? 0]?.id ?? 0] = 1;
    // An anchor of this list: one the value keeps in order under it, which only this list marks.
    const anchored = (item: number): boolean =>
      this.#anchor[item] === 1 && under(shape, item, parent);
    const slots = new Fenwick(old.length + written.length);
    let slot = 0;
    let freshAt = 0;
    let oldAt = 0;
    for (;;) {
      while (freshAt < written.length) {
        const at = written[freshAt] ?? 0;
        freshAt += 1;
        const id = nodes[at]?.id ?? NONE;
        if (id !== NONE && anchored(id)) break;
        this.fresh[at] = slot;
        slot += 1;
      }
      let closed = false;
      while (oldAt < old.length) {
        const item = old[oldAt] ?? 0;
        oldAt += 1;
        closed = anchored(item);
        slots.add(slot, 1);
        if (under(shape, item, parent)) this.old[item] = slot;
        slot += 1;
        if (closed) break;
      }
      if (!closed) break;
    }
    this.by.set(parent, slots);
  }
}

/** Whether `key` names a plain field of an item of `item`: not `_id`, `children` or a nested key. */
const plainKey = (item: Kind | undefined, key: string): boolean =>
  key !== "_id" &&
  key !== "children" &&
  (item === undefined || Schema.field(item, key) === undefined);

/** An item's plain fields: its value but `_id`, `children` and the keys its kind declares nested. */
export function plain(item: Kind | undefined, value: Value): Value {
  const fields = Values.object(value);
  const out: { [key: string]: Value } = {};
  if (fields === undefined) return out;
  for (const [key, held] of Values.entries(fields)) if (plainKey(item, key)) out[key] = held;
  return out;
}

const HIGH = 0xd800;
const LOW = 0xdc00;

/** Scalars as runs of consecutive ids, each joined onto the run before it when it continues it. */
class Covers {
  readonly runs: [Id, number][] = [];

  push(first: Id, len: number): void {
    if (len === 0) return;
    const last = this.runs.at(-1);
    if (last !== undefined && last[0].add(last[1] - 1).precedes(first)) last[1] += len;
    else this.runs.push([first, len]);
  }
}

/** The code point ending at UTF-16 offset `end` of `text`, and its width in units. */
function before(text: string, end: number): readonly [number, number] {
  const low = text.charCodeAt(end - 1);
  if (low >= LOW && low <= 0xdfff && end >= 2) {
    const high = text.charCodeAt(end - 2);
    if (high >= HIGH && high < LOW) return [text.codePointAt(end - 2) ?? low, 2];
  }
  return [low, 1];
}

/** The scalars `text` holds in `from..to`, a span that splits no surrogate pair. */
function count(text: string, from: number, to: number): number {
  let out = 0;
  for (let at = from; at < to; at++) {
    const code = text.charCodeAt(at);
    if (code >= HIGH && code < LOW && at + 1 < to) {
      const next = text.charCodeAt(at + 1);
      if (next >= LOW && next <= 0xdfff) at++;
    }
    out++;
  }
  return out;
}

const leading = (unit: number): boolean => unit >= HIGH && unit < LOW;
const trailing = (unit: number): boolean => unit >= LOW && unit <= 0xdfff;

/**
 * A text's base against its written value: their lengths in scalars, the scalars they share at
 * either end, and the written window between, as UTF-16 offsets into the written text. Read off
 * the two strings as they stand, so the write law copies neither, each shared end read once and
 * only the windows counted. `diff.rs` `Trim` is the same.
 */
class Trim {
  private constructor(
    readonly old: number,
    readonly fresh: number,
    readonly prefix: number,
    readonly suffix: number,
    readonly from: number,
    readonly to: number,
  ) {}

  static of(this: void, base: string, written: string): Trim {
    let prefix = 0;
    let at = 0;
    let from = 0;
    while (at < base.length && from < written.length) {
      const held = base.codePointAt(at) ?? 0;
      if (held !== written.codePointAt(from)) break;
      const width = held > 0xffff ? 2 : 1;
      at += width;
      from += width;
      prefix++;
    }
    let suffix = 0;
    let end = base.length;
    let to = written.length;
    while (end > at && to > from) {
      const [held, width] = before(base, end);
      const [wrote, size] = before(written, to);
      if (held !== wrote) break;
      end -= width;
      to -= size;
      suffix++;
    }
    const shared = prefix + suffix;
    return new Trim(
      shared + count(base, at, end),
      shared + count(written, from, to),
      prefix,
      suffix,
      from,
      to,
    );
  }

  /** The window between the shared ends: one delete, then one insert, at the prefix's rank. */
  changes(written: string): Change[] {
    const changes: Change[] = [];
    const removed = this.old - this.prefix - this.suffix;
    if (removed > 0) changes.push({ kind: "delete", rank: this.prefix, len: removed });
    if (this.to > this.from)
      changes.push({ kind: "insert", rank: this.prefix, text: written.slice(this.from, this.to) });
    return changes;
  }
}

/**
 * A text's base against its written value by UTF-16 units, as the deployment's compile reads them:
 * the units they share at either end, stepped back off a split surrogate pair; the scalars before
 * the window, in the base's window, in the written window and after it; and the written text's JSON
 * length (`Fits`). Each shared end is read once, the JSON measured as it is, and only the windows
 * counted.
 */
class Hunk {
  private constructor(
    readonly prefix: number,
    readonly suffix: number,
    readonly rank: number,
    readonly removed: number,
    readonly inserted: number,
    readonly after: number,
    readonly json: number,
  ) {}

  static of(this: void, base: string, written: string): Hunk {
    let json = 2;
    let prefix = 0;
    let rank = 0;
    let previous = NaN;
    let ahead = NaN;
    let unit = written.length > 0 ? written.charCodeAt(0) : NaN;
    while (prefix < base.length && prefix < written.length && base.charCodeAt(prefix) === unit) {
      const next = prefix + 1 < written.length ? written.charCodeAt(prefix + 1) : NaN;
      json += Fits.unit(unit, previous, next);
      if (!(trailing(unit) && leading(previous))) rank++;
      ahead = previous;
      previous = unit;
      unit = next;
      prefix++;
    }
    if (prefix > 0 && leading(previous)) {
      json -= Fits.unit(previous, ahead, unit);
      rank--;
      prefix--;
      unit = previous;
      previous = ahead;
    }
    let suffix = 0;
    let after = 0;
    let following = NaN;
    let behind = NaN;
    let last = written.length > prefix ? written.charCodeAt(written.length - 1) : NaN;
    while (
      suffix < base.length - prefix &&
      suffix < written.length - prefix &&
      base.charCodeAt(base.length - 1 - suffix) === last
    ) {
      const at = written.length - 2 - suffix;
      const next = at >= 0 ? written.charCodeAt(at) : NaN;
      json += Fits.unit(last, next, following);
      if (!(trailing(last) && leading(next))) after++;
      behind = following;
      following = last;
      last = next;
      suffix++;
    }
    if (suffix > 0 && trailing(following)) {
      json -= Fits.unit(following, last, behind);
      if (!leading(last)) after--;
      suffix--;
      last = following;
      following = behind;
    }
    const to = written.length - suffix;
    let inserted = 0;
    for (let at = prefix, prior = previous, held = unit; at < to; at++) {
      const next = at + 1 < to ? written.charCodeAt(at + 1) : following;
      json += Fits.unit(held, prior, next);
      if (!(trailing(held) && leading(prior) && at > prefix)) inserted++;
      prior = held;
      held = next;
    }
    return new Hunk(
      prefix,
      suffix,
      rank,
      scalars(base, prefix, base.length - suffix),
      inserted,
      after,
      json,
    );
  }

  /** One delete of the base's window, then one insert of the written one, at the prefix's rank. */
  changes(written: string): Text[] {
    const changes: Text[] = [];
    if (this.removed > 0) changes.push({ kind: "delete", rank: this.rank, len: this.removed });
    if (written.length - this.suffix > this.prefix)
      changes.push({
        kind: "insert",
        rank: this.rank,
        text: written.slice(this.prefix, written.length - this.suffix),
      });
    return changes;
  }
}

/** A stretch of one mark key's value: `[from, to)` and its value. */
type Stretch = readonly [number, number, Value];

/** A rendered mark: `[from, to, key, value]`. */
export type Rendered = readonly [number, number, string, Value];

/** The value `stretches` (disjoint, by `from`) hold at each of a run of rising positions. */
class Painted {
  #at = 0;

  constructor(private readonly stretches: readonly Stretch[]) {}

  at(position: number): Value | undefined {
    const stretches = this.stretches;
    while ((stretches[this.#at]?.[1] ?? Number.POSITIVE_INFINITY) <= position) this.#at++;
    const stretch = stretches[this.#at];
    return stretch !== undefined && stretch[0] <= position ? stretch[2] : undefined;
  }
}

/**
 * One key's written marks, a later one over an earlier where they overlap, as disjoint stretches by
 * `from`: a sweep over their ends, the latest mark open at each holding it.
 */
function painted(marks: readonly (readonly [number, number, Value, number])[]): Stretch[] {
  const ends: (readonly [number, number])[] = [];
  for (const [from, to, , order] of marks)
    if (from < to) {
      ends.push([from, order]);
      ends.push([to, -1 - order]);
    }
  ends.sort((a, b) => a[0] - b[0]);
  const open = new Set<number>();
  const heap: number[] = [];
  const push = (order: number): void => {
    heap.push(order);
    for (let at = heap.length - 1; at > 0;) {
      const up = (at - 1) >> 1;
      if ((heap[up] ?? 0) >= (heap[at] ?? 0)) break;
      [heap[up], heap[at]] = [heap[at] ?? 0, heap[up] ?? 0];
      at = up;
    }
  };
  const pop = (): void => {
    const last = heap.pop();
    if (last === undefined || heap.length === 0) return;
    heap[0] = last;
    for (let at = 0; ;) {
      const left = 2 * at + 1;
      const right = left + 1;
      let top = at;
      if (left < heap.length && (heap[left] ?? 0) > (heap[top] ?? 0)) top = left;
      if (right < heap.length && (heap[right] ?? 0) > (heap[top] ?? 0)) top = right;
      if (top === at) break;
      [heap[top], heap[at]] = [heap[at] ?? 0, heap[top] ?? 0];
      at = top;
    }
  };
  const byOrder = new Map<number, readonly [number, number, Value, number]>();
  for (const mark of marks) byOrder.set(mark[3], mark);
  const out: Stretch[] = [];
  for (let at = 0; at < ends.length;) {
    const position = ends[at]?.[0] ?? 0;
    for (; at < ends.length && ends[at]?.[0] === position; at++) {
      const order = ends[at]?.[1] ?? 0;
      if (order >= 0) {
        open.add(order);
        push(order);
      } else open.delete(-1 - order);
    }
    while (heap.length > 0 && !open.has(heap[0] ?? 0)) pop();
    const next = ends[at]?.[0];
    const top = heap[0];
    if (next !== undefined && next > position && top !== undefined) {
      const value = byOrder.get(top)?.[2] ?? null;
      const last = out.at(-1);
      if (last !== undefined && last[1] === position && last[2] === value)
        out[out.length - 1] = [last[0], next, value];
      else out.push([position, next, value]);
    }
  }
  return out;
}

/** A mark's character offset: a nonnegative integral number. */
function index(value: Value | undefined): number {
  if (typeof value === "number" && Number.isInteger(value) && value >= 0 && value < 2 ** 32)
    return value;
  throw new EmbeddedInvalidArgumentError(
    "a mark's from and to are character offsets: nonnegative integers",
  );
}

export class Diff {
  readonly edits: Edit[] = [];

  private constructor(
    private readonly base: Base,
    private readonly writer: Writer,
    private clock: number,
  ) {}

  /** The edits `written` authors against `base`'s root, minting `writer`'s clock from `clock`. */
  static edits(base: Base, written: Value, writer: Writer, clock: number): Edit[] {
    Fits.check(base.kind, written);
    const diff = new Diff(base, writer, clock);
    const empty = Schema.empty(base.kind);
    const removed = base.removed?.() === true;
    if (written === null && empty !== undefined) {
      diff.#container([], empty, false);
      if (!removed) diff.#push(Schema.presence, { kind: "clear" });
    } else {
      diff.#container([], written, false);
      if (
        empty !== undefined &&
        Values.equal(written, empty) &&
        (removed || base.unreached?.([]) === true)
      )
        diff.#push(Schema.presence, { kind: "cell", value: null });
    }
    return diff.edits;
  }

  /**
   * A text field's write against its base: the changes at its root, or `limitExceeded` for a text
   * past the document bound (`Fits`). It compares UTF-16 units and steps back off a split surrogate
   * pair, so it allocates only the window.
   */
  static textChanges(base: string, written: string): Text[] {
    const hunk = Hunk.of(base, written);
    Fits.text(hunk.json);
    return hunk.changes(written);
  }

  /**
   * A rich text's write against its base on the v2 engine ({@link DiffLaw}): the text's hunk,
   * then per key in key order each maximal run of the written text's scalars whose written mark
   * differs from what renders there after the hunk (the base's marks on the scalars it keeps, none
   * on those it inserts): a mark of the written value, absent where it retracts. `base` is the
   * held `{ text, marks }` as it renders, each mark `{ from, to, key, value }` over its scalars.
   */
  static richChanges(base: Value | undefined, value: Value | undefined): Change[] {
    const written = value ?? { marks: [], text: "" };
    Fits.check({ kind: "rich" }, written);
    if (Values.object(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const text = Values.text(Values.get(written, "text"));
    const hunk = Hunk.of(Values.text(Values.get(base ?? {}, "text")), text);
    const changes: Change[] = hunk.changes(text);
    const old = hunk.rank + hunk.removed + hunk.after;
    const fresh = hunk.rank + hunk.inserted + hunk.after;
    const prefix = changes.length > 0 ? hunk.rank : old;
    const suffix = old - prefix - hunk.removed;
    const held = Values.items(Values.get(base ?? {}, "marks")).flatMap((mark): Rendered[] => {
      const fields = Values.object(mark);
      return fields === undefined
        ? []
        : [
            [
              Number(fields.from),
              Number(fields.to),
              typeof fields.key === "string" ? fields.key : "",
              fields.value ?? null,
            ],
          ];
    });
    for (const [from, to, key, value] of Diff.#marked([old, fresh, prefix, suffix], held, written))
      changes.push({ kind: "mark", from, to, key, value, covers: [] });
    return changes;
  }

  /**
   * Per key in key order, each maximal run of the written text whose written mark differs from
   * what renders there after the window `old, fresh, prefix, suffix` (the base's mark on a kept
   * scalar, none on an inserted one): `[from, to, key, value]`, computed over the marks'
   * stretches so it costs the marks a logarithm each, never the text. `diff.rs` `marked` is the
   * same.
   */
  static #marked(
    [old, fresh, prefix, suffix]: readonly [number, number, number, number],
    held: readonly Rendered[],
    written: Value,
  ): [number, number, string, Value | undefined][] {
    const shown = new Map<string, Stretch[]>();
    const kept = old - suffix;
    const shift = fresh - old;
    for (const [from, to, key, value] of held) {
      let stretches = shown.get(key);
      if (stretches === undefined) shown.set(key, (stretches = []));
      if (from < prefix && from < Math.min(to, prefix))
        stretches.push([from, Math.min(to, prefix), value]);
      if (to > kept && Math.max(from, kept) < to)
        stretches.push([Math.max(from, kept) + shift, to + shift, value]);
    }
    const marks = new Map<string, (readonly [number, number, Value, number])[]>();
    Values.items(Values.get(written, "marks")).forEach((mark, order) => {
      const key = Values.text(Values.get(mark, "key"));
      let list = marks.get(key);
      if (list === undefined) marks.set(key, (list = []));
      list.push([
        index(Values.get(mark, "from")),
        Math.min(index(Values.get(mark, "to")), fresh),
        Values.get(mark, "value") ?? null,
        order,
      ]);
    });
    const out: [number, number, string, Value | undefined][] = [];
    const keys = [...new Set([...shown.keys(), ...marks.keys()])].sort(Values.compare);
    for (const key of keys) {
      const has = shown.get(key) ?? [];
      const want = painted(marks.get(key) ?? []);
      const cuts = new Set<number>([0, fresh]);
      for (const [from, to] of [...has, ...want]) {
        cuts.add(Math.min(from, fresh));
        cuts.add(Math.min(to, fresh));
      }
      const sorted = [...cuts].sort((a, b) => a - b);
      const [hasAt, wantAt] = [new Painted(has), new Painted(want)];
      let run: [number, number, Value | undefined] | undefined;
      const flush = (): void => {
        if (run !== undefined) out.push([run[0], run[1], key, run[2]]);
        run = undefined;
      };
      for (let at = 0; at + 1 < sorted.length; at++) {
        const from = sorted[at] ?? 0;
        const to = sorted[at + 1] ?? 0;
        const wants = wantAt.at(from);
        if (Values.equal(wants, hasAt.at(from))) {
          flush();
          continue;
        }
        if (run !== undefined && Values.equal(run[2], wants)) run[1] = to;
        else {
          flush();
          run = [from, to, wants];
        }
      }
      flush();
    }
    return out;
  }

  /** The text `changes`' deletes take from `base`, in order, each against the state before it. */
  static removed(base: string, changes: readonly Text[]): string {
    let text = base;
    let removed = "";
    for (const change of changes) {
      const from = advance(text, 0, change.rank);
      if (change.kind === "delete") {
        const to = advance(text, from, change.len);
        removed += text.slice(from, to);
        text = text.slice(0, from) + text.slice(to);
      } else text = text.slice(0, from) + change.text + text.slice(from);
    }
    return removed;
  }

  #push(path: Path, change: Change): void {
    const edit = { path, change };
    this.clock += minted(edit);
    this.edits.push(edit);
  }

  /** `fresh`: the container of an item this record places, which the base lacks. */
  #container(path: Path, written: Value, fresh: boolean): void {
    const base = this.base;
    const kind = Schema.at(base.kind, path);
    if (kind === undefined)
      throw new EmbeddedInvalidArgumentError("no field is declared at a path the value writes");
    switch (kind.kind) {
      case "text":
        if (typeof written !== "string")
          throw new EmbeddedInvalidArgumentError("a text field's value is a string");
        for (const change of Trim.of(
          fresh ? "" : (base.text(path)?.render() ?? ""),
          written,
        ).changes(written))
          this.#push(path, change);
        return;
      case "rich":
        this.#rich(path, fresh ? undefined : base.text(path), written);
        return;
      case "count":
        this.#count(path, fresh ? 0 : base.count(path), written);
        return;
      case "cell": {
        // A nested cell renders absent until assigned; a field's own renders null.
        const held = fresh ? undefined : base.cell(path);
        const shown = held === undefined && path.length === 0 ? null : held;
        if (shown === undefined || !Values.equal(shown, written))
          this.#push(path, { kind: "cell", value: written });
        return;
      }
      case "set":
        this.#set(path, fresh ? [] : base.set(path), written);
        return;
      case "map":
        this.#map(path, kind, written, fresh);
        return;
      case "list":
      case "tree":
        this.#seq(path, kind, fresh, written);
        return;
      case "value":
        return;
    }
  }

  #count(path: Path, held: number, written: Value): void {
    if (typeof written !== "number")
      throw new EmbeddedInvalidArgumentError("a count's value is a number");
    const delta = written - held;
    if (!Number.isSafeInteger(delta))
      throw new EmbeddedInvalidArgumentError(
        "a count changes by an integer: the written value less the base",
      );
    if (delta !== 0) this.#push(path, { kind: "count", delta });
  }

  /** The held leaves' keys merge-walked against the written members': only a removed one decodes. */
  #set(path: Path, held: readonly Leaf[], written: Value): void {
    if (!Array.isArray(written))
      throw new EmbeddedInvalidArgumentError("a set's value is an array");
    const sorted = written
      .map((value) => ({ key: Key.of(value), value }))
      .sort((a, b) => Values.bytes(a.key, b.key));
    const wanted: { readonly key: Uint8Array; readonly value: Value }[] = [];
    for (const member of sorted) {
      const last = wanted[wanted.length - 1];
      if (last !== undefined && Values.bytes(last.key, member.key) === 0) wanted.pop();
      wanted.push(member);
    }
    let next = 0;
    for (const leaf of held) {
      let found = wanted[next];
      while (found !== undefined && Values.bytes(found.key, leaf.key) < 0) {
        next += 1;
        found = wanted[next];
      }
      if (found === undefined || Values.bytes(found.key, leaf.key) !== 0)
        this.#push(path, { kind: "remove", value: Members.decode(leaf) });
    }
    let at = 0;
    for (const { key, value } of wanted) {
      let leaf = held[at];
      while (leaf !== undefined && Values.bytes(leaf.key, key) < 0) {
        at += 1;
        leaf = held[at];
      }
      if (leaf === undefined || Values.bytes(leaf.key, key) !== 0)
        this.#push(path, { kind: "add", value });
    }
  }

  /** `fresh`: the map of an item this record places, whose plain fields its placement carries. */
  #map(path: Path, kind: Kind & { readonly kind: "map" }, written: Value, fresh: boolean): void {
    if (Values.object(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a map's value is an object");
    const base = this.base;
    if (!fresh) {
      const held = base.map(path);
      const fields = Values.object(written) ?? {};
      const wrote = (key: string): Value | undefined =>
        Object.hasOwn(fields, key) && plainKey(kind, key) ? fields[key] : undefined;
      const changed: (readonly [string, Change])[] = [];
      for (const key in fields) {
        const after = wrote(key);
        if (after !== undefined && !Values.equal(held.get(key), after))
          changed.push([key, { kind: "assign", key, value: after }]);
      }
      for (const [key, before] of held)
        if (
          before !== undefined &&
          wrote(key) === undefined &&
          (Schema.field(kind, key) === undefined || Values.get(written, key) === undefined)
        )
          changed.push([key, { kind: "unset", key }]);
      changed.sort(([a], [b]) => Values.compare(a, b));
      for (const [, change] of changed) this.#push(path, change);
    }
    for (const [key, declared] of kind.fields) {
      const at = child(path, { key });
      const nested = Values.get(written, key);
      if (nested !== undefined) {
        if (fresh || !base.same(at, nested)) {
          this.#container(at, nested, fresh);
          const empty = Schema.empty(declared);
          if (
            empty !== undefined &&
            Values.equal(nested, empty) &&
            (base.unreached?.(at) === true || base.unset?.(at) === true)
          )
            this.#push(path, { kind: "assign", key, value: empty });
        }
      } else if (fresh) continue;
      else if (base.cell(at) !== undefined) this.#push(at, { kind: "clear" });
      else {
        const unset = base.unset?.(at);
        const empty = Schema.empty(declared);
        if (unset !== undefined && empty !== undefined) {
          this.#container(at, empty, false);
          if (!unset && !base.map(path).has(key)) this.#push(path, { kind: "unset", key });
        }
      }
    }
  }

  #rich(path: Path, base: Prose | undefined, written: Value): void {
    if (Values.object(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const text = Values.text(Values.get(written, "text"));
    const trim = Trim.of(base?.render() ?? "", text);
    const first = this.clock;
    for (const change of trim.changes(text)) this.#push(path, change);
    const held: readonly Rendered[] = base?.rich?.render() ?? [];
    const { old, fresh, prefix, suffix } = trim;
    const inserted = fresh - prefix - suffix;
    const kept = fresh - suffix;
    for (const [from, to, key, value] of Diff.#marked(
      [old, fresh, prefix, suffix],
      held,
      written,
    )) {
      const covers = new Covers();
      if (base !== undefined && from < prefix)
        for (const [id, len] of base.order.pieces(from, Math.min(to, prefix))) covers.push(id, len);
      const low = Math.max(from, prefix);
      const high = Math.min(to, prefix + inserted);
      if (low < high) covers.push(new Id(this.writer, first + low - prefix), high - low);
      if (base !== undefined && to > kept)
        for (const [id, len] of base.order.pieces(
          Math.max(from, kept) + old - fresh,
          to + old - fresh,
        ))
          covers.push(id, len);
      this.#push(path, { kind: "mark", from, to, key, value, covers: covers.runs });
    }
  }

  /**
   * The written nodes in pre-order, each with its parent among them and the base item it names:
   * an `_id` the base's render reaches, or for a list of plain values the base item its value's
   * occurrence matches.
   */
  #nodes(path: Path, kind: Kind, lists: Lists, written: Value, reached: Uint8Array): Node[] {
    if (!Array.isArray(written))
      throw new EmbeddedInvalidArgumentError("a list's value is an array");
    const nodes: Node[] = [];
    if (Schema.plain(kind)) {
      const held = new Map<string, number[]>();
      const base = lists.of(NONE);
      let at = 0;
      // The values written where the base holds them, from the front, name the base's items
      // there: every value's occurrence past them is the one counted from the start.
      let front = 0;
      let trimming = true;
      this.base.values(path, (value) => {
        const item = base[at];
        at += 1;
        if (item === undefined) return;
        if (trimming) {
          if (front < written.length && Key.same(value, written[front] ?? null)) {
            front += 1;
            return;
          }
          trimming = false;
        }
        const key = Key.text(value);
        const queue = held.get(key);
        if (queue === undefined) held.set(key, [item]);
        else queue.push(item);
      });
      // Each queue reversed once, so taking its next occurrence is a pop.
      for (const queue of held.values()) queue.reverse();
      written.forEach((value, at) => {
        const id = at < front ? (base[at] ?? NONE) : (held.get(Key.text(value))?.pop() ?? NONE);
        nodes.push({ id, parent: NONE, value });
      });
      return nodes;
    }
    const tree = kind.kind === "tree";
    const stack: [number, readonly Value[], number][] = [[NONE, written, 0]];
    for (;;) {
      const top = stack.pop();
      if (top === undefined) break;
      const [parent, items, at] = top;
      const value = items[at];
      if (value === undefined) continue;
      stack.push([parent, items, at + 1]);
      const named = Values.get(value, "_id");
      let id = NONE;
      if (typeof named === "string") {
        const parsed = Id.parse(named);
        const item = parsed === undefined ? undefined : lists.find(parsed);
        if (item === undefined || reached[item] !== 1)
          throw new EmbeddedInvalidArgumentError(`an _id the field does not hold: ${named}`);
        id = item;
      } else if (named !== undefined)
        throw new EmbeddedInvalidArgumentError("an _id is the string a read gave");
      nodes.push({ id, parent, value });
      if (tree) stack.push([nodes.length - 1, Values.items(Values.get(value, "children")), 0]);
    }
    return nodes;
  }

  #seq(path: Path, kind: Kind, fresh: boolean, written: Value): void {
    const tree = kind.kind === "tree";
    const item = Schema.item(kind);
    const lists = fresh ? new Lists() : Lists.read(this.base, path, tree);
    // The base's items as the application read them: those its render reaches, each under the
    // parent it is first reached under.
    const count = lists.ids.length;
    const reach: (readonly [number, number])[] = [];
    const reached = new Uint8Array(count);
    const parents = new Int32Array(count).fill(NONE);
    const walk: [number, number][] = [[NONE, 0]];
    for (;;) {
      const top = walk.pop();
      if (top === undefined) break;
      const [parent, at] = top;
      const listed = lists.of(parent);
      if (at >= listed.length) continue;
      const id = listed[at] ?? 0;
      walk.push([parent, at + 1]);
      if (reached[id] !== 1) {
        reached[id] = 1;
        parents[id] = parent;
        reach.push([parent, id]);
        if (tree) walk.push([id, 0]);
      }
    }
    const nodes = this.#nodes(path, kind, lists, written, reached);
    const kept = new Int32Array(count).fill(NONE);
    nodes.forEach((node, index) => {
      if (node.id === NONE) return;
      if (kept[node.id] !== NONE)
        throw new EmbeddedInvalidArgumentError(
          `an _id written twice: ${lists.id(node.id)?.text ?? ""}`,
        );
      kept[node.id] = index;
    });
    const children = new Children(nodes);
    const shape: Shape = { written: children, kept, parent: parents, reached };
    const value = (node: Node): Value =>
      Schema.plain(kind) ? node.value : plain(item, node.value);
    const layouts = new Layouts(lists, nodes, shape);
    const minted = new Map<number, Id>();
    const placedUnder = new Map<number, number>();
    const writer = this.writer;
    const node = (at: number): Node => {
      const found = nodes[at];
      if (found === undefined) throw new EmbeddedInvariantError("sequence: a node past the list");
      return found;
    };
    // Parents in pre-order: the root, then each written node.
    for (let parent = NONE; parent < nodes.length; parent++) {
      const written = children.of(parent);
      if (written.length === 0) continue;
      const existing =
        parent === NONE ? NONE : node(parent).id === NONE ? undefined : node(parent).id;
      // A list the value leaves as the base holds it moves, places and retracts nothing.
      if (existing !== undefined) {
        const held = lists.of(existing);
        if (
          held.length === written.length &&
          held.every((id, at) => node(written[at] ?? 0).id === id && under(shape, id, existing))
        )
          continue;
      }
      let at = 0;
      while (at < written.length) {
        const index = written[at] ?? 0;
        const id = node(index).id;
        if (id === NONE) {
          // Fresh items in a row: one placement.
          const values: Value[] = [];
          if (existing !== undefined) {
            const slots = layouts.slots(existing);
            const rank = slots.before(layouts.fresh[index] ?? 0);
            while (at < written.length && node(written[at] ?? 0).id === NONE) {
              const fresh = written[at] ?? 0;
              slots.add(layouts.fresh[fresh] ?? 0, 1);
              minted.set(fresh, new Id(writer, this.clock + values.length));
              values.push(value(node(fresh)));
              at++;
            }
            this.#push(path, { kind: "place", parent: lists.id(existing), rank, values });
          } else {
            const into = minted.get(parent);
            const rank = placedUnder.get(parent) ?? 0;
            while (at < written.length && node(written[at] ?? 0).id === NONE) {
              const fresh = written[at] ?? 0;
              minted.set(fresh, new Id(writer, this.clock + values.length));
              values.push(value(node(fresh)));
              at++;
            }
            placedUnder.set(parent, rank + values.length);
            this.#push(path, { kind: "place", parent: into, rank, values });
          }
          continue;
        }
        const from = parents[id] ?? NONE;
        const moved = lists.id(id);
        if (moved === undefined) throw new EmbeddedInvariantError("sequence: a node no id names");
        if (existing !== undefined) {
          layouts.lay(existing);
          if (from === existing && layouts.anchored(id)) {
            at++;
            continue;
          }
          const source = layouts.slots(from);
          const old = layouts.old[id] ?? 0;
          const rankFrom = source.before(old);
          source.add(old, -1);
          const slot = layouts.fresh[index] ?? 0;
          const target = layouts.slots(existing);
          const rankTo = target.before(slot);
          target.add(slot, 1);
          this.#push(path, {
            kind: "move",
            from: lists.id(from),
            at: rankFrom,
            to: lists.id(existing),
            rank: rankTo,
            id: moved,
          });
        } else {
          const source = layouts.slots(from);
          const old = layouts.old[id] ?? 0;
          const rankFrom = source.before(old);
          source.add(old, -1);
          const rank = placedUnder.get(parent) ?? 0;
          this.#push(path, {
            kind: "move",
            from: lists.id(from),
            at: rankFrom,
            to: minted.get(parent),
            rank,
            id: moved,
          });
          placedUnder.set(parent, rank + 1);
        }
        at++;
      }
    }
    // Retractions, after every move: each dropped node whose parent stays.
    for (const [parent, id] of reach) {
      if (kept[id] !== NONE || (parent !== NONE && kept[parent] === NONE)) continue;
      const slots = layouts.slots(parent);
      const slot = layouts.old[id] ?? 0;
      const rank = slots.before(slot);
      slots.add(slot, -1);
      const retracted = lists.id(id);
      if (retracted === undefined) throw new EmbeddedInvariantError("sequence: a node no id names");
      this.#push(path, { kind: "retract", parent: lists.id(parent), rank, id: retracted });
    }
    // Each item's fields, in pre-order; a plain value has none, and an item the value leaves as the
    // base renders it changes none.
    if (Schema.plain(kind)) return;
    nodes.forEach((held, index) => {
      const known = lists.id(held.id);
      if (known !== undefined && this.base.sameItem(path, known, held.value)) return;
      const id = known ?? minted.get(index);
      if (id === undefined) throw new EmbeddedInvariantError("sequence: a node no id names");
      this.#container(child(path, { item: id }), held.value, known === undefined);
    });
  }
}
